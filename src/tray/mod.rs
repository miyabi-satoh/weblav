//! システムトレイ。サーバーを同じプロセスで動かす (→ docs/distribution.md「常駐 (Windows)」)。

mod app_window;
mod controls;
mod embedded;
mod login_item;
#[cfg(target_os = "macos")]
mod press;
mod restart;
mod window_set;

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

use tray_icon::menu::Menu;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use weblav::config::TrayLanguage;
use weblav::server::AlreadyRunning;

pub use embedded::run;

#[cfg(windows)]
fn detach_console() {
    use windows::Win32::System::Console::FreeConsole;
    unsafe {
        let _ = FreeConsole();
    }
}

#[cfg(unix)]
fn detach_console() {}

/// 二重起動したときに、動いているほうが応答できるようになるのを待つ上限。
const STARTUP_WAIT: Duration = Duration::from_secs(15);
/// 応答できるようになったかを確かめ直す間隔。
const STARTUP_RETRY_INTERVAL: Duration = Duration::from_millis(500);
/// 動いているほうへの問い合わせを諦めるまでの時間。自分の PC の中への問い合わせなので、応答が
/// これより遅ければ動いていないのと変わらない。
const SHOW_WINDOW_TIMEOUT: Duration = Duration::from_secs(5);

/// システムトレイのメニューの表示言語 (→ docs/architecture.md「システムトレイの表示言語」)。ツールチップは言語で変えない。
/// フロントエンドの言語の選択とは独立の、日本語/英語の二択。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayLocale {
    Ja,
    En,
}

impl TrayLocale {
    fn open_label(self) -> &'static str {
        match self {
            TrayLocale::Ja => "WebLAV を開く",
            TrayLocale::En => "Open WebLAV",
        }
    }

    /// マニュアルを開く項目なので体言止めにする (→ docs/ui.md「UI 全般」)。
    fn manual_label(self) -> &'static str {
        match self {
            TrayLocale::Ja => "マニュアル",
            TrayLocale::En => "Manual",
        }
    }

    /// 設定のポートが使えず、ずらして起動したことを知らせる項目 (押せない)。
    fn port_moved_label(self, configured: u16, actual: u16) -> String {
        match self {
            TrayLocale::Ja => {
                format!("ポート {configured} を使えないため、{actual} で実行中です")
            }
            TrayLocale::En => {
                format!("Port {configured} is unavailable, so WebLAV is running on {actual}")
            }
        }
    }

    /// 「ログイン時に起動」。Windows では、OS やマニュアルと同じく「サインイン」と書く。
    /// アプリから変えられない状態のときは、どこで変えるかを添える。
    fn login_item_label(self, state: login_item::State) -> &'static str {
        use login_item::State;
        match (self, state, cfg!(windows)) {
            (TrayLocale::Ja, State::OffLocked, _) => {
                "サインイン時に起動 (Windows の設定で止められています)"
            }
            (TrayLocale::Ja, State::NeedsApproval, _) => {
                "ログイン時に起動 (システム設定で許可してください)"
            }
            (TrayLocale::Ja, _, true) => "サインイン時に起動",
            (TrayLocale::Ja, _, false) => "ログイン時に起動",
            (TrayLocale::En, State::OffLocked, _) => {
                "Start at Sign-In (turned off in Windows Settings)"
            }
            (TrayLocale::En, State::NeedsApproval, _) => {
                "Start at Login (allow it in System Settings)"
            }
            (TrayLocale::En, _, true) => "Start at Sign-In",
            (TrayLocale::En, _, false) => "Start at Login",
        }
    }

    fn restart_label(self) -> &'static str {
        match self {
            TrayLocale::Ja => "再起動",
            TrayLocale::En => "Restart",
        }
    }

    fn quit_label(self) -> &'static str {
        match self {
            TrayLocale::Ja => "終了",
            TrayLocale::En => "Quit",
        }
    }

    /// 表示言語を選ぶ項目。日本語のメニューでは英語を添える。日本語を読めない人が、OS の表示言語が
    /// 日本語の PC でメニューを英語にしようとしたとき、見つけられるように。英語は日本語の利用者も読める。
    fn language_label(self) -> &'static str {
        match self {
            TrayLocale::Ja => "表示言語 (Language)",
            TrayLocale::En => "Language",
        }
    }

    /// OS の表示言語に合わせる選択肢。呼び名は画面のテーマの選択肢と同じ。
    fn system_language_label(self) -> &'static str {
        match self {
            TrayLocale::Ja => "システム",
            TrayLocale::En => "System",
        }
    }
}

