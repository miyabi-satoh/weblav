//! macOS で、WebLAV の画面 (セットアップ・ログイン・管理・閲覧) をアプリのウィンドウ (WKWebView) で開く
//! (→ docs/architecture.md「macOS のアプリウィンドウ」)。

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event::WindowEvent;
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Window, WindowBuilder, WindowId};
use tray_icon::menu::accelerator::{Accelerator, Code, Modifiers};
use tray_icon::menu::{AboutMetadata, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use url::Url;
use wry::{NewWindowResponse, PageLoadEvent, WebView, WebViewBuilder, WebViewExtMacOS};

use super::TrayLocale;

/// ウィンドウのログインし直しが効かなかったとみなす間 (→ `create` の navigation handler)。
const LOGIN_RETRY_INTERVAL: Duration = Duration::from_secs(10);

/// 開いているウィンドウ。閉じたら捨てて、次に開くときに作り直す。
pub struct AppWindow {
    // WebView は載せている窓より先に捨てる (フィールドは書いた順に捨てられる)。
    webview: WebView,
    window: Rc<Window>,
}

impl AppWindow {
    /// ウィンドウを開いて前面に出す。開いていれば、`url` があるときだけそこへ移す。
    /// `slot` が無ければ作る。イベントループ (メインスレッド) の中で呼ぶこと。
    pub fn open<T>(
        slot: &mut Option<Self>,
        target: &EventLoopWindowTarget<T>,
        origin: &str,
        url: Option<&str>,
        login_redirect: Arc<dyn Fn(String) + Send + Sync>,
        open_new_window: Arc<dyn Fn(String) + Send + Sync>,
    ) {
        if let Some(existing) = slot {
            if let Some(url) = url
                && let Err(error) = existing.webview.load_url(url)
            {
                tracing::error!(%error, "failed to load app window URL");
            }
            activate();
            existing.window.set_minimized(false);
            existing.window.set_focus();
            return;
        }
        match Self::create(
            target,
            origin,
            url.unwrap_or(origin),
            login_redirect,
            open_new_window,
            None,
            None,
        ) {
            Ok(window) => {
                activate();
                window.window.set_visible(true);
                window.window.set_focus();
                *slot = Some(window);
            }
            Err(error) => tracing::error!(%error, "failed to create app window"),
        }
    }

    /// 追加のウィンドウを作る。直前のウィンドウがあれば少しずらす。
    /// 出すのはページを読み始めてから (→ `create` の `close_unshown`)。
    pub fn open_extra<T>(
        target: &EventLoopWindowTarget<T>,
        origin: &str,
        url: &str,
        login_redirect: Arc<dyn Fn(String) + Send + Sync>,
        open_new_window: Arc<dyn Fn(String) + Send + Sync>,
        previous: Option<&Self>,
        close_unshown: Arc<dyn Fn(WindowId) + Send + Sync>,
    ) -> Option<Self> {
        match Self::create(
            target,
            origin,
            url,
            login_redirect,
            open_new_window,
            previous,
            Some(close_unshown),
        ) {
            Ok(window) => {
                activate();
                Some(window)
            }
            Err(error) => {
                tracing::error!(%error, "failed to create app window");
                None
            }
        }
    }

    fn create<T>(
        target: &EventLoopWindowTarget<T>,
        origin: &str,
        url: &str,
        login_redirect: Arc<dyn Fn(String) + Send + Sync>,
        open_new_window: Arc<dyn Fn(String) + Send + Sync>,
        previous: Option<&Self>,
        close_unshown: Option<Arc<dyn Fn(WindowId) + Send + Sync>>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let window = WindowBuilder::new()
            .with_title("WebLAV")
            .with_inner_size(LogicalSize::new(1200.0, 800.0))
            .with_min_inner_size(LogicalSize::new(400.0, 500.0))
            .with_visible(false)
            .build(target)?;
        if let Some((position, scale)) = previous.and_then(|previous| {
            previous
                .window
                .outer_position()
                .ok()
                .map(|position| (position, previous.window.scale_factor()))
        }) {
            let offset = (30.0 * scale).round() as i32;
            window.set_outer_position(PhysicalPosition::new(
                position.x + offset,
                position.y + offset,
            ));
        } else if let Some(monitor) = window
            .current_monitor()
            .or_else(|| window.primary_monitor())
        {
            let position = monitor.position();
            let size = monitor.size();
            let outer = window.outer_size();
            window.set_outer_position(PhysicalPosition::new(
                position.x + (size.width as i32 - outer.width as i32) / 2,
                position.y + (size.height as i32 - outer.height as i32) / 2,
            ));
        }
        let window = Rc::new(window);
        // 窓の題はページの題にする (ブラウザーのタブと同じ)。WebView より窓が先に捨てられることはないが、弱い参照で持つ。
        let titled = Rc::downgrade(&window);
        let saving = Rc::downgrade(&window);
        let showing = Rc::downgrade(&window);
        // ADR: 追加のウィンドウは、ページを読み始めてから出す。新しいタブで開いた先がダウンロードなら、
        // ページを出さずに保存の窓だけを出し、ウィンドウは閉じる (Safari の新しいタブと同じ)。空のウィンドウを残さないため。
        let shown = Rc::new(std::cell::Cell::new(close_unshown.is_none()));
        let shown_on_load = Rc::clone(&shown);
        let window_id = window.id();
        let own_origin = origin.to_owned();
        let new_window_origin = origin.to_owned();
        // ADR: App Review Guideline 4 は、サインインで既定のブラウザーへ移すことを断る。WebLAV 自身の画面はこのウィンドウに留め、
        // 自身の新しいウィンドウもアプリで開く。ほかのサイトは既定のブラウザーに渡し、ダウンロードは保存の窓で保存先を選ばせる。
        let last_login_redirect = std::sync::Mutex::new(None);
        // WKWebView の既定のデータストアは共有され、追加のウィンドウにもログインの Cookie が渡る。
        let webview = WebViewBuilder::new()
            .with_url(url)
            // ADR: SvelteKit はログイン画面への移動に History API を使うため、通常のナビゲーションとして WebView に渡す。
            .with_initialization_script(
                r#"
                for (const name of ['pushState', 'replaceState']) {
                    const original = history[name];
                    history[name] = function(state, title, url) {
                        if (url != null) {
                            const target = new URL(url, location.href);
                            if (target.origin === location.origin && target.pathname === '/login') {
                                location.assign(target.href);
                                return;
                            }
                        }
                        return original.apply(this, arguments);
                    };
                }
            "#,
            )
            .with_navigation_handler(move |url| {
                if is_own_page(&url, &own_origin) {
                    if let Ok(parsed) = Url::parse(&url)
                        && is_login_path(parsed.path())
                    {
                        // ログインし直した直後にまたログインの画面へ送られたときは、鍵でのログインが効いていない
                        // (Cookie を残せないなど)。繰り返すと読み込み直しが止まらないので、ログインの画面を出す。
                        let mut last = last_login_redirect
                            .lock()
                            .expect("login redirect lock poisoned");
                        if last.is_some_and(|at: Instant| at.elapsed() < LOGIN_RETRY_INTERVAL) {
                            tracing::warn!("window login did not stick; showing the login page");
                            return true;
                        }
                        *last = Some(Instant::now());
                        let next = parsed
                            .query_pairs()
                            .find(|(key, _)| key == "redirect")
                            .map(|(_, value)| value.into_owned())
                            .filter(|next| !is_login_path(next))
                            .unwrap_or_else(|| "/".to_string());
                        login_redirect(next);
                        return false;
                    }
                    true
                } else {
                    open_in_browser(url);
                    false
                }
            })
            .with_new_window_req_handler(move |url, _| {
                if is_own_page(&url, &new_window_origin) {
                    open_new_window(url);
                } else {
                    open_in_browser(url);
                }
                NewWindowResponse::Deny
            })
            .with_on_page_load_handler(move |event, _url| {
                if matches!(event, PageLoadEvent::Started)
                    && !shown_on_load.replace(true)
                    && let Some(window) = showing.upgrade()
                {
                    window.set_visible(true);
                    window.set_focus();
                }
            })
            .with_download_started_handler(move |_url, destination| {
                if shown.get() {
                    return save_as(saving.upgrade().as_deref(), destination);
                }
                let save = save_as(None, destination);
                if let Some(close) = &close_unshown {
                    close(window_id);
                }
                save
            })
            .with_document_title_changed_handler(move |title| {
                if let Some(window) = titled.upgrade() {
                    window.set_title(&title);
                }
            })
            .build(window.as_ref())?;
        // FIX: セーフブラウジングの確認を切る。サンドボックスの中では確認を待ったまま、サーバーのファイルの
        // ダウンロードが始まらないため (→ docs/architecture.md「macOS のアプリウィンドウ」)。
        // SAFETY: メインスレッドで、作ったばかりの WebView の設定を変える。
        unsafe {
            webview
                .webview()
                .configuration()
                .preferences()
                .setFraudulentWebsiteWarningEnabled(false);
        }
        Ok(Self { webview, window })
    }

    /// ページを出さないまま用の済んだ追加のウィンドウを捨てる (→ `create` の `close_unshown`)。
    pub fn close_extra(slot: &Option<Self>, extras: &mut Vec<Self>, id: WindowId) {
        extras.retain(|window| window.window.id() != id);
        if slot.is_none() && extras.is_empty() {
            set_menu_bar_only();
        }
    }

    /// 閉じるボタン・⌘W で閉じられたら捨てる。アプリはメニューバーに残る。
    pub fn handle_event(
        slot: &mut Option<Self>,
        extras: &mut Vec<Self>,
        id: WindowId,
        event: &WindowEvent<'_>,
    ) {
        if !matches!(event, WindowEvent::CloseRequested | WindowEvent::Destroyed) {
            return;
        }
        if slot.as_ref().is_some_and(|window| window.window.id() == id) {
            *slot = None;
        } else if let Some(index) = extras.iter().position(|window| window.window.id() == id) {
            extras.remove(index);
        } else {
            return;
        }
        if slot.is_none() && extras.is_empty() {
            set_menu_bar_only();
        }
    }
}

/// ログインの画面のパスか (クエリ・断片が付いていてもよい)。`/login` で始まるほかのパスは含めない。
fn is_login_path(path: &str) -> bool {
    path.strip_prefix("/login")
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['?', '#', '/']))
}

