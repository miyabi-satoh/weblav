//! 開いているアプリのウィンドウの一覧と、開く・閉じる・終了の進め方 (→ docs/architecture.md「アプリのウィンドウ」)。

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use tao::event::WindowEvent;
use tao::event_loop::{EventLoopProxy, EventLoopWindowTarget};
use tao::window::WindowId;
use weblav::owner::WindowKeys;

use super::app_window::{
    self, AppWindow, DownloadOutcome, LeaveAction, WindowCallbacks, WindowContext,
};
#[cfg(unix)]
use super::app_window::{BrowserAction, CrashPageLink};
use super::embedded::{UserEvent, send_window as send};
use super::{TrayLocale, browser_origin};

type Target = EventLoopWindowTarget<UserEvent>;

/// ページの答えを待つ上限。応えないページのために、閉じる・終了を止めないため。
const LEAVE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);

/// ダウンロードが終わった後、WebView2 の一覧を出しておく時間。「ファイルを開く」を押せる長さにする。
#[cfg(windows)]
const DOWNLOAD_LIST_SHOWN: std::time::Duration = std::time::Duration::from_secs(5);

/// ウィンドウ・サーバー・メニューから、イベントループに届く頼み。
pub enum WindowMessage {
    /// ログインの画面へ移ろうとした。新しい鍵でログインし直して、続きを開く。
    Login(WindowId, String),
    /// 離れてよいかへのページの答え。止めたら `true`。
    LeaveResult(u64, bool),
    /// ダウンロードの保存を始めた。ファイルの名前を持つ。
    #[cfg(unix)]
    DownloadSaving(WindowId, String),
    DownloadFinished(WindowId, DownloadOutcome),
    /// ページを動かすプロセスが落ちた。
    #[cfg(unix)]
    PageCrashed(WindowId),
    /// 続けて落ちたページの案内のリンクを押した。
    #[cfg(unix)]
    CrashPageLink(WindowId, CrashPageLink),
    OpenExtra(String),
    /// ページを出さないまま (ダウンロードだけで) 用の済んだ追加のウィンドウを閉じる。
    CloseUnshown(WindowId),
    /// 利用者がページの拡大率を変えた。
    #[cfg(windows)]
    Zoomed(f64),
    /// 重ねて起動された。デスクトップから受け取った印があれば、前に出すのに使う。
    Show(Option<String>),
    /// 終了してよいかを確かめてから終える。OS からの終了の要求なら `true` (macOS)。
    QuitRequested(bool),
    /// 終了と同じく確かめてから、終了して起動し直す。
    RestartRequested,
    /// メニューかキーからの操作。`None` は、前にあるウィンドウへの操作。
    #[cfg(unix)]
    Action(Option<WindowId>, BrowserAction),
    #[cfg(windows)]
    DownloadElsewhere(String),
    /// ダウンロードが終わって少したった。WebView2 の一覧を閉じる。
    #[cfg(windows)]
    CloseDownloadList(WindowId, u64),
}

/// 頼みを受けた後に、アプリを終えるか。
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Quit,
    /// 終えてから起動し直す。`window_open` は、終える前にウィンドウが開いていたか。
    Restart {
        window_open: bool,
    },
}

