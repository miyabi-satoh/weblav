// `debug_assertions`で分けているのは、`cargo run`・`just dev-backend`では
// 素のコンソール出力を残したいため (→ docs/distribution.md「コンソールの扱い」)。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod tray;
// テスト用の共有ヘルパー (lib クレートと同じファイルを読む)。このクレートで使わない
// ものも含むので、モジュールごと dead_code を許可する。
#[cfg(test)]
#[path = "test_support.rs"]
#[allow(dead_code)]
mod test_support;

fn main() {
    // 本体はシステムトレイへの常駐専用で、引数を受け付けない。開発用の CLI は `weblav-cli`
    // (→ weblav::cli)。引数付きで呼ばれたら、黙って常駐せずに伝えて終える。
    if std::env::args_os().len() > 1 {
        fatal_startup_error("weblav takes no command-line options");
    }

    // サーバーを同じプロセスで動かしてから、トレイを出す (→ docs/distribution.md「常駐 (Windows)」)。
    // 設定のポートが使えなければずらして起動し、トレイで知らせる (→ docs/distribution.md「常駐 (Windows)」)。
    // フォルダー選択の窓はメインスレッドでしか開けない OS があるので、トレイのイベントループで開く。
    let (folder_picker, pick_requests) = weblav::folder_picker::on_main_thread();
    #[cfg(target_os = "macos")]
    let owner = Some(weblav::owner::OwnerMode {
        os_name: macos_login_name().unwrap_or_else(|| "owner".to_string()),
        keys: std::sync::Arc::default(),
        created_on_startup: std::sync::Arc::default(),
    });
    #[cfg(not(target_os = "macos"))]
    let owner = None;
    match weblav::server::start_with_owner(
        weblav::server::OnPortUnavailable::TryNext,
        folder_picker,
        owner,
    ) {
        Ok((server, exited)) => tray::run(server, exited, pick_requests),
        // スタートアップで起動したあとに、スタートメニューから開いたときなど。
        // ウィンドウを持たないので、黙って終えると起動しなかったように見える。代わりに画面を開く。
        Err(weblav::server::StartupError {
            already_running: Some(running),
            ..
        }) => tray::reopen_existing(*running),
        Err(err) => fatal_startup_error(&err.message),
    }
}

#[cfg(target_os = "macos")]
fn macos_login_name() -> Option<String> {
    // SAFETY: getpwuid returns a process-owned record; copy the name immediately.
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        if entry.is_null() || (*entry).pw_name.is_null() {
            return None;
        }
        std::ffi::CStr::from_ptr((*entry).pw_name)
            .to_str()
            .ok()
            .map(str::to_owned)
    }
}

/// システムトレイを出す前の起動失敗を報告して終了する。
/// ダブルクリック起動ではコンソールが無いため、stderrに加えてメッセージボックス (Windows) か
/// ダイアログ (macOS・Linux) でも伝える
/// (→ docs/distribution.md「コンソールの扱い」)。
fn fatal_startup_error(message: &str) -> ! {
    // `eprintln!`は書き込み失敗でパニックする(GUIサブシステムでstderrが無効な場合等)。
    // ここでパニックすると後続のメッセージボックスに辿り着けなくなるため、
    // 失敗しても無視して続ける書き方にする。
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{message}");
    #[cfg(windows)]
    show_message_box(message);
    #[cfg(not(windows))]
    show_message_dialog(message);
    std::process::exit(1);
}

/// macOS・Linux は rfd の窓で伝える。メッセージボックスと同じく、まだトレイの
/// イベントループを回していないメインスレッドから呼ぶ。Linux は zenity を使い、
/// 入っていなければ何も出ない (stderr には書いてある)。
#[cfg(not(windows))]
fn show_message_dialog(message: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("WebLAV")
        .set_description(message)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

#[cfg(windows)]
fn show_message_box(message: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::HSTRING;

    let text = HSTRING::from(message);
    let caption = HSTRING::from("WebLAV");
    unsafe {
        MessageBoxW(None, &text, &caption, MB_OK | MB_ICONERROR);
    }
}