/// 既定のブラウザーで開く。`that_detached` は待つことがあるので、イベントループを止めないよう別スレッドで開く。
/// 渡すのは `http`・`https`・`mailto` だけ。ページの中のリンクは利用者が登録したものなので、`file:` やほかのアプリの
/// スキームを OS に開かせない。
fn open_in_browser(url: String) {
    if !is_browser_url(&url) {
        tracing::warn!(%url, "refused to hand a non-web URL to the browser");
        return;
    }
    std::thread::spawn(move || {
        if let Err(error) = open::that_detached(&url) {
            tracing::warn!(%error, "failed to open URL in browser");
        }
    });
}

fn is_browser_url(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https" | "mailto"))
}

/// 動画サイトの埋め込みのプレイヤー (`frontend/src/lib/video-embed.ts` が作る URL)。
/// FIX: wry は iframe の中の移動も、どのフレームかを渡さずに同じ判定に通す (wry 0.58.2)。
/// 埋め込みを WebLAV のページの外と見なすと、プレイヤーを読まずにブラウザーが開く。
const EMBED_PREFIXES: &[&str] = &["https://www.youtube-nocookie.com/embed/"];

/// ウィンドウの中で開いてよいか。WebLAV 自身のオリジン (scheme・host・port が同じ) と、そこから作る `blob:`、
/// 空のページ、動画サイトの埋め込みのプレイヤーだけ。
fn is_own_page(url: &str, origin: &str) -> bool {
    if url == "about:blank" || EMBED_PREFIXES.iter().any(|prefix| url.starts_with(prefix)) {
        return true;
    }
    if let Some(inner) = url.strip_prefix("blob:") {
        return is_own_page(inner, origin);
    }
    let (Ok(url), Ok(origin)) = (Url::parse(url), Url::parse(origin)) else {
        return false;
    };
    url.scheme() == origin.scheme()
        && url.host() == origin.host()
        && url.port_or_known_default() == origin.port_or_known_default()
}

