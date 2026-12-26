//! 終わる前に、次の WebLAV を起動する (→ docs/distribution.md「システムトレイ (`weblav`)」)。

use std::path::Path;
use std::time::Duration;

use super::{TrayLocale, app_window};

/// 再起動の前にウィンドウが開いていたことと、閉じていたことを表す、渡すファイルの中身。
const WINDOW_OPEN: &str = "window-open";
const WINDOW_CLOSED: &str = "window-closed";

/// 渡したものを使う期限。次の WebLAV が設定の書き間違いなどで起動できず、読まれずに残ったものを、
/// 後のふつうの起動に効かせない。
const WINDOW_STATE_LIFETIME: Duration = Duration::from_secs(120);

/// 再起動で起動したとき、その前にウィンドウが開いていたか。ふつうの起動なら `None`。
/// 次の起動に効かないよう、読んだら消す。
pub fn take_window_state(path: &Path) -> Option<bool> {
    let text = std::fs::read_to_string(path).ok()?;
    let age = std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|saved| saved.elapsed().ok());
    remove_window_state(path);
    if age.is_none_or(|age| age > WINDOW_STATE_LIFETIME) {
        return None;
    }
    match text.as_str() {
        WINDOW_OPEN => Some(true),
        WINDOW_CLOSED => Some(false),
        _ => None,
    }
}

/// ADR: 起動の引数で渡さない。macOS のサンドボックスの中から `open` で開くと、引数が相手に渡らないため。
fn save_window_state(path: &Path, open: bool) {
    let text = if open { WINDOW_OPEN } else { WINDOW_CLOSED };
    if let Err(err) = std::fs::write(path, text) {
        // 渡せなくても、設定のとおりに起動する。
        tracing::warn!(%err, "failed to hand over the window state");
    }
}

fn remove_window_state(path: &Path) {
    if let Err(err) = std::fs::remove_file(path) {
        tracing::warn!(%err, "failed to remove the window state");
    }
}

