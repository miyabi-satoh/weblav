//! 開いているアプリのウィンドウの一覧と、開く・閉じる・終了の進め方 (→ docs/architecture.md「アプリのウィンドウ」)。

use std::cell::Cell;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use tao::event::WindowEvent;
use tao::event_loop::{EventLoopProxy, EventLoopWindowTarget};
use tao::window::WindowId;
use weblav::config::OnClose;
use weblav::owner::WindowKeys;

#[cfg(not(windows))]
use super::app_window::BrowserAction;
use super::app_window::{
    self, AppWindow, DownloadOutcome, LeaveAction, WindowCallbacks, WindowContext,
};
use super::embedded::{UserEvent, send_window as send};
use super::{TrayLocale, browser_origin};

type Target = EventLoopWindowTarget<UserEvent>;

/// ページの答えを待つ上限。応えないページのために、閉じる・終了を止めないため。
const ANSWER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);

/// ウィンドウ・サーバー・メニューから、イベントループに届く頼み。
pub enum WindowMessage {
    /// ログインの画面へ移ろうとした。新しい鍵でログインし直して、続きを開く。
    Login(WindowId, String),
    /// ページに聞いたこと (`Question`) への答え。
    PageAnswered(u64, bool),
    /// ウィンドウを閉じるときの問いで、終了 (`true`) か、実行を続ける (`false`) を選んだ。
    CloseAnswered(bool),
    DownloadFinished(WindowId, DownloadOutcome),
    OpenExtra(String),
    /// ページを出さないまま (ダウンロードだけで) 用の済んだ追加のウィンドウを閉じる。
    CloseUnshown(WindowId),
    /// 重ねて起動された。デスクトップから受け取った印があれば、前に出すのに使う。
    Show(Option<String>),
    /// 終了してよいかを確かめてから終える。OS からの終了の要求なら `true` (macOS)。
    QuitRequested(bool),
    /// メニューかキーからの操作。`None` は、前にあるウィンドウへの操作。
    #[cfg(not(windows))]
    Action(Option<WindowId>, BrowserAction),
    #[cfg(windows)]
    DownloadElsewhere(String),
}

/// 頼みを受けた後に、アプリを終えるか。
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Quit,
}

/// ページに聞くこと。
#[derive(Clone, Copy)]
enum Question {
    /// 離れてよいか。止めたら `true`。
    Leave(LeaveAction),
    /// 終了するかを聞くダイアログを、ページの中に出せるか。出したら `true`。
    AskOnClose { unsaved: bool },
}

/// ページに聞いている途中。
struct PendingQuestion {
    token: u64,
    current: WindowId,
    remaining: Vec<WindowId>,
    question: Question,
}

pub struct WindowSet {
    addr: SocketAddr,
    keys: Arc<WindowKeys>,
    proxy: EventLoopProxy<UserEvent>,
    main: Option<AppWindow>,
    extras: Vec<AppWindow>,
    /// 閉じたが、ダウンロードが終わるまで裏で残しているもの。
    retired: Vec<AppWindow>,
    // ウィンドウより後に捨てる (フィールドは書いた順に捨てられる)。
    context: WindowContext,
    focused: Option<WindowId>,
    on_close: Rc<Cell<OnClose>>,
    pending: Option<PendingQuestion>,
    token: u64,
    /// 終了するかを聞くダイアログを出しているウィンドウ。取り消してもそのまま残り、次に聞くときに置き換わる。
    asking_on_close: Option<WindowId>,
    /// 終了の確かめで、最初に止めたウィンドウ。
    quit_blocked: Option<WindowId>,
    /// 終了の答えを macOS が待っている。
    #[cfg(target_os = "macos")]
    terminate_pending: bool,
}

