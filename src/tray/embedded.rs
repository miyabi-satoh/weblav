//! トレイ。サーバーを同じプロセスで動かし、「終了」で一緒に止める。

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tray_icon::TrayIconEvent;

use tray_icon::menu::{
    CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use weblav::config::{self, TrayLanguage};
#[cfg(not(target_os = "linux"))]
use weblav::folder_picker::PickRequest;
use weblav::folder_picker::PickRequests;
use weblav::server::{Running, ServerExited};

#[cfg(target_os = "macos")]
use super::app_window::AppMenu;
use super::window_set::{Flow, WindowMessage, WindowSet};
use super::{
    ENGLISH_LABEL, JAPANESE_LABEL, TRAY_TOOLTIP, TrayLocale, build_tray, detach_console,
    login_item, resolve_locale,
};

pub(super) enum UserEvent {
    Tray(TrayIconEvent),
    Menu(MenuEvent),
    // アプリのウィンドウへの頼み。
    Window(WindowMessage),
    // サーバーが自分で落ちた。
    ServerExited,
    // 「ログイン時に起動」の読み直しの結果。読めなければ `None`。
    LoginState(Option<login_item::State>),
    // フォルダー選択の窓を開く頼み (→ weblav::folder_picker)。
    #[cfg(not(target_os = "linux"))]
    PickFolder(PickRequest),
    // ログアウト・シャットダウンで、デスクトップが終了を頼んだ (SIGTERM・SIGHUP)。
    #[cfg(target_os = "linux")]
    Terminate,
}

/// アプリのウィンドウへの頼みを、イベントループに送る。イベントループが終わっていれば捨てる。
pub(super) fn send_window(proxy: &EventLoopProxy<UserEvent>, message: WindowMessage) {
    let _ = proxy.send_event(UserEvent::Window(message));
}

/// 起動済みのサーバーを受け取り、トレイを出す。
///
/// `tao` のイベントループ(`event_loop.run`)は正常終了時も `-> !` で戻ってこない。
/// そのため `server` の所有権をイベントループに移し、終了時に止める。
/// `pick_requests` は、サーバーからのフォルダー選択の窓を開く頼み。メインスレッドで開く。
/// Linux は別のプロセスが窓を出すので、頼みを受けたスレッドで開く。
/// `show_requests` は、重ねて起動した WebLAV からの、ウィンドウを前に出す頼み。
/// `background` は、ウィンドウを開かずに起動するよう言われたか (ログイン時の自動起動など)。
pub fn run(
    server: Running,
    exited: ServerExited,
    pick_requests: PickRequests,
    show_requests: mpsc::Receiver<Option<String>>,
    background: bool,
) {
    // システムトレイに常駐するモード。ターミナルから起動された場合でもそのターミナルは
    // 巻き込まず、このプロセスだけをコンソールから切り離す。
    detach_console();
    #[cfg(windows)]
    login_item::register_restart_after_update();

    let addr = server.addr;
    let configured = server.configured;
    let open_window_on_launch = server.open_window_on_launch && !background;
    let window_keys = server
        .owner
        .as_ref()
        .expect("the tray requires owner mode")
        .keys
        .clone();
    let webview_dir = server.webview_dir.clone();
    let mut language = server.tray_language;
    let mut saver = Some(LanguageSaver::spawn(server.config_path.clone()));
    let mut server = Some(server);

    #[cfg(target_os = "linux")]
    super::app_window::prepare_event_loop();
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    // FIX: tao は起動時に、指定が無ければ Dock に出る形 (`Regular`) にし、Info.plist の `LSUIElement` を上書きする
    // (tao 0.38.0)。ウィンドウを開くまではメニューバーだけに出す (→ `app_window::activate`)。
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }

    let proxy = event_loop.create_proxy();
    TrayIconEvent::set_event_handler(Some(move |event| {
        let _ = proxy.send_event(UserEvent::Tray(event));
    }));

    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        let _ = proxy.send_event(UserEvent::Menu(event));
    })));

    let proxy = event_loop.create_proxy();
    std::thread::spawn(move || {
        while let Ok(token) = show_requests.recv() {
            let message = WindowMessage::Show(token);
            if proxy.send_event(UserEvent::Window(message)).is_err() {
                break;
            }
        }
    });

    // サーバーが自分で落ちたら、トレイを閉じてプロセスを終える。
    let proxy = event_loop.create_proxy();
    std::thread::spawn(move || {
        exited.wait();
        let _ = proxy.send_event(UserEvent::ServerExited);
    });

    // Linux のログアウト・シャットダウンは、トレイのアプリに SIGTERM (端末を閉じたときは SIGHUP) を送る。
    // 受けないとその場で終わり、処理中の要求 (アップロード・共有の作業) を待たずに切るので、サービス版と同じく
    // 受けてからサーバーを止めきって終わる。Windows と macOS は OS のイベント (`LoopDestroyed` など) で同じことをする。
    #[cfg(target_os = "linux")]
    {
        let proxy = event_loop.create_proxy();
        std::thread::spawn(move || {
            wait_for_terminate_signal();
            let _ = proxy.send_event(UserEvent::Terminate);
        });
    }

    // ADR: Linux の窓 (デスクトップのポータルか zenity) は別のプロセスが出すので、受けたスレッドで閉じるのを待つ。
    // イベントループで待つと、開いているウィンドウが止まり、デスクトップが「応答していません」と出す。
    #[cfg(target_os = "linux")]
    pick_requests.forward(|request| {
        request.serve();
        true
    });
    #[cfg(not(target_os = "linux"))]
    let proxy = event_loop.create_proxy();
    #[cfg(not(target_os = "linux"))]
    pick_requests.forward(move |request| proxy.send_event(UserEvent::PickFolder(request)).is_ok());

    // macOS でアクセシビリティから押されたときの読み直し (`reread_before_press`) からも、今の言語を引く。
    let locale = Rc::new(Cell::new(resolve_locale(language)));
    // 書き換えるのは Linux だけ (サブメニューの差し替え。`replace_submenu`)。
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut items = LabeledItems {
        open: MenuItem::new("", true, None),
        manual: MenuItem::new("", true, None),
        quit: MenuItem::new("", true, None),
        language: Submenu::new("", true),
        system_language: CheckMenuItem::new("", true, false, None),
    };
    let ja_item = CheckMenuItem::new(JAPANESE_LABEL, true, false, None);
    let en_item = CheckMenuItem::new(ENGLISH_LABEL, true, false, None);
    items
        .language
        .append_items(&[&items.system_language, &ja_item, &en_item])
        .expect("failed to append tray menu item");
    items.show(locale.get());
    show_language(
        language,
        language_choices(&items.system_language, &ja_item, &en_item),
    );
    // 設定のポートが使えずにずらしたときだけ、メニューの先頭に出したままにする。
    // ほかの端末のブックマークが開けない理由に、気づけるように。
    let port_moved_item = (addr.port() != configured.port()).then(|| {
        MenuItem::new(
            locale
                .get()
                .port_moved_label(configured.port(), addr.port()),
            false,
            None,
        )
    });
    // 「ログイン時に起動」。対応していない OS・版では出さない。
    // OS への問い合わせは応答を待つことがあるので、イベントループ (メインスレッド) を止めないよう
    // 別スレッドで行い、結果を `UserEvent::LoginState` で受け取る。その間は押せなくする。
    let mut login_state = login_item::supported().then_some(login_item::State::Off);
    let login_item = login_state
        .map(|state| CheckMenuItem::new(locale.get().login_item_label(state), false, false, None));
    let login_proxy = event_loop.create_proxy();
    let mut login_busy = false;
    reread_login_state(login_item.is_some(), &mut login_busy, &login_proxy);
    // tray_icon はメインスレッドかつイベントループ稼働中に作る必要があるため、
    // NewEvents(Init) を待ってから生成する。
    // Drop されるとアイコンが消えるため、イベントループの外に出るまで保持し続ける。
    let mut _tray_icon = None;
    // 「表示言語」を差し替えるために持っておく (`replace_submenu`)。
    #[cfg(target_os = "linux")]
    let mut menu: Option<Menu> = None;

    let window_proxy = event_loop.create_proxy();
    let mut windows = WindowSet::new(addr, window_keys, webview_dir, window_proxy.clone());
    // ウィンドウが前にあるときのアプリのメニュー (macOS だけ)。
    #[cfg(target_os = "macos")]
    let mut app_menu: Option<AppMenu> = None;

    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::NewEvents(StartCause::Init) => {
                let root = Menu::new();
                let append = |item: &dyn IsMenuItem| {
                    root.append(item).expect("failed to append tray menu item");
                };
                if let Some(item) = &port_moved_item {
                    append(item);
                    append(&PredefinedMenuItem::separator());
                }
                #[cfg(target_os = "macos")]
                {
                    install_terminate_hook(window_proxy.clone());
                    app_menu = Some(super::app_window::install_menu(locale.get()));
                }
                append(&items.open);
                append(&items.manual);
                append(&PredefinedMenuItem::separator());
                append(&items.language);
                if let Some(item) = &login_item {
                    append(item);
                }
                append(&PredefinedMenuItem::separator());
                append(&items.quit);

                let tray = build_tray(root.clone(), TRAY_TOOLTIP);
                #[cfg(target_os = "macos")]
                super::press::open_menu_on_press(
                    &tray,
                    reread_before_press(login_item.clone(), locale.clone()),
                );
                _tray_icon = Some(tray);
                #[cfg(target_os = "linux")]
                {
                    menu = Some(root);
                }
                if open_window_on_launch && !launched_at_login() {
                    windows.show(target, locale.get());
                }
            }
            // OS の設定で変えられていることがあるので、メニューを開く前 (ポインタを載せた・押した) に読み直す。
            // 押したときの知らせはメニューが出た後に届くこともあるので、載せたときにも読む。
            // アクセシビリティから押されたときは、`reread_before_press` が読む。
            Event::UserEvent(UserEvent::Tray(
                TrayIconEvent::Enter { .. } | TrayIconEvent::Click { .. },
            )) => reread_login_state(login_item.is_some(), &mut login_busy, &login_proxy),
            Event::UserEvent(UserEvent::LoginState(read)) => {
                login_busy = false;
                if let (Some(item), Some(state)) = (&login_item, &mut login_state) {
                    if let Some(read) = read {
                        *state = read;
                    }
                    show_login_state(item, *state, locale.get());
                }
            }
            Event::UserEvent(UserEvent::Window(message)) => {
                if windows.handle(message, target, locale.get()) == Flow::Quit {
                    // `tao`は`ControlFlow::Exit`をセットすると事実上即座にプロセスを終了させる
                    // ため、先にサーバーを止めきっておかないと graceful shutdown が完走しない。
                    shut_down(&mut saver, &mut server);
                    *control_flow = ControlFlow::Exit;
                }
            }
            // Dock のアイコンを押したとき・動いている WebLAV を Finder などからもう一度開いたとき。
            #[cfg(target_os = "macos")]
            Event::Reopen { .. } => windows.show(target, locale.get()),
            Event::WindowEvent {
                window_id,
                ref event,
                ..
            } => windows.window_event(window_id, event),
            // Windows のサインアウト・シャットダウンのとき。
            // tao はこのイベントを送った直後にプロセスを終えるので、ここでサーバーを止めきる。
            Event::LoopDestroyed => {
                windows.clear();
                shut_down(&mut saver, &mut server);
            }
            // 窓を閉じるまでイベントループは止まる。窓はモーダルで、閉じるまでほかの操作を受けないため。
            #[cfg(not(target_os = "linux"))]
            Event::UserEvent(UserEvent::PickFolder(request)) => request.serve(),
            #[cfg(target_os = "linux")]
            Event::UserEvent(UserEvent::Terminate) => {
                tracing::info!("shutdown signal received");
                windows.clear();
                shut_down(&mut saver, &mut server);
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::ServerExited) => {
                tracing::error!("the server stopped unexpectedly");
                windows.clear();
                shut_down(&mut saver, &mut server);
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::Menu(event)) => {
                let choices = language_choices(&items.system_language, &ja_item, &en_item);
                let quit = event.id == items.quit.id();
                #[cfg(target_os = "macos")]
                let quit = quit
                    || app_menu
                        .as_ref()
                        .is_some_and(|menu| menu.is_quit(&event.id));
                if quit {
                    tracing::info!("quit menu item selected");
                    send_window(&window_proxy, WindowMessage::QuitRequested(false));
                    return;
                }
                if let Some(chosen) = choices
                    .into_iter()
                    .find_map(|(item, value)| (event.id == item.id()).then_some(value))
                {
                    // muda は押された時点でチェックを反転させているので、選んだものだけに付け直す。
                    show_language(chosen, choices);
                    if chosen != language {
                        language = chosen;
                        locale.set(resolve_locale(chosen));
                        items.show(locale.get());
                        #[cfg(target_os = "macos")]
                        {
                            app_menu = Some(super::app_window::install_menu(locale.get()));
                        }
                        #[cfg(target_os = "linux")]
                        if let Some(menu) = &menu
                            && let Some(replaced) = replace_submenu(
                                menu,
                                &items.language,
                                locale.get().language_label(),
                                &[&items.system_language, &ja_item, &en_item],
                            )
                        {
                            items.language = replaced;
                        }
                        if let Some(item) = &port_moved_item {
                            item.set_text(
                                locale
                                    .get()
                                    .port_moved_label(configured.port(), addr.port()),
                            );
                        }
                        if let Some(saver) = &saver {
                            saver.save(chosen);
                        }
                        // 「ログイン時に起動」は、持っている状態ですぐ今の言語にし、古いことがあるので読み直して合わせる。
                        // 読み直しや切り替えの途中なら、その結果が今の言語で出す。
                        if let (Some(item), Some(state)) = (&login_item, login_state) {
                            item.set_text(locale.get().login_item_label(state));
                        }
                        reread_login_state(login_item.is_some(), &mut login_busy, &login_proxy);
                    }
                    return;
                }
                if let Some(item) = login_item.as_ref().filter(|item| event.id == item.id())
                    && let Some(state) = login_state
                {
                    // muda は押された時点でチェックを反転させている。読み直しの途中なら、押す前に戻す。
                    if login_busy {
                        show_login_state(item, state, locale.get());
                    } else {
                        login_busy = true;
                        item.set_enabled(false);
                        let change = if state == login_item::State::NeedsApproval {
                            login_item::open_settings();
                            None
                        } else {
                            Some(item.is_checked())
                        };
                        // 失敗したときや許可が要るときも、読み直した実際の状態にチェックを合わせる。
                        spawn_login_task(login_proxy.clone(), change);
                    }
                    return;
                }
                #[cfg(target_os = "macos")]
                if let Some(menu) = &app_menu {
                    if let Some(action) = menu.action(&event.id) {
                        send_window(&window_proxy, WindowMessage::Action(None, action));
                        return;
                    }
                    if menu.is_manual(&event.id) {
                        windows.open_manual(target, locale.get());
                        return;
                    }
                }
                if event.id == items.open.id() {
                    windows.show(target, locale.get());
                } else if event.id == items.manual.id() {
                    windows.open_manual(target, locale.get());
                }
            }
            _ => {}
        }
    });
}

