//! アプリのウィンドウのうち、Windows (WebView2) だけの部分。
//!
//! 検索・拡大と縮小・履歴の移動・再読み込みのキーは、WebView2 が Edge と同じものを自分で受ける。

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use tao::dpi::{PhysicalPosition, PhysicalSize};
use tao::monitor::MonitorHandle;
use tao::platform::windows::{MonitorHandleExtWindows, WindowExtWindows};
use tao::window::{Fullscreen, Window, WindowBuilder};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON, COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED,
    COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED, COREWEBVIEW2_DOWNLOAD_STATE,
    COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED, COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS,
    COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, ICoreWebView2,
    ICoreWebView2_4, ICoreWebView2_9, ICoreWebView2Controller, ICoreWebView2DownloadOperation,
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, ContainsFullScreenElementChangedEventHandler,
    DownloadStartingEventHandler, StateChangedEventHandler, ZoomFactorChangedEventHandler,
    take_pwstr,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_0, VK_CONTROL, VK_MENU, VK_NUMPAD0, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsZoomed};
use windows::core::{BOOL, Interface, PWSTR};
use wry::{WebView, WebViewBuilder, WebViewExtWindows};

use super::super::TrayLocale;
use super::place::{self, Shown};
use super::{AppWindow, Confirm, DownloadOutcome, Hooks, WindowContext};

/// リンクを新しいウィンドウで開くときに押すキー (ページの `MouseEvent` の名前)。
pub const NEW_WINDOW_MODIFIER: &str = "ctrlKey";

/// WebView2 のランタイムを入れるページ (Microsoft の利用者向けの案内)。
const RUNTIME_URL: &str = "https://developer.microsoft.com/microsoft-edge/webview2/consumer/";

pub fn webview_builder(context: &mut WindowContext) -> WebViewBuilder<'_> {
    WebViewBuilder::new_with_web_context(&mut context.web).with_hotkeys_zoom(true)
}

/// ウィンドウを置ける範囲。タスクバーの分を除く。
pub fn work_area(monitor: &MonitorHandle) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: tao が持つモニターのハンドルと、大きさを入れた有効な構造体を渡す。
    if !unsafe { GetMonitorInfoW(HMONITOR(monitor.hmonitor() as _), &mut info) }.as_bool() {
        return (monitor.position(), monitor.size());
    }
    let area = info.rcWork;
    (
        PhysicalPosition::new(area.left, area.top),
        PhysicalSize::new(
            (area.right - area.left).max(0) as u32,
            (area.bottom - area.top).max(0) as u32,
        ),
    )
}

/// 今の状態。
/// FIX: tao (0.38.0) の最大化の印は、最大化した位置を知らせた後に付き、しまうと外れるので、Windows に直に聞く。
pub fn shown(window: &Window) -> Shown {
    let hwnd = HWND(window.hwnd() as _);
    // SAFETY: 開いているウィンドウのハンドルを渡す。
    let (minimized, maximized) = unsafe { (IsIconic(hwnd).as_bool(), IsZoomed(hwnd).as_bool()) };
    if minimized || window.fullscreen().is_some() {
        Shown::Away
    } else if maximized {
        Shown::Maximized
    } else {
        place::read(window).map_or(Shown::Away, Shown::Normal)
    }
}

pub fn window_builder(builder: WindowBuilder) -> WindowBuilder {
    builder.with_window_icon(super::super::window_icon())
}

/// ADR: ダウンロードは WebView2 に任せ、Edge と同じく「ダウンロード」フォルダーに保存して、右上の一覧に出す。
/// 一覧を出すために、wry のハンドラの結果を戻す (→ `watch_downloads`)。
pub fn handle_downloads<'a>(builder: WebViewBuilder<'a>, _hooks: &Hooks) -> WebViewBuilder<'a> {
    builder
}

pub fn build(builder: WebViewBuilder<'_>, window: &Window) -> wry::Result<WebView> {
    builder.build(window)
}

/// WebView2 は、付けたハンドラを WebView と一緒に片付けるので、持っておくものがない。
pub struct Native;

impl Native {
    pub fn attach(
        webview: &WebView,
        window: &Rc<Window>,
        _context: &WindowContext,
        hooks: &Hooks,
        _locale: TrayLocale,
    ) -> wry::Result<Self> {
        let view = webview.webview();
        if let Err(error) = watch_downloads(&view, hooks) {
            tracing::error!(%error, "failed to watch downloads");
        }
        if let Err(error) = follow_fullscreen(&view, window) {
            tracing::error!(%error, "failed to watch full screen changes");
        }
        if let Err(error) = follow_zoom(&webview.controller(), hooks) {
            tracing::error!(%error, "failed to watch zoom changes");
        }
        Ok(Self)
    }
}

fn read_string(
    read: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>,
) -> windows::core::Result<String> {
    let mut value = PWSTR::null();
    read(&mut value)?;
    Ok(take_pwstr(value))
}