/// 言語の選択肢の名前。その言語の利用者が読めるよう、メニューの表示言語によらずその言語で書く。
const JAPANESE_LABEL: &str = "日本語";
const ENGLISH_LABEL: &str = "English";

/// 選んだ表示言語から、メニューの表示言語を決める。
fn resolve_locale(language: TrayLanguage) -> TrayLocale {
    match language {
        TrayLanguage::System => tray_locale(),
        TrayLanguage::Ja => TrayLocale::Ja,
        TrayLanguage::En => TrayLocale::En,
    }
}

/// Win32 の `LANGID` (`GetUserDefaultUILanguage` の戻り値) から表示言語を判定する。
/// OS呼び出しから切り離してあるのは、実際のOSの言語設定に依らずテストするため。
///
/// 下位10bit (`PRIMARYLANGID`) だけを見る。上位6bit の `SUBLANGID`
/// (地域: 日本語はほぼ`SUBLANG_JAPANESE_JAPAN`のみだが判定に含める理由がない) は無視する。
// Windows 以外では `tray_locale` から呼ばれず、テストからしか使わない。
#[cfg_attr(not(any(windows, test)), expect(dead_code))]
fn locale_from_langid(langid: u16) -> TrayLocale {
    /// `LANG_JAPANESE` (winnt.h)。この定数のためだけに windows-sys を足さない。
    const LANG_JAPANESE: u16 = 0x11;
    const PRIMARY_LANGID_MASK: u16 = 0x3ff;

    if langid & PRIMARY_LANGID_MASK == LANG_JAPANESE {
        TrayLocale::Ja
    } else {
        TrayLocale::En
    }
}

/// OS の表示言語を判定する (Windows)。
#[cfg(windows)]
fn tray_locale() -> TrayLocale {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    locale_from_langid(unsafe { GetUserDefaultUILanguage() })
}

/// macOS は、OS の優先する言語の一覧の先頭を見る。ログイン項目や Finder から起動すると
/// `LANG` が渡らないため、環境変数では決められない。
#[cfg(target_os = "macos")]
fn tray_locale() -> TrayLocale {
    let first = objc2_foundation::NSLocale::preferredLanguages().firstObject();
    first.map_or(TrayLocale::En, |tag| locale_from_name(&tag.to_string()))
}

/// Windows・macOS 以外 (Linux) は、POSIX のロケール環境変数から判定する。
/// 優先順位 (`LC_ALL` → `LC_MESSAGES` → `LANG`) も POSIX に倣う。
#[cfg(target_os = "linux")]
fn tray_locale() -> TrayLocale {
    locale_from_env(|name| std::env::var(name).ok())
}

/// `locale_from_env` の値取得を差し替え可能にして、実際の環境変数に依らずテストする。
// Windows・macOS では `tray_locale` から呼ばれず、テストからしか使わない。
#[cfg_attr(all(any(windows, target_os = "macos"), not(test)), expect(dead_code))]
fn locale_from_env(var: impl Fn(&str) -> Option<String>) -> TrayLocale {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|name| var(name).filter(|v| !v.is_empty()))
        .map_or(TrayLocale::En, |v| locale_from_name(&v))
}

/// ロケール名 (`ja_JP.UTF-8`) や言語タグ (`ja-JP`) から判定する。どちらも言語部分が先頭に来る。
/// 言語部分を区切りまで取り出して比べるのは、`jam` のような ja で始まる別の言語と分けるため。
fn locale_from_name(name: &str) -> TrayLocale {
    let language = name.split(['-', '_', '.', '@']).next().unwrap_or_default();
    if language.eq_ignore_ascii_case("ja") {
        TrayLocale::Ja
    } else {
        TrayLocale::En
    }
}