#[cfg(target_os = "macos")]
static TERMINATE_PROXY: std::sync::OnceLock<EventLoopProxy<UserEvent>> = std::sync::OnceLock::new();

#[cfg(target_os = "macos")]
unsafe extern "C-unwind" fn should_terminate(
    _: &objc2::runtime::AnyObject,
    _: objc2::runtime::Sel,
    _: &objc2::runtime::AnyObject,
) -> isize {
    if TERMINATE_PROXY.get().is_some_and(|proxy| {
        let message = WindowMessage::QuitRequested(true);
        proxy.send_event(UserEvent::Window(message)).is_ok()
    }) {
        // ADR: Cancel ではログアウト・再起動・システム終了が中断されたと macOS に伝わる。
        2 // NSTerminateLater
    } else {
        0 // NSTerminateCancel
    }
}

#[cfg(target_os = "macos")]
fn install_terminate_hook(proxy: EventLoopProxy<UserEvent>) {
    use objc2::runtime::{AnyObject, Imp, Sel};
    use objc2::{class, msg_send, sel};
    let _ = TERMINATE_PROXY.set(proxy);
    // SAFETY: Init はメインスレッドで実行され、delegate は tao が作成済み。
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let delegate: *mut AnyObject = msg_send![app, delegate];
        assert!(!delegate.is_null(), "application delegate exists");
        let class = objc2::ffi::object_getClass(delegate) as *mut _;
        let selector = sel!(applicationShouldTerminate:);
        let imp: Imp = std::mem::transmute(
            should_terminate as unsafe extern "C-unwind" fn(&AnyObject, Sel, &AnyObject) -> isize,
        );
        if !objc2::ffi::class_addMethod(class, selector, imp, c"q@:@".as_ptr()).as_bool() {
            objc2::ffi::class_replaceMethod(class, selector, imp, c"q@:@".as_ptr());
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) fn reply_terminate(quit: bool) {
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    // SAFETY: AppKit の終了要求に対し、メインスレッドから一度だけ返答する。
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, replyToApplicationShouldTerminate: Bool::new(quit)];
    }
}