/// 離れてよいかを、ページに聞いている途中。
struct PendingLeave {
    token: u64,
    current: WindowId,
    remaining: Vec<WindowId>,
    action: LeaveAction,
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
    pending: Option<PendingLeave>,
    token: u64,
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
        place_path: PathBuf,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Self {
        Self {
            addr,
            keys,
            proxy,
            main: None,
            extras: Vec::new(),
            retired: Vec::new(),
            context: WindowContext::new(webview_dir, place_path),
            focused: None,
            pending: None,
            token: 0,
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
            WindowMessage::LeaveResult(token, blocked) => {
                return self.leave_answered(token, blocked, locale);
            }
            #[cfg(unix)]
            WindowMessage::DownloadSaving(id, name) => {
                self.announce_download(id, "started", &name);
            }
            #[cfg(unix)]
            WindowMessage::PageCrashed(id) => {
                if let Some(window) = self.find_mut(id) {
                    window.reload_after_crash(locale);
                }
            }
            #[cfg(unix)]
            WindowMessage::CrashPageLink(id, link) => {
                if let Some(window) = self.find(id) {
                    match link {
                        CrashPageLink::Reload => window.reload(),
                        CrashPageLink::Home => {
                            window.load_url(&format!("{}/", browser_origin(self.addr)));
                        }
                    }
                }
            }
            WindowMessage::DownloadFinished(id, outcome) => {
                self.download_finished(id, outcome, locale);
            }
            WindowMessage::OpenExtra(url) => self.open_extra(target, &url, locale),
            WindowMessage::CloseUnshown(id) => self.retire(id),
            #[cfg(windows)]
            WindowMessage::Zoomed(zoom) => self.context.remember_zoom(zoom),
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
            WindowMessage::QuitRequested(from_os) => {
                return self.request_quit(LeaveAction::Quit, from_os, locale);
            }
            WindowMessage::RestartRequested => {
                return self.request_quit(LeaveAction::Restart, false, locale);
            }
            #[cfg(unix)]
            WindowMessage::Action(id, action) => self.act(id, action),
            #[cfg(windows)]
            WindowMessage::DownloadElsewhere(url) => self.download_elsewhere(&url),
            #[cfg(windows)]
            WindowMessage::CloseDownloadList(id, change) => {
                if let Some(window) = self.find(id) {
                    window.close_download_list(change);
                }
            }
        }
        Flow::Continue
    }

