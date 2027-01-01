//! 管理画面から変える、サーバーの設定 (→ docs/access.md「ロールと操作」)。`admin` だけが読み書きできる。
//!
//! 値は `config.toml` に書き、保存したらすぐ効かせる。ポートは、新しい番号を開けたときだけ保存して切り替える
//! (→ `crate::listen`)。
//! 書き換えは `toml_edit` で行い、手で書いたほかの項目やコメントは残す。

use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::auth::{AdminUser, ConfirmedAdmin};
use crate::computer::AppRequest;
use crate::config::{self, Config, UploadConfig};
use crate::error::{AppError, AppJson, run_blocking};
use crate::listen::{ListenPort, Opened};
use crate::session;
use crate::state::AppState;

use super::error_detail::ValidationDetail;
use super::operations::{Op, record_changes};

/// アップロードの上限の上限 (MiB)。100 GiB。桁を打ち間違えたときに気づけるよう、実用の範囲で止める。
const MAX_UPLOAD_MAX_SIZE_MB: u64 = 100 * 1024;
/// セッションの有効日数の上限。10年。
const MAX_SESSION_EXPIRY_DAYS: i64 = 3650;

/// 管理画面で変えられる設定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerSettings {
    /// 待ち受けるポート。
    pub port: u16,
    /// 共有へのファイルのアップロード1件あたりの上限 (MiB)。`None` なら上限なし。
    pub upload_max_size_mb: Option<u64>,
    /// 最後に使ってから、ログインが切れるまでの日数。0 なら期限なし。
    pub session_expiry_days: i64,
}

impl ServerSettings {
    pub fn from_config(config: &Config) -> Self {
        Self {
            port: config.server.port,
            upload_max_size_mb: config.upload.max_size_mb,
            session_expiry_days: config.session.expiry_days,
        }
    }
}

/// 今効いている設定のうち、ポート以外。セッションの層と要求の処理が、要求ごとに読む。
/// ポートは、ずらして起動したときなどに保存した値と違うので、`ListenPort` が持つ。
#[derive(Debug, Clone)]
pub struct RunningSettings(Arc<RwLock<ServerSettings>>);

impl RunningSettings {
    pub fn from_config(config: &Config) -> Self {
        Self(Arc::new(RwLock::new(ServerSettings::from_config(config))))
    }

    fn get(&self) -> ServerSettings {
        *self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn session_expiry_days(&self) -> i64 {
        self.get().session_expiry_days
    }

    /// 1ファイルあたりの最大バイト数。上限なしなら `None`。
    pub fn upload_max_bytes(&self) -> Option<u64> {
        let max_size_mb = self.get().upload_max_size_mb;
        UploadConfig { max_size_mb }.max_bytes()
    }

    fn apply(&self, saved: ServerSettings) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = saved;
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerSettingsResponse {
    /// `config.toml` に書かれている値 (無ければ既定値)。
    saved: ServerSettings,
    /// 実際に待ち受けているポート。保存したポートを使えずにほかの番号で動いているときは、保存した値と違う。
    running_port: u16,
    /// `config.toml` に書いていないときの値。画面が、変えてある項目に印を付け、戻せるようにするため。
    defaults: ServerSettings,
}

impl ServerSettingsResponse {
    fn new(saved: ServerSettings, listen: &ListenPort) -> Self {
        Self {
            saved,
            running_port: listen.port(),
            defaults: ServerSettings::from_config(&Config::default()),
        }
    }
}

#[utoipa::path(
    get,
    path = "/admin/server-settings",
    responses(
        (status = OK, body = ServerSettingsResponse, description = "保存した値・待ち受けているポート・既定の値"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "admin以外"),
        (status = 409, body = crate::error::ErrorResponse, description = "config.toml を読めない"),
    )
)]
async fn get_server_settings(
    _admin: AdminUser,
    State(state): State<AppState>,
) -> Result<Json<ServerSettingsResponse>, AppError> {
    let saved = ServerSettings::from_config(&load_config(&state).await?);
    Ok(Json(ServerSettingsResponse::new(saved, &state.listen)))
}