/// OS のログイン時の自動起動で動き出したか。そのときはウィンドウを開かない。
/// Linux は、起動の登録に付けた引数で見分ける (→ `login_item`)。
fn launched_at_login() -> bool {
    #[cfg(target_os = "macos")]
    return launched_as_login_item();
    #[cfg(windows)]
    return login_item::launched_as_startup_task();
    #[cfg(target_os = "linux")]
    return false;
}

/// ログイン項目として起動されたか。起動の Apple event の起動の理由 (keyAEPropData) で見分ける。
/// Dock やログイン項目から開くと理由が付き、`open` や Finder からでは付かない。
#[cfg(target_os = "macos")]
fn launched_as_login_item() -> bool {
    use objc2_foundation::NSAppleEventManager;
    // 起動イベントは Init の間だけ読める。
    let event = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent();
    is_login_item_launch(event.as_deref())
}

/// 起動の Apple event が、ログイン項目からの起動 (keyAELaunchedAsLogInItem) を表すか。
/// 理由が列挙型でなければ列挙型に読み替え、読めなければ 0 になる (`enumCodeValue`)。
#[cfg(target_os = "macos")]
fn is_login_item_launch(event: Option<&objc2_foundation::NSAppleEventDescriptor>) -> bool {
    use objc2_core_services::{keyAELaunchedAsLogInItem, keyAEPropData};
    let reason = event
        .and_then(|event| event.paramDescriptorForKeyword(keyAEPropData))
        .map(|reason| reason.enumCodeValue());
    // 起動の経路ごとに付く理由は文書に無いので、ログで見られるようにする。
    let shown = reason.map(|code| String::from_utf8_lossy(&code.to_be_bytes()).into_owned());
    tracing::info!(reason = ?shown, "launch reason");
    reason == Some(keyAELaunchedAsLogInItem)
}

