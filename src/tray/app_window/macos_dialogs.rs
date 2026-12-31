//! ページの `alert`・`confirm`・`prompt` を、ウィンドウのシートで出す (→ docs/architecture.md「アプリのウィンドウ」)。
//!
//! FIX: WKWebView はこの3つを出すのをアプリの役目にしていて、wry (0.58.2) の UI delegate は受けない。受けないと、
//! `alert` は何も出ず、`confirm` は常に「いいえ」になる。ファイルの選択や新しいウィンドウは wry の delegate の
//! まま使うので、delegate を差し替えずに、そのクラスへ足りないメソッドだけを足す。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr;
use std::rc::Rc;
use std::sync::Once;
use std::time::Instant;

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, Imp, Sel};
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSControlStateValueOn,
    NSModalResponse, NSTextField, NSWindow,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_web_kit::{WKFrameInfo, WKWebView};

use super::super::super::TrayLocale;
use super::super::page_dialog::{self, Guard};

thread_local! {
    static LOCALE: Cell<TrayLocale> = const { Cell::new(TrayLocale::En) };
    /// 開いているウィンドウ (NSWindow のアドレス) ごとの、ページの窓。
    static WINDOWS: RefCell<HashMap<usize, Rc<PageDialogs>>> = RefCell::default();
}

/// 窓のボタンの表示言語を決める。
pub fn set_locale(locale: TrayLocale) {
    LOCALE.set(locale);
}

/// 答え。`alert`・`confirm` の「OK」は空の文字、`prompt` の「OK」は入れた文字、取り消しは `None`。
type Answer = Box<dyn FnOnce(Option<Retained<NSString>>)>;

enum Kind {
    Alert,
    Confirm,
    /// 初めから入れておく文字を持つ。
    Prompt(Retained<NSString>),
}

/// 出している窓。
struct Pending {
    alert: Retained<NSAlert>,
    field: Option<Retained<NSTextField>>,
    /// 答えたら空になる。WebKit は、答えないまま捨てても、2度答えても、アプリを落とす。
    answer: Cell<Option<Answer>>,
}

#[derive(Default)]
struct PageDialogs {
    guard: RefCell<Guard>,
    /// 別のサイトの枠は並んで動くので、2つ以上になることがある。後のものは、前のものが閉じてから出る。
    pending: RefCell<Vec<Rc<Pending>>>,
}

impl PageDialogs {
    fn finish(&self, pending: &Rc<Pending>, accepted: bool) {
        self.pending
            .borrow_mut()
            .retain(|other| !Rc::ptr_eq(other, pending));
        let Some(answer) = pending.answer.take() else {
            return;
        };
        let suppress = pending
            .alert
            .suppressionButton()
            .is_some_and(|button| button.state() == NSControlStateValueOn);
        self.guard.borrow_mut().answered(Instant::now(), suppress);
        answer(accepted.then(|| {
            pending
                .field
                .as_ref()
                .map_or_else(NSString::new, |field| field.stringValue())
        }));
    }

    /// 出している窓を、取り消したものとして閉じる。
    fn cancel(&self, window: &NSWindow) {
        let pending = self.pending.take();
        // 前のものから閉じると、待っている次のものが出てしまう。
        for pending in pending.iter().rev() {
            self.finish(pending, false);
            let sheet = pending.alert.window();
            window.endSheet_returnCode(&sheet, NSAlertSecondButtonReturn);
            sheet.orderOut(None);
        }
    }
}

fn key(window: &NSWindow) -> usize {
    ptr::from_ref(window).addr()
}

fn find(window: &NSWindow) -> Option<Rc<PageDialogs>> {
    WINDOWS.with_borrow(|windows| windows.get(&key(window)).cloned())
}

/// 新しいページに切り替わった。前のページが出した窓は閉じる。新しいページのスクリプトはこの後に動くので、
/// そのページの窓は閉じない (wry は `didCommitNavigation` で知らせる)。
pub fn page_started(window: &NSWindow) {
    if let Some(page) = find(window) {
        page.cancel(window);
        page.guard.borrow_mut().page_changed();
    }
}

/// ページが出している窓を、取り消したものとして閉じる。アプリの確認や保存の窓を出す前に呼ぶ
/// (前のシートが残ると、後のシートは出ないまま待ち続ける)。
pub fn cancel(window: &NSWindow) {
    if let Some(page) = find(window) {
        page.cancel(window);
    }
}