/// SVG から生成した生のRGBAバッファ (→ scripts/generate-icon.mjs)。
/// 実際の表示は16〜32px程度だが、高DPI環境での縮小表示をきれいにするため
/// 大きめに持つ (→ docs/distribution.md、実機確認: 100%/150%)。
/// パースが要らない生データにしてあるのは、実行時に画像デコード用のcrateを
/// 増やさないため。
/// 生成元は `assets/icon.svg`。
#[cfg(not(target_os = "macos"))]
const TRAY_ICON_RGBA: &[u8] = include_bytes!("../../assets/tray-icon-64.rgba");
/// macOS のメニューバーは単色のテンプレート画像が作法 (色はOSが明暗に合わせて付ける)。
/// `assets/tray-icon-mac.svg` から生成する。
#[cfg(target_os = "macos")]
const TRAY_ICON_RGBA: &[u8] = include_bytes!("../../assets/tray-icon-mac-64.rgba");

/// 一辺の長さ (px)。正方形のRGBA (4バイト/px) のはずなので、バイト数から逆算する。
/// 生成スクリプト側でサイズを変えても、ここで数値を直し忘れる心配が無い。
/// 空、または正方形のRGBAとして辻褄が合わないバイト数なら `None`。
fn tray_icon_side(rgba_len: usize) -> Option<u32> {
    let side = (rgba_len / 4).isqrt();
    // 4の倍数でない長さも、ここで逆算した値と辻褄が合わず弾かれる。
    if side == 0 || side * side * 4 != rgba_len {
        return None;
    }
    u32::try_from(side).ok()
}

fn make_tray_icon() -> Icon {
    let side =
        tray_icon_side(TRAY_ICON_RGBA.len()).expect("tray icon asset is not a square RGBA buffer");
    Icon::from_rgba(TRAY_ICON_RGBA.to_vec(), side, side)
        .expect("tray icon asset does not match its size")
}

/// ウィンドウのアイコン (タスクバーと、ウィンドウの左上)。macOS のウィンドウには無い。
#[cfg(not(target_os = "macos"))]
fn window_icon() -> Option<tao::window::Icon> {
    let side = tray_icon_side(TRAY_ICON_RGBA.len())?;
    tao::window::Icon::from_rgba(TRAY_ICON_RGBA.to_vec(), side, side).ok()
}

/// Windows で、トレイのアイコンを見分ける GUID。変えない (→ docs/distribution.md「システムトレイ (`weblav`)」)。
/// ほかの OS では使われない。
const TRAY_ICON_GUID: u128 = 0xf5151fce_d3bc_457a_bb6b_3f873015be9b;

/// 組み立てたメニューとツールチップからトレイアイコンを作る。
/// tray-icon はメインスレッドかつイベントループ稼働中に作る必要があるため、
/// `NewEvents(Init)` を受けてから呼ぶこと。
fn build_tray(menu: Menu, tooltip: &str) -> tray_icon::Result<TrayIcon> {
    #[cfg(windows)]
    let guid = tray_guid_accepted().then_some(TRAY_ICON_GUID);
    #[cfg(unix)]
    let guid = Some(TRAY_ICON_GUID);
    build_tray_icon(menu, tooltip, guid)
}