/// ダウンロードの保存先を、保存の窓で選ばせる。選ばなければ取りやめる (`false`)。
/// `destination` には wry が「ダウンロード」フォルダーと提案のファイル名を入れて渡すので、名前だけを使う。
/// ADR: サンドボックスの中では「ダウンロード」フォルダーに書けない (その権限を持たない)。保存の窓で選んだ所は、
/// 今の権限 (利用者が選んだファイルの読み書き) で書ける。リカバリコードやバックアップは `blob:` のダウンロードなので、
/// ブラウザーに渡しても開けない。
fn save_as(owner: Option<&Window>, destination: &mut std::path::PathBuf) -> bool {
    let mut dialog = rfd::FileDialog::new();
    if let Some(name) = destination.file_name().and_then(|name| name.to_str()) {
        dialog = dialog.set_file_name(name);
    }
    if let Some(owner) = owner {
        dialog = dialog.set_parent(owner);
    }
    match dialog.save_file() {
        Some(path) => {
            *destination = path;
            true
        }
        None => false,
    }
}

/// 前面に出す。ウィンドウを開いている間は Dock と ⌘Tab に出す (`Regular`)。閉じたら `set_menu_bar_only` で戻す。
/// ADR: メニューバーだけのアプリのままだと、ウィンドウが後ろに回ったときに戻る手段がメニューバーのアイコンしかない。
/// メニューバーだけでは、窓が後ろに隠れもする (→ `crate::folder_picker` と同じ)。
fn activate() {
    if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        let _ = app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
    }
}