/// 表示言語で文言が変わる項目。選び直したときに、まとめて書き換える。
struct LabeledItems {
    open: MenuItem,
    manual: MenuItem,
    quit: MenuItem,
    language: Submenu,
    system_language: CheckMenuItem,
}

impl LabeledItems {
    fn show(&self, locale: TrayLocale) {
        self.open.set_text(locale.open_label());
        self.manual.set_text(locale.manual_label());
        self.quit.set_text(locale.quit_label());
        self.language.set_text(locale.language_label());
        self.system_language
            .set_text(locale.system_language_label());
    }
}

/// `old` のサブメニューを、文言を `text` にした同じ中身のものに差し替える。差し替えられなければ None (古いまま残る)。
///
/// FIX: muda の GTK 版は、サブメニューの文言を `set_text` で書き換えない (muda 0.22.2)。サブメニューの項目は、
/// アイコンを並べる箱の中にラベルを持ち、`set_text` は項目自身のラベルしか書き換えないため。
/// 作ってから付けると、その時の文言で出る。
#[cfg(target_os = "linux")]
fn replace_submenu(
    menu: &Menu,
    old: &Submenu,
    text: &str,
    children: &[&dyn IsMenuItem],
) -> Option<Submenu> {
    let position = menu.items().iter().position(|item| item.id() == old.id())?;
    let new = Submenu::with_items(text, true, children).ok()?;
    // 先に新しいものを入れてから古いものを外す。途中で失敗しても、言語の項目がメニューから消えないように。
    menu.insert(&new, position).ok()?;
    if menu.remove(old).is_err() {
        let _ = menu.remove(&new);
        return None;
    }
    Some(new)
}