impl AppWindow {
    /// ダウンロードの一覧を閉じる。続いているダウンロードがあれば、進み具合が見えるように残す。`change` (成功したか
    /// 取り消したときの番号) の後に別のダウンロードが動いていれば、その結果が見えるように残す。
    /// FIX: WebView2 の一覧は、Edge と違って自分では閉じず、ページを押しても Esc でも閉じない。
    /// 右上のボタン (検索・共有・ユーザーメニューなど) を覆ったままになる。
    pub fn close_download_list(&self, change: u64) {
        if self.downloading.get() > 0 || self.download_change.get() != change {
            return;
        }
        // SAFETY: メインスレッドで、開いているウィンドウの WebView に頼む。
        let closed = self
            .webview
            .webview()
            .cast::<ICoreWebView2_9>()
            .and_then(|view| unsafe { view.CloseDefaultDownloadDialog() });
        if let Err(error) = closed {
            tracing::warn!(%error, "failed to close the download list");
        }
    }
}

/// 途中のダウンロードを数える (閉じたウィンドウのものも、終わるまで続けるため)。
/// FIX: WebView2 は、途中で切れたダウンロードを自動で数回やり直し、そのたびに DownloadStarting を呼ぶ。前の回の操作には
/// 終わりを知らせないので、保存先が同じものは1つと数える。最後の回の失敗も、前の回までの操作をすべて持ち続けて
/// いないと知らせない。
fn watch_downloads(view: &ICoreWebView2, hooks: &Hooks) -> windows::core::Result<()> {
    let hooks = hooks.clone();
    let running: Rc<RefCell<Vec<(String, ICoreWebView2DownloadOperation)>>> = Rc::default();
    let handler = DownloadStartingEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: WebView2 がハンドラを呼んでいる間の、有効な引数を使う。
        unsafe {
            let operation = args.DownloadOperation()?;
            // ADR: 追加のウィンドウで開いた先がダウンロードなら、ページを出さないまま閉じる。WebView2 の一覧は
            // 見えているウィンドウにしか出ないので、出ているウィンドウでやり直す。
            if !hooks.shown.get() {
                let url = read_string(|value| operation.Uri(value))?;
                args.SetCancel(true)?;
                args.SetHandled(true)?;
                (hooks.callbacks.download_elsewhere)(url);
                hooks.close_if_unshown("a download");
                return Ok(());
            }
            // FIX: wry (0.58.2) は、ハンドラを渡さなくても既定のものを付け、先に「処理済み」にして一覧を隠す。
            args.SetHandled(false)?;
            let target = read_string(|value| operation.ResultFilePath(value))?;
            let retried = {
                let mut running = running.borrow_mut();
                let retried = running.iter().any(|(path, _)| *path == target);
                running.push((target.clone(), operation.clone()));
                retried
            };
            if !retried {
                hooks.download_started();
            }
            let finishing = hooks.clone();
            let running = Rc::clone(&running);
            let mut token = 0;
            operation.add_StateChanged(
                &StateChangedEventHandler::create(Box::new(move |operation, _| {
                    let Some(operation) = operation else {
                        return Ok(());
                    };
                    let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
                    operation.State(&mut state)?;
                    let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
                    operation.InterruptReason(&mut reason)?;
                    // 一覧の「一時停止」も中断として届く。同じ操作のまま再開できるので、終わりと数えない。
                    if state == COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS
                        || reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED
                    {
                        return Ok(());
                    }
                    let ended = {
                        let mut running = running.borrow_mut();
                        let before = running.len();
                        running.retain(|(path, _)| *path != target);
                        running.len() < before
                    };
                    if !ended {
                        return Ok(());
                    }
                    let completed = state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED;
                    let canceled = reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED;
                    let path = read_string(|value| operation.ResultFilePath(value))
                        .map(PathBuf::from)
                        .unwrap_or_default();
                    finishing.download_finished(if completed {
                        DownloadOutcome::Saved(path)
                    } else if canceled {
                        DownloadOutcome::Canceled
                    } else {
                        DownloadOutcome::failed(&path)
                    });
                    if completed || canceled {
                        (finishing.callbacks.close_download_list)(
                            finishing.id,
                            finishing.download_change.get(),
                        );
                    }
                    Ok(())
                })),
                &mut token,
            )
        }
    }));
    let mut token = 0;
    // SAFETY: メインスレッドで、作ったばかりの WebView にハンドラを付ける。
    unsafe {
        view.cast::<ICoreWebView2_4>()?
            .add_DownloadStarting(&handler, &mut token)
    }
}

