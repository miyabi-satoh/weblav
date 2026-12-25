//! アプリのウィンドウのうち、macOS (WKWebView と AppKit) だけの部分。

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Once, OnceLock};

use objc2::rc::Retained;
use objc2::runtime::{Imp, ProtocolObject, Sel};
use objc2::{
    ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertStyle, NSApplication,
    NSApplicationActivationPolicy, NSAutoresizingMaskOptions, NSEvent, NSMenu, NSModalResponse,
    NSTextFinder, NSTextFinderAction, NSTextFinderBarContainer, NSView, NSWindow,
};
use objc2_foundation::{
    NSDistributedNotificationCenter, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use tao::platform::macos::WindowExtMacOS;
use tao::window::{Window, WindowBuilder};
use tray_icon::menu::accelerator::{Accelerator, Code, Modifiers};
use tray_icon::menu::{AboutMetadata, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use wry::{WebView, WebViewBuilder, WebViewExtMacOS};

use super::super::TrayLocale;
use super::{
    AppWindow, BrowserAction, CloseChoice, CloseQuestion, Confirm, DownloadOutcome, FindAction,
    Hooks, WindowContext,
};

/// リンクを新しいウィンドウで開くときに押すキー (ページの `MouseEvent` の名前)。
pub const NEW_WINDOW_MODIFIER: &str = "metaKey";

/// WKWebView の既定のデータストアは共有され、追加のウィンドウにもログインの Cookie が渡る。
pub fn webview_builder(_context: &mut WindowContext) -> WebViewBuilder<'_> {
    WebViewBuilder::new()
}

pub fn window_builder(builder: WindowBuilder) -> WindowBuilder {
    builder
}

/// ダウンロードの保存先を、保存の窓で選ばせる。
pub fn handle_downloads<'a>(builder: WebViewBuilder<'a>, hooks: &Hooks) -> WebViewBuilder<'a> {
    let saving: Rc<RefCell<HashMap<String, VecDeque<PathBuf>>>> = Rc::default();
    let starting = Rc::clone(&saving);
    let start_hooks = hooks.clone();
    let end_hooks = hooks.clone();
    builder
        .with_download_started_handler(move |url, destination| {
            let save = save_as(start_hooks.shown_window().as_deref(), destination);
            if save {
                start_hooks.download_started();
                starting
                    .borrow_mut()
                    .entry(url)
                    .or_default()
                    .push_back(destination.clone());
            }
            start_hooks.close_if_unshown("a download");
            save
        })
        .with_download_completed_handler(move |url, _, success| {
            let path = saving
                .borrow_mut()
                .get_mut(&url)
                .and_then(|paths| paths.pop_front());
            if let Some(path) = path {
                end_hooks.download_finished(if success {
                    DownloadOutcome::Saved(path)
                } else {
                    DownloadOutcome::failed(&path)
                });
            }
        })
}

pub fn build(builder: WebViewBuilder<'_>, window: &Window) -> wry::Result<WebView> {
    builder.build(window)
}

/// ページの中の検索 (`NSTextFinder`) と、検索バーを載せる入れ物。
pub struct Native {
    finder: Retained<NSTextFinder>,
    _find_container: Retained<FindBarContainer>,
}

impl Native {
    pub fn attach(
        webview: &WebView,
        _window: &Rc<Window>,
        _context: &WindowContext,
        _hooks: &Hooks,
        _locale: TrayLocale,
    ) -> wry::Result<Self> {
        // FIX: セーフブラウジングの確認を切る。サンドボックスの中では確認を待ったまま、サーバーのファイルの
        // ダウンロードが始まらないため (→ docs/architecture.md「アプリのウィンドウ」)。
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
            finder,
            _find_container: container,
        })
    }

    pub fn find(&self, action: FindAction) {
        let action = match action {
            FindAction::Show => NSTextFinderAction::ShowFindInterface,
            FindAction::Next => NSTextFinderAction::NextMatch,
            FindAction::Previous => NSTextFinderAction::PreviousMatch,
            FindAction::UseSelection => NSTextFinderAction::SetSearchString,
        };
        let valid = self.finder.validateAction(action);
        tracing::debug!(action = action.0, valid, "find action");
        if valid {
            self.finder.performAction(action);
        }
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        // SAFETY: ビューを解放する前に finder の非所有参照を外す。
        unsafe {
            self.finder.setClient(None);
            self.finder.setFindBarContainer(None);
        }
    }
}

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

/// 離れてよいかを確かめる窓を出す。`window` があれば、そのウィンドウを戻して前に出し、シートで出す。
pub fn confirm(window: Option<&AppWindow>, confirm: &Confirm) -> bool {
    // ADR: 閉じる・再読み込み・終了とも、ページが止めたウインドウにシートで出す。macOS 26 の TextEdit (未保存の書類) と
    // ターミナル (処理中のウインドウ) は、閉じるときも、対象のウインドウが1つの終了のときも、そのウインドウにシートで出す。
    // アプリモーダルにするのは、終了で複数のウインドウにまたがるときだけ。WebLAV は止めたウインドウのうち最初の1つに
    // 1回だけ出すが、文が失われるものをアプリ全体として書いているので、まとめの確認は出さない。Safari は beforeunload を
    // 「"localhost"から:」と添えたアプリモーダルで出すが、それはページの言葉として出すブラウザーの形で、
    // アプリの言葉で書くこの確認には当てない
    if let Some(window) = window {
        return run_sheet(
            window,
            confirm.title,
            confirm.description,
            &[confirm.button, confirm.cancel],
        ) == NSAlertFirstButtonReturn;
    }
    // 親が無ければ、rfd はシステムの通知の窓 (CFUserNotification) で出す。アプリが後ろにいても前面に出る
    let result = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title(confirm.title)
        .set_description(confirm.description)
        .set_buttons(rfd::MessageButtons::OkCancelCustom(
            confirm.button.into(),
            confirm.cancel.into(),
        ))
        .show();
    result == rfd::MessageDialogResult::Custom(confirm.button.into())
        || result == rfd::MessageDialogResult::Ok
}

