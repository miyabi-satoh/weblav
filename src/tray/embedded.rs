//! トレイ。サーバーを同じプロセスで動かし、「終了する」で一緒に止める。

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tray_icon::TrayIconEvent;

use tray_icon::menu::{
    CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use weblav::config::{self, TrayLanguage};
use weblav::folder_picker::{PickRequest, PickRequests};
use weblav::server::{Running, ServerExited};

use super::{
    ENGLISH_LABEL, JAPANESE_LABEL, TRAY_TOOLTIP, TrayLocale, browser_origin, build_tray,
    detach_console, login_item, open_addr, resolve_locale,
};
#[cfg(not(target_os = "macos"))]
use super::{POLL_INTERVAL, POLL_TIMEOUT, setup};

enum UserEvent {
    Tray(TrayIconEvent),
    Menu(MenuEvent),
    // セットアップが要るか (管理者がまだいないか)。
    #[cfg(not(target_os = "macos"))]
    Setup(bool),
    #[cfg(target_os = "macos")]
    WindowLogin(tao::window::WindowId, String),
    #[cfg(target_os = "macos")]
    LeaveResult(u64, bool),
    #[cfg(target_os = "macos")]
    DownloadFinished(tao::window::WindowId, PathBuf, bool),
    #[cfg(target_os = "macos")]
    OpenExtraWindow(String),
    #[cfg(target_os = "macos")]
    QuitRequested(bool),
    // ページを出さないまま (ダウンロードだけで) 用の済んだ追加のウィンドウを閉じる。
    #[cfg(target_os = "macos")]
    CloseExtraWindow(tao::window::WindowId),
    // サーバーが自分で落ちた。
    ServerExited,
    // 「ログイン時に起動」の読み直しの結果。読めなければ `None`。
    LoginState(Option<login_item::State>),
    // フォルダー選択の窓を開く頼み (→ weblav::folder_picker)。
    PickFolder(PickRequest),
}

/// 起動済みのサーバーを受け取り、トレイを出す。
///
/// `tao` のイベントループ(`event_loop.run`)は正常終了時も `-> !` で戻ってこない。
/// そのため `server` の所有権をイベントループに移し、終了時に止める。
/// `pick_requests` は、サーバーからのフォルダー選択の窓を開く頼み。メインスレッドで開く。
pub fn run(server: Running, exited: ServerExited, pick_requests: PickRequests) {
    // システムトレイに常駐するモード。ターミナルから起動された場合でもそのターミナルは
    // 巻き込まず、このプロセスだけをコンソールから切り離す。
    detach_console();
    #[cfg(windows)]
    login_item::register_restart_after_update();

    let addr = server.addr;
    let configured = server.configured;
    let open_setup_on_launch = server.open_setup_on_launch;
    #[cfg(target_os = "macos")]
    let window_keys = server
        .owner
        .as_ref()
        .expect("macOS tray requires owner mode")
        .keys
        .clone();
    let mut language = server.tray_language;
    let mut saver = Some(LanguageSaver::spawn(server.config_path.clone()));
    let mut server = Some(server);

    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    // FIX: tao は起動時に、指定が無ければ Dock に出る形 (`Regular`) にし、Info.plist の `LSUIElement` を上書きする
    // (tao 0.37.2)。ウィンドウを開くまではメニューバーだけに出す (→ `app_window::activate`)。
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
    MenuEvent::set_event_handler(Some(move |event| {
        let _ = proxy.send_event(UserEvent::Menu(event));
    }));

    // 管理者がまだいないかを定期的に確かめる。セットアップが済めばメニューから消し、
    // DB を作り直したときは出し直す。
    let poll_addr = open_addr(addr);
    #[cfg(not(target_os = "macos"))]
    {
        let proxy = event_loop.create_proxy();
        std::thread::spawn(move || {
            let mut open_setup_now = open_setup_on_launch;
            loop {
                let required = setup::required(poll_addr, POLL_TIMEOUT);
                // 入れた直後に起動しても窓は出ず、Windows 11 は新しいアイコンを「^」の中に隠すので、
                // 何も起きないように見える。起動したときに管理者がまだいなければ、セットアップの画面を開く。
                if open_setup_now && required {
                    let _ = open::that_detached(setup::url(poll_addr, POLL_TIMEOUT));
                }
                open_setup_now = false;
                // イベントループが終わっていれば送れない。そのときはこのスレッドも終える。
                if proxy.send_event(UserEvent::Setup(required)).is_err() {
                    break;
                }
                std::thread::sleep(POLL_INTERVAL);
            }
        });
    }

    // サーバーが自分で落ちたら、トレイを閉じてプロセスを終える。
    let proxy = event_loop.create_proxy();
    std::thread::spawn(move || {
        exited.wait();
        let _ = proxy.send_event(UserEvent::ServerExited);
    });

    let proxy = event_loop.create_proxy();
    pick_requests.forward(move |request| proxy.send_event(UserEvent::PickFolder(request)).is_ok());

    // macOS でアクセシビリティから押されたときの読み直し (`reread_before_press`) からも、今の言語を引く。
    let locale = Rc::new(Cell::new(resolve_locale(language)));
    // 書き換えるのは Linux だけ (サブメニューの差し替え。`replace_submenu`)。
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut items = LabeledItems {
        setup: MenuItem::new("", true, None),
        #[cfg(target_os = "macos")]
        app_open: MenuItem::new("", true, None),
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
    let mut login_busy = login_item.is_some();
    if login_busy {
        spawn_login_task(login_proxy.clone(), None);
    }
    // 最初の問い合わせが返るまでは出さない。
    #[cfg_attr(target_os = "macos", allow(unused_mut))]
    let mut setup_shown = false;

    // tray_icon はメインスレッドかつイベントループ稼働中に作る必要があるため、
    // NewEvents(Init) を待ってから生成する。
    // Drop されるとアイコンが消えるため、イベントループの外に出るまで保持し続ける。
    let mut _tray_icon = None;
    // 「セットアップ」を差し込む・取り除くために持っておく。
    #[cfg(not(target_os = "macos"))]
    let mut menu: Option<Menu> = None;

    #[cfg(target_os = "macos")]
    let mut app_window = None;
    #[cfg(target_os = "macos")]
    let mut extra_windows = Vec::new();
    #[cfg(target_os = "macos")]
    let mut retired_windows = Vec::new();
    #[cfg(target_os = "macos")]
    let mut focused = None;
    #[cfg(target_os = "macos")]
    let mut pending_leave: Option<PendingLeave> = None;
    #[cfg(target_os = "macos")]
    let mut leave_token = 0u64;
    #[cfg(target_os = "macos")]
    let mut quit_blocked = None;
    #[cfg(target_os = "macos")]
    let mut terminate_pending = false;
    // ウィンドウが前にあるときのアプリのメニュー (macOS だけ)。
    #[cfg(target_os = "macos")]
    let mut _app_menu: Option<AppMenu> = None;
    #[cfg(not(target_os = "macos"))]
    let _app_menu: Option<AppMenu> = None;
    #[cfg(target_os = "macos")]
    let window_proxy = event_loop.create_proxy();

    event_loop.run(move |event, _target, control_flow| {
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
                    _app_menu = Some(super::app_window::install_menu(locale.get()));
                    append(&items.app_open);
                }
                // 問い合わせが Init より先に返っていることもある。
                if cfg!(not(target_os = "macos")) && setup_shown {
                    append(&items.setup);
                }
                #[cfg(not(target_os = "macos"))]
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
                #[cfg(not(target_os = "macos"))]
                {
                    menu = Some(root);
                }
                #[cfg(target_os = "macos")]
                if open_setup_on_launch && !launched_as_login_item() {
                    open_window(
                        &mut app_window,
                        _target,
                        poll_addr,
                        &window_keys,
                        &window_proxy,
                        "/",
                    );
                }
            }
            // OS の設定で変えられていることがあるので、メニューを開く前 (ポインタを載せた・押した) に読み直す。
            // 押したときの知らせはメニューが出た後に届くこともあるので、載せたときにも読む。
            // アクセシビリティから押されたときは、`reread_before_press` が読む。
            Event::UserEvent(UserEvent::Tray(
                TrayIconEvent::Enter { .. } | TrayIconEvent::Click { .. },
            )) if login_item.is_some() && !login_busy => {
                login_busy = true;
                spawn_login_task(login_proxy.clone(), None);
            }
            Event::UserEvent(UserEvent::LoginState(read)) => {
                login_busy = false;
                if let (Some(item), Some(state)) = (&login_item, &mut login_state) {
                    if let Some(read) = read {
                        *state = read;
                    }
                    show_login_state(item, *state, locale.get());
                }
            }
            #[cfg(not(target_os = "macos"))]
            Event::UserEvent(UserEvent::Setup(required)) if required != setup_shown => {
                setup_shown = required;
                if let Some(menu) = &menu {
                    if required {
                        // 「セットアップ」は、ポートの知らせとその区切りの後ろ。
                        let position = if port_moved_item.is_some() { 2 } else { 0 };
                        #[cfg(target_os = "macos")]
                        let position = position + 1;
                        let _ = menu.insert(&items.setup, position);
                    } else {
                        let _ = menu.remove(&items.setup);
                    }
                }
            }
            #[cfg(target_os = "macos")]
            Event::UserEvent(UserEvent::WindowLogin(id, next)) => {
                if let Some(window) = extra_windows
                    .iter()
                    .find(|window: &&super::app_window::AppWindow| window.id() == id)
                {
                    if let Some(url) = window_login_url(poll_addr, &window_keys, &next) {
                        window.load_url(url.as_str());
                    }
                } else if app_window
                    .as_ref()
                    .is_some_and(|window: &super::app_window::AppWindow| window.id() == id)
                {
                    open_window(
                        &mut app_window,
                        _target,
                        poll_addr,
                        &window_keys,
                        &window_proxy,
                        &next,
                    );
                }
            }
            #[cfg(target_os = "macos")]
            Event::UserEvent(UserEvent::OpenExtraWindow(url)) => {
                open_extra_window(
                    &app_window,
                    &mut extra_windows,
                    _target,
                    poll_addr,
                    &window_proxy,
                    &url,
                );
            }
            #[cfg(target_os = "macos")]
            Event::UserEvent(UserEvent::CloseExtraWindow(id)) => {
                super::app_window::AppWindow::retire(
                    &mut app_window,
                    &mut extra_windows,
                    &mut retired_windows,
                    id,
                );
            }
            #[cfg(target_os = "macos")]
            Event::UserEvent(UserEvent::LeaveResult(token, blocked)) => {
                if pending_leave
                    .as_ref()
                    .is_some_and(|pending| pending.token == token)
                {
                    let mut pending = pending_leave.take().expect("pending leave exists");
                    let id = pending.current;
                    let quitting = matches!(pending.action, super::app_window::LeaveAction::Quit);
                    if quitting && blocked && quit_blocked.is_none() {
                        quit_blocked = Some(id);
                    }
                    if quitting && !pending.remaining.is_empty() {
                        start_leave(
                            &mut pending_leave,
                            &mut leave_token,
                            pending.action,
                            std::mem::take(&mut pending.remaining),
                            &app_window,
                            &extra_windows,
                            &window_proxy,
                        );
                    } else {
                        let confirm_id = if quitting {
                            quit_blocked.take()
                        } else if blocked {
                            Some(id)
                        } else {
                            None
                        };
                        let window = confirm_id.and_then(|id| {
                            app_window
                                .iter()
                                .chain(extra_windows.iter())
                                .find(|window| window.id() == id)
                        });
                        // 終了すると、閉じた後もダウンロードを続けているウィンドウのものまで止まる
                        let downloading = quitting
                            && app_window
                                .iter()
                                .chain(extra_windows.iter())
                                .chain(retired_windows.iter())
                                .any(|window| window.downloading());
                        // ADR: ダウンロードのためだけに確かめるときは、前に出ているウィンドウがあればその上に出す。
                        // 無ければどのウィンドウにも付けない (付けたウィンドウは戻して前に出すので、関係の無いウィンドウを出さないため)
                        let parent = window.or_else(|| {
                            app_window
                                .iter()
                                .chain(extra_windows.iter())
                                .find(|window| Some(window.id()) == focused)
                        });
                        let canceled = (window.is_some() || downloading)
                            && !super::app_window::AppWindow::confirm_leave(
                                parent,
                                pending.action,
                                locale.get(),
                                downloading,
                            );
                        if canceled && quitting && terminate_pending {
                            terminate_pending = false;
                            reply_terminate(false);
                        }
                        if !canceled {
                            match pending.action {
                                super::app_window::LeaveAction::Close => {
                                    super::app_window::AppWindow::retire(
                                        &mut app_window,
                                        &mut extra_windows,
                                        &mut retired_windows,
                                        id,
                                    )
                                }
                                super::app_window::LeaveAction::Reload => {
                                    if let Some(window) = app_window
                                        .iter()
                                        .chain(extra_windows.iter())
                                        .find(|window| window.id() == id)
                                    {
                                        window.script("location.reload()");
                                    }
                                }
                                super::app_window::LeaveAction::Quit => {
                                    drop_windows(
                                        &mut app_window,
                                        &mut extra_windows,
                                        &mut retired_windows,
                                    );
                                    if terminate_pending {
                                        terminate_pending = false;
                                        reply_terminate(true);
                                    } else {
                                        shut_down(&mut saver, &mut server);
                                        *control_flow = ControlFlow::Exit;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            #[cfg(target_os = "macos")]
            Event::UserEvent(UserEvent::DownloadFinished(id, path, success)) => {
                if success {
                    use objc2_foundation::{NSDistributedNotificationCenter, NSString};
                    let name = NSString::from_str("com.apple.DownloadFileFinished");
                    let file = NSString::from_str(&path.to_string_lossy());
                    // SAFETY: 通知名と保存先は有効な NSString。
                    unsafe {
                        NSDistributedNotificationCenter::defaultCenter()
                            .postNotificationName_object(&name, Some(&file));
                    }
                } else {
                    let ja = locale.get() == TrayLocale::Ja;
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    rfd::MessageDialog::new()
                        .set_level(rfd::MessageLevel::Error)
                        .set_title(if ja {
                            "ダウンロードできませんでした"
                        } else {
                            "The download failed"
                        })
                        .set_description(name.as_ref())
                        .show();
                }
                retired_windows.retain(|window: &super::app_window::AppWindow| {
                    window.id() != id || window.downloading()
                });
            }
            // Dock のアイコンを押したとき・動いている WebLAV を Finder などからもう一度開いたとき。
            #[cfg(target_os = "macos")]
            Event::Reopen { .. } => {
                show_window(
                    &mut app_window,
                    _target,
                    poll_addr,
                    &window_keys,
                    &window_proxy,
                );
            }
            #[cfg(target_os = "macos")]
            Event::WindowEvent {
                window_id,
                ref event,
                ..
            } => {
                use tao::event::WindowEvent;
                if matches!(event, WindowEvent::Focused(true)) {
                    focused = Some(window_id);
                }
                if matches!(event, WindowEvent::Focused(false)) && focused == Some(window_id) {
                    focused = None;
                }
                if matches!(event, WindowEvent::CloseRequested) {
                    tracing::info!(window = ?window_id, waiting = pending_leave.is_some(), "app window close requested");
                }
                if matches!(event, WindowEvent::CloseRequested) && pending_leave.is_none() {
                    start_leave(
                        &mut pending_leave,
                        &mut leave_token,
                        super::app_window::LeaveAction::Close,
                        vec![window_id],
                        &app_window,
                        &extra_windows,
                        &window_proxy,
                    );
                }
                if matches!(event, WindowEvent::Destroyed) {
                    super::app_window::AppWindow::handle_event(
                        &mut app_window,
                        &mut extra_windows,
                        window_id,
                        event,
                    );
                }
            }
            // Windows のサインアウト・シャットダウンのとき。
            // tao はこのイベントを送った直後にプロセスを終えるので、ここでサーバーを止めきる。
            Event::LoopDestroyed => {
                #[cfg(target_os = "macos")]
                drop_windows(&mut app_window, &mut extra_windows, &mut retired_windows);
                shut_down(&mut saver, &mut server);
            }
            // 窓を閉じるまでイベントループは止まる。窓はモーダルで、閉じるまでほかの操作を受けないため。
            Event::UserEvent(UserEvent::PickFolder(request)) => request.serve(),
            Event::UserEvent(UserEvent::ServerExited) => {
                tracing::error!("the server stopped unexpectedly");
                #[cfg(target_os = "macos")]
                drop_windows(&mut app_window, &mut extra_windows, &mut retired_windows);
                shut_down(&mut saver, &mut server);
                *control_flow = ControlFlow::Exit;
            }
            #[cfg(target_os = "macos")]
            Event::UserEvent(UserEvent::QuitRequested(from_terminate)) => {
                if pending_leave.is_some() {
                    if from_terminate {
                        reply_terminate(false);
                    }
                } else {
                    let ids = app_window
                        .iter()
                        .chain(extra_windows.iter())
                        .map(|window| window.id())
                        .collect::<Vec<_>>();
                    if ids.is_empty() {
                        let downloading = retired_windows
                            .iter()
                            .any(|window: &super::app_window::AppWindow| window.downloading());
                        let quit = !downloading
                            || super::app_window::AppWindow::confirm_leave(
                                None,
                                super::app_window::LeaveAction::Quit,
                                locale.get(),
                                true,
                            );
                        if quit {
                            drop_windows(&mut app_window, &mut extra_windows, &mut retired_windows);
                        }
                        if from_terminate {
                            reply_terminate(quit);
                        } else if quit {
                            shut_down(&mut saver, &mut server);
                            *control_flow = ControlFlow::Exit;
                        }
                    } else {
                        terminate_pending = from_terminate;
                        start_leave(
                            &mut pending_leave,
                            &mut leave_token,
                            super::app_window::LeaveAction::Quit,
                            ids,
                            &app_window,
                            &extra_windows,
                            &window_proxy,
                        );
                    }
                }
            }
            Event::UserEvent(UserEvent::Menu(event)) => {
                let choices = language_choices(&items.system_language, &ja_item, &en_item);
                if event.id == items.quit.id() || is_app_menu_quit(_app_menu.as_ref(), &event) {
                    tracing::info!("quit menu item selected");
                    // `tao`は`ControlFlow::Exit`をセットすると事実上即座にプロセスを終了させる
                    // ため、先にサーバーを止めきっておかないと graceful shutdown が完走しない。
                    #[cfg(not(target_os = "macos"))]
                    {
                        shut_down(&mut saver, &mut server);
                        *control_flow = ControlFlow::Exit;
                    }
                    #[cfg(target_os = "macos")]
                    let _ = window_proxy.send_event(UserEvent::QuitRequested(false));
                } else if let Some(chosen) = choices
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
                            _app_menu = Some(super::app_window::install_menu(locale.get()));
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
                        if login_item.is_some() && !login_busy {
                            login_busy = true;
                            spawn_login_task(login_proxy.clone(), None);
                        }
                    }
                } else if event.id == items.setup.id() {
                    // トークンの発行はサーバーへの問い合わせなので、イベントループ
                    // (メインスレッド) を止めないよう別スレッドで行う。
                    #[cfg(not(target_os = "macos"))]
                    std::thread::spawn(move || {
                        let _ = open::that_detached(setup::url(poll_addr, POLL_TIMEOUT));
                    });
                } else if let Some(item) = login_item.as_ref().filter(|item| event.id == item.id())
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
                } else if app_menu_action(_app_menu.as_ref(), &event) {
                    #[cfg(target_os = "macos")]
                    if let Some(action) = _app_menu.as_ref().and_then(|menu| menu.action(&event.id))
                    {
                        use super::app_window::BrowserAction;
                        let id = focused
                            .filter(|id| {
                                app_window
                                    .iter()
                                    .chain(extra_windows.iter())
                                    .any(|window| window.id() == *id)
                            })
                            .or_else(|| app_window.as_ref().map(|window| window.id()));
                        if let Some(id) = id {
                            if matches!(action, BrowserAction::Reload) {
                                if pending_leave.is_none() {
                                    start_leave(
                                        &mut pending_leave,
                                        &mut leave_token,
                                        super::app_window::LeaveAction::Reload,
                                        vec![id],
                                        &app_window,
                                        &extra_windows,
                                        &window_proxy,
                                    );
                                }
                            } else if let Some(window) = app_window
                                .iter_mut()
                                .chain(extra_windows.iter_mut())
                                .find(|window| window.id() == id)
                            {
                                match action {
                                    BrowserAction::Back => window.script("history.back()"),
                                    BrowserAction::Forward => window.script("history.forward()"),
                                    BrowserAction::ActualSize => window.zoom(0),
                                    BrowserAction::ZoomIn => window.zoom(1),
                                    BrowserAction::ZoomOut => window.zoom(-1),
                                    BrowserAction::Find(action) => window.find(action),
                                    BrowserAction::Reload => {}
                                }
                            }
                        }
                    }
                } else if cfg!(target_os = "macos") && is_app_open(&items, &event) {
                    #[cfg(target_os = "macos")]
                    show_window(
                        &mut app_window,
                        _target,
                        poll_addr,
                        &window_keys,
                        &window_proxy,
                    );
                } else if is_app_menu_manual(_app_menu.as_ref(), &event) {
                    #[cfg(target_os = "macos")]
                    open_manual(
                        &mut app_window,
                        &mut extra_windows,
                        _target,
                        poll_addr,
                        &window_keys,
                        &window_proxy,
                    );
                } else if event.id == items.open.id() {
                    // `that_detached` も、ランチャーが終わるのを最大 250ms 待つ (open 5.4.5)。
                    // tao のイベントループ (メインスレッド) を止めないよう、別スレッドで開く。
                    std::thread::spawn(move || {
                        let _ = open::that_detached(browser_origin(poll_addr));
                    });
                } else if event.id == items.manual.id() {
                    #[cfg(target_os = "macos")]
                    open_manual(
                        &mut app_window,
                        &mut extra_windows,
                        _target,
                        poll_addr,
                        &window_keys,
                        &window_proxy,
                    );
                    // マニュアルはログインしなくても読める (→ docs/help.md)。
                    #[cfg(not(target_os = "macos"))]
                    std::thread::spawn(move || {
                        let _ = open::that_detached(format!("{}/help", browser_origin(poll_addr)));
                    });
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
    if TERMINATE_PROXY
        .get()
        .is_some_and(|proxy| proxy.send_event(UserEvent::QuitRequested(true)).is_ok())
    {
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
fn reply_terminate(quit: bool) {
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    // SAFETY: AppKit の終了要求に対し、メインスレッドから一度だけ返答する。
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, replyToApplicationShouldTerminate: Bool::new(quit)];
    }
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

#[cfg(target_os = "macos")]
fn drop_windows(
    main: &mut Option<super::app_window::AppWindow>,
    extras: &mut Vec<super::app_window::AppWindow>,
    retired: &mut Vec<super::app_window::AppWindow>,
) {
    *main = None;
    extras.clear();
    retired.clear();
}

#[cfg(target_os = "macos")]
fn open_extra_window(
    main: &Option<super::app_window::AppWindow>,
    extras: &mut Vec<super::app_window::AppWindow>,
    target: &tao::event_loop::EventLoopWindowTarget<UserEvent>,
    addr: std::net::SocketAddr,
    proxy: &EventLoopProxy<UserEvent>,
    url: &str,
) {
    let origin = browser_origin(addr);
    let (redirect, open_new, download_finished) = window_callbacks(proxy);
    let previous = extras.last().or(main.as_ref());
    let proxy = proxy.clone();
    let close = std::sync::Arc::new(move |id| {
        let _ = proxy.send_event(UserEvent::CloseExtraWindow(id));
    });
    if let Some(window) = super::app_window::AppWindow::open_extra(
        target,
        &origin,
        url,
        redirect,
        (open_new, download_finished),
        previous,
        close,
    ) {
        extras.push(window);
    }
}

#[cfg(target_os = "macos")]
fn open_manual(
    main: &mut Option<super::app_window::AppWindow>,
    extras: &mut Vec<super::app_window::AppWindow>,
    target: &tao::event_loop::EventLoopWindowTarget<UserEvent>,
    addr: std::net::SocketAddr,
    keys: &weblav::owner::WindowKeys,
    proxy: &EventLoopProxy<UserEvent>,
) {
    if main.is_some() || !extras.is_empty() {
        open_extra_window(
            main,
            extras,
            target,
            addr,
            proxy,
            &format!("{}/help", browser_origin(addr)),
        );
    } else {
        open_window(main, target, addr, keys, proxy, "/help");
    }
}

/// ウィンドウを前に出す。開いていれば読み込み直さない (入力の途中や、アップロードの途中を消さないため)。
/// 無ければ、鍵でログインしてサイトの先頭を開く。
#[cfg(target_os = "macos")]
fn show_window(
    slot: &mut Option<super::app_window::AppWindow>,
    target: &tao::event_loop::EventLoopWindowTarget<UserEvent>,
    addr: std::net::SocketAddr,
    keys: &weblav::owner::WindowKeys,
    proxy: &EventLoopProxy<UserEvent>,
) {
    if slot.is_some() {
        let origin = browser_origin(addr);
        let (redirect, open_new, download_finished) = window_callbacks(proxy);
        super::app_window::AppWindow::open(
            slot,
            target,
            &origin,
            None,
            redirect,
            (open_new, download_finished),
        );
    } else {
        open_window(slot, target, addr, keys, proxy, "/");
    }
}

/// 新しい鍵でこのコンピューターのユーザーにログインして、ウィンドウで `next` を開く
/// (→ docs/access.md「このコンピューターのユーザー (macOS)」)。開いていれば、そのウィンドウを移す。
#[cfg(target_os = "macos")]
fn open_window(
    slot: &mut Option<super::app_window::AppWindow>,
    target: &tao::event_loop::EventLoopWindowTarget<UserEvent>,
    addr: std::net::SocketAddr,
    keys: &weblav::owner::WindowKeys,
    proxy: &EventLoopProxy<UserEvent>,
    next: &str,
) {
    let Some(url) = window_login_url(addr, keys, next) else {
        return;
    };
    let origin = browser_origin(addr);
    let (redirect, open_new, download_finished) = window_callbacks(proxy);
    super::app_window::AppWindow::open(
        slot,
        target,
        &origin,
        Some(url.as_str()),
        redirect,
        (open_new, download_finished),
    );
}

#[cfg(target_os = "macos")]
type WindowCallback = std::sync::Arc<dyn Fn(String) + Send + Sync>;
#[cfg(target_os = "macos")]
type LoginCallback = std::sync::Arc<dyn Fn(tao::window::WindowId, String) + Send + Sync>;

#[cfg(target_os = "macos")]
type DownloadCallback = std::sync::Arc<dyn Fn(tao::window::WindowId, PathBuf, bool) + Send + Sync>;

#[cfg(target_os = "macos")]
fn window_callbacks(
    proxy: &EventLoopProxy<UserEvent>,
) -> (LoginCallback, WindowCallback, DownloadCallback) {
    let login_proxy = proxy.clone();
    let window_proxy = proxy.clone();
    let download_proxy = proxy.clone();
    (
        std::sync::Arc::new(move |id, next| {
            let _ = login_proxy.send_event(UserEvent::WindowLogin(id, next));
        }),
        std::sync::Arc::new(move |url| {
            let _ = window_proxy.send_event(UserEvent::OpenExtraWindow(url));
        }),
        std::sync::Arc::new(move |id, path, success| {
            let _ = download_proxy.send_event(UserEvent::DownloadFinished(id, path, success));
        }),
    )
}

#[cfg(target_os = "macos")]
fn window_login_url(
    addr: std::net::SocketAddr,
    keys: &weblav::owner::WindowKeys,
    next: &str,
) -> Option<url::Url> {
    let key = keys
        .issue()
        .inspect_err(|error| tracing::error!(%error, "failed to issue window key"))
        .ok()?;
    let mut url = url::Url::parse(&format!("{}/api/v1/auth/window", browser_origin(addr)))
        .expect("valid local origin");
    url.query_pairs_mut()
        .append_pair("key", &key)
        .append_pair("next", next);
    Some(url)
}

#[cfg(target_os = "macos")]
struct PendingLeave {
    token: u64,
    current: tao::window::WindowId,
    remaining: Vec<tao::window::WindowId>,
    action: super::app_window::LeaveAction,
}

#[cfg(target_os = "macos")]
fn start_leave(
    pending: &mut Option<PendingLeave>,
    token: &mut u64,
    action: super::app_window::LeaveAction,
    mut ids: Vec<tao::window::WindowId>,
    main: &Option<super::app_window::AppWindow>,
    extras: &[super::app_window::AppWindow],
    proxy: &EventLoopProxy<UserEvent>,
) {
    let id = ids.remove(0);
    *token += 1;
    let current_token = *token;
    *pending = Some(PendingLeave {
        token: current_token,
        current: id,
        remaining: ids,
        action,
    });
    let callback_proxy = proxy.clone();
    let result = main
        .iter()
        .chain(extras.iter())
        .find(|window| window.id() == id)
        .map(|window| {
            window.check_leave(move |value| {
                let _ = callback_proxy
                    .send_event(UserEvent::LeaveResult(current_token, value == "true"));
            })
        });
    if !matches!(result, Some(Ok(()))) {
        let _ = proxy.send_event(UserEvent::LeaveResult(current_token, false));
        return;
    }
    let timeout_proxy = proxy.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let _ = timeout_proxy.send_event(UserEvent::LeaveResult(current_token, false));
    });
}

#[cfg(target_os = "macos")]
fn app_menu_action(menu: Option<&AppMenu>, event: &MenuEvent) -> bool {
    menu.and_then(|menu| menu.action(&event.id)).is_some()
}
#[cfg(not(target_os = "macos"))]
fn app_menu_action(_: Option<&AppMenu>, _: &MenuEvent) -> bool {
    false
}

/// 表示言語で文言が変わる項目。選び直したときに、まとめて書き換える。
struct LabeledItems {
    #[cfg(target_os = "macos")]
    app_open: MenuItem,
    setup: MenuItem,
    open: MenuItem,
    manual: MenuItem,
    quit: MenuItem,
    language: Submenu,
    system_language: CheckMenuItem,
}

impl LabeledItems {
    fn show(&self, locale: TrayLocale) {
        #[cfg(target_os = "macos")]
        self.app_open.set_text(locale.app_open_label());
        self.setup.set_text(locale.setup_label());
        self.open.set_text(locale.open_label());
        self.manual.set_text(locale.manual_label());
        self.quit.set_text(locale.quit_label());
        self.language.set_text(locale.language_label());
        self.system_language
            .set_text(locale.system_language_label());
    }
}

#[cfg(target_os = "macos")]
type AppMenu = super::app_window::AppMenu;
#[cfg(not(target_os = "macos"))]
type AppMenu = ();

#[cfg(target_os = "macos")]
fn is_app_menu_quit(menu: Option<&AppMenu>, event: &MenuEvent) -> bool {
    menu.is_some_and(|menu| menu.is_quit(&event.id))
}
#[cfg(not(target_os = "macos"))]
fn is_app_menu_quit(_menu: Option<&AppMenu>, _event: &MenuEvent) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn is_app_menu_manual(menu: Option<&AppMenu>, event: &MenuEvent) -> bool {
    menu.is_some_and(|menu| menu.is_manual(&event.id))
}
#[cfg(not(target_os = "macos"))]
fn is_app_menu_manual(_menu: Option<&AppMenu>, _event: &MenuEvent) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn is_app_open(items: &LabeledItems, event: &MenuEvent) -> bool {
    event.id == items.app_open.id()
}
#[cfg(not(target_os = "macos"))]
fn is_app_open(_items: &LabeledItems, _event: &MenuEvent) -> bool {
    false
}

/// `old` のサブメニューを、文言を `text` にした同じ中身のものに差し替える。差し替えられなければ None (古いまま残る)。
///
/// FIX: muda の GTK 版は、サブメニューの文言を `set_text` で書き換えない (muda 0.21.2)。サブメニューの項目は、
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
            return;
        };
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(read_login_state());
        });
        if let Ok(Some(state)) = receiver.recv_timeout(PRESS_READ_WAIT) {
            show_login_state(item, state, locale.get());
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