/// 動画などを全画面にしたら、ウィンドウも全画面にする。WebView2 は自分の枠の中でしか広げないため。
fn follow_fullscreen(view: &ICoreWebView2, window: &Rc<Window>) -> windows::core::Result<()> {
    let window = Rc::downgrade(window);
    let handler = ContainsFullScreenElementChangedEventHandler::create(Box::new(move |view, _| {
        if let (Some(view), Some(window)) = (view, window.upgrade()) {
            let mut fullscreen = BOOL::default();
            // SAFETY: WebView2 がハンドラを呼んでいる間の、有効な引数を使う。
            unsafe { view.ContainsFullScreenElement(&mut fullscreen)? };
            window.set_fullscreen(fullscreen.as_bool().then_some(Fullscreen::Borderless(None)));
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: メインスレッドで、作ったばかりの WebView にハンドラを付ける。
    unsafe { view.add_ContainsFullScreenElementChanged(&handler, &mut token) }
}

/// 利用者が変えた拡大率を控える。
/// FIX: WebView2 は、アプリが決めた拡大率を「実際のサイズ」とみなす。戻した拡大率のまま Ctrl+0 を押しても 100% にならないので、
/// 自分で受けて 100% にする。利用者が変えた拡大率は、ページを読み直すとアプリが決めたものに戻るので、変えるたびに決め直す。
fn follow_zoom(controller: &ICoreWebView2Controller, hooks: &Hooks) -> windows::core::Result<()> {
    let callbacks = Rc::clone(&hooks.callbacks);
    let changed = ZoomFactorChangedEventHandler::create(Box::new(move |controller, _| {
        if let Some(controller) = controller {
            let mut zoom = 0.0;
            // SAFETY: WebView2 がハンドラを呼んでいる間の、有効な引数を使う。
            unsafe {
                controller.ZoomFactor(&mut zoom)?;
                controller.SetZoomFactor(zoom)?;
            }
            (callbacks.zoomed)(zoom);
        }
        Ok(())
    }));
    let callbacks = Rc::clone(&hooks.callbacks);
    let pressed = AcceleratorKeyPressedEventHandler::create(Box::new(move |controller, args| {
        let (Some(controller), Some(args)) = (controller, args) else {
            return Ok(());
        };
        let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
        let mut key = 0;
        // SAFETY: WebView2 がハンドラを呼んでいる間の、有効な引数を使う。
        unsafe {
            args.KeyEventKind(&mut kind)?;
            args.VirtualKey(&mut key)?;
            let held = |key: VIRTUAL_KEY| GetKeyState(key.0.into()) < 0;
            let zero = [VK_0, VK_NUMPAD0]
                .iter()
                .any(|zero| u32::from(zero.0) == key);
            if kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                && zero
                && held(VK_CONTROL)
                && !held(VK_SHIFT)
                && !held(VK_MENU)
            {
                args.SetHandled(true)?;
                controller.SetZoomFactor(1.0)?;
                (callbacks.zoomed)(1.0);
            }
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: メインスレッドで、作ったばかりの WebView にハンドラを付ける。
    unsafe {
        controller.add_ZoomFactorChanged(&changed, &mut token)?;
        controller.add_AcceleratorKeyPressed(&pressed, &mut token)
    }
}

/// FIX: Windows の窓 (MessageBox) はボタンの文言を変えられないので、何をするかは本文に書く。文言を変えられる TaskDialog は、
/// マニフェストでコモン コントロール 6 を指す必要があり、指さないテストの exe が起動しなくなる。
pub fn confirm(window: Option<&AppWindow>, confirm: &Confirm) -> bool {
    let mut dialog = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title("WebLAV")
        .set_description(format!("{}\n\n{}", confirm.title, confirm.description))
        .set_buttons(rfd::MessageButtons::OkCancel);
    if let Some(window) = window {
        bring_to_front(&window.window);
        dialog = dialog.set_parent(window.window.as_ref());
    }
    dialog.show() == rfd::MessageDialogResult::Ok
}

pub fn show_error(title: &str, description: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("WebLAV")
        .set_description(format!("{title}\n\n{description}"))
        .show();
}

/// WebView2 のランタイムが無くてウィンドウを開けないときに、必要なことと入れる場所を伝える。
/// Windows 11 と、Windows 10 のほとんどには入っている。無くてもサーバーは動いていて、ほかの端末からは使える。
/// ランタイムがあれば (ほかの理由で開けなかったなら)、何もせずに `false` を返す。
pub fn explain_missing_runtime(locale: TrayLocale) -> bool {
    if wry::webview_version().is_ok() {
        return false;
    }
    let description = match locale {
        TrayLocale::Ja => {
            "WebLAV の画面を表示するには、Microsoft Edge WebView2 ランタイムが必要です。\n\n「OK」を押すと、Microsoft のダウンロードのページをブラウザーで開きます。インストールした後で、もう一度 WebLAV を開いてください。"
        }
        TrayLocale::En => {
            "WebLAV needs the Microsoft Edge WebView2 Runtime to show its window.\n\nSelect OK to open the Microsoft download page in your browser. After installing it, open WebLAV again."
        }
    };
    let result = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Info)
        .set_title("WebLAV")
        .set_description(description)
        .set_buttons(rfd::MessageButtons::OkCancel)
        .show();
    if result == rfd::MessageDialogResult::Ok {
        super::open_in_browser(RUNTIME_URL.to_owned());
    }
    true
}

/// Windows では、ウィンドウを出すときに前面に出る。
pub fn activate() {}

/// 最小化していれば戻し、前に出す。
pub fn bring_to_front(window: &Window) {
    window.set_visible(true);
    window.set_minimized(false);
    window.set_focus();
}
