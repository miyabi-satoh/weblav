//! バックアップに入れる設定と、それを戻す処理 (→ docs/access.md「バックアップとリストア」)。

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::RestoreBackupResponse;
use crate::api::app_window::computer_settings;
use crate::api::server_settings::{self, ServerSettings};
use crate::computer::ComputerSettingsChange;
use crate::config::{self, Config, TrayLanguage};
use crate::error::{AppError, error_chain, run_blocking};
use crate::state::AppState;

/// バックアップに入れる設定。
///
/// ADR: 画面で変えられるものだけを、ここに挙げて入れる。`config.toml` の写しから除く形にしない。
/// 手で書く項目には、セッションの署名の鍵 (`session.secret`) のように外へ出してはいけないものや、
/// `bind`・`secure_cookie` のように、戻すと開けなくなったりログインできなくなったりしうるものがあるため。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BackupSettings {
    port: u16,
    upload_max_size_mb: Option<u64>,
    session_expiry_days: i64,
    menu_language: TrayLanguage,
}

impl BackupSettings {
    fn from_config(config: &Config) -> Self {
        let server = ServerSettings::from_config(config);
        Self {
            port: server.port,
            upload_max_size_mb: server.upload_max_size_mb,
            session_expiry_days: server.session_expiry_days,
            menu_language: config.tray.language,
        }
    }
}

/// バックアップから読んだ設定。受け取ったファイルの値なので、サイト設定で保存できないものは `None` にして戻さない。
#[derive(Debug, Default, PartialEq, Eq)]
struct Usable {
    port: Option<u16>,
    /// 内側の `None` は上限なし。
    upload_max_size_mb: Option<Option<u64>>,
    session_expiry_days: Option<i64>,
    menu_language: Option<TrayLanguage>,
    /// ポートの番号だが、サイト設定では保存できないもの。
    refused_port: Option<u16>,
}

impl Usable {
    fn read(settings: &Value) -> Self {
        // 1つの項目だけを差し替えて、保存のときと同じ検査に通す。ほかの項目の誤りで断られないようにするため。
        let defaults = ServerSettings::from_config(&Config::default());
        let accepted = |candidate: ServerSettings| server_settings::validate(&candidate).is_ok();

        let (port, refused_port) = match item(settings, "port") {
            Some(port) if accepted(ServerSettings { port, ..defaults }) => (Some(port), None),
            refused => (None, refused),
        };
        Self {
            port,
            refused_port,
            upload_max_size_mb: item(settings, "uploadMaxSizeMb").filter(|&upload_max_size_mb| {
                accepted(ServerSettings {
                    upload_max_size_mb,
                    ..defaults
                })
            }),
            session_expiry_days: item(settings, "sessionExpiryDays").filter(
                |&session_expiry_days| {
                    accepted(ServerSettings {
                        session_expiry_days,
                        ..defaults
                    })
                },
            ),
            menu_language: item(settings, "menuLanguage"),
        }
    }
}

fn item<T: DeserializeOwned>(settings: &Value, key: &str) -> Option<T> {
    serde_json::from_value(settings.get(key)?.clone()).ok()
}

async fn read_config(state: &AppState) -> Result<Config, AppError> {
    let guard = state.config_write_lock.clone().lock_owned().await;
    let path = state.config_path.clone();
    run_blocking(move || {
        let _guard = guard;
        server_settings::read_config(&path)
    })
    .await?
}

/// バックアップに入れる、今の設定。`config.toml` を読めなくても、データのバックアップは取れるよう、設定だけを省く。
pub(super) async fn collect(state: &AppState) -> Option<Value> {
    let config = read_config(state)
        .await
        .inspect_err(|err| tracing::warn!(error = %error_chain(err), "the settings are left out of the backup"))
        .ok()?;
    serde_json::to_value(BackupSettings::from_config(&config)).ok()
}

