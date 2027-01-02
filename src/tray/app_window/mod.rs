//! WebLAV の画面 (ログイン・管理・閲覧) を、アプリのウィンドウの WebView で開く
//! (→ docs/architecture.md「アプリのウィンドウ」)。OS で違う部分は `platform` に分ける。

#[cfg(unix)]
mod crash_page;
#[cfg(any(target_os = "macos", test))]
mod page_dialog;
mod place;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use tao::dpi::PhysicalPosition;
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Window, WindowBuilder, WindowId};
use url::Url;
use wry::{NewWindowResponse, PageLoadEvent, WebView};

use super::TrayLocale;
use place::{Place, Remembered, Shown, Wanted};

pub use platform::show_error;
#[cfg(target_os = "macos")]
pub use platform::{AppMenu, announce_download, install_menu};
#[cfg(target_os = "linux")]
pub use platform::{prepare_event_loop, set_activation_token};

/// ウィンドウのログインし直しが効かなかったとみなす間 (→ `create` の navigation handler)。
const LOGIN_RETRY_INTERVAL: Duration = Duration::from_secs(10);

// ADR: SvelteKit はログイン画面への移動に History API を使うため、通常のナビゲーションとして WebView に渡す。
// `NEW_WINDOW_MODIFIER` は、OS ごとのキーの名前に置き換えて使う。
const INITIALIZATION_SCRIPT: &str = r#"
                // FIX: wry の navigation handler は修飾キーを渡さず、SvelteKit は修飾クリックをブラウザーに任せる。
                for (const type of ['click', 'auxclick']) {
                    document.addEventListener(type, (event) => {
                        if (!(type === 'click' && event.NEW_WINDOW_MODIFIER && event.button === 0) &&
                            !(type === 'auxclick' && event.button === 1)) return;
                        const a = event.target instanceof Element && event.target.closest('a[href]');
                        if (!a || a.hasAttribute('download')) return;
                        const url = new URL(a.href, location.href);
                        if (url.protocol === 'javascript:' || url.origin !== location.origin) return;
                        event.preventDefault();
                        event.stopImmediatePropagation();
                        window.open(a.href, '_blank', 'noopener');
                    }, true);
                }
                // FIX: SvelteKit は立ち上がるときに今の URL で replaceState を呼ぶ。ログインの画面 (入り直しが効かずに
                // 出したもの) でそれも読み込み直すと、立ち上がるたびに読み込み直しが続くので、今の URL と同じなら任せる。
                for (const name of ['pushState', 'replaceState']) {
                    const original = history[name];
                    history[name] = function(state, title, url) {
                        if (url != null) {
                            const target = new URL(url, location.href);
                            if (target.origin === location.origin && target.pathname === '/login' &&
                                target.href !== location.href) {
                                location.assign(target.href);
                                return;
                            }
                        }
                        return original.apply(this, arguments);
                    };
                }
            "#;

/// 閉じたウィンドウの再生を止める。ダウンロードが終わるまで隠して残す間、音が鳴り続けないようにするため。
/// キーボードの再生キーなどで、隠れたまま鳴り直すこともないようにする。受け口は外さずに、何もしないものに替える。
/// 外すと、ブラウザーの既定の動き (止めた音声の再生) に戻るため。
const STOP_PLAYBACK_SCRIPT: &str = r#"
                for (const media of document.querySelectorAll('audio, video')) media.pause();
                for (const frame of document.querySelectorAll('iframe')) frame.remove();
                for (const action of ['play', 'nexttrack', 'previoustrack']) {
                    navigator.mediaSession?.setActionHandler(action, () => {});
                }
            "#;

const BLANK_PAGE: &str = "about:blank";

/// ダウンロードの終わり方。
pub enum DownloadOutcome {
    Saved(PathBuf),
    /// 利用者が取りやめた。macOS では、保存の窓で取りやめたものは始まらない。
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Canceled,
    /// 失敗した。ファイルの名前を持つ。
    Failed(String),
}

impl DownloadOutcome {
    /// `path` へのダウンロードが失敗した。
    #[cfg(not(target_os = "linux"))]
    fn failed(path: &std::path::Path) -> Self {
        Self::Failed(file_name(path))
    }
}

pub fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// ページが続けて落ちるときに、読み直しを止める回数と、数える間。開くたびに落ちるページで、読み直し続けないため。
#[cfg(unix)]
const CRASH_RELOADS: usize = 2;
#[cfg(unix)]
const CRASH_WINDOW: Duration = Duration::from_secs(60);

/// 落ちたページを自動で読み直した時刻。
#[cfg(unix)]
#[derive(Default)]
struct CrashReloads(Vec<Instant>);