/// サーバーを止めきってから呼ぶ。二重起動のロックが外れているので、次の WebLAV は待たずに動き出す。
/// 起動できなければ、このまま終わって何も動いていない状態になるので、開き直すよう伝える。
///
/// `window_open` は、終わる前にウィンドウが開いていたか。次の WebLAV は、設定によらず同じ状態で始める。
/// メニューから再起動したのにウィンドウが消えたままだと失敗に見え、閉じて使っている人には余計なウィンドウが出るため。
pub fn launch(locale: TrayLocale, window_open: bool, state_path: &Path) {
    save_window_state(state_path, window_open);
    match platform::launch() {
        Ok(()) => tracing::info!("started the next instance"),
        Err(error) => {
            tracing::error!(%error, "failed to start the next instance");
            remove_window_state(state_path);
            let title = match locale {
                TrayLocale::Ja => "WebLAV を起動し直せませんでした。もう一度開いてください。",
                TrayLocale::En => "WebLAV couldn't restart. Open it again.",
            };
            app_window::show_error(title, &error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 次の起動にだけ効く。再起動の後の、ふつうの起動には残らない。
    #[test]
    fn the_window_state_is_handed_over_once() {
        let tmp = crate::test_support::TempDir::new("restart");
        let path = tmp.path().join("weblav.restart");
        assert_eq!(take_window_state(&path), None);
        for open in [true, false] {
            save_window_state(&path, open);
            assert_eq!(take_window_state(&path), Some(open));
            assert_eq!(take_window_state(&path), None);
        }
    }

    #[test]
    fn a_window_state_left_unread_expires() {
        let tmp = crate::test_support::TempDir::new("restart-expired");
        let path = tmp.path().join("weblav.restart");
        save_window_state(&path, false);
        let old = std::time::SystemTime::now() - WINDOW_STATE_LIFETIME * 2;
        std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(old))
            .expect("更新時刻を戻せるはず");
        assert_eq!(take_window_state(&path), None);
        assert!(!path.exists(), "残さないはず");
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::path::Path;
    use std::process::Command;

    /// ADR: 実行ファイルを直に起動しない。サンドボックスの中から起動した子は親のサンドボックスを継いで、
    /// アプリとして動けないため。`open` は LaunchServices に頼むので、Finder から開いたのと同じになる。
    /// `-n` は、終わりかけの自分が前に出されるだけで終わらないように付ける。
    pub fn launch() -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|err| err.to_string())?;
        let mut command = match exe.ancestors().find(|path| is_bundle(path)) {
            Some(bundle) => {
                let mut command = Command::new("/usr/bin/open");
                command.arg("-n");
                // `open` は環境変数を渡さない。置き場を変えて動かしているとき (開発・e2e) に、別のデータで動き出さないように。
                if let Some(home) = std::env::var_os("WEBLAV_HOME") {
                    let mut value = std::ffi::OsString::from("WEBLAV_HOME=");
                    value.push(home);
                    command.arg("--env").arg(value);
                }
                command.arg(bundle);
                command
            }
            // 開発中の、.app に入れていない実行ファイル。
            None => {
                return Command::new(exe)
                    .spawn()
                    .map(drop)
                    .map_err(|err| err.to_string());
            }
        };
        let output = command.output().map_err(|err| err.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
        }
    }

    fn is_bundle(path: &Path) -> bool {
        path.extension().is_some_and(|extension| extension == "app")
    }
}

#[cfg(windows)]
mod platform {
    use windows::Win32::Storage::Packaging::Appx::GetCurrentApplicationUserModelId;
    use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::{
        AO_NONE, ApplicationActivationManager, IApplicationActivationManager,
    };
    use windows::core::{HSTRING, PCWSTR, PWSTR};

    /// ADR: MSIX では実行ファイルを直に起動しない。子のプロセスはパッケージの外で動くことがあり、
    /// 設定とデータの置き場所 (パッケージごとの場所にリダイレクトされる) が変わるため。
    /// アプリの ID で起動すると、スタートメニューから開いたのと同じになる。
    pub fn launch() -> Result<(), String> {
        super::super::allow_foreground();
        let Some(id) = application_id() else {
            // 開発中の、パッケージに入れていない実行ファイル。
            return std::env::current_exe()
                .and_then(|exe| std::process::Command::new(exe).spawn())
                .map(drop)
                .map_err(|err| err.to_string());
        };
        // COM は、イベントループ (tao) がこのスレッドで初期化している。
        unsafe {
            CoCreateInstance::<_, IApplicationActivationManager>(
                &ApplicationActivationManager,
                None,
                CLSCTX_LOCAL_SERVER,
            )
            .and_then(|manager| {
                manager.ActivateApplication(&HSTRING::from(id), PCWSTR::null(), AO_NONE)
            })
        }
        .map(drop)
        .map_err(|err| err.to_string())
    }

    /// パッケージの中で動いているときの、アプリの ID (AUMID)。
    fn application_id() -> Option<String> {
        // APPLICATION_USER_MODEL_ID_MAX_LENGTH (130) と、終わりの NUL。
        let mut buffer = [0_u16; 131];
        let mut len = buffer.len() as u32;
        unsafe { GetCurrentApplicationUserModelId(&mut len, Some(PWSTR(buffer.as_mut_ptr()))) }
            .ok()
            .ok()?;
        // 返る長さは、終わりの NUL を含む。
        String::from_utf16(buffer.get(..(len as usize).checked_sub(1)?)?).ok()
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::process::Command;

    pub fn launch() -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|err| err.to_string())?;
        Command::new(installed_path(exe.as_os_str()))
            // 前の起動のときに受け取った、ウィンドウを前に出してよい印。使い終わっている。
            .env_remove("XDG_ACTIVATION_TOKEN")
            .env_remove("DESKTOP_STARTUP_ID")
            .spawn()
            .map(drop)
            .map_err(|err| err.to_string())
    }

    /// 動いている間にパッケージが更新されると、Linux は自分のパスの後ろに ` (deleted)` を付けて返す。
    /// 同じ場所にある新しい版を起動する。
    fn installed_path(exe: &OsStr) -> OsString {
        let bytes = exe.as_bytes();
        OsString::from_vec(bytes.strip_suffix(b" (deleted)").unwrap_or(bytes).to_vec())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn installed_path_points_at_the_updated_file() {
            for path in ["/usr/bin/weblav", "/usr/bin/weblav (deleted)"] {
                assert_eq!(installed_path(OsStr::new(path)), "/usr/bin/weblav");
            }
        }
    }
}