/// トレイのアイコンを GUID で登録できるか。隠したアイコンを1つ足し、すぐ消して確認する。
///
/// Windows 10 は、GUID と実行ファイルの置き場所を結びつけて覚え、MSIX の更新で置き場所が変わると登録を断る。
/// 前の版が消さずに終わったアイコンが残っている間も断る。
/// FIX: tray-icon は、断られても成功を返す。作った後のアイコンの差し替えが通るかでは見分けられない。残っているアイコンが
/// あると、GUID が同じなのでそちらが差し替わって成功し、押せないアイコンだけが出たままになる。
/// エクスプローラーより先に起動したときも断られるが、タスクバーが出れば tray-icon が登録し直すので、GUID のまま待つ
/// (→ docs/distribution.md「システムトレイ (`weblav`)」)。
#[cfg(windows)]
fn tray_guid_accepted() -> bool {
    use windows::Win32::UI::Shell::{
        NIF_GUID, NIF_STATE, NIM_ADD, NIM_DELETE, NIS_HIDDEN, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
    };
    use windows::core::{GUID, w};

    if !taskbar_exists() {
        tracing::info!(
            "the taskbar is not ready; the tray icon will be registered when it appears"
        );
        return true;
    }
    // SAFETY: 引数は定数だけで、作ったウィンドウはこの関数の中で消す。
    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
    };
    let Ok(window) = window else {
        return true;
    };
    let icon = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uFlags: NIF_GUID | NIF_STATE,
        dwState: NIS_HIDDEN,
        dwStateMask: NIS_HIDDEN,
        guidItem: GUID::from_u128(TRAY_ICON_GUID),
        ..Default::default()
    };
    // SAFETY: 大きさを入れた有効な構造体を渡す。
    let accepted = unsafe { Shell_NotifyIconW(NIM_ADD, &icon) }.as_bool();
    if accepted {
        // SAFETY: 上と同じ。
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &icon) };
    } else {
        tracing::warn!("the tray icon was refused; registering it without the GUID");
    }
    // SAFETY: 上で作ったウィンドウ。
    let _ = unsafe { DestroyWindow(window) };
    accepted
}

#[cfg(windows)]
fn taskbar_exists() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    use windows::core::{PCWSTR, w};

    // SAFETY: クラス名は NUL で終わる定数で、ウィンドウの名前は問わない (NULL)。
    unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }.is_ok()
}

fn build_tray_icon(menu: Menu, tooltip: &str, guid: Option<u128>) -> tray_icon::Result<TrayIcon> {
    let mut builder = TrayIconBuilder::new();
    if let Some(guid) = guid {
        builder = builder.with_guid(guid);
    }
    // macOS のメニューバーでは、明暗に合わせて OS が塗り直すテンプレートの絵として渡す。
    #[cfg(target_os = "macos")]
    let builder = builder.with_icon_templated(make_tray_icon());
    #[cfg(not(target_os = "macos"))]
    let builder = builder.with_icon(make_tray_icon());
    builder
        .with_menu(Box::new(menu))
        .with_tooltip(tooltip)
        .build()
}

/// ウィンドウで開く URL 用のアドレスを返す。
/// `bind = 0.0.0.0` 等の未指定アドレスをそのまま使うとブラウザーで開けないため、
/// その場合はループバックアドレスに読み替える。
fn open_addr(addr: SocketAddr) -> SocketAddr {
    if addr.ip().is_unspecified() {
        SocketAddr::new(
            if addr.is_ipv6() {
                Ipv6Addr::LOCALHOST.into()
            } else {
                Ipv4Addr::LOCALHOST.into()
            },
            addr.port(),
        )
    } else {
        addr
    }
}

/// ウィンドウで開くときのオリジン (`http://localhost:8370` など)。
///
/// ループバックは `127.0.0.1` ではなく `localhost` と書く。`session.secure_cookie` を有効にすると、
/// Edge・Chrome は HTTP の `127.0.0.1` ではログインの Cookie を受け取らず、`localhost` だけを
/// 例外にするため。WebKit のための扱いは `session::allow_plain_http_on_this_computer` にある
/// (→ docs/architecture.md「LAN からの到達性」)。`127.0.0.2` のようなほかのループバックは、
/// `localhost` では届かないのでそのまま書く。
fn browser_origin(addr: SocketAddr) -> String {
    let addr = open_addr(addr);
    let ip = addr.ip();
    if ip == Ipv4Addr::LOCALHOST || ip == Ipv6Addr::LOCALHOST {
        format!("http://localhost:{}", addr.port())
    } else {
        format!("http://{addr}")
    }
}