#[cfg(unix)]
impl CrashReloads {
    /// `now` に落ちたページを、読み直してよいか。
    fn allow(&mut self, now: Instant) -> bool {
        self.0.retain(|at| now.duration_since(*at) < CRASH_WINDOW);
        if self.0.len() >= CRASH_RELOADS {
            return false;
        }
        self.0.push(now);
        true
    }
}

type UrlCallback = Box<dyn Fn(String)>;

/// 続けて落ちたページの案内のリンク。
#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashPageLink {
    Reload,
    Home,
}

/// 続けて落ちたページの代わりに出す案内 (`crash_page`) の状態。
#[cfg(unix)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum CrashNotice {
    #[default]
    Hidden,
    Loading,
    Shown,
}

#[cfg(unix)]
impl CrashNotice {
    /// ページの読み込みが進んだ後の状態。案内は HTML を直に渡して出すので、URL は about:blank になる。
    fn after(self, event: &PageLoadEvent, url: &str) -> Self {
        match event {
            PageLoadEvent::Started if url != BLANK_PAGE => Self::Hidden,
            PageLoadEvent::Finished if url == BLANK_PAGE && self == Self::Loading => Self::Shown,
            _ => self,
        }
    }

    /// 案内の中で、`url` へ移ろうとしたときに押したリンク。案内を出していなければ無し。
    fn link(self, url: &str) -> Option<CrashPageLink> {
        match url {
            _ if self == Self::Hidden => None,
            crash_page::RELOAD_LINK => Some(CrashPageLink::Reload),
            crash_page::HOME_LINK => Some(CrashPageLink::Home),
            _ => None,
        }
    }
}

/// ウィンドウから、トレイのイベントループへ知らせること。
pub struct WindowCallbacks {
    pub(super) login_redirect: Box<dyn Fn(WindowId, String)>,
    pub(super) open_new_window: UrlCallback,
    /// ダウンロードの保存先が決まり、保存を始めた。Windows は、WebView2 が自分の一覧に出す。
    #[cfg(unix)]
    pub(super) download_saving: Box<dyn Fn(WindowId, String)>,
    /// ページを動かすプロセスが落ちた。Windows は、WebView2 が自分で読み直すか、エラーのページを出す。
    #[cfg(unix)]
    pub(super) page_crashed: Box<dyn Fn(WindowId)>,
    /// 続けて落ちたページの案内 (`crash_page`) のリンクを押した。
    #[cfg(unix)]
    pub(super) crash_page_link: Box<dyn Fn(WindowId, CrashPageLink)>,
    pub(super) download_finished: Box<dyn Fn(WindowId, DownloadOutcome)>,
    /// ページを出さないまま用の済んだ追加のウィンドウを閉じる。
    pub(super) close_unshown: Box<dyn Fn(WindowId)>,
    /// 利用者がページの拡大率を変えた。ほかの OS では、メニューかキーの操作をアプリが受けて変える。
    #[cfg(windows)]
    pub(super) zoomed: Box<dyn Fn(f64)>,
    /// 出していないウィンドウで始まったダウンロードを、出ているウィンドウでやり直す。
    #[cfg(windows)]
    pub(super) download_elsewhere: UrlCallback,
    /// ダウンロードが成功したか、利用者が取り消した。少したってから、WebView2 の一覧を閉じる。
    #[cfg(windows)]
    pub(super) close_download_list: Box<dyn Fn(WindowId, u64)>,
    /// ウィンドウのキー操作。
    #[cfg(target_os = "linux")]
    pub(super) action: Box<dyn Fn(WindowId, BrowserAction)>,
}

/// すべてのウィンドウで使い回すもの。WebView のデータの置き場 (Cookie・画面の設定・キャッシュ) と、次に開くときに戻すもの。
pub struct WindowContext {
    remembered: Remembered,
    /// 最後に書いたもの。書けなかった後は、ファイルの中身が分からないので無し。
    saved: Option<Remembered>,
    place_path: PathBuf,
    // macOS の WebView は、アプリの既定のデータストアを使う。
    #[cfg(not(target_os = "macos"))]
    web: wry::WebContext,
    #[cfg(target_os = "linux")]
    downloads: platform::Downloads,
}

impl WindowContext {
    #[cfg_attr(target_os = "macos", allow(unused_variables))]
    pub fn new(data_dir: PathBuf, place_path: PathBuf) -> Self {
        let remembered = Remembered::load(&place_path);
        Self {
            remembered,
            saved: Some(remembered),
            place_path,
            #[cfg(not(target_os = "macos"))]
            web: wry::WebContext::new(Some(data_dir)),
            #[cfg(target_os = "linux")]
            downloads: Default::default(),
        }
    }

    /// 拡大率を控える。どのウィンドウで変えたものも、次に開くウィンドウに使う (ブラウザーがサイトごとに覚えるのと同じ)。
    pub fn remember_zoom(&mut self, zoom: f64) {
        self.remembered.zoom = zoom;
    }

