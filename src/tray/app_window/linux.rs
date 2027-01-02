//! アプリのウィンドウのうち、Linux (WebKitGTK と GTK) だけの部分。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::LazyLock;

use gtk::gdk;
use gtk::glib;
use gtk::glib::translate::IntoGlib;
use gtk::prelude::*;
use tao::platform::unix::WindowExtUnix;
use tao::window::{Window, WindowBuilder, WindowId};
use webkit2gtk::{
    BackForwardListExt, BackForwardListItemExt, DownloadError, DownloadExt, FindController,
    FindControllerExt, FindOptions, LoadEvent, ScriptDialogType, SettingsExt, WebContextExt,
    WebProcessTerminationReason, WebViewExt,
};
use wry::{WebView, WebViewBuilder, WebViewBuilderExtUnix, WebViewExtUnix};

use super::super::TrayLocale;
use super::place::{Place, Shown};
use super::{
    AppWindow, BrowserAction, Confirm, DownloadOutcome, FindAction, Hooks, WindowCallbacks,
    WindowContext,
};

/// リンクを新しいウィンドウで開くときに押すキー (ページの `MouseEvent` の名前)。
pub const NEW_WINDOW_MODIFIER: &str = "ctrlKey";

/// 検索で数える一致の上限。数は見せないので、止まらない大きさであればよい。
const MAX_MATCHES: u32 = 1000;

/// イベントループを作る前に呼ぶ。Wayland ではこの名前がアプリの ID になり、デスクトップが
/// `weblav.desktop` の名前とアイコンをウィンドウに付ける。
pub fn prepare_event_loop() {
    glib::set_prgname(Some("weblav"));
}

/// 2つ目の起動がデスクトップから受け取った印を、次に前面へ出すウィンドウに使う。
/// Wayland では、この印がないとほかのアプリの上に出せない。
pub fn set_activation_token(token: &str) {
    if let Some(display) = gdk::Display::default() {
        display.notify_startup_complete(token);
    }
    PENDING_TOKEN.with(|pending| *pending.borrow_mut() = Some(token.to_owned()));
}

thread_local! {
    static PENDING_TOKEN: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub fn webview_builder(context: &mut WindowContext) -> WebViewBuilder<'_> {
    WebViewBuilder::new_with_web_context(&mut context.web)
}

/// 今の状態。
/// FIX: tao (0.38.0) の大きさは、GNOME の Wayland のようにアプリが枠を描く環境で、影とタイトルバーの分を含む。それを戻すと
/// 開くたびに大きくなるので、開くときの指定と対になる GTK の値を読む。
pub fn shown(window: &Window) -> Shown {
    let window = window.gtk_window();
    let Some(state) = window.window().map(|window| window.state()) else {
        return Shown::Away;
    };
    if state.intersects(gdk::WindowState::FULLSCREEN | gdk::WindowState::ICONIFIED) {
        return Shown::Away;
    }
    if state.contains(gdk::WindowState::MAXIMIZED) {
        return Shown::Maximized;
    }
    let (x, y) = window.position();
    let (width, height) = window.size();
    Shown::Normal(Place {
        x: x.into(),
        y: y.into(),
        width: width.into(),
        height: height.into(),
    })
}

pub fn window_builder(builder: WindowBuilder) -> WindowBuilder {
    builder.with_window_icon(super::super::window_icon())
}

/// wry のダウンロードのハンドラは使わない (→ `Downloads`)。
pub fn handle_downloads<'a>(builder: WebViewBuilder<'a>, _hooks: &Hooks) -> WebViewBuilder<'a> {
    builder
}

/// ページを動かすプロセスが落ちた知らせは、`Native::attach` で受ける。
pub fn watch_crashes<'a>(builder: WebViewBuilder<'a>, _hooks: &Hooks) -> WebViewBuilder<'a> {
    builder
}

/// `build_gtk` は X11 と Wayland の両方で動く (`build` は X11 だけ)。
pub fn build(builder: WebViewBuilder<'_>, window: &Window) -> wry::Result<WebView> {
    builder.build_gtk(content_box(window))
}