/// ウィンドウのページの窓を受け持つ。捨てると、出している窓に答えて閉じる。
pub struct Dialogs {
    window: Retained<NSWindow>,
    page: Rc<PageDialogs>,
}

impl Dialogs {
    pub fn attach(webview: &WKWebView, window: Retained<NSWindow>) -> Self {
        let page = Rc::<PageDialogs>::default();
        WINDOWS.with_borrow_mut(|windows| windows.insert(key(&window), Rc::clone(&page)));
        add_delegate_methods(webview);
        Self { window, page }
    }

    /// ウィンドウを閉じた (ダウンロードが終わるまで、隠して残す)。
    pub fn close(&self) {
        self.page.guard.borrow_mut().close();
        self.page.cancel(&self.window);
    }
}

impl Drop for Dialogs {
    fn drop(&mut self) {
        WINDOWS.with_borrow_mut(|windows| windows.remove(&key(&self.window)));
        self.close();
    }
}

type AlertMethod = unsafe extern "C-unwind" fn(
    &AnyObject,
    Sel,
    &WKWebView,
    &NSString,
    &WKFrameInfo,
    &DynBlock<dyn Fn()>,
);
type ConfirmMethod = unsafe extern "C-unwind" fn(
    &AnyObject,
    Sel,
    &WKWebView,
    &NSString,
    &WKFrameInfo,
    &DynBlock<dyn Fn(Bool)>,
);
type PromptMethod = unsafe extern "C-unwind" fn(
    &AnyObject,
    Sel,
    &WKWebView,
    &NSString,
    Option<&NSString>,
    &WKFrameInfo,
    &DynBlock<dyn Fn(*mut NSString)>,
);

fn add_delegate_methods(webview: &WKWebView) {
    static ADDED: Once = Once::new();
    // SAFETY: メインスレッドで、wry が作った直後の WebView の delegate を取る。
    let Some(delegate) = (unsafe { webview.UIDelegate() }) else {
        tracing::error!("the web view has no UI delegate; page dialogs are unavailable");
        return;
    };
    // wry が自分で受けるようになれば、足さずにそちらを使う (`class_addMethod` は、あるものを変えない)。
    ADDED.call_once(|| {
        // SAFETY: 生きているオブジェクトのクラスに、`WKUIDelegate` の宣言と同じ引数のメソッドを足す。
        unsafe {
            let object: *const AnyObject = Retained::as_ptr(&delegate).cast();
            let class = objc2::ffi::object_getClass(object) as *mut _;
            let alert: Imp = std::mem::transmute(run_alert as AlertMethod);
            let confirm: Imp = std::mem::transmute(run_confirm as ConfirmMethod);
            let prompt: Imp = std::mem::transmute(run_prompt as PromptMethod);
            objc2::ffi::class_addMethod(
                class,
                sel!(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:),
                alert,
                c"v@:@@@@?".as_ptr(),
            );
            objc2::ffi::class_addMethod(
                class,
                sel!(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:),
                confirm,
                c"v@:@@@@?".as_ptr(),
            );
            objc2::ffi::class_addMethod(
                class,
                sel!(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:),
                prompt,
                c"v@:@@@@@?".as_ptr(),
            );
        }
    });
    // WebKit は、delegate がどのメソッドを持つかを付けたときに調べて覚えるので、足した後に付け直す。
    // SAFETY: 同じ delegate を付け直すだけ。wry が WebView と一緒に持ち続ける。
    unsafe { webview.setUIDelegate(Some(&delegate)) };
}

unsafe extern "C-unwind" fn run_alert(
    _: &AnyObject,
    _: Sel,
    webview: &WKWebView,
    message: &NSString,
    frame: &WKFrameInfo,
    done: &DynBlock<dyn Fn()>,
) {
    let done = done.copy();
    let answer = Box::new(move |_: Option<Retained<NSString>>| done.call(()));
    ask(webview, message, frame, Kind::Alert, answer);
}