    /// ウィンドウを閉じる前に、次に開くときに戻すものを書く。
    /// ADR: 大きさと位置は、最初のウィンドウのものだけを控える。追加のウィンドウはずらして開くので、それを控えると、
    /// 開き直すたびに位置がずれていく。
    pub fn remember(&mut self, main: Option<&AppWindow>) {
        if let Some(main) = main {
            // X11 では、大きさの知らせが、最大化したという印より先に届くことがある。落ち着いた後の状態を読み直す。
            #[cfg(target_os = "linux")]
            main.moved_or_resized();
            self.remembered.place = Some(main.place.get());
            self.remembered.maximized = main.maximized.get();
        }
        if self.saved != Some(self.remembered) {
            let written = self.remembered.save(&self.place_path);
            self.saved = written.then_some(self.remembered);
        }
    }
}

/// 1つのウィンドウのダウンロードの扱いで、OS ごとの実装から使うもの。
#[derive(Clone)]
struct Hooks {
    id: WindowId,
    // Windows は、保存の窓を出さない。
    #[cfg_attr(windows, allow(dead_code))]
    window: Weak<Window>,
    /// ウィンドウを出したか。追加のウィンドウは、ページを読み始めてから出す。
    shown: Rc<Cell<bool>>,
    downloading: Rc<Cell<usize>>,
    /// ダウンロードが始まるか終わるたびに増やす番号。一覧を閉じるまでの間に、別のダウンロードが動いたかを見る。
    #[cfg(windows)]
    download_change: Rc<Cell<u64>>,
    /// ページを動かすプロセスが落ちて、まだ読み直していないか。
    #[cfg(target_os = "macos")]
    page_gone: Rc<Cell<bool>>,
    #[cfg(unix)]
    crash_notice: Rc<Cell<CrashNotice>>,
    callbacks: Rc<WindowCallbacks>,
}

impl Hooks {
    /// 出ているウィンドウ。出していなければ `None`。
    #[cfg(unix)]
    fn shown_window(&self) -> Option<Rc<Window>> {
        self.shown.get().then(|| self.window.upgrade()).flatten()
    }

    fn download_started(&self) {
        self.downloading.set(self.downloading.get() + 1);
        #[cfg(windows)]
        self.download_change.set(self.download_change.get() + 1);
    }

    /// `path` への保存を始めた。
    #[cfg(unix)]
    fn download_saving(&self, path: &std::path::Path) {
        (self.callbacks.download_saving)(self.id, file_name(path));
    }

    #[cfg(unix)]
    fn page_crashed(&self) {
        (self.callbacks.page_crashed)(self.id);
    }

    fn download_finished(&self, outcome: DownloadOutcome) {
        self.downloading
            .set(self.downloading.get().saturating_sub(1));
        #[cfg(windows)]
        self.download_change.set(self.download_change.get() + 1);
        (self.callbacks.download_finished)(self.id, outcome);
    }

    /// まだ出していない追加のウィンドウなら閉じる。空のウィンドウを残さないため。
    fn close_if_unshown(&self, reason: &str) {
        if !self.shown.get() {
            tracing::info!(window = ?self.id, reason, "closing an unshown extra window");
            (self.callbacks.close_unshown)(self.id);
        }
    }
}

/// 開いているウィンドウ。閉じたら捨てて、次に開くときに作り直す。
pub struct AppWindow {
    // 載せている窓より先に捨てる (フィールドは書いた順に捨てられる)。
    #[cfg_attr(windows, allow(dead_code))]
    native: platform::Native,
    webview: WebView,
    window: Rc<Window>,
    /// 最大化・全画面・しまう前の、大きさと位置。
    place: Cell<Place>,
    /// 最大化しているか。全画面・しまっている間は、その前の状態。
    maximized: Cell<bool>,
    /// 最後に見たときにいたディスプレイの位置。
    monitor: Cell<Option<PhysicalPosition<i32>>>,
    #[cfg(unix)]
    zoom_index: usize,
    #[cfg(unix)]
    crash_reloads: CrashReloads,
    #[cfg(unix)]
    crash_notice: Rc<Cell<CrashNotice>>,
    #[cfg(unix)]
    home: String,
    downloading: Rc<Cell<usize>>,
    #[cfg(windows)]
    download_change: Rc<Cell<u64>>,
    shown: Rc<Cell<bool>>,
}

/// ウィンドウを開けなかった理由。
pub type OpenError = Box<dyn std::error::Error>;