#[utoipa::path(
    put,
    path = "/admin/server-settings",
    request_body = ServerSettings,
    responses(
        (status = OK, body = ServerSettingsResponse, description = "保存した後の値"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "admin以外・パスワードの確かめ直しが要る"),
        (status = 409, body = crate::error::ErrorResponse, description = "config.toml を読めない"),
        (status = 422, body = crate::error::ErrorResponse, description = "範囲の外の値・使えないポート"),
    )
)]
async fn update_server_settings(
    admin: ConfirmedAdmin,
    State(state): State<AppState>,
    AppJson(payload): AppJson<ServerSettings>,
) -> Result<Json<ServerSettingsResponse>, AppError> {
    validate(&payload)?;
    let Saved { before, saved, .. } = save(&state, move |before, listen| {
        // ポートを変えていない保存では開かない。ずらして起動しているときに、ほかの項目を保存できなくなるため。
        let port_change = if payload.port == before.port {
            PortChange::Keep
        } else {
            PortChange::Switch(open_port(listen, payload.port)?)
        };
        Ok((payload, port_change, ()))
    })
    .await?;
    record_changes(
        &state.pool,
        Op::UpdateServerSettings,
        &admin,
        &before,
        &saved,
    )
    .await;
    tracing::info!(?payload, "server settings saved");
    Ok(Json(ServerSettingsResponse::new(saved, &state.listen)))
}

/// `save` の結果。
pub(super) struct Saved<T> {
    pub before: ServerSettings,
    pub saved: ServerSettings,
    /// `plan` が決めたときに分かったこと。
    pub noted: T,
}

/// 設定を書いた後の、待ち受けるポート。
pub(super) enum PortChange {
    /// 変えない。
    Keep,
    /// 開いたポートに切り替える。
    Switch(Opened),
    /// 書いたポートを今は開けないので、今のポートで動き続けて知らせる。次の起動では、書いたポートから試す。
    StayMovedFrom(u16),
}

/// 設定を `config.toml` に書き、すぐ効かせる。`plan` は、書く前の値から、書く値と、待ち受けるポートをどうするかを決める。
/// ポートは書く前に開く。書けなければ、開いたものは捨てられて閉じる。
pub(super) async fn save<T: Send + 'static>(
    state: &AppState,
    plan: impl FnOnce(ServerSettings, &ListenPort) -> Result<(ServerSettings, PortChange, T), AppError>
    + Send
    + 'static,
) -> Result<Saved<T>, AppError> {
    // 別のタスクで動かす。接続が切れてハンドラが捨てられても、書いた値を効かせ終えるまで続け、
    // その間は次の保存を待たせるため。
    let guard = state.config_write_lock.clone().lock_owned().await;
    let path = state.config_path.clone();
    let running = state.running_settings.clone();
    let listen = state.listen.clone();
    let owner = state.owner.clone();
    let pool = state.pool.clone();
    tokio::spawn(async move {
        let _guard = guard;
        let opening = listen.clone();
        let (before, saved, port_change, noted) = run_blocking(move || {
            let before = read_saved(&path)?;
            let (settings, port_change, noted) = plan(before, &opening)?;
            write_saved(&path, &settings)?;
            Ok::<_, AppError>((before, read_saved(&path)?, port_change, noted))
        })
        .await??;
        // 効かせる前に直す。後にすると、新しい日数で延ばしたばかりの期限まで直すため。
        // 直せなくても、使っている端末は次に使ったときに新しい日数になるので、保存は成功にする。
        if let Err(err) = session::change_expiry(
            &pool,
            running.session_expiry_days(),
            saved.session_expiry_days,
        )
        .await
        {
            tracing::warn!(error = %crate::error::error_chain(&err), "updating the expiry of existing sessions failed");
        }
        running.apply(saved);
        let notice = match port_change {
            PortChange::Keep => None,
            PortChange::Switch(opened) => {
                listen.switch_to(opened).then_some(AppRequest::PortSettled)
            }
            PortChange::StayMovedFrom(configured) => Some(AppRequest::PortMoved {
                configured,
                actual: listen.stay_moved_from(configured),
            }),
        };
        if let (Some(notice), Some(owner)) = (notice, owner) {
            (owner.app)(notice);
        }
        Ok::<_, AppError>(Saved {
            before,
            saved,
            noted,
        })
    })
    .await?
}

/// ブラウザーが接続を断るポート。WHATWG Fetch の「bad port」の表をそのまま写した
/// (https://fetch.spec.whatwg.org/#port-blocking 。2026-11-14 の版)。主なブラウザーはこの表に従って断る。
/// 0 は前の検査で断るので含めない。
pub(crate) const BROWSER_BLOCKED_PORTS: &[u16] = &[
    1, 7, 9, 11, 13, 15, 17, 19, 20, 21, 22, 23, 25, 37, 42, 43, 53, 69, 77, 79, 87, 95, 101, 102,
    103, 104, 109, 110, 111, 113, 115, 117, 119, 123, 135, 137, 139, 143, 161, 179, 389, 427, 465,
    512, 513, 514, 515, 526, 530, 531, 532, 540, 548, 554, 556, 563, 587, 601, 636, 989, 990, 993,
    995, 1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566, 6665, 6666, 6667, 6668,
    6669, 6679, 6697, 10080,
];