/// 表示言語のメニューの項目と、それぞれで選ぶ言語。
fn language_choices<'a>(
    system: &'a CheckMenuItem,
    ja: &'a CheckMenuItem,
    en: &'a CheckMenuItem,
) -> [(&'a CheckMenuItem, TrayLanguage); 3] {
    [
        (system, TrayLanguage::System),
        (ja, TrayLanguage::Ja),
        (en, TrayLanguage::En),
    ]
}

/// 選んでいる表示言語にだけチェックを付ける。
fn show_language(language: TrayLanguage, choices: [(&CheckMenuItem, TrayLanguage); 3]) {
    for (item, value) in choices {
        item.set_checked(value == language);
    }
}

/// 終わる前に、選んだ表示言語を書き終え、サーバーを止めきる。選んだ直後に終わっても、選んだものを残すため。
fn shut_down(saver: &mut Option<LanguageSaver>, server: &mut Option<Running>) {
    if let Some(saver) = saver.take() {
        saver.finish();
    }
    if let Some(server) = server.take() {
        server.stop();
    }
}

/// 選んだ表示言語を `config.toml` に書くスレッド。ファイルの読み書きでイベントループ (メインスレッド) を
/// 止めないよう、別スレッドで書く。書けなくても、今動いている間のメニューは選んだ言語のままにする。
/// 1つのスレッドが届いた順に書き、溜まっていれば最後のものだけを書くので、ファイルは最後に選んだものになる。
struct LanguageSaver {
    sender: mpsc::Sender<TrayLanguage>,
    handle: std::thread::JoinHandle<()>,
}

impl LanguageSaver {
    fn spawn(path: PathBuf) -> Self {
        let (sender, receiver) = mpsc::channel::<TrayLanguage>();
        let handle = std::thread::spawn(move || {
            while let Ok(mut language) = receiver.recv() {
                while let Ok(next) = receiver.try_recv() {
                    language = next;
                }
                if let Err(err) = config::write_tray_language(&path, language) {
                    tracing::warn!(error = %err, "failed to save the tray language");
                }
            }
        });
        Self { sender, handle }
    }

    fn save(&self, language: TrayLanguage) {
        let _ = self.sender.send(language);
    }

    /// 頼んだ分を書き終えるまで待つ。
    fn finish(self) {
        drop(self.sender);
        let _ = self.handle.join();
    }
}

/// 「ログイン時に起動」を出していて (`shown`)、読み直しや切り替えの途中 (`busy`) でなければ、読み直しを始める。
fn reread_login_state(shown: bool, busy: &mut bool, proxy: &EventLoopProxy<UserEvent>) {
    if shown && !*busy {
        *busy = true;
        spawn_login_task(proxy.clone(), None);
    }
}

/// SIGTERM か SIGHUP が届くまで待つ。受けられなければ (登録に失敗したら) 戻らない。
#[cfg(target_os = "linux")]
fn wait_for_terminate_signal() {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        tracing::warn!("failed to listen for shutdown signals");
        // park は理由なく戻ることがあるので、戻っても待ち続ける。
        loop {
            std::thread::park();
        }
    };
    rt.block_on(async {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut terminate), Ok(mut hangup)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::hangup()),
        ) else {
            tracing::warn!("failed to listen for shutdown signals");
            return std::future::pending().await;
        };
        tokio::select! {
            _ = terminate.recv() => {}
            _ = hangup.recv() => {}
        }
    });
}