impl AppWindow {
    /// ウィンドウを開いて前面に出す。開いていれば、`url` があるときだけそこへ移す。
    /// `slot` が無ければ作る。イベントループ (メインスレッド) の中で呼ぶこと。
    pub fn open<T>(
        slot: &mut Option<Self>,
        target: &EventLoopWindowTarget<T>,
        context: &mut WindowContext,
        origin: &str,
        url: Option<&str>,
        callbacks: WindowCallbacks,
        locale: TrayLocale,
    ) -> Result<(), OpenError> {
        if let Some(existing) = slot {
            if let Some(url) = url {
                existing.load_url(url);
            }
            tracing::info!(window = ?existing.id(), "app window brought to front");
            platform::activate();
            platform::bring_to_front(&existing.window);
            return Ok(());
        }
        let window = Self::create(
            target,
            context,
            origin,
            url.unwrap_or(origin),
            callbacks,
            Placement::Main,
            locale,
        )?;
        tracing::info!(window = ?window.id(), "app window opened");
        platform::activate();
        if context.remembered.maximized {
            // 出す前に頼むと、初めから最大化して出る (出してからだと、ふつうの大きさが一瞬見える)。
            window.window.set_maximized(true);
            window.maximized.set(true);
        }
        window.window.set_visible(true);
        window.window.set_focus();
        *slot = Some(window);
        Ok(())
    }

    /// 追加のウィンドウを作る。直前のウィンドウがあれば、同じ大きさで少しずらす。
    /// 出すのはページを読み始めてから (→ `create` の `shown`)。
    pub fn open_extra<T>(
        target: &EventLoopWindowTarget<T>,
        context: &mut WindowContext,
        origin: &str,
        url: &str,
        callbacks: WindowCallbacks,
        previous: Option<&Self>,
        locale: TrayLocale,
    ) -> Result<Self, OpenError> {
        let window = Self::create(
            target,
            context,
            origin,
            url,
            callbacks,
            Placement::Extra(previous),
            locale,
        )?;
        // 出すのはページを読み始めてから。出なければ、この後に "extra window shown" が無い
        tracing::info!(window = ?window.id(), %url, "extra window created");
        platform::activate();
        Ok(window)
    }