/// 履歴の今のページの URL。ページを動かすプロセスが落ちた後も残る。
pub fn current_history_url(webview: &WebView) -> Option<String> {
    let item = webview.webview().back_forward_list()?.current_item()?;
    Some(item.uri()?.to_string())
}

/// 音を出す GStreamer の部品 (`gst-plugins-good` の `autoaudiosink`) があるか。起動している間は変わらないとみなす
/// (GStreamer も、後から入れた部品を読み直さない)。
static HAS_AUDIO_SINK: LazyLock<bool> = LazyLock::new(|| {
    let found = has_gstreamer_element(c"autoaudiosink").unwrap_or(true);
    if !found {
        tracing::warn!(
            "GStreamer element autoaudiosink (gst-plugins-good) not found; video and audio are disabled in app windows"
        );
    }
    found
});

/// GStreamer に `name` の部品があるか。GStreamer を呼べなければ `None`。
/// ADR: 呼ぶ関数は、読み込み済みのライブラリから名前で引く。GStreamer は WebKitGTK が必ず引き込むが、
/// WebKitGTK の開発用のパッケージには GStreamer のものが付かず、リンクするとビルドに要るパッケージが増えるため。
fn has_gstreamer_element(name: &CStr) -> Option<bool> {
    type InitCheck = unsafe extern "C" fn(
        *mut c_int,
        *mut *mut *mut c_char,
        *mut *mut glib::ffi::GError,
    ) -> glib::ffi::gboolean;
    type FactoryFind = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type ObjectUnref = unsafe extern "C" fn(*mut c_void);

    let symbol = |name: &CStr| {
        // SAFETY: NUL で終わる名前を渡す。
        let address = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
        (!address.is_null()).then_some(address)
    };
    let init = symbol(c"gst_init_check")?;
    let find = symbol(c"gst_element_factory_find")?;
    let unref = symbol(c"gst_object_unref")?;
    // SAFETY: GStreamer 1.x の公開の関数で、型は上のとおり。引数は省けるものを省いている。見つけたものは1回だけ手放す。
    unsafe {
        let init: InitCheck = std::mem::transmute(init);
        let find: FactoryFind = std::mem::transmute(find);
        let unref: ObjectUnref = std::mem::transmute(unref);
        if init(
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) == glib::ffi::GFALSE
        {
            return None;
        }
        let factory = find(name.as_ptr());
        if factory.is_null() {
            return Some(false);
        }
        unref(factory);
        Some(true)
    }
}

fn content_box(window: &Window) -> &gtk::Box {
    window
        .default_vbox()
        .expect("tao creates the default box for every window")
}

/// すべてのウィンドウのダウンロード。ページの ID で、どのウィンドウのものかを引く。
///
/// FIX: wry (0.58.2) は、WebView を作るたびに共有の WebContext へハンドラを重ねて付けるので、
/// 追加のウィンドウのダウンロードも最初のウィンドウのハンドラが受ける。WebContext に1回だけ、自分で付ける。
#[derive(Default)]
pub struct Downloads {
    connected: Cell<bool>,
    windows: Rc<RefCell<HashMap<u64, Hooks>>>,
}

impl Downloads {
    fn register(&self, webview: &webkit2gtk::WebView, hooks: &Hooks) {
        self.windows
            .borrow_mut()
            .insert(webview.page_id(), hooks.clone());
        let windows = Rc::downgrade(&self.windows);
        let page_id = webview.page_id();
        webview.connect_destroy(move |_| {
            if let Some(windows) = windows.upgrade() {
                windows.borrow_mut().remove(&page_id);
            }
        });
        if self.connected.replace(true) {
            return;
        }
        let Some(context) = webview.context() else {
            tracing::error!("the web view has no context; downloads are unavailable");
            return;
        };
        let windows = Rc::clone(&self.windows);
        context.connect_download_started(move |_, download| {
            let hooks = download
                .web_view()
                .and_then(|view| windows.borrow().get(&view.page_id()).cloned());
            match hooks {
                Some(hooks) => save_download(download, hooks),
                None => {
                    tracing::warn!("canceled a download from an unknown window");
                    download.cancel();
                }
            }
        });
    }
}