/// 別スレッドで、`change` があれば OS に反映してから状態を読み直し、結果をイベントループへ送る。
fn spawn_login_task(proxy: EventLoopProxy<UserEvent>, change: Option<bool>) {
    std::thread::spawn(move || {
        if let Some(on) = change
            && let Err(err) = login_item::set(on)
        {
            tracing::warn!(error = %err, "failed to change the login item");
        }
        let _ = proxy.send_event(UserEvent::LoginState(read_login_state()));
    });
}

/// アクセシビリティから押されたときに、読み終わるのを待ってメインスレッドを止めておく上限。
/// 間に合わないのは OS が詰まっているときだけで、そのときにメニューを長く待たせない。
#[cfg(target_os = "macos")]
const PRESS_READ_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// アクセシビリティから押されたときに、メニューを開く前に「ログイン時に起動」を OS から読んで見せる。
/// 押す操作はポインタを通らず、載せたときの読み直しが起きないため。
/// メニューを開いている間はイベントループが止まるので、`PRESS_READ_WAIT` まではここで待って項目に入れる。
/// 間に合わなければ前の状態のまま開き、結果は捨てる。メニューを開いている間に届いた結果で項目を変えると、
/// 利用者が押して変わったチェックを上書きするため。
/// 切り替えの途中 (押せない間) は、途中の状態を見せないよう読まない。
/// 変えるのは項目の見た目だけで、イベントループの `login_state` は次の読み直しで揃う。
#[cfg(target_os = "macos")]
fn reread_before_press(item: Option<CheckMenuItem>, locale: Rc<Cell<TrayLocale>>) -> Box<dyn Fn()> {
    Box::new(move || {
        let Some(item) = item.as_ref().filter(|item| item.is_enabled()) else {
            tracing::info!("opened the menu without reading the login item");
            return;
        };
        let (sender, receiver) = mpsc::channel();
        let started = std::time::Instant::now();
        std::thread::spawn(move || {
            let state = read_login_state();
            // 待つ側がもう諦めていた。かかった時間と読めた状態は、待ちの長さを見直す材料になる。
            if sender.send(state).is_err() {
                tracing::warn!(
                    elapsed_ms = started.elapsed().as_millis(),
                    ?state,
                    "finished reading the login item after the menu opened"
                );
            }
        });
        match receiver.recv_timeout(PRESS_READ_WAIT) {
            Ok(Some(state)) => {
                tracing::info!(
                    ?state,
                    elapsed_ms = started.elapsed().as_millis(),
                    "read the login item before opening the menu"
                );
                show_login_state(item, state, locale.get());
            }
            // 読めなかった理由は `read_login_state` がログに出す。
            Ok(None) => {}
            Err(error) => tracing::warn!(
                %error,
                wait_ms = PRESS_READ_WAIT.as_millis(),
                "opened the menu with the previous login item state"
            ),
        }
    })
}