    fn create<T>(
        target: &EventLoopWindowTarget<T>,
        context: &mut WindowContext,
        origin: &str,
        url: &str,
        callbacks: WindowCallbacks,
        placement: Placement<'_>,
        locale: TrayLocale,
    ) -> Result<Self, OpenError> {
        let Remembered { place, zoom, .. } = context.remembered;
        let (previous, extra) = match placement {
            Placement::Main => (None, false),
            Placement::Extra(previous) => (previous, true),
        };
        let wanted = match (previous, place) {
            (Some(previous), _) => Wanted::Beside(previous.place.get()),
            (None, Some(place)) => Wanted::Reopened(place),
            (None, None) => Wanted::Centered,
        };
        let window = platform::window_builder(
            WindowBuilder::new()
                .with_title("WebLAV")
                .with_inner_size(wanted.size())
                .with_min_inner_size(place::MIN_SIZE)
                .with_visible(false),
        )
        .build(target)?;
        let place = place::put(&window, wanted);
        let monitor = window.current_monitor();
        tracing::info!(
            window = ?window.id(),
            position = ?window.outer_position().ok(),
            size = ?window.outer_size(),
            scale = window.scale_factor(),
            monitor = ?monitor.as_ref().and_then(|m| m.name()),
            monitor_position = ?monitor.as_ref().map(|m| m.position()),
            monitor_scale = ?monitor.as_ref().map(|m| m.scale_factor()),
            previous = ?previous.map(|p| (p.id(), p.window.outer_position().ok(), p.window.scale_factor())),
            ?wanted,
            zoom,
            "app window placed"
        );
        let window = Rc::new(window);
        // 窓の題はページの題にする (ブラウザーのタブと同じ)。WebView より窓が先に捨てられることはないが、弱い参照で持つ。
        let titled = Rc::downgrade(&window);
        let showing = Rc::downgrade(&window);
        // ADR: 追加のウィンドウは、ページを読み始めてから出す。新しいタブで開いた先がダウンロードなら、
        // ページを出さずに保存だけをし、ウィンドウは閉じる (Safari の新しいタブと同じ)。空のウィンドウを残さないため。
        let hooks = Hooks {
            id: window.id(),
            window: Rc::downgrade(&window),
            shown: Rc::new(Cell::new(!extra)),
            downloading: Rc::default(),
            #[cfg(windows)]
            download_change: Rc::default(),
            #[cfg(target_os = "macos")]
            page_gone: Rc::default(),
            #[cfg(unix)]
            crash_notice: Rc::default(),
            callbacks: Rc::new(callbacks),
        };
        let window_id = window.id();
        let navigation = hooks.clone();
        let new_window = hooks.clone();
        let shown = Rc::clone(&hooks.shown);
        #[cfg(target_os = "macos")]
        let page_gone = Rc::clone(&hooks.page_gone);
        #[cfg(unix)]
        let crash_notice = Rc::clone(&hooks.crash_notice);
        let own_origin = origin.to_owned();
        let new_window_origin = origin.to_owned();
        // ADR: App Review Guideline 4 は、サインインで既定のブラウザーへ移すことを断る。WebLAV 自身の画面はこのウィンドウに留め、
        // 自身の新しいウィンドウもアプリで開く。ほかのサイトは既定のブラウザーに渡す。
        let last_login_redirect = std::sync::Mutex::new(None);
        let builder = platform::webview_builder(context)
            .with_url(url)
            .with_initialization_script(
                INITIALIZATION_SCRIPT.replace("NEW_WINDOW_MODIFIER", platform::NEW_WINDOW_MODIFIER),
            )
            .with_navigation_handler(move |url| {
                #[cfg(unix)]
                if let Some(link) = navigation.crash_notice.get().link(&url) {
                    (navigation.callbacks.crash_page_link)(window_id, link);
                    return false;
                }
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
                        (navigation.callbacks.login_redirect)(window_id, next);
                        return false;
                    }
                    true
                } else {
                    open_in_browser(url);
                    navigation.close_if_unshown("an outside page");
                    false
                }
            })
            .with_new_window_req_handler(move |url, _| {
                // 案内のリンクを新しいウィンドウで開こうとしても (中ボタンなど)、このウィンドウで開く。
                #[cfg(unix)]
                if let Some(link) = new_window.crash_notice.get().link(&url) {
                    (new_window.callbacks.crash_page_link)(window_id, link);
                    return NewWindowResponse::Deny;
                }
                let in_app = opens_in_app_window(&url, &new_window_origin);
                tracing::info!(%url, in_app, "new window requested");
                if in_app {
                    (new_window.callbacks.open_new_window)(url);
                } else {
                    open_in_browser(url);
                }
                NewWindowResponse::Deny
            })
            .with_on_page_load_handler(move |event, _url| {
                #[cfg(unix)]
                crash_notice.set(crash_notice.get().after(&event, &_url));
                #[cfg(target_os = "macos")]
                if matches!(event, PageLoadEvent::Started) {
                    page_gone.set(false);
                    if let Some(window) = showing.upgrade() {
                        platform::page_started(&window);
                    }
                }
                if matches!(event, PageLoadEvent::Started)
                    && !shown.replace(true)
                    && let Some(window) = showing.upgrade()
                {
                    tracing::info!(
                        window = ?window_id,
                        position = ?window.outer_position().ok(),
                        monitor = ?window.current_monitor().and_then(|m| m.name()),
                        "extra window shown"
                    );
                    window.set_visible(true);
                    window.set_focus();
                }
            })
            .with_document_title_changed_handler(move |title| {
                if let Some(window) = titled.upgrade() {
                    window.set_title(&title);
                }
            });
        let builder = platform::handle_downloads(builder, &hooks);
        #[cfg(unix)]
        let builder = platform::watch_crashes(builder, &hooks);
        let webview = platform::build(builder, &window)?;
        let native = platform::Native::attach(&webview, &window, context, &hooks, locale)?;
        if zoom != 1.0
            && let Err(error) = webview.zoom(zoom)
        {
            tracing::warn!(%error, "failed to restore the zoom");
        }
        Ok(Self {
            native,
            webview,
            window,
            place: Cell::new(place),
            maximized: Cell::new(false),
            monitor: Cell::new(None),
            #[cfg(unix)]
            zoom_index: nearest_zoom_index(zoom),
            #[cfg(unix)]
            crash_reloads: CrashReloads::default(),
            #[cfg(unix)]
            crash_notice: hooks.crash_notice,
            #[cfg(unix)]
            home: format!("{origin}/"),
            downloading: hooks.downloading,
            #[cfg(windows)]
            download_change: hooks.download_change,
            shown: hooks.shown,
        })
    }

    pub fn downloading(&self) -> bool {
        self.downloading.get() > 0
    }

    /// 動かした・大きさを変えた知らせを受けて、今の所を控える。最大化・全画面・しまっている間は、その前の所を残す。
    pub fn moved_or_resized(&self) {
        let monitor = self.window.current_monitor().map(|m| m.position());
        match platform::shown(&self.window) {
            Shown::Normal(place) => {
                self.place.set(place);
                self.maximized.set(false);
                self.monitor.set(monitor.or(self.monitor.get()));
            }
            Shown::Maximized => {
                let before = self.monitor.get();
                self.monitor.set(monitor.or(before));
                if before.is_some() && monitor.is_some() && before != monitor {
                    self.place
                        .set(place::center_on_monitor(&self.window, self.place.get()));
                }
                self.maximized.set(true);
            }
            Shown::Away => {}
        }
    }

    /// ウィンドウを出したか。
    pub fn shown(&self) -> bool {
        self.shown.get()
    }

    /// `url` を、このウィンドウのページからダウンロードする。
    #[cfg(windows)]
    pub fn download(&self, url: &str) {
        // JSON の文字列は、そのまま JavaScript の文字列になる。
        let url = serde_json::Value::from(url);
        self.script(&format!(
            "(() => {{ const a = document.createElement('a'); a.href = {url}; a.download = ''; a.click(); }})()"
        ));
    }

    pub fn retire(
        slot: &mut Option<Self>,
        extras: &mut Vec<Self>,
        retired: &mut Vec<Self>,
        id: WindowId,
    ) {
        Self::remove_window(slot, extras, id, Some(retired));
    }

    /// 破棄の通知を受けたウィンドウを一覧から外す。閉じる要求は start_leave で先に扱う。
    pub fn forget(slot: &mut Option<Self>, extras: &mut Vec<Self>, id: WindowId) {
        Self::remove_window(slot, extras, id, None);
    }

    fn remove_window(
        slot: &mut Option<Self>,
        extras: &mut Vec<Self>,
        id: WindowId,
        retired: Option<&mut Vec<Self>>,
    ) {
        let window = if slot.as_ref().is_some_and(|window| window.id() == id) {
            slot.take()
        } else {
            extras
                .iter()
                .position(|window| window.id() == id)
                .map(|index| extras.remove(index))
        };
        if let Some(window) = &window {
            if retired.is_some() {
                tracing::info!(window = ?id, downloading = window.downloading(), "app window closed");
            } else {
                tracing::info!(window = ?id, event = %"Destroyed", "app window closed");
            }
        }
        // 既に一覧から外したウィンドウの破棄通知では、メニューバーの状態を変えない。
        if window.is_none() && retired.is_none() {
            return;
        }
        if let (Some(window), Some(retired)) = (window, retired)
            && window.downloading()
        {
            window.script(STOP_PLAYBACK_SCRIPT);
            #[cfg(target_os = "macos")]
            window.native.retire();
            window.window.set_visible(false);
            retired.push(window);
        }
        #[cfg(target_os = "macos")]
        if slot.is_none() && extras.is_empty() {
            platform::set_menu_bar_only();
        }
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    pub fn load_url(&self, url: &str) {
        if let Err(error) = self.webview.load_url(url) {
            tracing::error!(%error, "failed to load app window URL");
        }
    }

    #[cfg(unix)]
    pub fn open_home(&self) {
        self.load_url(&self.home);
    }

    /// アプリの側から読み直す。ページの `location.reload()` は、ページを動かすプロセスが落ちていると届かない。
    #[cfg(unix)]
    pub fn reload(&self) {
        if self.crash_notice.get() != CrashNotice::Hidden {
            // 案内は履歴に入らないので、履歴の今のページが、落ちたページになる。
            match platform::current_history_url(&self.webview) {
                Some(page) => self.load_url(&page),
                None => self.open_home(),
            }
            return;
        }
        if let Err(error) = self.webview.reload() {
            tracing::error!(%error, "failed to reload the app window");
        }
    }

    /// ページを動かすプロセスが落ちて空になったウィンドウを読み直す。短い間に続けて落ちるなら、読み直さずに案内を出す。
    #[cfg(unix)]
    pub fn reload_after_crash(&mut self, locale: TrayLocale) {
        let reload = self.crash_reloads.allow(Instant::now());
        tracing::warn!(window = ?self.id(), reload, "the page process of an app window ended unexpectedly");
        if reload {
            // 最初のページを出しきる前に落ちると、履歴が空のままで、WebKit は読み直さない。
            if platform::current_history_url(&self.webview).is_some() {
                self.reload();
            } else {
                self.open_home();
            }
            return;
        }
        // 案内を出しきる前に落ちるなら、どのページも出せない。出し直しを繰り返さない。
        if self.crash_notice.replace(CrashNotice::Loading) == CrashNotice::Loading {
            return;
        }
        if let Err(error) = self.webview.load_html(&crash_page::html(locale)) {
            tracing::error!(%error, "failed to show the crash page");
        }
    }

    pub fn script(&self, script: &str) {
        if let Err(error) = self.webview.evaluate_script(script) {
            tracing::warn!(%error, "failed to evaluate script");
        }
    }

    pub fn check_leave(&self, callback: impl Fn(String) + Send + 'static) -> wry::Result<()> {
        const CHECK_LEAVE: &str = "(() => { const e = new Event('beforeunload', { cancelable: true }); window.dispatchEvent(e); return e.defaultPrevented; })()";
        self.webview
            .evaluate_script_with_callback(CHECK_LEAVE, callback)
    }

    /// 離れてよいかを確かめる窓を出す。`window` があれば、そのウィンドウの前に出す。
    /// `downloading` なら、途中のダウンロードも失われると添える (終了のとき)。
    pub fn confirm_leave(
        window: Option<&Self>,
        action: LeaveAction,
        locale: TrayLocale,
        downloading: bool,
    ) -> bool {
        let ja = locale == TrayLocale::Ja;
        let (title, button) = match (action, ja) {
            // 「ウインドウ」は macOS の表記、「ウィンドウ」は Windows・Linux の表記。
            (LeaveAction::Close, true) if cfg!(target_os = "macos") => {
                ("このウインドウを閉じますか?", "閉じる")
            }
            (LeaveAction::Close, true) => ("このウィンドウを閉じますか?", "閉じる"),
            #[cfg(unix)]
            (LeaveAction::Reload, true) => ("ページを再読み込みしますか?", "再読み込み"),
            (LeaveAction::Quit, true) => ("WebLAV を終了しますか?", "終了"),
            (LeaveAction::Restart, true) => ("WebLAV を再起動しますか?", "再起動"),
            (LeaveAction::Close, false) => ("Close this window?", "Close"),
            #[cfg(unix)]
            (LeaveAction::Reload, false) => ("Reload this page?", "Reload"),
            (LeaveAction::Quit, false) => ("Quit WebLAV?", "Quit"),
            (LeaveAction::Restart, false) => ("Restart WebLAV?", "Restart"),
        };
        let description = match (downloading, ja) {
            (false, true) => "保存していない変更や、途中のアップロードは失われます。",
            (true, true) => "保存していない変更や、途中のアップロード・ダウンロードは失われます。",
            (false, false) => "Unsaved changes and uploads in progress will be lost.",
            (true, false) => "Unsaved changes, uploads and downloads in progress will be lost.",
        };
        platform::confirm(
            window,
            &Confirm {
                title,
                description,
                button,
                cancel: if ja { "キャンセル" } else { "Cancel" },
            },
        )
    }

    /// 拡大・縮小し、変えた後の拡大率を返す。`direction` が 0 なら実際のサイズに戻す。
    #[cfg(unix)]
    pub fn zoom(&mut self, direction: i8) -> f64 {
        self.zoom_index = zoom_index(self.zoom_index, direction);
        let zoom = ZOOM_STEPS[self.zoom_index];
        if let Err(error) = self.webview.zoom(zoom) {
            tracing::warn!(%error, "failed to zoom webview");
        }
        zoom
    }

    #[cfg(unix)]
    pub fn find(&self, action: FindAction) {
        self.native.find(action);
    }
}