    pub fn window_event(&mut self, id: WindowId, event: &WindowEvent<'_>) {
        match event {
            WindowEvent::Focused(true) => self.focused = Some(id),
            WindowEvent::Focused(false) if self.focused == Some(id) => self.focused = None,
            WindowEvent::CloseRequested => {
                tracing::info!(window = ?id, waiting = self.pending.is_some(), "app window close requested");
                if self.pending.is_none() {
                    self.start_leave(LeaveAction::Close, vec![id]);
                }
            }
            WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                if let Some(window) = self.find(id) {
                    window.moved_or_resized();
                }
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

    /// 新しい鍵で WebLAV を実行しているユーザーにログインして、ウィンドウで `next` を開く
    /// (→ docs/access.md「WebLAV を実行しているユーザー」)。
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
        #[cfg(unix)]
        let saving = self.proxy.clone();
        #[cfg(unix)]
        let crashed = self.proxy.clone();
        #[cfg(unix)]
        let crash_link = self.proxy.clone();
        let close = self.proxy.clone();
        #[cfg(windows)]
        let zoomed = self.proxy.clone();
        #[cfg(windows)]
        let elsewhere = self.proxy.clone();
        #[cfg(windows)]
        let close_list = self.proxy.clone();
        #[cfg(target_os = "linux")]
        let action = self.proxy.clone();
        WindowCallbacks {
            login_redirect: Box::new(move |id, next| send(&login, WindowMessage::Login(id, next))),
            open_new_window: Box::new(move |url| send(&open, WindowMessage::OpenExtra(url))),
            download_finished: Box::new(move |id, outcome| {
                send(&download, WindowMessage::DownloadFinished(id, outcome));
            }),
            #[cfg(unix)]
            download_saving: Box::new(move |id, name| {
                send(&saving, WindowMessage::DownloadSaving(id, name));
            }),
            #[cfg(unix)]
            page_crashed: Box::new(move |id| send(&crashed, WindowMessage::PageCrashed(id))),
            #[cfg(unix)]
            crash_page_link: Box::new(move |id, link| {
                send(&crash_link, WindowMessage::CrashPageLink(id, link));
            }),
            close_unshown: Box::new(move |id| send(&close, WindowMessage::CloseUnshown(id))),
            #[cfg(windows)]
            zoomed: Box::new(move |zoom| send(&zoomed, WindowMessage::Zoomed(zoom))),
            #[cfg(windows)]
            download_elsewhere: Box::new(move |url| {
                send(&elsewhere, WindowMessage::DownloadElsewhere(url));
            }),
            #[cfg(windows)]
            close_download_list: Box::new(move |id, change| {
                let proxy = close_list.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(DOWNLOAD_LIST_SHOWN);
                    send(&proxy, WindowMessage::CloseDownloadList(id, change));
                });
            }),
            #[cfg(target_os = "linux")]
            action: Box::new(move |id, chosen| {
                send(&action, WindowMessage::Action(Some(id), chosen));
            }),
        }
    }

    /// 開いているウィンドウに、このコンピューターの設定が変わったことを知らせる (→ frontend の `computer-section.svelte`)。
    pub fn settings_changed(&self) {
        for window in self.windows() {
            window.script("window.dispatchEvent(new Event('weblav:settings-changed'))");
        }
    }

    fn windows(&self) -> impl Iterator<Item = &AppWindow> {
        self.main.iter().chain(&self.extras)
    }

    fn find(&self, id: WindowId) -> Option<&AppWindow> {
        self.windows().find(|window| window.id() == id)
    }

    #[cfg(unix)]
    fn find_mut(&mut self, id: WindowId) -> Option<&mut AppWindow> {
        self.main
            .iter_mut()
            .chain(&mut self.extras)
            .find(|window| window.id() == id)
    }

    /// 出ているウィンドウ。`id` のもの、前にあるもの、ほかのものの順に選ぶ。
    fn shown_window(&self, id: Option<WindowId>) -> Option<&AppWindow> {
        [id, self.focused]
            .into_iter()
            .flatten()
            .filter_map(|id| self.find(id))
            .chain(self.windows())
            .find(|window| window.shown())
    }

    /// ダウンロードの始まりと終わりを、ページに知らせる (→ frontend の `+layout.svelte`)。始めたウィンドウを
    /// 閉じた後なら、ほかのウィンドウに出す。
    #[cfg(unix)]
    fn announce_download(&self, id: WindowId, state: &str, name: &str) {
        if let Some(window) = self.shown_window(Some(id)) {
            // JSON は、そのまま JavaScript の式になる。
            let detail = serde_json::json!({ "state": state, "name": name });
            window.script(&format!(
                "window.dispatchEvent(new CustomEvent('weblav:download', {{ detail: {detail} }}))"
            ));
        }
    }

    fn retire(&mut self, id: WindowId) {
        self.context.remember(self.main.as_ref());
        AppWindow::retire(&mut self.main, &mut self.extras, &mut self.retired, id);
    }

    /// すべてのウィンドウを捨てる。サーバーを止める前に呼ぶ。
    pub fn clear(&mut self) {
        self.context.remember(self.main.as_ref());
        self.main = None;
        self.extras.clear();
        self.retired.clear();
    }

    #[cfg(unix)]
    fn act(&mut self, id: Option<WindowId>, action: BrowserAction) {
        let Some(id) = id
            .or(self.focused)
            .filter(|id| self.find(*id).is_some())
            .or_else(|| self.main.as_ref().map(AppWindow::id))
        else {
            return;
        };
        let leave = match action {
            BrowserAction::Reload => Some(LeaveAction::Reload),
            #[cfg(target_os = "linux")]
            BrowserAction::Close => Some(LeaveAction::Close),
            _ => None,
        };
        if let Some(leave) = leave {
            if self.pending.is_none() {
                self.start_leave(leave, vec![id]);
            }
            return;
        }
        let Some(window) = self.find_mut(id) else {
            return;
        };
        match action {
            BrowserAction::Back => window.script("history.back()"),
            BrowserAction::Forward => window.script("history.forward()"),
            BrowserAction::ActualSize | BrowserAction::ZoomIn | BrowserAction::ZoomOut => {
                let zoom = window.zoom(match action {
                    BrowserAction::ZoomIn => 1,
                    BrowserAction::ZoomOut => -1,
                    _ => 0,
                });
                self.context.remember_zoom(zoom);
            }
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
                #[cfg(unix)]
                self.announce_download(id, "finished", &app_window::file_name(&path));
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
        let Some(window) = self.shown_window(None) else {
            tracing::warn!("no window is left to show the download");
            return;
        };
        window.download(url);
    }

    /// 離れてよいかを `ids` の順に聞く。`Quit`・`Restart` 以外は、聞くのは1つだけ。
    fn start_leave(&mut self, action: LeaveAction, mut ids: Vec<WindowId>) {
        let id = ids.remove(0);
        self.token += 1;
        let token = self.token;
        self.pending = Some(PendingLeave {
            token,
            current: id,
            remaining: ids,
            action,
        });
        let answer = {
            let proxy = self.proxy.clone();
            move |blocked| {
                send(&proxy, WindowMessage::LeaveResult(token, blocked));
            }
        };
        let answered = answer.clone();
        let asked = self
            .find(id)
            .map(|window| window.check_leave(move |value| answered(value == "true")));
        if !matches!(asked, Some(Ok(()))) {
            answer(false);
            return;
        }
        std::thread::spawn(move || {
            std::thread::sleep(LEAVE_TIMEOUT);
            answer(false);
        });
    }

    fn leave_answered(&mut self, token: u64, blocked: bool, locale: TrayLocale) -> Flow {
        let Some(pending) = self.pending.take_if(|pending| pending.token == token) else {
            return Flow::Continue;
        };
        let id = pending.current;
        match pending.action {
            LeaveAction::Quit | LeaveAction::Restart => {
                if blocked && self.quit_blocked.is_none() {
                    self.quit_blocked = Some(id);
                }
                if pending.remaining.is_empty() {
                    let blocked = self.quit_blocked.take();
                    return self.confirm_quit(pending.action, blocked, locale);
                }
                self.start_leave(pending.action, pending.remaining);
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
                    #[cfg(unix)]
                    LeaveAction::Reload => {
                        if let Some(window) = window {
                            window.reload();
                        }
                    }
                    _ => self.retire(id),
                }
            }
        }
        Flow::Continue
    }

    /// 終了してよいかを、開いているページに聞いてから終える。`action` は `Quit` か `Restart`。
    fn request_quit(&mut self, action: LeaveAction, from_os: bool, locale: TrayLocale) -> Flow {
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
            return self.confirm_quit(action, None, locale);
        }
        self.start_leave(action, ids);
        Flow::Continue
    }

    /// 失うものがあれば確かめてから、ウィンドウを捨てて終える。`blocked` は、ページが止めたウィンドウ。
    fn confirm_quit(
        &mut self,
        action: LeaveAction,
        blocked: Option<WindowId>,
        locale: TrayLocale,
    ) -> Flow {
        let window = blocked.and_then(|id| self.find(id));
        // 終了すると、閉じた後もダウンロードを続けているウィンドウのものまで止まる
        let downloading = self
            .windows()
            .chain(&self.retired)
            .any(AppWindow::downloading);
        // ADR: ダウンロードのためだけに確かめるときは、前に出ているウィンドウがあればその上に出す。
        // 無ければどのウィンドウにも付けない (付けたウィンドウは戻して前に出すので、関係の無いウィンドウを出さないため)
        let parent = window.or_else(|| self.focused.and_then(|id| self.find(id)));
        let quit = !(window.is_some() || downloading)
            || AppWindow::confirm_leave(parent, action, locale, downloading);
        let window_open = self.windows().next().is_some();
        if quit {
            self.clear();
        }
        #[cfg(target_os = "macos")]
        if std::mem::take(&mut self.terminate_pending) {
            // macOS が終える。サーバーは `LoopDestroyed` で止める。
            super::embedded::reply_terminate(quit);
            return Flow::Continue;
        }
        match action {
            _ if !quit => Flow::Continue,
            LeaveAction::Restart => Flow::Restart { window_open },
            _ => Flow::Quit,
        }
    }
}