/// 既に動いている WebLAV に、ウィンドウを前に出してもらう。出せなければ、画面に出す文言を返す。
/// macOS で Finder などから開いたときは、2つ目は起動せず、動いているほうに Reopen が届く。
pub fn show_running_window(running: AlreadyRunning) -> Result<(), String> {
    // 動いているほうがまだ起動の途中 (初回のマイグレーションなど) なら、応答できるようになるまで少し待つ。
    // 実際のアドレスは応答できるようになってから書かれるので、それが現れるのを待つ。
    let deadline = Instant::now() + STARTUP_WAIT;
    let addr = loop {
        if let Some(addr) = running.addr() {
            break addr;
        }
        if Instant::now() >= deadline {
            break running.configured;
        }
        std::thread::sleep(STARTUP_RETRY_INTERVAL);
    };
    allow_foreground();
    let url = format!("{}/api/v1/app/show-window", browser_origin(addr));
    let body = serde_json::json!({ "activationToken": activation_token() }).to_string();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(SHOW_WINDOW_TIMEOUT))
        // 環境変数のプロキシを通すと、自分の PC に届かない。
        .proxy(None)
        .build()
        .into();
    let result = agent
        .post(&url)
        .header("Content-Type", "application/json")
        .send(&body);
    let result = match result {
        Ok(_) => {
            tracing::info!(%addr, "asked the running instance to show its window");
            Ok(())
        }
        Err(error) => {
            tracing::error!(%addr, %error, "the running instance did not show its window");
            Err(format!(
                "WebLAV is already running, but its window could not be shown: {error}"
            ))
        }
    };
    // 書いたログを書き出して閉じる。
    drop(running);
    result
}

/// 動いているほうがウィンドウを前に出すのを許す。Windows は、利用者がいま操作したプロセスにしか前に出させない。
fn allow_foreground() {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        if let Err(error) = unsafe { AllowSetForegroundWindow(ASFW_ANY) } {
            tracing::info!(%error, "could not hand over the foreground");
        }
    }
}

/// 起動したときにデスクトップから受け取った、ウィンドウを前に出してよい印 (Wayland・X11)。
fn activation_token() -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok().filter(|token| !token.is_empty()))
}

/// システムトレイのツールチップの内容。アドレスは出さない (→ docs/architecture.md「LAN からの到達性」)。
/// 言語でも変わらない (→ docs/architecture.md「システムトレイの表示言語」)。
const TRAY_TOOLTIP: &str = "WebLAV";

#[cfg(test)]
mod tests {
    use super::*;

    /// 言語を選んであれば、OS の表示言語によらずその言語にする。
    #[test]
    fn chosen_language_overrides_the_os() {
        assert_eq!(resolve_locale(TrayLanguage::Ja), TrayLocale::Ja);
        assert_eq!(resolve_locale(TrayLanguage::En), TrayLocale::En);
        assert_eq!(resolve_locale(TrayLanguage::System), tray_locale());
    }

    /// 日本語の`LANGID`はプライマリ言語部分(下位10bit)だけで判定する。
    /// 地域(サブ言語)が変わっても日本語のままであることを含めて確認する。
    #[test]
    fn locale_from_langid_recognizes_japanese() {
        assert_eq!(locale_from_langid(0x0411), TrayLocale::Ja); // ja-JP
        // SUBLANGID が既定 (0) でもプライマリ言語だけで日本語と判定される。
        assert_eq!(locale_from_langid(0x0011), TrayLocale::Ja);
    }

    #[test]
    fn locale_from_langid_falls_back_to_english_for_others() {
        assert_eq!(locale_from_langid(0x0409), TrayLocale::En); // en-US
        assert_eq!(locale_from_langid(0x0809), TrayLocale::En); // en-GB
        assert_eq!(locale_from_langid(0x0407), TrayLocale::En); // de-DE
        assert_eq!(locale_from_langid(0x0000), TrayLocale::En); // LANG_NEUTRAL
    }

    fn env(values: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let values: Vec<(String, String)> = values
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| {
            values
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        }
    }

    #[test]
    fn locale_from_env_recognizes_japanese() {
        assert_eq!(
            locale_from_env(env(&[("LANG", "ja_JP.UTF-8")])),
            TrayLocale::Ja
        );
        // 地域(サブタグ)が変わっても言語部分だけで判定する。
        assert_eq!(locale_from_env(env(&[("LANG", "ja")])), TrayLocale::Ja);
    }