/// ウィンドウを開けなかったことを伝える。サーバーは動いているので、ほかの端末からは使える。
pub fn explain_open_failure(error: &dyn std::error::Error, locale: TrayLocale) {
    #[cfg(windows)]
    if platform::explain_missing_runtime(locale) {
        return;
    }
    let title = match locale {
        TrayLocale::Ja => "WebLAV の画面を開けませんでした",
        TrayLocale::En => "Couldn't open the WebLAV window",
    };
    show_error(title, &error.to_string());
}

/// 新しいウィンドウの置き場所と、出し方。
enum Placement<'a> {
    /// 前に閉じた所に置き (初めてなら画面の中央)、作ったらすぐに出す。
    Main,
    /// 直前のウィンドウから少しずらし、ページを読み始めてから出す。
    Extra(Option<&'a AppWindow>),
}

/// 確かめの窓の文言。
// Windows の窓は、ボタンの文言を変えられない。
#[cfg_attr(windows, allow(dead_code))]
struct Confirm {
    title: &'static str,
    description: &'static str,
    button: &'static str,
    cancel: &'static str,
}

/// ウィンドウの操作。macOS はアプリのメニュー、Linux はキーから届く。Windows は WebView2 が自分で受ける。
#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserAction {
    Back,
    Forward,
    Reload,
    ActualSize,
    ZoomIn,
    ZoomOut,
    Find(FindAction),
    /// macOS は、メニューの標準の「ウインドウを閉じる」が受ける。
    #[cfg(target_os = "linux")]
    Close,
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindAction {
    Show,
    Next,
    Previous,
    /// 選んでいる文字を検索の欄に入れる (macOS の ⌘E)。
    #[cfg(target_os = "macos")]
    UseSelection,
}