impl WindowSet {
    pub fn new(
        addr: SocketAddr,
        keys: Arc<WindowKeys>,
        webview_dir: PathBuf,
        on_close: Rc<Cell<OnClose>>,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Self {
        Self {
            addr,
            keys,
            proxy,
            main: None,
            extras: Vec::new(),
            retired: Vec::new(),
            context: WindowContext::new(webview_dir),
            focused: None,
            on_close,
            pending: None,
            token: 0,
            asking_on_close: None,
            quit_blocked: None,
            #[cfg(target_os = "macos")]
            terminate_pending: false,
        }
    }

    pub fn handle(&mut self, message: WindowMessage, target: &Target, locale: TrayLocale) -> Flow {
        match message {
            WindowMessage::Login(id, next) => {
                if let (Some(window), Some(url)) = (self.find(id), self.login_url(&next)) {
                    window.load_url(url.as_str());
                }
            }
            WindowMessage::PageAnswered(token, yes) => {
                return self.page_answered(token, yes, locale);
            }
            WindowMessage::CloseAnswered(quit) => return self.close_answered(quit, locale),
            WindowMessage::DownloadFinished(id, outcome) => {
                self.download_finished(id, outcome, locale);
            }
            WindowMessage::OpenExtra(url) => self.open_extra(target, &url, locale),
            WindowMessage::CloseUnshown(id) => self.retire(id),
            WindowMessage::Show(token) => {
                #[cfg(target_os = "linux")]
                if let Some(token) = &token {
                    app_window::set_activation_token(token);
                }
                tracing::info!(
                    activation_token = token.is_some(),
                    "another launch asked for the window"
                );
                self.show(target, locale);
            }
            WindowMessage::QuitRequested(from_os) => return self.request_quit(from_os, locale),
            #[cfg(not(windows))]
            WindowMessage::Action(id, action) => self.act(id, action),
            #[cfg(windows)]
            WindowMessage::DownloadElsewhere(url) => self.download_elsewhere(&url),
        }
        Flow::Continue
    }

    pub fn window_event(&mut self, id: WindowId, event: &WindowEvent<'_>) {
        match event {
            WindowEvent::Focused(true) => self.focused = Some(id),
            WindowEvent::Focused(false) if self.focused == Some(id) => self.focused = None,
            WindowEvent::CloseRequested => {
                tracing::info!(window = ?id, waiting = self.pending.is_some(), "app window close requested");
                self.request_close(id);
            }
            WindowEvent::Destroyed => AppWindow::forget(&mut self.main, &mut self.extras, id),
            _ => {}
        }
    }

    /// ウィンドウを前に出す。開いていれば読み込み直さない (入力の途中や、アップロードの途中を消さないため)。
    /// 無ければ、鍵でログインしてサイトの先頭を開く。
    pub fn show(&mut self, target: &Target, locale: TrayLocale) {
        if self.main.is_some() {
            self.open_at(target, None, locale);
        } else {
            self.open(target, "/", locale);
        }
    }

    /// マニュアルを開く。ウィンドウが開いていれば、その内容を残して別のウィンドウで開く。
    pub fn open_manual(&mut self, target: &Target, locale: TrayLocale) {
        if self.main.is_some() || !self.extras.is_empty() {
            let url = format!("{}/help", browser_origin(self.addr));
            self.open_extra(target, &url, locale);
        } else {
            self.open(target, "/help", locale);
        }
    }

    /// 新しい鍵でこのコンピューターのユーザーにログインして、ウィンドウで `next` を開く
    /// (→ docs/access.md「このコンピューターのユーザー」)。
    fn open(&mut self, target: &Target, next: &str, locale: TrayLocale) {
        if let Some(url) = self.login_url(next) {
            self.open_at(target, Some(url.as_str()), locale);
        }
    }

    fn open_at(&mut self, target: &Target, url: Option<&str>, locale: TrayLocale) {
        let origin = browser_origin(self.addr);
        let callbacks = self.callbacks();
        if let Err(error) = AppWindow::open(
            &mut self.main,
            target,
            &mut self.context,
            &origin,
            url,
            callbacks,
            locale,
        ) {
            tracing::error!(%error, "failed to open the app window");
            app_window::explain_open_failure(error.as_ref(), locale);
        }
    }

    fn open_extra(&mut self, target: &Target, url: &str, locale: TrayLocale) {
        let origin = browser_origin(self.addr);
        let callbacks = self.callbacks();
        let previous = self.extras.last().or(self.main.as_ref());
        match AppWindow::open_extra(
            target,
            &mut self.context,
            &origin,
            url,
            callbacks,
            previous,
            locale,
        ) {
            Ok(window) => self.extras.push(window),
            Err(error) => {
                tracing::error!(%error, "failed to open an extra app window");
                app_window::explain_open_failure(error.as_ref(), locale);
            }
        }
    }

    fn login_url(&self, next: &str) -> Option<url::Url> {
        let key = self
            .keys
            .issue()
            .inspect_err(|error| tracing::error!(%error, "failed to issue window key"))
            .ok()?;
        let mut url = url::Url::parse(&format!("{}/api/v1/auth/window", browser_origin(self.addr)))
            .expect("valid local origin");
        url.query_pairs_mut()
            .append_pair("key", &key)
            .append_pair("next", next);
        Some(url)
    }

    fn callbacks(&self) -> WindowCallbacks {
        let login = self.proxy.clone();
        let open = self.proxy.clone();
        let download = self.proxy.clone();
        let close = self.proxy.clone();
        #[cfg(windows)]
        let elsewhere = self.proxy.clone();
        #[cfg(target_os = "linux")]
        let action = self.proxy.clone();
        WindowCallbacks {
            login_redirect: Box::new(move |id, next| send(&login, WindowMessage::Login(id, next))),
            open_new_window: Box::new(move |url| send(&open, WindowMessage::OpenExtra(url))),
            download_finished: Box::new(move |id, outcome| {
                send(&download, WindowMessage::DownloadFinished(id, outcome));
            }),
            close_unshown: Box::new(move |id| send(&close, WindowMessage::CloseUnshown(id))),
            #[cfg(windows)]
            download_elsewhere: Box::new(move |url| {
                send(&elsewhere, WindowMessage::DownloadElsewhere(url));
            }),
            #[cfg(target_os = "linux")]
            action: Box::new(move |id, chosen| {
                send(&action, WindowMessage::Action(Some(id), chosen));
            }),
        }
    }

    fn windows(&self) -> impl Iterator<Item = &AppWindow> {
        self.main.iter().chain(&self.extras)
    }

    fn find(&self, id: WindowId) -> Option<&AppWindow> {
        self.windows().find(|window| window.id() == id)
    }

    fn retire(&mut self, id: WindowId) {
        AppWindow::retire(&mut self.main, &mut self.extras, &mut self.retired, id);
    }

    /// すべてのウィンドウを捨てる。サーバーを止める前に呼ぶ。
    pub fn clear(&mut self) {
        self.main = None;
        self.extras.clear();
        self.retired.clear();
    }

    #[cfg(not(windows))]
    fn act(&mut self, id: Option<WindowId>, action: BrowserAction) {
        let Some(id) = id
            .or(self.focused)
            .filter(|id| self.find(*id).is_some())
            .or_else(|| self.main.as_ref().map(AppWindow::id))
        else {
            return;
        };
        match action {
            BrowserAction::Reload => {
                if self.pending.is_none() {
                    self.ask_page(Question::Leave(LeaveAction::Reload), vec![id]);
                }
                return;
            }
            #[cfg(target_os = "linux")]
            BrowserAction::Close => {
                self.request_close(id);
                return;
            }
            _ => {}
        }
        let Some(window) = self
            .main
            .iter_mut()
            .chain(&mut self.extras)
            .find(|window| window.id() == id)
        else {
            return;
        };
        match action {
            BrowserAction::Back => window.script("history.back()"),
            BrowserAction::Forward => window.script("history.forward()"),
            BrowserAction::ActualSize => window.zoom(0),
            BrowserAction::ZoomIn => window.zoom(1),
            BrowserAction::ZoomOut => window.zoom(-1),
            BrowserAction::Find(action) => window.find(action),
            // 上で扱った。
            BrowserAction::Reload => {}
            #[cfg(target_os = "linux")]
            BrowserAction::Close => {}
        }
    }

    fn download_finished(&mut self, id: WindowId, outcome: DownloadOutcome, locale: TrayLocale) {
        match outcome {
            DownloadOutcome::Saved(path) => {
                tracing::info!(path = %path.display(), "download saved");
                #[cfg(target_os = "macos")]
                app_window::announce_download(&path);
            }
            DownloadOutcome::Canceled => {}
            // Windows は、開いているウィンドウの失敗を WebView2 のダウンロードの一覧に出している。
            DownloadOutcome::Failed(_)
                if cfg!(windows) && !self.retired.iter().any(|window| window.id() == id) => {}
            DownloadOutcome::Failed(name) => {
                let title = match locale {
                    TrayLocale::Ja => "ダウンロードできませんでした",
                    TrayLocale::En => "The download failed",
                };
                app_window::show_error(title, &name);
            }
        }
        self.retired
            .retain(|window| window.id() != id || window.downloading());
    }

    /// 出ているウィンドウで、ダウンロードをやり直す (→ `app_window::windows`)。
    #[cfg(windows)]
    fn download_elsewhere(&self, url: &str) {
        let shown = |window: &&AppWindow| window.shown();
        let window = self
            .focused
            .and_then(|id| self.find(id))
            .filter(shown)
            .or_else(|| self.windows().find(shown));
        let Some(window) = window else {
            tracing::warn!("no window is left to show the download");
            return;
        };
        window.download(url);
    }

    /// ほかにウィンドウが出ていないか。追加のウィンドウは、ページを読み始めるまで出ない。
    fn is_last_shown(&self, id: WindowId) -> bool {
        !self
            .windows()
            .any(|window| window.id() != id && window.shown())
    }

    /// ウィンドウを閉じる。最後の1つなら、選んである動きに従う (→ docs/architecture.md「アプリのウィンドウ」)。
    fn request_close(&mut self, id: WindowId) {
        if self.pending.is_some() {
            return;
        }
        if self.on_close.get() == OnClose::Quit && self.is_last_shown(id) {
            send(&self.proxy, WindowMessage::QuitRequested(false));
        } else {
            self.ask_page(Question::Leave(LeaveAction::Close), vec![id]);
        }
    }

    /// 終了するかを聞くダイアログを、ページの中に出させる。`unsaved` は、閉じると失われるものがページにあるか。
    fn ask_on_close(&mut self, id: WindowId, unsaved: bool) {
        if let Some(window) = self.find(id) {
            // しまったウィンドウや、後ろのウィンドウの中に出しても気づけない。
            window.bring_to_front();
        }
        self.asking_on_close = Some(id);
        self.ask_page(Question::AskOnClose { unsaved }, vec![id]);
    }

    /// 終了するかを聞いている途中か。
    pub fn asking_on_close(&self) -> bool {
        self.asking_on_close.is_some()
    }

    /// 終了するかを聞くダイアログで選ばれた。失うものはダイアログに書いてあるので、確かめ直さない。
    fn close_answered(&mut self, quit: bool, locale: TrayLocale) -> Flow {
        let Some(id) = self
            .asking_on_close
            .take()
            .filter(|id| self.find(*id).is_some())
        else {
            return Flow::Continue;
        };
        if !quit {
            self.retire(id);
            return Flow::Continue;
        }
        // 聞いている間にトレイから開いたウィンドウがあれば、そこで失うものを確かめる。
        if !self.is_last_shown(id) {
            return self.request_quit(false, locale);
        }
        self.clear();
        Flow::Quit
    }

    /// 開いているウィンドウに、このコンピューターの設定が変わったことを知らせる (→ frontend の `computer-section.svelte`)。
    pub fn settings_changed(&self) {
        for window in self.windows() {
            window.script("window.dispatchEvent(new Event('weblav:settings-changed'))");
        }
    }

    /// 終了すると止まるダウンロードがあるか。閉じた後も続けているウィンドウのものも含む。
    fn downloading(&self) -> bool {
        self.windows()
            .chain(&self.retired)
            .any(AppWindow::downloading)
    }

    /// `ids` の順にページに聞く。終了のとき以外は、聞くのは1つだけ。
    fn ask_page(&mut self, question: Question, mut ids: Vec<WindowId>) {
        let id = ids.remove(0);
        self.token += 1;
        let token = self.token;
        self.pending = Some(PendingQuestion {
            token,
            current: id,
            remaining: ids,
            question,
        });
        let answer = {
            let proxy = self.proxy.clone();
            move |yes| {
                send(&proxy, WindowMessage::PageAnswered(token, yes));
            }
        };
        let answered = answer.clone();
        let answered = move |value: String| answered(value == "true");
        let asked = self.find(id).map(|window| match question {
            Question::Leave(_) => window.check_leave(answered),
            Question::AskOnClose { unsaved } => {
                window.ask_on_close(unsaved, self.downloading(), answered)
            }
        });
        if !matches!(asked, Some(Ok(()))) {
            answer(false);
            return;
        }
        std::thread::spawn(move || {
            std::thread::sleep(ANSWER_TIMEOUT);
            answer(false);
        });
    }

    fn page_answered(&mut self, token: u64, yes: bool, locale: TrayLocale) -> Flow {
        let Some(pending) = self.pending.take_if(|pending| pending.token == token) else {
            return Flow::Continue;
        };
        let id = pending.current;
        match pending.question {
            Question::Leave(action) => {
                self.leave_answered(id, pending.remaining, action, yes, locale)
            }
            Question::AskOnClose { .. } if yes => Flow::Continue,
            // ページが出せない (読み込めていない・応えない) ときは、アプリの窓で聞く。
            Question::AskOnClose { unsaved } => {
                let window = self.find(id);
                if window.is_none() {
                    return Flow::Continue;
                }
                // 1つにまとめない。次の窓は「終了」と「実行を続ける」の2つで、閉じるのをやめられないため。
                if unsaved && !AppWindow::confirm_leave(window, LeaveAction::Close, locale, false) {
                    return Flow::Continue;
                }
                let quit = AppWindow::confirm_quit_on_close(window, locale, self.downloading());
                self.close_answered(quit, locale)
            }
        }
    }

    /// 離れてよいかを、ページが答えた。止めたら `blocked` が `true`。
    fn leave_answered(
        &mut self,
        id: WindowId,
        remaining: Vec<WindowId>,
        action: LeaveAction,
        blocked: bool,
        locale: TrayLocale,
    ) -> Flow {
        match action {
            // 失うものは、終了するかを聞くダイアログに一緒に書く。確認を続けて2つ出さないため。
            LeaveAction::Close if self.on_close.get() == OnClose::Ask && self.is_last_shown(id) => {
                self.ask_on_close(id, blocked);
            }
            LeaveAction::Quit => {
                if blocked && self.quit_blocked.is_none() {
                    self.quit_blocked = Some(id);
                }
                if remaining.is_empty() {
                    let blocked = self.quit_blocked.take();
                    return self.confirm_quit(blocked, locale);
                }
                self.ask_page(Question::Leave(LeaveAction::Quit), remaining);
            }
            action => {
                let window = self.find(id);
                if blocked
                    && window.is_some()
                    && !AppWindow::confirm_leave(window, action, locale, false)
                {
                    return Flow::Continue;
                }
                match action {
                    #[cfg(not(windows))]
                    LeaveAction::Reload => {
                        if let Some(window) = window {
                            window.script("location.reload()");
                        }
                    }
                    _ => self.retire(id),
                }
            }
        }
        Flow::Continue
    }

    /// 終了してよいかを、開いているページに聞いてから終える。
    fn request_quit(&mut self, from_os: bool, locale: TrayLocale) -> Flow {
        if self.pending.is_some() {
            #[cfg(target_os = "macos")]
            if from_os {
                super::embedded::reply_terminate(false);
            }
            return Flow::Continue;
        }
        #[cfg(target_os = "macos")]
        {
            self.terminate_pending = from_os;
        }
        #[cfg(not(target_os = "macos"))]
        let _ = from_os;
        let ids: Vec<_> = self.windows().map(AppWindow::id).collect();
        if ids.is_empty() {
            return self.confirm_quit(None, locale);
        }
        self.ask_page(Question::Leave(LeaveAction::Quit), ids);
        Flow::Continue
    }

    /// 失うものがあれば確かめてから、ウィンドウを捨てて終える。`blocked` は、ページが止めたウィンドウ。
    fn confirm_quit(&mut self, blocked: Option<WindowId>, locale: TrayLocale) -> Flow {
        let window = blocked.and_then(|id| self.find(id));
        let downloading = self.downloading();
        // ADR: ダウンロードのためだけに確かめるときは、前に出ているウィンドウがあればその上に出す。
        // 無ければどのウィンドウにも付けない (付けたウィンドウは戻して前に出すので、関係の無いウィンドウを出さないため)
        let parent = window.or_else(|| self.focused.and_then(|id| self.find(id)));
        let quit = !(window.is_some() || downloading)
            || AppWindow::confirm_leave(parent, LeaveAction::Quit, locale, downloading);
        if quit {
            self.clear();
        }
        #[cfg(target_os = "macos")]
        if std::mem::take(&mut self.terminate_pending) {
            // macOS が終える。サーバーは `LoopDestroyed` で止める。
            super::embedded::reply_terminate(quit);
            return Flow::Continue;
        }
        if quit { Flow::Quit } else { Flow::Continue }
    }
}