/// 保存の窓で選んだ所へ保存する。選ばなければ取りやめる。
fn save_download(download: &webkit2gtk::Download, hooks: Hooks) {
    let destination: Rc<RefCell<Option<PathBuf>>> = Rc::default();
    let name: Rc<RefCell<String>> = Rc::default();
    let failure: Rc<RefCell<Option<DownloadOutcome>>> = Rc::default();
    hooks.download_started();
    disconnect_decide_destination(download);

    let chosen = Rc::clone(&destination);
    let named = Rc::clone(&name);
    let refused = Rc::clone(&failure);
    let saving = hooks.clone();
    download.connect_decide_destination(move |download, suggested| {
        *named.borrow_mut() = suggested.to_owned();
        let mut dialog = rfd::AsyncFileDialog::new().set_file_name(suggested);
        // ADR: 「ダウンロード」フォルダーで開く。指定しないと最後に使ったフォルダーで開き、共有を追加した直後は共有の中になる。
        // そのままバックアップを保存すると、データベースの入ったファイルが、共有を見られる人の全員に渡る。
        // 「ダウンロード」フォルダーを決めていないデスクトップ (xdg-user-dirs のない Hyprland など) では、ホームで開く。
        let downloads = glib::user_special_dir(glib::UserDirectory::Downloads)
            .filter(|dir| dir.is_dir())
            .unwrap_or_else(glib::home_dir);
        dialog = dialog.set_directory(downloads);
        if let Some(window) = saving.shown_window() {
            dialog = dialog.set_parent(window.as_ref());
        }
        let download = download.clone();
        let chosen = Rc::clone(&chosen);
        let refused = Rc::clone(&refused);
        let started = saving.clone();
        let name = suggested.to_owned();
        // ADR: 窓が閉じるのを待つ間も、イベントループを止めない。止めると、デスクトップが
        // 「応答していません」と出す。WebKitGTK は、保存先を後から決めるのを待つ (2.40 以降)。
        glib::MainContext::default().spawn_local(async move {
            let Some(file) = dialog.save_file().await else {
                download.cancel();
                return;
            };
            let path = file.path().to_path_buf();
            let Some(text) = path.to_str().map(str::to_owned) else {
                tracing::warn!(path = %path.display(), "cannot save to a path that is not UTF-8");
                *refused.borrow_mut() = Some(DownloadOutcome::Failed(name));
                download.cancel();
                return;
            };
            started.download_saving(&path);
            *chosen.borrow_mut() = Some(path);
            // 上書きしてよいかは、保存の窓が確認している。
            download.set_allow_overwrite(true);
            download.set_destination(&text);
        });
        saving.close_if_unshown("a download");
        true
    });

    let failing = Rc::clone(&failure);
    download.connect_failed(move |_, error| {
        tracing::info!(%error, "a download did not finish");
        failing.borrow_mut().get_or_insert_with(|| {
            if error.matches(DownloadError::CancelledByUser) {
                DownloadOutcome::Canceled
            } else {
                DownloadOutcome::Failed(name.borrow().clone())
            }
        });
    });
    // 失敗したときも、`failed` の後に必ず届く。
    download.connect_finished(move |_| {
        let outcome = failure.borrow_mut().take();
        hooks.download_finished(outcome.unwrap_or_else(|| {
            DownloadOutcome::Saved(destination.borrow_mut().take().unwrap_or_default())
        }));
    });
}