unsafe extern "C-unwind" fn run_confirm(
    _: &AnyObject,
    _: Sel,
    webview: &WKWebView,
    message: &NSString,
    frame: &WKFrameInfo,
    done: &DynBlock<dyn Fn(Bool)>,
) {
    let done = done.copy();
    let answer = Box::new(move |text: Option<Retained<NSString>>| {
        done.call((Bool::new(text.is_some()),));
    });
    ask(webview, message, frame, Kind::Confirm, answer);
}

unsafe extern "C-unwind" fn run_prompt(
    _: &AnyObject,
    _: Sel,
    webview: &WKWebView,
    message: &NSString,
    default: Option<&NSString>,
    frame: &WKFrameInfo,
    done: &DynBlock<dyn Fn(*mut NSString)>,
) {
    let done = done.copy();
    let answer = Box::new(move |text: Option<Retained<NSString>>| {
        // `text` は、呼び終わるまで生きている。
        let text = text
            .as_ref()
            .map_or(ptr::null_mut(), |text| Retained::as_ptr(text).cast_mut());
        done.call((text,));
    });
    let default = default.map_or_else(NSString::new, |text| NSString::from_str(&text.to_string()));
    ask(webview, message, frame, Kind::Prompt(default), answer);
}

/// 窓を出す。出せないときは、取り消したものとして答える。閉じるのは待たずに戻る。
fn ask(webview: &WKWebView, message: &NSString, frame: &WKFrameInfo, kind: Kind, answer: Answer) {
    let Some(window) = webview.window() else {
        return answer(None);
    };
    let Some(page) = find(&window).filter(|page| !page.guard.borrow().refuses()) else {
        return answer(None);
    };
    let mtm = MainThreadMarker::new().expect("page dialogs must run on the main thread");
    let locale = LOCALE.get();
    let label = |ja, en| NSString::from_str(if locale == TrayLocale::Ja { ja } else { en });

    let alert = NSAlert::new(mtm);
    let heading = page_dialog::heading(locale, &asker(webview, frame));
    alert.setMessageText(&NSString::from_str(&heading));
    alert.setInformativeText(&NSString::from_str(&page_dialog::message(
        &message.to_string(),
    )));
    alert.addButtonWithTitle(&NSString::from_str("OK"));
    if !matches!(kind, Kind::Alert) {
        let cancel = alert.addButtonWithTitle(&label("キャンセル", "Cancel"));
        cancel.setKeyEquivalent(&NSString::from_str("\u{1b}"));
    }
    if page.guard.borrow().offers_suppression(Instant::now()) {
        alert.setShowsSuppressionButton(true);
        if let Some(button) = alert.suppressionButton() {
            button.setTitle(&label(
                "このページのダイアログをこれ以上表示しない",
                "Don’t show more dialogs from this page",
            ));
        }
    }
    let field = if let Kind::Prompt(default) = &kind {
        let field = NSTextField::textFieldWithString(default, mtm);
        field.setFrame(NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(260.0, 24.0),
        ));
        alert.setAccessoryView(Some(&field));
        alert.layout();
        alert.window().setInitialFirstResponder(Some(&field));
        Some(field)
    } else {
        None
    };

    let pending = Rc::new(Pending {
        alert: alert.clone(),
        field,
        answer: Cell::new(Some(answer)),
    });
    page.pending.borrow_mut().push(Rc::clone(&pending));
    let completion = RcBlock::new(move |code: NSModalResponse| {
        page.finish(&pending, code == NSAlertFirstButtonReturn);
    });
    alert.beginSheetModalForWindow_completionHandler(&window, Some(&completion));
}

/// 窓を出したページの名前。ページの題か、題がなければホスト。中の枠のほかのサイトは、そのホスト。
fn asker(webview: &WKWebView, frame: &WKFrameInfo) -> String {
    // SAFETY: メインスレッドで、WebKit から渡された、生きているオブジェクトを読む。
    let (main_frame, frame_host, title, url) = unsafe {
        (
            frame.isMainFrame(),
            frame.securityOrigin().host().to_string(),
            webview.title(),
            webview.URL(),
        )
    };
    if !main_frame && !frame_host.is_empty() {
        return frame_host;
    }
    title
        .map(|title| title.to_string())
        .filter(|title| !title.trim().is_empty())
        .or_else(|| url.and_then(|url| url.host()).map(|host| host.to_string()))
        .unwrap_or_else(|| "WebLAV".to_owned())
}