/// 最後のウィンドウを閉じるときに、終了・実行を続ける・やめるを、そのウィンドウのシートで選ばせる。
pub fn choose_on_close(window: &AppWindow, question: &CloseQuestion) -> CloseChoice {
    // 先頭のボタンは Return で押せるので、失うものの少ない「実行を続ける」にする。
    let response = run_sheet(
        window,
        question.title,
        &question.description,
        &[question.keep, question.quit, question.cancel],
    );
    if response == NSAlertFirstButtonReturn {
        CloseChoice::Keep
    } else if response == NSAlertSecondButtonReturn {
        CloseChoice::Quit
    } else {
        CloseChoice::Cancel
    }
}

/// ウィンドウを戻して前に出し、シートで聞く。最後のボタンは、Esc でも押せる。
fn run_sheet(
    window: &AppWindow,
    title: &str,
    description: &str,
    buttons: &[&str],
) -> NSModalResponse {
    let mtm = MainThreadMarker::new().expect("confirmation sheet must run on the main thread");
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(description));
    let mut last = None;
    for button in buttons {
        last = Some(alert.addButtonWithTitle(&NSString::from_str(button)));
    }
    if let Some(cancel) = last {
        cancel.setKeyEquivalent(&NSString::from_str("\u{1b}"));
    }
    // シートはウィンドウに付くので、しまったウィンドウや後ろのアプリのウィンドウのままだと見えずに待ち続ける。
    // 戻して前に出してから出す
    activate();
    bring_to_front(&window.window);
    let parent = ns_window(&window.window);
    let completion = block2::RcBlock::new(move |code| {
        NSApplication::sharedApplication(mtm).stopModalWithCode(code);
    });
    // FIX: rfd 0.18 は同じ NSAlert をシートと runModal の両方で出すため、アイコンの無い
    // シートからアイコン付きのアプリモーダルへ表示後に組み直される。シートだけで出す。
    alert.beginSheetModalForWindow_completionHandler(parent, Some(&completion));
    // ADR: 呼び出し元は同期的な答えを期待するため、確認中はイベントループを止める。
    NSApplication::sharedApplication(mtm).runModalForWindow(&alert.window())
}

/// 保存し終えたことを macOS に伝える (Dock の「ダウンロード」が弾む)。
pub fn announce_download(path: &Path) {
    let name = NSString::from_str("com.apple.DownloadFileFinished");
    let file = NSString::from_str(&path.to_string_lossy());
    // SAFETY: 通知名と保存先は有効な NSString。
    unsafe {
        NSDistributedNotificationCenter::defaultCenter()
            .postNotificationName_object(&name, Some(&file));
    }
}

pub fn show_error(title: &str, description: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(title)
        .set_description(description)
        .show();
}

fn ns_window(window: &Window) -> &NSWindow {
    // SAFETY: tao のウィンドウは、生きている間 NSWindow を指す。
    unsafe { &*window.ns_window().cast::<NSWindow>() }
}

/// しまっていれば戻し、キーにして前に出す。一度表示したウィンドウに使う (隠していても出してしまうため)。
pub fn bring_to_front(window: &Window) {
    window.set_minimized(false);
    // FIX: tao の set_focus は、しまったウィンドウが戻りきる前 (isMiniaturized の間) は何もしないので、直に呼ぶ
    ns_window(window).makeKeyAndOrderFront(None);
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
/// メニューバーだけでは、窓が後ろに隠れもする (→ `weblav::folder_picker` と同じ)。
pub fn activate() {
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

impl AppMenu {
    pub fn action(&self, id: &MenuId) -> Option<BrowserAction> {
        self.actions
            .iter()
            .find_map(|(item, action)| (item == id).then_some(*action))
    }

    /// 「WebLAV を終了」か。トレイの「終了」と同じく、サーバーを止めてから終える。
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
            (find, BrowserAction::Find(FindAction::Show)),
            (find_next, BrowserAction::Find(FindAction::Next)),
            (find_previous, BrowserAction::Find(FindAction::Previous)),
            (
                find_selection,
                BrowserAction::Find(FindAction::UseSelection),
            ),
        ]
        .into_iter()
        .map(|(item, action)| (item.id().clone(), action))
        .collect(),
    }
}
#[cfg(test)]
mod tests {
    use super::FindBarContainer;
    use objc2::ClassType;

    // objc2 は、クラスを登録するときに、宣言したプロトコルの必須のメソッドと型を確かめる (デバッグビルドだけ)。
    // 外れていると、ウィンドウを開いた所で落ちるので、登録だけを単体で通す。
    #[test]
    fn find_bar_container_class_registers() {
        let _ = FindBarContainer::class();
    }
}