/// FIX: wry (0.58.2) は、ハンドラを渡さなくても、`decide-destination` に「ダウンロード」フォルダーへ保存するハンドラを
/// 付ける。先に付いたほうが保存先を決め、ここの保存の窓が出なくなるので、先に付いているものを外す。
fn disconnect_decide_destination(download: &webkit2gtk::Download) {
    let signal = glib::subclass::SignalId::lookup("decide-destination", download.type_())
        .expect("WebKitDownload has the decide-destination signal");
    // SAFETY: 有効な GObject から、シグナルの ID だけで選んでハンドラを外す。
    unsafe {
        glib::gobject_ffi::g_signal_handlers_disconnect_matched(
            download.as_ptr().cast(),
            glib::gobject_ffi::G_SIGNAL_MATCH_ID,
            signal.into_glib(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
    }
}

/// ページの中の検索バー。
pub struct Native {
    bar: gtk::SearchBar,
    entry: gtk::SearchEntry,
    finder: Option<FindController>,
}

impl Native {
    pub fn attach(
        webview: &WebView,
        window: &Rc<Window>,
        context: &WindowContext,
        hooks: &Hooks,
        locale: TrayLocale,
    ) -> wry::Result<Self> {
        let view = webview.webview();
        context.downloads.register(&view, hooks);
        // FIX: WebKitGTK (2.54.3) は、音を出す部品がないと、動画か音声を読み込んだ所でページのプロセスごと落ちる。
        // 読み直しても同じページでまた落ちるので、動画と音声の要素だけを働かなくする (画面は再生できない理由を出す
        // → frontend の `media-support.ts`)。
        if !*HAS_AUDIO_SINK && let Some(settings) = WebViewExt::settings(&view) {
            settings.set_enable_media(false);
        }
        // 離れてよいかは自分で確認してから読み込み直すので、ページの側の確認はそのまま通す (macOS の WebView と同じ)。
        view.connect_script_dialog(|_, dialog| {
            if dialog.dialog_type() != ScriptDialogType::BeforeUnloadConfirm {
                return false;
            }
            dialog.confirm_set_confirmed(true);
            true
        });

        // WebKitGTK は、落ちたページを空のまま残し、自分では読み直さない。
        let crashed = hooks.clone();
        let page_gone = Rc::new(Cell::new(false));
        let gone = Rc::clone(&page_gone);
        view.connect_web_process_terminated(move |_, reason| {
            gone.set(true);
            if reason != WebProcessTerminationReason::TerminatedByApi {
                crashed.page_crashed();
            }
        });
        let gone = Rc::clone(&page_gone);
        view.connect_load_changed(move |_, event| {
            if event == LoadEvent::Started {
                gone.set(false);
            }
        });
        // FIX: WebKitGTK は、ページを動かすプロセスがない間のキーを捨て、下の `content` まで上げない。
        // 読み直しのキーが効かなくなるので、その間だけ WebView より先に受ける。
        let callbacks = Rc::clone(&hooks.callbacks);
        let id = hooks.id;
        view.connect_key_press_event(move |_, event| {
            if page_gone.get() {
                run_shortcut(&callbacks, id, event)
            } else {
                glib::Propagation::Proceed
            }
        });

        let content = content_box(window);
        let native = Self::find_bar(&view, locale);
        content.pack_start(&native.bar, false, false, 0);
        content.reorder_child(&native.bar, 0);
        // ページが使わなかったキーだけが、ここまで上がってくる。
        let callbacks = Rc::clone(&hooks.callbacks);
        let id = hooks.id;
        content.connect_key_press_event(move |_, event| run_shortcut(&callbacks, id, event));
        view.grab_focus();
        Ok(native)
    }

    fn find_bar(view: &webkit2gtk::WebView, locale: TrayLocale) -> Self {
        let ja = locale == TrayLocale::Ja;
        let bar = gtk::SearchBar::new();
        let entry = gtk::SearchEntry::new();
        entry.set_width_chars(30);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        row.add(&entry);
        let finder = view.find_controller();
        for (icon, label, next) in [
            (
                "go-up-symbolic",
                if ja { "前を検索" } else { "Find Previous" },
                false,
            ),
            (
                "go-down-symbolic",
                if ja { "次を検索" } else { "Find Next" },
                true,
            ),
        ] {
            let button = gtk::Button::from_icon_name(Some(icon), gtk::IconSize::Button);
            button.set_tooltip_text(Some(label));
            if let Some(name) = button.accessible() {
                name.set_name(label);
            }
            let finder = finder.clone();
            button.connect_clicked(move |_| step(finder.as_ref(), next));
            row.add(&button);
        }
        bar.add(&row);
        bar.connect_entry(&entry);
        bar.set_show_close_button(true);

        let searching = finder.clone();
        entry.connect_search_changed(move |entry| {
            let Some(finder) = &searching else { return };
            let text = entry.text();
            if text.is_empty() {
                finder.search_finish();
            } else {
                let options = FindOptions::CASE_INSENSITIVE | FindOptions::WRAP_AROUND;
                finder.search(&text, options.bits(), MAX_MATCHES);
            }
        });
        let next = finder.clone();
        entry.connect_activate(move |_| step(next.as_ref(), true));
        let closing = finder.clone();
        let focus = view.clone();
        bar.connect_search_mode_enabled_notify(move |bar| {
            if !bar.is_search_mode() {
                if let Some(finder) = &closing {
                    finder.search_finish();
                }
                focus.grab_focus();
            }
        });
        Self { bar, entry, finder }
    }

    pub fn find(&self, action: FindAction) {
        match action {
            FindAction::Show => {
                self.bar.set_search_mode(true);
                self.entry.grab_focus();
            }
            FindAction::Next => step(self.finder.as_ref(), true),
            FindAction::Previous => step(self.finder.as_ref(), false),
        }
    }
}

fn step(finder: Option<&FindController>, next: bool) {
    match finder {
        Some(finder) if next => finder.search_next(),
        Some(finder) => finder.search_previous(),
        None => {}
    }
}

/// 押したキーの操作をし、ページへ渡さない。操作のないキーは、そのまま渡す。
fn run_shortcut(
    callbacks: &WindowCallbacks,
    id: WindowId,
    event: &gdk::EventKey,
) -> glib::Propagation {
    match shortcut(event.keyval(), event.state()) {
        Some(action) => {
            (callbacks.action)(id, action);
            glib::Propagation::Stop
        }
        None => glib::Propagation::Proceed,
    }
}

/// キーの割り当て。Linux のブラウザー (GNOME Web・Firefox) と同じにする。
fn shortcut(key: gdk::keys::Key, state: gdk::ModifierType) -> Option<BrowserAction> {
    use gdk::keys::constants as keys;

    let held = state
        & (gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::SHIFT_MASK
            | gdk::ModifierType::MOD1_MASK);
    let control = gdk::ModifierType::CONTROL_MASK;
    let shift = gdk::ModifierType::SHIFT_MASK;
    let alt = gdk::ModifierType::MOD1_MASK;
    let letter = key.to_lower();

    if held == control {
        match letter {
            keys::f => return Some(BrowserAction::Find(FindAction::Show)),
            keys::g => return Some(BrowserAction::Find(FindAction::Next)),
            keys::r => return Some(BrowserAction::Reload),
            keys::w => return Some(BrowserAction::Close),
            keys::_0 | keys::KP_0 => return Some(BrowserAction::ActualSize),
            _ => {}
        }
    }
    // `+` は、配列によって Shift を押して打つ。
    if held == control || held == control | shift {
        match letter {
            keys::plus | keys::equal | keys::KP_Add => return Some(BrowserAction::ZoomIn),
            keys::minus | keys::KP_Subtract => return Some(BrowserAction::ZoomOut),
            _ => {}
        }
    }
    if held == control | shift && letter == keys::g {
        return Some(BrowserAction::Find(FindAction::Previous));
    }
    if held == alt {
        match key {
            keys::Left | keys::KP_Left => return Some(BrowserAction::Back),
            keys::Right | keys::KP_Right => return Some(BrowserAction::Forward),
            _ => {}
        }
    }
    match key {
        keys::F5 if held.is_empty() => Some(BrowserAction::Reload),
        keys::F3 if held.is_empty() => Some(BrowserAction::Find(FindAction::Next)),
        keys::F3 if held == shift => Some(BrowserAction::Find(FindAction::Previous)),
        _ => None,
    }
}

/// ADR: 離れてよいかの確認は GTK のダイアログで出す。rfd の窓 (zenity) は閉じるまでイベントループを止め、
/// その間にデスクトップが「応答していません」と出す。
pub fn confirm(window: Option<&AppWindow>, confirm: &Confirm) -> bool {
    let dialog = message_dialog(
        window.map(|window| window.window.gtk_window()),
        gtk::MessageType::Warning,
        confirm.title,
        confirm.description,
    );
    dialog.add_button(confirm.cancel, gtk::ResponseType::Cancel);
    dialog.add_button(confirm.button, gtk::ResponseType::Accept);
    // 失うものがあるので、Enter だけで進まないようにする。
    dialog.set_default_response(gtk::ResponseType::Cancel);
    if let Some(window) = window {
        bring_to_front(&window.window);
    }
    let response = dialog.run();
    // SAFETY: この後は使わない。
    unsafe { dialog.destroy() };
    response == gtk::ResponseType::Accept
}

pub fn show_error(title: &str, description: &str) {
    let dialog = message_dialog(None, gtk::MessageType::Error, title, description);
    dialog.add_button("OK", gtk::ResponseType::Close);
    dialog.run();
    // SAFETY: この後は使わない。
    unsafe { dialog.destroy() };
}

fn message_dialog(
    parent: Option<&gtk::ApplicationWindow>,
    kind: gtk::MessageType,
    title: &str,
    description: &str,
) -> gtk::MessageDialog {
    let dialog = gtk::MessageDialog::new(
        parent,
        gtk::DialogFlags::MODAL,
        kind,
        gtk::ButtonsType::None,
        title,
    );
    dialog.set_title("WebLAV");
    dialog.set_secondary_text(Some(description));
    dialog
}

/// Linux では、ウィンドウを出すときに前面に出る。
pub fn activate() {}

/// しまっていれば戻し、前に出す。前に出せるかはデスクトップが決める。
pub fn bring_to_front(window: &Window) {
    window.set_visible(true);
    window.set_minimized(false);
    let window = window.gtk_window();
    if let Some(token) = PENDING_TOKEN.with(|pending| pending.borrow_mut().take()) {
        window.set_startup_id(&token);
    }
    window.present();
}

#[cfg(test)]
mod tests {
    use super::*;
    use gdk::ModifierType as Held;
    use gdk::keys::constants as keys;

    #[test]
    fn shortcuts_follow_the_browsers_on_linux() {
        let control = Held::CONTROL_MASK;
        let shift = Held::SHIFT_MASK;
        for (key, held, expected) in [
            (keys::f, control, BrowserAction::Find(FindAction::Show)),
            // CapsLock が効いていると、Shift を押さなくても大文字が届く。
            (
                keys::F,
                control | Held::LOCK_MASK,
                BrowserAction::Find(FindAction::Show),
            ),
            (
                keys::G,
                control | shift,
                BrowserAction::Find(FindAction::Previous),
            ),
            (keys::r, control, BrowserAction::Reload),
            (keys::F5, Held::empty(), BrowserAction::Reload),
            (keys::w, control, BrowserAction::Close),
            (keys::plus, control | shift, BrowserAction::ZoomIn),
            (keys::equal, control, BrowserAction::ZoomIn),
            (keys::minus, control, BrowserAction::ZoomOut),
            (keys::_0, control, BrowserAction::ActualSize),
            (keys::Left, Held::MOD1_MASK, BrowserAction::Back),
            (keys::Right, Held::MOD1_MASK, BrowserAction::Forward),
        ] {
            assert_eq!(shortcut(key, held), Some(expected), "{key:?} {held:?}");
        }
    }

    #[test]
    fn gstreamer_elements_are_found_by_name() {
        // アプリと同じく、WebKitGTK が引き込む GStreamer を読み込んでおく。テストの実行ファイルは WebKitGTK の関数を
        // 呼ばないので、リンカーが WebKitGTK を外すため。
        // SAFETY: NUL で終わる名前を渡す。読み込んだものは閉じない。
        let webkit = unsafe {
            libc::dlopen(
                c"libwebkit2gtk-4.1.so.0".as_ptr(),
                libc::RTLD_LAZY | libc::RTLD_GLOBAL,
            )
        };
        assert!(!webkit.is_null(), "WebKitGTK を読み込める");
        // `fakesink` は GStreamer の本体に入っている。
        assert_eq!(has_gstreamer_element(c"fakesink"), Some(true));
        assert_eq!(
            has_gstreamer_element(c"weblav-no-such-element"),
            Some(false)
        );
    }

    #[test]
    fn plain_typing_is_not_a_shortcut() {
        for (key, held) in [
            (keys::f, Held::empty()),
            (keys::Left, Held::empty()),
            (keys::r, Held::CONTROL_MASK | Held::SHIFT_MASK),
            (keys::f, Held::CONTROL_MASK | Held::MOD1_MASK),
        ] {
            assert_eq!(shortcut(key, held), None, "{key:?} {held:?}");
        }
    }
}