/// 戻すとポートが変わるときの、新しいポート。確認の画面に出す。
pub(super) async fn new_port(state: &AppState, settings: &Value) -> Option<u16> {
    let port = Usable::read(settings).port?;
    let saved = read_config(state).await.ok()?.server.port;
    (port != saved && port != state.listen.port()).then_some(port)
}

/// 設定を `config.toml` に書いて、すぐ効かせる。データはもう戻っているので、失敗は返す値で知らせる。
pub(super) async fn restore(state: &AppState, settings: &Value) -> RestoreBackupResponse {
    let usable = Usable::read(settings);
    let menu_language = usable.menu_language;
    let mut response = RestoreBackupResponse::default();
    match restore_server(state, usable).await {
        Ok(unusable_port) => response.unusable_port = unusable_port,
        Err(err) => {
            tracing::warn!(error = %error_chain(&err), "restoring the server settings failed");
            response.settings_failed = true;
        }
    }
    if let Some(language) = menu_language
        && let Err(err) = restore_menu_language(state, language).await
    {
        tracing::warn!(error = %error_chain(&err), "restoring the menu language failed");
        response.settings_failed = true;
    }
    response
}

/// メニューの表示言語のほかを戻す。バックアップのポートを使えなければ今のポートのままにし、使えなかったポートを返す。
async fn restore_server(state: &AppState, usable: Usable) -> Result<Option<u16>, AppError> {
    let saved = server_settings::save(state, move |before, listen| {
        let mut unusable_port = usable.refused_port;
        let mut opened = None;
        let mut port = before.port;
        if let Some(wanted) = usable.port.filter(|&wanted| wanted != before.port) {
            match server_settings::open_port(listen, wanted) {
                Ok(listener) => {
                    port = wanted;
                    opened = Some(listener);
                }
                Err(_) => unusable_port = Some(wanted),
            }
        }
        let settings = ServerSettings {
            port,
            upload_max_size_mb: usable
                .upload_max_size_mb
                .unwrap_or(before.upload_max_size_mb),
            session_expiry_days: usable
                .session_expiry_days
                .unwrap_or(before.session_expiry_days),
        };
        Ok((settings, opened, unusable_port))
    })
    .await?;
    Ok(saved.noted)
}

/// メニューの表示言語を戻す。トレイがあれば、サイト設定で変えるときと同じく頼む。
async fn restore_menu_language(state: &AppState, language: TrayLanguage) -> Result<(), AppError> {
    if read_config(state).await?.tray.language == language {
        return Ok(());
    }
    if state.owner.is_some() {
        let change = ComputerSettingsChange {
            menu_language: Some(language),
            ..Default::default()
        };
        computer_settings(state, change).await?;
        return Ok(());
    }
    let guard = state.config_write_lock.clone().lock_owned().await;
    let path = state.config_path.clone();
    run_blocking(move || {
        let _guard = guard;
        config::write_tray_language(&path, language).map_err(server_settings::edit_error)
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_values_the_settings_page_accepts_are_restored() {
        assert_eq!(
            Usable::read(&json!({
                "port": 3100,
                "uploadMaxSizeMb": null,
                "sessionExpiryDays": 30,
                "menuLanguage": "en",
                "secret": "ignored"
            })),
            Usable {
                port: Some(3100),
                upload_max_size_mb: Some(None),
                session_expiry_days: Some(30),
                menu_language: Some(TrayLanguage::En),
                refused_port: None,
            }
        );
        // 1つの項目が使えなくても、ほかは戻す。
        assert_eq!(
            Usable::read(&json!({
                "port": 6000,
                "uploadMaxSizeMb": 0,
                "sessionExpiryDays": 7,
                "menuLanguage": "xx"
            })),
            Usable {
                session_expiry_days: Some(7),
                refused_port: Some(6000),
                ..Usable::default()
            }
        );
        for broken in [
            json!({}),
            json!("text"),
            json!({"port": "8370"}),
            json!({"port": 70000}),
        ] {
            assert_eq!(Usable::read(&broken), Usable::default(), "{broken}");
        }
    }
}
