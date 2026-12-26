//! 終わる前に、次の WebLAV を起動する (→ docs/distribution.md「システムトレイ (`weblav`)」)。

use super::{TrayLocale, app_window};

/// サーバーを止めきってから呼ぶ。二重起動のロックが外れているので、次の WebLAV は待たずに動き出す。
/// 起動できなければ、このまま終わって何も動いていない状態になるので、開き直すよう伝える。
pub fn launch(locale: TrayLocale) {
    match platform::launch() {
        Ok(()) => tracing::info!("started the next instance"),
        Err(error) => {
            tracing::error!(%error, "failed to start the next instance");
            let title = match locale {
                TrayLocale::Ja => "WebLAV を起動し直せませんでした。もう一度開いてください。",
                TrayLocale::En => "WebLAV couldn't restart. Open it again.",
            };
            app_window::show_error(title, &error);
        }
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