#[cfg(unix)]
const DEFAULT_ZOOM_INDEX: usize = 5;
#[cfg(unix)]
const ZOOM_STEPS: [f64; 13] = [
    0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0,
];

/// 控えた拡大率に最も近い段。
#[cfg(unix)]
fn nearest_zoom_index(zoom: f64) -> usize {
    (0..ZOOM_STEPS.len())
        .min_by(|a, b| {
            let distance = |index: usize| (ZOOM_STEPS[index] - zoom).abs();
            distance(*a).total_cmp(&distance(*b))
        })
        .unwrap_or(DEFAULT_ZOOM_INDEX)
}

#[cfg(unix)]
fn zoom_index(current: usize, direction: i8) -> usize {
    if direction == 0 {
        DEFAULT_ZOOM_INDEX
    } else {
        current
            .saturating_add_signed(direction as isize)
            .min(ZOOM_STEPS.len() - 1)
    }
}

#[derive(Clone, Copy)]
pub enum LeaveAction {
    Close,
    // Windows では、WebView2 が自分で確かめてから読み込み直す。
    #[cfg(unix)]
    Reload,
    Quit,
    Restart,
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
    tracing::info!(%url, "opening in the default browser");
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

/// 新しいウィンドウとしてアプリで開くか。WebLAV 自身のページだけ。動画サイトの埋め込みはページの中で読むために
/// 許しているもので、それ自体を新しいウィンドウで開くなら、ほかのサイトと同じくブラウザーに渡す。
fn opens_in_app_window(url: &str, origin: &str) -> bool {
    !EMBED_PREFIXES.iter().any(|prefix| url.starts_with(prefix)) && is_own_page(url, origin)
}

/// ウィンドウの中で開いてよいか。WebLAV 自身のオリジン (scheme・host・port が同じ) と、そこから作る `blob:`、
/// 空のページ、動画サイトの埋め込みのプレイヤーだけ。
fn is_own_page(url: &str, origin: &str) -> bool {
    if url == BLANK_PAGE || EMBED_PREFIXES.iter().any(|prefix| url.starts_with(prefix)) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_players_opened_as_new_windows_go_to_the_browser() {
        let origin = "http://localhost:8370";
        assert!(opens_in_app_window("http://localhost:8370/s/1", origin));
        assert!(!opens_in_app_window(
            "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ",
            origin
        ));
        assert!(!opens_in_app_window("https://example.com/", origin));
    }

    #[cfg(unix)]
    #[test]
    fn zoom_steps_stop_at_limits_and_reset() {
        assert_eq!(zoom_index(0, -1), 0);
        assert_eq!(zoom_index(12, 1), 12);
        assert_eq!(zoom_index(5, 1), 6);
        assert_eq!(zoom_index(6, -1), 5);
        assert_eq!(zoom_index(12, 0), 5);
    }

    #[cfg(unix)]
    #[test]
    fn the_remembered_zoom_selects_its_step() {
        assert_eq!(nearest_zoom_index(1.0), DEFAULT_ZOOM_INDEX);
        for (index, zoom) in ZOOM_STEPS.iter().enumerate() {
            assert_eq!(nearest_zoom_index(*zoom), index);
        }
        assert_eq!(nearest_zoom_index(5.0), ZOOM_STEPS.len() - 1);
    }

    #[cfg(unix)]
    #[test]
    fn the_crash_notice_answers_its_links_until_another_page_starts() {
        let started = |notice: CrashNotice, url| notice.after(&PageLoadEvent::Started, url);
        let finished = |notice: CrashNotice, url| notice.after(&PageLoadEvent::Finished, url);
        let page = "http://localhost:8370/";

        let notice = started(CrashNotice::Loading, BLANK_PAGE);
        assert_eq!(notice, CrashNotice::Loading);
        // 落ちたページの知らせが後から届いても、案内が出たことにしない
        assert_eq!(finished(notice, page), CrashNotice::Loading);
        let notice = finished(notice, BLANK_PAGE);
        assert_eq!(notice, CrashNotice::Shown);
        assert_eq!(
            notice.link(crash_page::RELOAD_LINK),
            Some(CrashPageLink::Reload)
        );
        assert_eq!(
            notice.link(crash_page::HOME_LINK),
            Some(CrashPageLink::Home)
        );
        assert_eq!(notice.link(page), None);

        let notice = started(notice, page);
        assert_eq!(notice, CrashNotice::Hidden);
        assert_eq!(notice.link(crash_page::HOME_LINK), None);
        assert_eq!(finished(notice, BLANK_PAGE), CrashNotice::Hidden);
    }

    #[cfg(unix)]
    #[test]
    fn crashing_pages_are_reloaded_a_limited_number_of_times() {
        let start = Instant::now();
        let mut reloads = CrashReloads::default();
        assert!(reloads.allow(start));
        assert!(reloads.allow(start + Duration::from_secs(1)));
        assert!(!reloads.allow(start + Duration::from_secs(2)));
        // 間があけば、また読み直す。
        assert!(reloads.allow(start + CRASH_WINDOW));
        assert!(!reloads.allow(start + CRASH_WINDOW));
    }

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

    #[test]
    fn is_own_page_rejects_unparseable_url() {
        assert!(!is_own_page("not a url", "http://localhost:8370"));
    }
}