/// メニューバーだけのアプリに戻す (Dock と ⌘Tab から消える)。ウィンドウが無いときの形。
pub fn set_menu_bar_only() {
    if let Some(mtm) = MainThreadMarker::new() {
        let _ = NSApplication::sharedApplication(mtm)
            .setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    }
}

/// ウィンドウが前にあるときに、メニューバーに出るアプリのメニュー。mac の標準の形 (WebLAV・編集・ウインドウ・ヘルプ) に揃える。
/// 「終了」と「マニュアル」は自分で受ける項目で、押されるとトレイのメニューと同じ `MenuEvent` で届く。
pub struct AppMenu {
    _menu: Menu,
    quit: MenuId,
    manual: MenuId,
}

impl AppMenu {
    /// 「WebLAV を終了」か。トレイの「終了する」と同じく、サーバーを止めてから終える。
    /// ADR: muda の標準の「終了」(`terminate:`) にしない。イベントループの外で終わり、サーバーを止めきれないため。
    pub fn is_quit(&self, id: &MenuId) -> bool {
        *id == self.quit
    }

    /// 「WebLAV マニュアル」か。マニュアルは WebLAV 自身のページなので、このウィンドウで開く。
    pub fn is_manual(&self, id: &MenuId) -> bool {
        *id == self.manual
    }
}

