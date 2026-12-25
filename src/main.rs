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
    // 本体はシステムトレイへの常駐専用で、受け付ける引数は、ログイン時の自動起動が付ける `--background` だけ
    // (ウィンドウを開かずに起動する)。開発用の CLI は `weblav-cli` (→ weblav::cli)。
    // ほかの引数で呼ばれたら、黙って常駐せずに伝えて終える。
    let mut background = false;
    for arg in std::env::args_os().skip(1) {
        if arg != "--background" {
            fatal_startup_error("weblav takes no command-line options");
        }
        background = true;
    }

    // サーバーを同じプロセスで動かしてから、トレイを出す (→ docs/distribution.md「常駐 (Windows)」「ほかの OS」)。
    // 設定のポートが使えなければずらして起動し、トレイで知らせる (→ docs/distribution.md「システムトレイ (`weblav`)」)。
    // フォルダー選択の窓はメインスレッドでしか開けない OS があるので、トレイのイベントループで開く。
    let (folder_picker, pick_requests) = weblav::folder_picker::on_main_thread();
    let (app, app_requests) = std::sync::mpsc::channel();
    let owner = weblav::owner::OwnerMode {
        os_name: login_name().unwrap_or_else(|| "owner".to_string()),
        keys: std::sync::Arc::default(),
        app: std::sync::Arc::new(move |request| app.send(request).is_ok()),
        moved_from_port: None,
    };
    match weblav::server::start_with_owner(
        weblav::server::OnPortUnavailable::TryNext,
        folder_picker,
        Some(owner),
    ) {
        Ok((server, exited)) => {
            tray::run(server, exited, pick_requests, app_requests, background);
        }
        // ログイン時の自動起動が、動いているものに重なったとき。ウィンドウを出す場面ではないので、黙って終える。
        Err(weblav::server::StartupError {
            already_running: Some(_),
            ..
        }) if background => {}
        // 動いている WebLAV を、スタートメニューなどからもう一度開いたとき。動いているほうのウィンドウを前に出す。
        Err(weblav::server::StartupError {
            already_running: Some(running),
            ..
        }) => {
            if let Err(message) = tray::show_running_window(*running) {
                fatal_startup_error(&message);
            }
        }
        Err(err) => fatal_startup_error(&err.message),
    }
}

/// OS のログイン名。このコンピューターのユーザーの最初の名前にする (→ `weblav::owner`)。
#[cfg(unix)]
fn login_name() -> Option<String> {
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

#[cfg(windows)]
fn login_name() -> Option<String> {
    use windows::Win32::System::WindowsProgramming::GetUserNameW;
    use windows::core::PWSTR;

    // UNLEN (256) と、終わりの NUL。
    let mut buffer = [0_u16; 257];
    let mut len = buffer.len() as u32;
    unsafe { GetUserNameW(Some(PWSTR(buffer.as_mut_ptr())), &mut len) }.ok()?;
    // 返る長さは、終わりの NUL を含む。
    let name = buffer.get(..(len as usize).checked_sub(1)?)?;
    String::from_utf16(name)
        .ok()
        .filter(|name| !name.is_empty())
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
