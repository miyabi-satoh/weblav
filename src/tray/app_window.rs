//! macOS で、WebLAV の画面 (セットアップ・ログイン・管理・閲覧) をアプリのウィンドウ (WKWebView) で開く
//! (→ docs/architecture.md「macOS のアプリウィンドウ」)。

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;

use objc2::rc::Retained;
use objc2::runtime::{Imp, ProtocolObject, Sel};
use objc2::{
    ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication, NSApplicationActivationPolicy,
    NSAutoresizingMaskOptions, NSEvent, NSMenu, NSTextFinder, NSTextFinderAction,
    NSTextFinderBarContainer, NSView, NSWindow,
};
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use std::rc::Rc;
use std::sync::{Arc, Once, OnceLock};
use std::time::{Duration, Instant};
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event_loop::EventLoopWindowTarget;
use tao::platform::macos::WindowExtMacOS;
use tao::window::{Window, WindowBuilder, WindowId};
use tray_icon::menu::accelerator::{Accelerator, Code, Modifiers};
use tray_icon::menu::{AboutMetadata, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use url::Url;
use wry::{NewWindowResponse, PageLoadEvent, WebView, WebViewBuilder, WebViewExtMacOS};

use super::TrayLocale;

/// ウィンドウのログインし直しが効かなかったとみなす間 (→ `create` の navigation handler)。
const LOGIN_RETRY_INTERVAL: Duration = Duration::from_secs(10);

// ADR: SvelteKit はログイン画面への移動に History API を使うため、通常のナビゲーションとして WebView に渡す。
const INITIALIZATION_SCRIPT: &str = r#"
                // FIX: wry の navigation handler は修飾キーを渡さず、SvelteKit は修飾クリックをブラウザーに任せる。
                for (const type of ['click', 'auxclick']) {
                    document.addEventListener(type, (event) => {
                        if (!(type === 'click' && event.metaKey && event.button === 0) &&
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

static MENU_HOOK: Once = Once::new();
static ORIGINAL_MENU_METHOD: OnceLock<Option<Imp>> = OnceLock::new();

// FIX: コンテキストメニューのダウンロードは非公開 SPI にしか渡らず、wry はそれを実装していない。
// ファイルは行のメニューの「ダウンロード」から通常の経路で保存できる。
unsafe extern "C-unwind" fn filter_webview_menu(
    view: &wry::WryWebView,
    selector: Sel,
    menu: &NSMenu,
    event: &NSEvent,
) {
    for index in (0..menu.numberOfItems()).rev() {
        if let Some(item) = menu.itemAtIndex(index) {
            // SAFETY: NSMenuItem の identifier は NSString または nil を返す。
            let identifier: Option<Retained<NSString>> = unsafe { msg_send![&*item, identifier] };
            if identifier.is_some_and(|id| {
                matches!(
                    id.to_string().as_str(),
                    "WKMenuItemIdentifierDownloadImage"
                        | "WKMenuItemIdentifierDownloadLinkedFile"
                        | "WKMenuItemIdentifierDownloadMedia"
                )
            }) {
                menu.removeItemAtIndex(index);
            }
        }
    }
    let mut index = 0;
    let mut previous_separator = true;
    while index < menu.numberOfItems() {
        let separator = menu
            .itemAtIndex(index)
            .is_some_and(|item| item.isSeparatorItem());
        if separator && (previous_separator || index == menu.numberOfItems() - 1) {
            menu.removeItemAtIndex(index);
        } else {
            previous_separator = separator;
            index += 1;
        }
    }
    // SAFETY: 元の実装か、実行時に取得した直上のクラスの実装を同じ引数で呼ぶ。
    unsafe {
        let imp = ORIGINAL_MENU_METHOD
            .get()
            .copied()
            .flatten()
            .unwrap_or_else(|| {
                let superclass = objc2::ffi::class_getSuperclass(wry::WryWebView::class());
                let method = objc2::ffi::class_getInstanceMethod(superclass, selector);
                objc2::ffi::method_getImplementation(method)
                    .expect("superclass menu implementation")
            });
        let implementation: unsafe extern "C-unwind" fn(&wry::WryWebView, Sel, &NSMenu, &NSEvent) =
            std::mem::transmute(imp);
        implementation(view, selector, menu, event);
    }
}

fn install_webview_menu_hook() {
    MENU_HOOK.call_once(|| {
        // SAFETY: wry のクラスだけに、同じシグネチャのメソッドを一度だけ追加または交換する。
        unsafe {
            let class = wry::WryWebView::class() as *const _ as *mut _;
            let selector = sel!(willOpenMenu:withEvent:);
            let imp: Imp = std::mem::transmute(
                filter_webview_menu
                    as unsafe extern "C-unwind" fn(&wry::WryWebView, Sel, &NSMenu, &NSEvent),
            );
            let added =
                objc2::ffi::class_addMethod(class, selector, imp, c"v@:@@".as_ptr()).as_bool();
            let original = if added {
                None
            } else {
                let method = objc2::ffi::class_getInstanceMethod(class, selector);
                Some(
                    objc2::ffi::method_setImplementation(method, imp)
                        .expect("original menu implementation"),
                )
            };
            ORIGINAL_MENU_METHOD
                .set(original)
                .expect("menu hook installed once");
        }
    });
}

type LoginCallback = Arc<dyn Fn(WindowId, String) + Send + Sync>;
type WindowCallback = Arc<dyn Fn(String) + Send + Sync>;
type DownloadCallback = Arc<dyn Fn(WindowId, PathBuf, bool) + Send + Sync>;
type CloseCallback = Arc<dyn Fn(WindowId) + Send + Sync>;

pub struct WindowCallbacks {
    pub(super) login_redirect: LoginCallback,
    pub(super) open_new_window: WindowCallback,
    pub(super) download_finished: DownloadCallback,
}

type Downloads = Rc<RefCell<HashMap<String, VecDeque<PathBuf>>>>;

struct FindBarIvars {
    webview: Retained<NSView>,
    bar: RefCell<Option<Retained<NSView>>>,
    visible: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "WeblavFindBarContainer"]
    #[ivars = FindBarIvars]
    struct FindBarContainer;

    impl FindBarContainer {
        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            // SAFETY: NSView の実装にサイズの変更を渡す。
            unsafe { let _: () = msg_send![super(self), setFrameSize: size]; }
            self.layout_views();
        }
    }

    unsafe impl NSObjectProtocol for FindBarContainer {}

    // ADR: NSTextFinder が呼ぶメソッドは、プロトコルの impl に置く。objc2 は、クラスを登録するときに
    // プロトコルの必須のメソッドがそろっているかを、この中だけで数える (デバッグビルドでは、外にあると落ちる)。
    unsafe impl NSTextFinderBarContainer for FindBarContainer {
        #[unsafe(method(findBarView))]
        fn find_bar_view(&self) -> *const NSView {
            self.ivars().bar.borrow().as_ref().map_or(std::ptr::null(), |bar| &**bar)
        }

        #[unsafe(method(setFindBarView:))]
        fn set_find_bar_view(&self, bar: Option<&NSView>) {
            // FIX: ここで検索バーをビューに足すと、NSTextFinder が setFindBarVisible: を呼ばず、バーが出ない
            // (macOS 26)。足すのは出すときにする (Apple の CocoaWebViewAdapter.swift と同じ)。
            if let Some(old) = self.ivars().bar.borrow_mut().take() {
                old.removeFromSuperview();
            }
            *self.ivars().bar.borrow_mut() = bar.map(|bar| bar.retain());
            if self.ivars().visible.get() {
                self.attach_bar();
            }
        }

        #[unsafe(method(isFindBarVisible))]
        fn is_find_bar_visible(&self) -> bool {
            self.ivars().visible.get()
        }

        #[unsafe(method(setFindBarVisible:))]
        fn set_find_bar_visible(&self, visible: bool) {
            self.ivars().visible.set(visible);
            if visible {
                self.attach_bar();
            } else if let Some(bar) = self.ivars().bar.borrow().as_ref() {
                bar.removeFromSuperview();
            }
            self.layout_views();
            if !visible && let Some(window) = self.window() {
                window.makeFirstResponder(Some(&self.ivars().webview));
            }
        }

        #[unsafe(method(findBarViewDidChangeHeight))]
        fn find_bar_view_did_change_height(&self) { self.layout_views(); }

        #[unsafe(method(contentView))]
        fn content_view(&self) -> *const NSView {
            &*self.ivars().webview
        }
    }
);

impl FindBarContainer {
    /// 検索バーをビューに足す (足してあれば何もしない)。
    fn attach_bar(&self) {
        if let Some(bar) = self.ivars().bar.borrow().as_ref()
            && unsafe { bar.superview() }.is_none()
        {
            self.addSubview(bar);
        }
        self.layout_views();
    }

    fn layout_views(&self) {
        let bounds = self.bounds();
        let bar = self.ivars().bar.borrow();
        let height = if self.ivars().visible.get() {
            bar.as_ref()
                .map_or(0.0, |bar| bar.frame().size.height)
                .min(bounds.size.height)
        } else {
            0.0
        };
        self.ivars().webview.setFrame(NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(bounds.size.width, bounds.size.height - height),
        ));
        if let Some(bar) = bar.as_ref()
            && height > 0.0
        {
            bar.setFrame(NSRect::new(
                NSPoint::new(0.0, bounds.size.height - height),
                NSSize::new(bounds.size.width, height),
            ));
        }
    }
}

/// 開いているウィンドウ。閉じたら捨てて、次に開くときに作り直す。
pub struct AppWindow {
    // WebView は載せている窓より先に捨てる (フィールドは書いた順に捨てられる)。
    webview: WebView,
    finder: Retained<NSTextFinder>,
    _find_container: Retained<FindBarContainer>,
    window: Rc<Window>,
    zoom_index: usize,
    downloads: Downloads,
}

impl AppWindow {
    /// ウィンドウを開いて前面に出す。開いていれば、`url` があるときだけそこへ移す。
    /// `slot` が無ければ作る。イベントループ (メインスレッド) の中で呼ぶこと。
    pub fn open<T>(
        slot: &mut Option<Self>,
        target: &EventLoopWindowTarget<T>,
        origin: &str,
        url: Option<&str>,
        callbacks: WindowCallbacks,
    ) {
        if let Some(existing) = slot {
            if let Some(url) = url {
                existing.load_url(url);
            }
            tracing::info!(window = ?existing.id(), "app window brought to front");
            activate();
            existing.bring_to_front();
            return;
        }
        match Self::create(target, origin, url.unwrap_or(origin), callbacks, None, None) {
            Ok(window) => {
                tracing::info!(window = ?window.id(), "app window opened");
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
        callbacks: WindowCallbacks,
        previous: Option<&Self>,
        close_unshown: CloseCallback,
    ) -> Option<Self> {
        match Self::create(
            target,
            origin,
            url,
            callbacks,
            previous,
            Some(close_unshown),
        ) {
            Ok(window) => {
                // 出すのはページを読み始めてから。出なければ、この後に "extra window shown" が無い
                tracing::info!(window = ?window.id(), %url, "extra window created");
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
        callbacks: WindowCallbacks,
        previous: Option<&Self>,
        close_unshown: Option<CloseCallback>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let WindowCallbacks {
            login_redirect,
            open_new_window,
            download_finished,
        } = callbacks;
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
            "app window placed"
        );
        let window = Rc::new(window);
        // 窓の題はページの題にする (ブラウザーのタブと同じ)。WebView より窓が先に捨てられることはないが、弱い参照で持つ。
        let titled = Rc::downgrade(&window);
        let saving = Rc::downgrade(&window);
        let showing = Rc::downgrade(&window);
        // ADR: 追加のウィンドウは、ページを読み始めてから出す。新しいタブで開いた先がダウンロードなら、
        // ページを出さずに保存の窓だけを出し、ウィンドウは閉じる (Safari の新しいタブと同じ)。空のウィンドウを残さないため。
        let shown = Rc::new(Cell::new(close_unshown.is_none()));
        let shown_on_load = Rc::clone(&shown);
        let shown_on_navigation = Rc::clone(&shown);
        let close_on_navigation = close_unshown.clone();
        let window_id = window.id();
        let downloads = Downloads::default();
        let starting_downloads = Rc::clone(&downloads);
        let completed_downloads = Rc::clone(&downloads);
        let own_origin = origin.to_owned();
        let new_window_origin = origin.to_owned();
        // ADR: App Review Guideline 4 は、サインインで既定のブラウザーへ移すことを断る。WebLAV 自身の画面はこのウィンドウに留め、
        // 自身の新しいウィンドウもアプリで開く。ほかのサイトは既定のブラウザーに渡し、ダウンロードは保存の窓で保存先を選ばせる。
        let last_login_redirect = std::sync::Mutex::new(None);
        // WKWebView の既定のデータストアは共有され、追加のウィンドウにもログインの Cookie が渡る。
        let webview = WebViewBuilder::new()
            .with_url(url)
            .with_initialization_script(INITIALIZATION_SCRIPT)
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
                        login_redirect(window_id, next);
                        return false;
                    }
                    true
                } else {
                    open_in_browser(url);
                    if !shown_on_navigation.get()
                        && let Some(close) = &close_on_navigation
                    {
                        tracing::info!(window = ?window_id, "closing an unshown extra window for an outside page");
                        close(window_id);
                    }
                    false
                }
            })
            .with_new_window_req_handler(move |url, _| {
                let in_app = opens_in_app_window(&url, &new_window_origin);
                tracing::info!(%url, in_app, "new window requested");
                if in_app {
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
            .with_download_started_handler(move |url, destination| {
                let save = save_as(
                    if shown.get() { saving.upgrade() } else { None }.as_deref(),
                    destination,
                );
                if save {
                    starting_downloads
                        .borrow_mut()
                        .entry(url)
                        .or_default()
                        .push_back(destination.clone());
                }
                if !shown.get()
                    && let Some(close) = &close_unshown
                {
                    tracing::info!(window = ?window_id, "closing an unshown extra window for a download");
                    close(window_id);
                }
                save
            })
            .with_download_completed_handler(move |url, _, success| {
                let path = completed_downloads
                    .borrow_mut()
                    .get_mut(&url)
                    .and_then(|paths| paths.pop_front());
                if let Some(path) = path {
                    download_finished(window_id, path, success);
                }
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
        let view = webview.webview();
        install_webview_menu_hook();
        // SAFETY: メインスレッドで、wry が作った直後の WebView の親を取る。
        let parent = unsafe { view.superview() }.expect("web view has no parent");
        let mtm = MainThreadMarker::new().expect("app window must be created on the main thread");
        let container = FindBarContainer::alloc(mtm).set_ivars(FindBarIvars {
            webview: Retained::clone(&view).into_super().into_super(),
            bar: RefCell::new(None),
            visible: Cell::new(false),
        });
        // SAFETY: ivar を初期化済みで、NSView の初期化に親の bounds を渡す。
        let container: Retained<FindBarContainer> =
            unsafe { msg_send![super(container), initWithFrame: parent.bounds()] };
        container.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        view.removeFromSuperview();
        parent.addSubview(&container);
        container.addSubview(&view);
        container.layout_views();
        let finder = NSTextFinder::new();
        finder.setIncrementalSearchingEnabled(true);
        finder.setIncrementalSearchingShouldDimContentView(false);
        // SAFETY: 代入する2つのオブジェクトは finder の使用中生存し、Drop で参照を外す。
        unsafe {
            finder.setClient(Some(ProtocolObject::from_ref(&**view)));
            finder.setFindBarContainer(Some(ProtocolObject::from_ref(&*container)));
        }
        if let Some(window) = view.window() {
            window.makeFirstResponder(Some(&view));
        }
        Ok(Self {
            webview,
            finder,
            _find_container: container,
            window,
            zoom_index: DEFAULT_ZOOM_INDEX,
            downloads,
        })
    }

    pub fn downloading(&self) -> bool {
        self.downloads
            .borrow()
            .values()
            .any(|paths| !paths.is_empty())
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
            window.window.set_visible(false);
            retired.push(window);
        }
        if slot.is_none() && extras.is_empty() {
            set_menu_bar_only();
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

    /// 離れてよいかを確かめる窓を出す。`window` があれば、そのウィンドウを戻して前に出し、シートで出す。
    /// `downloading` なら、途中のダウンロードも失われると添える (終了のとき)。
    pub fn confirm_leave(
        window: Option<&Self>,
        action: LeaveAction,
        locale: TrayLocale,
        downloading: bool,
    ) -> bool {
        let ja = locale == TrayLocale::Ja;
        let (title, button) = match (action, ja) {
            (LeaveAction::Close, true) => ("このウインドウを閉じますか?", "閉じる"),
            (LeaveAction::Reload, true) => ("ページを再読み込みしますか?", "再読み込み"),
            (LeaveAction::Quit, true) => ("WebLAV を終了しますか?", "終了"),
            (LeaveAction::Close, false) => ("Close this window?", "Close"),
            (LeaveAction::Reload, false) => ("Reload this page?", "Reload"),
            (LeaveAction::Quit, false) => ("Quit WebLAV?", "Quit"),
        };
        let description = match (downloading, ja) {
            (false, true) => "保存していない変更や、途中のアップロードは失われます。",
            (true, true) => "保存していない変更や、途中のアップロード・ダウンロードは失われます。",
            (false, false) => "Unsaved changes and uploads in progress will be lost.",
            (true, false) => "Unsaved changes, uploads and downloads in progress will be lost.",
        };
        // ADR: 閉じる・再読み込み・終了とも、ページが止めたウインドウにシートで出す。macOS 26 の TextEdit (未保存の書類) と
        // ターミナル (処理中のウインドウ) は、閉じるときも、対象のウインドウが1つの終了のときも、そのウインドウにシートで出す。
        // アプリモーダルにするのは、終了で複数のウインドウにまたがるときだけ。WebLAV は止めたウインドウのうち最初の1つに
        // 1回だけ出すが、文が失われるものをアプリ全体として書いているので、まとめの確認は出さない。Safari は beforeunload を
        // 「"localhost"から:」と添えたアプリモーダルで出すが、それはページの言葉として出すブラウザーの形で、
        // アプリの言葉で書くこの確認には当てない
        if let Some(window) = window {
            let mtm =
                MainThreadMarker::new().expect("leave confirmation must run on the main thread");
            let alert = NSAlert::new(mtm);
            alert.setAlertStyle(NSAlertStyle::Warning);
            alert.setMessageText(&NSString::from_str(title));
            alert.setInformativeText(&NSString::from_str(description));
            alert.addButtonWithTitle(&NSString::from_str(button));
            alert.addButtonWithTitle(&NSString::from_str(if ja {
                "キャンセル"
            } else {
                "Cancel"
            }));
            // シートはウィンドウに付くので、しまったウィンドウや後ろのアプリのウィンドウのままだと見えずに待ち続ける。
            // 戻して前に出してから出す
            activate();
            window.bring_to_front();
            let parent = window.ns_window();
            let completion = block2::RcBlock::new(move |code| {
                NSApplication::sharedApplication(mtm).stopModalWithCode(code);
            });
            // FIX: rfd 0.18 は同じ NSAlert をシートと runModal の両方で出すため、アイコンの無い
            // シートからアイコン付きのアプリモーダルへ表示後に組み直される。シートだけで出す。
            alert.beginSheetModalForWindow_completionHandler(parent, Some(&completion));
            // ADR: 呼び出し元は同期的な答えを期待するため、従来どおり確認中はイベントループを止める。
            return NSApplication::sharedApplication(mtm).runModalForWindow(&alert.window())
                == NSAlertFirstButtonReturn;
        }
        // 親が無ければ、rfd はシステムの通知の窓 (CFUserNotification) で出す。アプリが後ろにいても前面に出る
        let dialog = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title(title)
            .set_description(description)
            .set_buttons(rfd::MessageButtons::OkCancelCustom(
                button.into(),
                if ja { "キャンセル" } else { "Cancel" }.into(),
            ));
        let result = dialog.show();
        result == rfd::MessageDialogResult::Custom(button.into())
            || result == rfd::MessageDialogResult::Ok
    }

    fn ns_window(&self) -> &NSWindow {
        // SAFETY: tao のウィンドウは、AppWindow が持っている間 NSWindow を指す。
        unsafe { &*self.window.ns_window().cast::<NSWindow>() }
    }

    /// しまっていれば戻し、キーにして前に出す。一度表示したウィンドウに使う (隠していても出してしまうため)。
    fn bring_to_front(&self) {
        self.window.set_minimized(false);
        // FIX: tao の set_focus は、しまったウィンドウが戻りきる前 (isMiniaturized の間) は何もしないので、直に呼ぶ
        self.ns_window().makeKeyAndOrderFront(None);
    }

    pub fn zoom(&mut self, direction: i8) {
        self.zoom_index = zoom_index(self.zoom_index, direction);
        if let Err(error) = self.webview.zoom(ZOOM_STEPS[self.zoom_index]) {
            tracing::warn!(%error, "failed to zoom webview");
        }
    }

    pub fn find(&self, action: NSTextFinderAction) {
        let valid = self.finder.validateAction(action);
        tracing::debug!(action = action.0, valid, "find action");
        if valid {
            self.finder.performAction(action);
        }
    }
}

impl Drop for AppWindow {
    fn drop(&mut self) {
        // SAFETY: ビューを解放する前に finder の非所有参照を外す。
        unsafe {
            self.finder.setClient(None);
            self.finder.setFindBarContainer(None);
        }
    }
}

const DEFAULT_ZOOM_INDEX: usize = 5;
const ZOOM_STEPS: [f64; 13] = [
    0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0,
];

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
    Reload,
    Quit,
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
fn save_as(owner: Option<&Window>, destination: &mut PathBuf) -> bool {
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
    actions: Vec<(MenuId, BrowserAction)>,
}

#[derive(Clone, Copy)]
pub enum BrowserAction {
    Back,
    Forward,
    Reload,
    ActualSize,
    ZoomIn,
    ZoomOut,
    Find(NSTextFinderAction),
}

impl AppMenu {
    pub fn action(&self, id: &MenuId) -> Option<BrowserAction> {
        self.actions
            .iter()
            .find_map(|(item, action)| (item == id).then_some(*action))
    }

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

    let find = MenuItem::new(label("検索...", "Find..."), true, command(Code::KeyF));
    let find_next = MenuItem::new(label("次を検索", "Find Next"), true, command(Code::KeyG));
    let find_previous = MenuItem::new(
        label("前を検索", "Find Previous"),
        true,
        Some(Accelerator::new(
            Modifiers::META | Modifiers::SHIFT,
            Code::KeyG,
        )),
    );
    let find_selection = MenuItem::new(
        label("選択部分を検索に使用", "Use Selection for Find"),
        true,
        command(Code::KeyE),
    );
    let back = MenuItem::new(label("戻る", "Back"), true, command(Code::BracketLeft));
    let forward = MenuItem::new(label("進む", "Forward"), true, command(Code::BracketRight));
    let reload = MenuItem::new(
        label("ページを再読み込み", "Reload Page"),
        true,
        command(Code::KeyR),
    );
    let actual = MenuItem::new(
        label("実際のサイズ", "Actual Size"),
        true,
        command(Code::Digit0),
    );
    let zoom_in = MenuItem::new(label("拡大", "Zoom In"), true, command(Code::Equal));
    let zoom_out = MenuItem::new(label("縮小", "Zoom Out"), true, command(Code::Minus));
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
        &PredefinedMenuItem::separator(),
        &find,
        &find_next,
        &find_previous,
        &find_selection,
    ])
    .expect("failed to create edit menu");
    let view = Submenu::new(label("表示", "View"), true);
    view.append_items(&[
        &back,
        &forward,
        &PredefinedMenuItem::separator(),
        &reload,
        &PredefinedMenuItem::separator(),
        &actual,
        &zoom_in,
        &zoom_out,
    ])
    .expect("failed to create view menu");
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
    menu.append_items(&[&app, &edit, &view, &window, &help])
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
        actions: [
            (back, BrowserAction::Back),
            (forward, BrowserAction::Forward),
            (reload, BrowserAction::Reload),
            (actual, BrowserAction::ActualSize),
            (zoom_in, BrowserAction::ZoomIn),
            (zoom_out, BrowserAction::ZoomOut),
            (
                find,
                BrowserAction::Find(NSTextFinderAction::ShowFindInterface),
            ),
            (
                find_next,
                BrowserAction::Find(NSTextFinderAction::NextMatch),
            ),
            (
                find_previous,
                BrowserAction::Find(NSTextFinderAction::PreviousMatch),
            ),
            (
                find_selection,
                BrowserAction::Find(NSTextFinderAction::SetSearchString),
            ),
        ]
        .into_iter()
        .map(|(item, action)| (item.id().clone(), action))
        .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FindBarContainer, is_browser_url, is_login_path, is_own_page, opens_in_app_window,
        zoom_index,
    };
    use objc2::ClassType;

    // objc2 は、クラスを登録するときに、宣言したプロトコルの必須のメソッドと型を確かめる (デバッグビルドだけ)。
    // 外れていると、ウィンドウを開いた所で落ちるので、登録だけを単体で通す。
    #[test]
    fn find_bar_container_class_registers() {
        let _ = FindBarContainer::class();
    }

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

    #[test]
    fn zoom_steps_stop_at_limits_and_reset() {
        assert_eq!(zoom_index(0, -1), 0);
        assert_eq!(zoom_index(12, 1), 12);
        assert_eq!(zoom_index(5, 1), 6);
        assert_eq!(zoom_index(6, -1), 5);
        assert_eq!(zoom_index(12, 0), 5);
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