/// アプリのメニューを作って NSApp に付ける。表示言語を変えたら作り直す。
pub fn install_menu(locale: TrayLocale) -> AppMenu {
    let ja = locale == TrayLocale::Ja;
    let label = |j, e| if ja { j } else { e };
    let command = |code: Code| Some(Accelerator::new(Modifiers::META, code));
    let quit = MenuItem::new(
        label("WebLAV を終了", "Quit WebLAV"),
        true,
        command(Code::KeyQ),
    );
    let manual = MenuItem::new(label("WebLAV マニュアル", "WebLAV Manual"), true, None);

    let app = Submenu::new("WebLAV", true);
    app.append_items(&[
        &PredefinedMenuItem::about(
            Some(label("WebLAV について", "About WebLAV")),
            Some(AboutMetadata {
                name: Some("WebLAV".into()),
                version: Some(env!("CARGO_PKG_VERSION").into()),
                ..Default::default()
            }),
        ),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::hide(Some(label("WebLAV を隠す", "Hide WebLAV"))),
        &PredefinedMenuItem::hide_others(Some(label("ほかを隠す", "Hide Others"))),
        &PredefinedMenuItem::show_all(Some(label("すべてを表示", "Show All"))),
        &PredefinedMenuItem::separator(),
        &quit,
    ])
    .expect("failed to create app menu");
    let edit = Submenu::new(label("編集", "Edit"), true);
    edit.append_items(&[
        &PredefinedMenuItem::undo(Some(label("取り消す", "Undo"))),
        &PredefinedMenuItem::redo(Some(label("やり直す", "Redo"))),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::cut(Some(label("カット", "Cut"))),
        &PredefinedMenuItem::copy(Some(label("コピー", "Copy"))),
        &PredefinedMenuItem::paste(Some(label("ペースト", "Paste"))),
        &PredefinedMenuItem::select_all(Some(label("すべてを選択", "Select All"))),
    ])
    .expect("failed to create edit menu");
    let window = Submenu::new(label("ウインドウ", "Window"), true);
    window
        .append_items(&[
            &PredefinedMenuItem::minimize(Some(label("しまう", "Minimize"))),
            &PredefinedMenuItem::maximize(Some(label("拡大/縮小", "Zoom"))),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::close_window(Some(label("ウインドウを閉じる", "Close Window"))),
        ])
        .expect("failed to create window menu");
    let help = Submenu::new(label("ヘルプ", "Help"), true);
    help.append(&manual).expect("failed to create help menu");

    let menu = Menu::new();
    menu.append_items(&[&app, &edit, &window, &help])
        .expect("failed to create application menu");
    // FIX: メインメニューが無いと、WKWebView に ⌘C・⌘V などのキーが届かない (メニューバーだけのアプリでも要る)。
    menu.init_for_nsapp();
    // ウインドウの一覧と、ヘルプの検索の欄を macOS に足してもらう。
    window.set_as_windows_menu_for_nsapp();
    help.set_as_help_menu_for_nsapp();
    AppMenu {
        _menu: menu,
        quit: quit.id().clone(),
        manual: manual.id().clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::{is_browser_url, is_login_path, is_own_page};

    #[test]
    fn only_web_urls_are_handed_to_the_browser() {
        for url in [
            "https://example.com/",
            "http://192.168.1.2:8370/",
            "mailto:a@example.com",
        ] {
            assert!(is_browser_url(url), "{url}");
        }
        for url in [
            "file:///Applications/Calculator.app",
            "vnc://host",
            "x-apple.systempreferences:",
            "not a url",
        ] {
            assert!(!is_browser_url(url), "{url}");
        }
    }

    #[test]
    fn only_the_login_page_counts_as_a_login_path() {
        for path in ["/login", "/login?redirect=/admin", "/login#top", "/login/"] {
            assert!(is_login_path(path), "{path}");
        }
        for path in ["/", "/loginfoo", "/admin/login", "login"] {
            assert!(!is_login_path(path), "{path}");
        }
    }

    #[test]
    fn navigation_is_restricted_to_the_site_origin() {
        let origin = "http://localhost:8370";
        for url in [
            "http://localhost:8370/login",
            "about:blank",
            "blob:http://localhost:8370/abc",
            "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ",
        ] {
            assert!(is_own_page(url, origin), "{url}");
        }
        for url in [
            "http://localhost:8371/",
            "http://127.0.0.1:8370/",
            "https://example.com/",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "data:text/html,hello",
            "blob:http://localhost:8371/abc",
        ] {
            assert!(!is_own_page(url, origin), "{url}");
        }
    }
}