pub(super) fn validate(settings: &ServerSettings) -> Result<(), AppError> {
    if settings.port == 0 {
        return Err(AppError::Validation("port must be 1 or greater".into()));
    }
    if BROWSER_BLOCKED_PORTS.contains(&settings.port) {
        return Err(AppError::ValidationDetailed {
            message: format!("browsers refuse to open port {}", settings.port),
            detail: ValidationDetail::PortBlockedByBrowsers {
                port: settings.port,
            },
        });
    }
    if settings
        .upload_max_size_mb
        .is_some_and(|mb| !(1..=MAX_UPLOAD_MAX_SIZE_MB).contains(&mb))
    {
        return Err(AppError::Validation(format!(
            "uploadMaxSizeMb must be between 1 and {MAX_UPLOAD_MAX_SIZE_MB}"
        )));
    }
    if !(0..=MAX_SESSION_EXPIRY_DAYS).contains(&settings.session_expiry_days) {
        return Err(AppError::Validation(format!(
            "sessionExpiryDays must be between 0 and {MAX_SESSION_EXPIRY_DAYS}"
        )));
    }
    Ok(())
}

pub(super) fn open_port(listen: &ListenPort, port: u16) -> Result<Opened, AppError> {
    listen.open(port).map_err(|err| {
        tracing::warn!(port, %err, "the new port is unavailable");
        AppError::ValidationDetailed {
            message: format!("port {port} is unavailable: {err}"),
            detail: ValidationDetail::PortUnavailable { port },
        }
    })
}

/// `config.toml` が壊れている (起動した後に手で書き換えた等) ときは、書き換えずに知らせる。
/// 読めない形のまま上書きすると、手で書いた内容を消してしまうため。
fn broken_config(reason: impl std::fmt::Display) -> AppError {
    AppError::ConfigUnreadable(format!("config.toml cannot be read: {reason}"))
}

/// `config.toml` を読む。無ければ既定値。
fn read_config(path: &Path) -> Result<Config, AppError> {
    Config::load_from(path).map_err(|err| match err {
        config::Error::Read { source, .. } => AppError::Io(source),
        config::Error::Parse { position, .. } => broken_config(position),
        err => broken_config(err),
    })
}

/// 書き込みと重ならないよう `config_write_lock` を取って、`config.toml` を読む。
pub(super) async fn load_config(state: &AppState) -> Result<Config, AppError> {
    let guard = state.config_write_lock.clone().lock_owned().await;
    let path = state.config_path.clone();
    run_blocking(move || {
        let _guard = guard;
        read_config(&path)
    })
    .await?
}

fn read_saved(path: &Path) -> Result<ServerSettings, AppError> {
    Ok(ServerSettings::from_config(&read_config(path)?))
}

fn write_saved(path: &Path, settings: &ServerSettings) -> Result<(), AppError> {
    config::edit_file(path, |doc| apply(doc, settings)).map_err(edit_error)
}

/// `config.toml` を書き換えられなかった理由。
pub(super) fn edit_error(err: config::EditError) -> AppError {
    match err {
        config::EditError::Io(err) => AppError::Io(err),
        config::EditError::Broken(reason) => broken_config(reason),
    }
}

/// 該当する項目だけを書き換える。表 (`[server]` など) が無ければ足す。
fn apply(doc: &mut toml_edit::DocumentMut, settings: &ServerSettings) -> Result<(), String> {
    config::set_value(doc, "server", "port", i64::from(settings.port))?;
    // 上限は `validate` で i64 に収まる範囲に絞ってある。上限なしは 0 と書く。項目が無ければ既定 (上限なし) に任せる。
    match settings.upload_max_size_mb {
        Some(mb) => config::set_value(doc, "upload", "max_size_mb", mb as i64)?,
        None => config::reset_value(doc, "upload", "max_size_mb", 0),
    }
    config::set_value(doc, "session", "expiry_days", settings.session_expiry_days)
}

pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_server_settings, update_server_settings))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: ServerSettings = ServerSettings {
        port: 3100,
        upload_max_size_mb: Some(500),
        session_expiry_days: 30,
    };

    /// `text` を読み、`settings` を書き込んだ結果の文字列。
    fn apply_to(text: &str, settings: &ServerSettings) -> Result<String, String> {
        let mut doc: toml_edit::DocumentMut = text.parse().map_err(|err| format!("{err}"))?;
        apply(&mut doc, settings)?;
        Ok(doc.to_string())
    }

    #[test]
    fn apply_keeps_other_items_and_comments() {
        let text = "# 手で書いたコメント\n[server]\nbind = \"127.0.0.1\" # 右のコメント\nport = 8370\n\n[log]\nfilter = \"debug\"\n";
        let updated = apply_to(text, &SETTINGS).expect("書き換えられなかった");
        assert!(updated.contains("# 手で書いたコメント"), "{updated}");
        assert!(
            updated.contains("bind = \"127.0.0.1\" # 右のコメント"),
            "{updated}"
        );
        assert!(updated.contains("filter = \"debug\""), "{updated}");

        let config: Config = toml::from_str(&updated).expect("書き換えた結果が読めない");
        assert_eq!(ServerSettings::from_config(&config), SETTINGS);
        assert_eq!(config.server.bind.to_string(), "127.0.0.1");
    }

    /// 書き換える項目そのものに付けたコメントも残す。
    #[test]
    fn apply_keeps_comments_of_the_changed_items() {
        let text = "[server]\n# 上のコメント\nport = 8370 # 右のコメント\n\n[upload]\n# 上限のコメント\nmax_size_mb = 100 # 上限の右\n";
        let updated = apply_to(text, &SETTINGS).expect("書き換えられなかった");
        assert_eq!(
            updated,
            "[server]\n# 上のコメント\nport = 3100 # 右のコメント\n\n[upload]\n# 上限のコメント\nmax_size_mb = 500 # 上限の右\n\n[session]\nexpiry_days = 30\n"
        );
        let unlimited = ServerSettings {
            upload_max_size_mb: None,
            ..SETTINGS
        };
        let updated = apply_to(text, &unlimited).expect("書き換えられなかった");
        assert!(
            updated.contains("# 上限のコメント\nmax_size_mb = 0 # 上限の右\n"),
            "{updated}"
        );
    }

    #[test]
    fn apply_to_empty_file_adds_tables() {
        let updated = apply_to("", &SETTINGS).expect("書き換えられなかった");
        let config: Config = toml::from_str(&updated).expect("書き換えた結果が読めない");
        assert_eq!(ServerSettings::from_config(&config), SETTINGS);
    }

    #[test]
    fn apply_lifts_the_upload_cap_when_unlimited() {
        let text = "[upload]\nmax_size_mb = 100\n";
        let unlimited = ServerSettings {
            upload_max_size_mb: None,
            ..SETTINGS
        };
        let updated = apply_to(text, &unlimited).expect("書き換えられなかった");
        let config: Config = toml::from_str(&updated).expect("書き換えた結果が読めない");
        assert_eq!(ServerSettings::from_config(&config), unlimited);
        assert!(validate(&unlimited).is_ok());
        let updated = apply_to("", &unlimited).expect("書き換えられなかった");
        assert!(!updated.contains("max_size_mb"), "{updated}");
    }

    #[test]
    fn apply_rejects_a_non_table_section() {
        assert!(apply_to("server = 1\n", &SETTINGS).is_err());
    }

    #[test]
    fn validate_rejects_out_of_range() {
        assert!(validate(&SETTINGS).is_ok());
        assert!(
            validate(&ServerSettings {
                session_expiry_days: 0,
                ..SETTINGS
            })
            .is_ok()
        );
        for bad in [
            ServerSettings {
                port: 0,
                ..SETTINGS
            },
            ServerSettings {
                port: 6000,
                ..SETTINGS
            },
            ServerSettings {
                port: 10080,
                ..SETTINGS
            },
            ServerSettings {
                upload_max_size_mb: Some(0),
                ..SETTINGS
            },
            ServerSettings {
                upload_max_size_mb: Some(MAX_UPLOAD_MAX_SIZE_MB + 1),
                ..SETTINGS
            },
            ServerSettings {
                session_expiry_days: -1,
                ..SETTINGS
            },
            ServerSettings {
                session_expiry_days: MAX_SESSION_EXPIRY_DAYS + 1,
                ..SETTINGS
            },
        ] {
            assert!(validate(&bad).is_err(), "{bad:?}");
        }
    }
}