    #[test]
    fn locale_from_env_falls_back_to_english_for_others() {
        assert_eq!(
            locale_from_env(env(&[("LANG", "en_US.UTF-8")])),
            TrayLocale::En
        );
        // 環境変数が1つも無い (GUI起動で未設定など) 場合も英語に倒す。
        assert_eq!(locale_from_env(env(&[])), TrayLocale::En);
        // 空文字は未設定と同じ扱いにする。
        assert_eq!(locale_from_env(env(&[("LANG", "")])), TrayLocale::En);
    }

    /// macOS の優先する言語は `ja-JP` のような言語タグで返る。
    #[test]
    fn locale_from_name_accepts_language_tags() {
        assert_eq!(locale_from_name("ja-JP"), TrayLocale::Ja);
        assert_eq!(locale_from_name("ja"), TrayLocale::Ja);
        assert_eq!(locale_from_name("en-JP"), TrayLocale::En);
        assert_eq!(locale_from_name("jam"), TrayLocale::En);
    }

    /// POSIX の優先順位 (`LC_ALL` → `LC_MESSAGES` → `LANG`) どおりに、
    /// より優先度の高い変数がある場合はそちらを使う。
    #[test]
    fn locale_from_env_prefers_lc_all_over_lang() {
        assert_eq!(
            locale_from_env(env(&[("LANG", "ja_JP.UTF-8"), ("LC_ALL", "en_US.UTF-8")])),
            TrayLocale::En
        );
        assert_eq!(
            locale_from_env(env(&[
                ("LANG", "en_US.UTF-8"),
                ("LC_MESSAGES", "ja_JP.UTF-8")
            ])),
            TrayLocale::Ja
        );
    }

    /// このOSで埋め込む `TRAY_ICON_RGBA` が正方形のRGBA (4バイト/px) として矛盾しない
    /// バイト数であることを確認する。矛盾すると`make_tray_icon`が起動時にパニックする。
    /// この不一致を実際に起動するより前、テストの時点で検知する。
    #[test]
    fn tray_icon_asset_is_a_valid_square_rgba_buffer() {
        assert!(tray_icon_side(TRAY_ICON_RGBA.len()).is_some());
    }

    #[test]
    fn tray_icon_side_rejects_lengths_that_are_not_square_rgba() {
        assert_eq!(tray_icon_side(64 * 64 * 4), Some(64));
        assert_eq!(tray_icon_side(0), None);
        assert_eq!(tray_icon_side(64 * 64 * 4 + 4), None); // 正方形でない
        assert_eq!(tray_icon_side(64 * 64 * 4 + 1), None); // 4の倍数でない
    }

    #[test]
    fn unspecified_addr_becomes_loopback() {
        let addr: SocketAddr = "0.0.0.0:8370".parse().expect("アドレスを読めるはず");
        assert_eq!(
            open_addr(addr),
            "127.0.0.1:8370".parse().expect("アドレスを読めるはず")
        );
    }

    #[test]
    fn loopback_addr_is_unchanged() {
        let addr: SocketAddr = "127.0.0.1:8370".parse().expect("アドレスを読めるはず");
        assert_eq!(open_addr(addr), addr);
    }

    #[test]
    fn browser_origin_names_the_loopback_localhost() {
        let unspecified: SocketAddr = "0.0.0.0:8370".parse().expect("アドレスを解釈できなかった");
        assert_eq!(browser_origin(unspecified), "http://localhost:8370");
        let loopback: SocketAddr = "127.0.0.1:3100"
            .parse()
            .expect("アドレスを解釈できなかった");
        assert_eq!(browser_origin(loopback), "http://localhost:3100");
        let v6: SocketAddr = "[::1]:8370".parse().expect("アドレスを解釈できなかった");
        assert_eq!(browser_origin(v6), "http://localhost:8370");
        // `localhost` では届かないループバック・LAN のアドレスはそのまま。
        let other_loopback: SocketAddr = "127.0.0.2:8370"
            .parse()
            .expect("アドレスを解釈できなかった");
        assert_eq!(browser_origin(other_loopback), "http://127.0.0.2:8370");
        let lan: SocketAddr = "192.168.1.5:8370"
            .parse()
            .expect("アドレスを解釈できなかった");
        assert_eq!(browser_origin(lan), "http://192.168.1.5:8370");
    }
}