/// OS から「ログイン時に起動」を読む。読めなければ `None`。
fn read_login_state() -> Option<login_item::State> {
    login_item::state()
        .inspect_err(|err| tracing::warn!(error = %err, "failed to read the login item"))
        .ok()
}

/// 状態を、メニューの項目に反映する。
fn show_login_state(item: &CheckMenuItem, state: login_item::State, locale: TrayLocale) {
    item.set_text(locale.login_item_label(state));
    item.set_enabled(state.changeable());
    item.set_checked(state.checked());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 続けて選んでも最後に選んだものが残り、`finish` は書き終えるまで待つ。
    #[test]
    fn language_saver_writes_the_last_choice_before_finishing() {
        let dir = crate::test_support::TempDir::new("language-saver");
        let path = dir.join("config.toml");

        let saver = LanguageSaver::spawn(path.clone());
        saver.save(TrayLanguage::En);
        saver.save(TrayLanguage::System);
        saver.save(TrayLanguage::Ja);
        saver.finish();

        let text = std::fs::read_to_string(&path).expect("書かれているはず");
        let config: weblav::config::Config = toml::from_str(&text).expect("設定を読めるはず");
        assert_eq!(config.tray.language, TrayLanguage::Ja);
    }

    /// 起動の理由が無い起動 (`open`・Finder) と、ほかの理由での起動 (Dock など) を、
    /// ログイン項目からの起動と取り違えない。理由を読めずに例外を出すと、起動の途中で
    /// イベントループが止まり、アプリが応えなくなる。
    #[cfg(target_os = "macos")]
    #[test]
    fn is_login_item_launch_reads_only_the_login_item_reason() {
        use objc2_core_services::{
            kAECoreSuite, kAnyTransactionID, kAutoGenerateReturnID, keyAELaunchedAsLogInItem,
            keyAELaunchedAsServiceItem, keyAEPropData,
        };
        use objc2_foundation::NSAppleEventDescriptor;
        // kAEOpenApplication (AppleEvents の feature は CoreFoundation の部品まで引き込むので使わない)
        let open_application = u32::from_be_bytes(*b"oapp");

        let open_event = || {
            NSAppleEventDescriptor::appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
                kAECoreSuite,
                open_application,
                None,
                kAutoGenerateReturnID as _,
                kAnyTransactionID as _,
            )
        };
        let with_reason = |reason: &NSAppleEventDescriptor| {
            let event = open_event();
            event.setParamDescriptor_forKeyword(reason, keyAEPropData);
            event
        };

        let login_item = with_reason(&NSAppleEventDescriptor::descriptorWithEnumCode(
            keyAELaunchedAsLogInItem,
        ));
        assert!(is_login_item_launch(Some(&login_item)));

        let service_item = with_reason(&NSAppleEventDescriptor::descriptorWithEnumCode(
            keyAELaunchedAsServiceItem,
        ));
        assert!(!is_login_item_launch(Some(&service_item)));
        let number = with_reason(&NSAppleEventDescriptor::descriptorWithInt32(1));
        assert!(!is_login_item_launch(Some(&number)));
        assert!(!is_login_item_launch(Some(&open_event())));
        assert!(!is_login_item_launch(None));
    }
}
