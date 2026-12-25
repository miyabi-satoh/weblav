//! アプリのウィンドウのうち、Windows (WebView2) だけの部分。
//!
//! 検索・拡大と縮小・履歴の移動・再読み込みのキーは、WebView2 が Edge と同じものを自分で受ける。

use std::path::PathBuf;
use std::rc::Rc;

use tao::platform::windows::WindowExtWindows;
use tao::window::{Fullscreen, Window, WindowBuilder};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON, COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED,
    COREWEBVIEW2_DOWNLOAD_STATE, COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
    COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS, ICoreWebView2, ICoreWebView2_4,
};
use webview2_com::{
    ContainsFullScreenElementChangedEventHandler, DownloadStartingEventHandler,
    StateChangedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    IDNO, IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNOCANCEL, MessageBoxW,
};
use windows::core::{BOOL, HSTRING, Interface, PWSTR, w};
use wry::{WebView, WebViewBuilder, WebViewExtWindows};

use super::super::TrayLocale;
use super::{
    AppWindow, CloseChoice, CloseQuestion, Confirm, DownloadOutcome, Hooks, WindowContext,
};

/// リンクを新しいウィンドウで開くときに押すキー (ページの `MouseEvent` の名前)。
pub const NEW_WINDOW_MODIFIER: &str = "ctrlKey";

/// WebView2 のランタイムを入れるページ (Microsoft の利用者向けの案内)。
const RUNTIME_URL: &str = "https://developer.microsoft.com/microsoft-edge/webview2/consumer/";

pub fn webview_builder(context: &mut WindowContext) -> WebViewBuilder<'_> {
    WebViewBuilder::new_with_web_context(&mut context.web).with_hotkeys_zoom(true)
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

/// 途中のダウンロードを数える (閉じたウィンドウのものも、終わるまで続けるため)。
fn watch_downloads(view: &ICoreWebView2, hooks: &Hooks) -> windows::core::Result<()> {
    let hooks = hooks.clone();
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
            hooks.download_started();
            let finishing = hooks.clone();
            let finished = std::cell::Cell::new(false);
            let mut token = 0;
            operation.add_StateChanged(
                &StateChangedEventHandler::create(Box::new(move |operation, _| {
                    let Some(operation) = operation else {
                        return Ok(());
                    };
                    let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
                    operation.State(&mut state)?;
                    if state == COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS || finished.replace(true) {
                        return Ok(());
                    }
                    let completed = state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED;
                    let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
                    operation.InterruptReason(&mut reason)?;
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

/// 最後のウィンドウを閉じるときに、終了・実行を続ける・やめるを選ばせる。ボタンは「はい」「いいえ」「キャンセル」にする
/// (文言を変えられない理由は `confirm`)。
// rfd の窓は、初めに選ばれているボタンを変えられず、Enter だけで終了してしまうので、直に呼ぶ。
pub fn choose_on_close(window: &AppWindow, question: &CloseQuestion) -> CloseChoice {
    bring_to_front(&window.window);
    let text = HSTRING::from(format!("{}\n\n{}", question.title, question.description));
    // SAFETY: 渡すウィンドウと文字列は、呼び出しの間は生きている。
    let answer = unsafe {
        MessageBoxW(
            Some(HWND(window.window.hwnd() as _)),
            &text,
            w!("WebLAV"),
            MB_YESNOCANCEL | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    match answer {
        IDYES => CloseChoice::Quit,
        IDNO => CloseChoice::Keep,
        _ => CloseChoice::Cancel,
    }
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
