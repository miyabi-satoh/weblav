//! トレイ。サーバーを同じプロセスで動かし、「終了」で一緒に止める。

use std::sync::{Arc, mpsc};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tracing_appender::non_blocking::WorkerGuard;
use tray_icon::TrayIconEvent;

use tray_icon::menu::MenuEvent;
use weblav::computer::AppRequest;
#[cfg(not(target_os = "linux"))]
use weblav::folder_picker::PickRequest;
use weblav::folder_picker::PickRequests;
use weblav::server::{Running, ServerExited};

use super::controls::{Controls, Pressed};
use super::window_set::{Flow, WindowMessage, WindowSet};
use super::{TRAY_TOOLTIP, build_tray, detach_console, login_item, restart};

pub(super) enum UserEvent {
    Tray(TrayIconEvent),
    Menu(MenuEvent),
    // アプリのウィンドウへの頼み。
    Window(WindowMessage),
    // サーバーからの頼み (→ weblav::computer)。
    App(AppRequest),
    // サーバーが自分で落ちた。
    ServerExited,
    // 「ログイン時に起動」の読み直しの結果。読めなければ `None`。
    LoginState(Option<login_item::State>),
    // メニューを開いた後に届いた読み直しの結果と、開いたときに出していたチェック (→ `Controls::late_login_item_read`)。
    #[cfg(target_os = "macos")]
    LateLoginState {
        state: login_item::State,
        shown: bool,
    },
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
/// `app_requests` は、サーバーからの、ウィンドウの操作とこのコンピューターの設定の頼み。
/// `background` は、ウィンドウを開かずに起動するよう言われたか (ログイン時の自動起動など)。
pub fn run(
    server: Running,
    exited: ServerExited,
    pick_requests: PickRequests,
    app_requests: mpsc::Receiver<AppRequest>,
    background: bool,
) {
    // システムトレイに常駐するモード。ターミナルから起動された場合でもそのターミナルは
    // 巻き込まず、このプロセスだけをコンソールから切り離す。
    detach_console();
    #[cfg(windows)]
    login_item::register_restart_after_update();

    let addr = server.addr;
    let open_window_on_launch = server.open_window_on_launch && !background;
    let restart_path = server.restart_path.clone();
    let window_before_restart = restart::take_window_state(&restart_path);
    let window_keys = server
        .owner
        .as_ref()
        .expect("the tray requires owner mode")
        .keys
        .clone();
    let webview_dir = server.webview_dir.clone();
    let window_place_path = server.window_place_path.clone();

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
        for request in app_requests {
            if proxy.send_event(UserEvent::App(request)).is_err() {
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

    let window_proxy = event_loop.create_proxy();
    let mut controls = Controls::new(&server, window_proxy.clone());
    let mut windows = WindowSet::new(
        addr,
        window_keys,
        webview_dir,
        window_place_path,
        window_proxy.clone(),
    );
    let mut server = Some(server);
    // tray_icon はメインスレッドかつイベントループ稼働中に作る必要があるため、
    // NewEvents(Init) を待ってから生成する。
    // Drop されるとアイコンが消えるため、イベントループの外に出るまで保持し続ける。
    let mut _tray_icon = None;

    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::NewEvents(StartCause::Init) => {
                #[cfg(target_os = "macos")]
                install_terminate_hook(window_proxy.clone());
                match build_tray(controls.build_menu(), TRAY_TOOLTIP) {
                    Ok(tray) => {
                        #[cfg(target_os = "macos")]
                        super::press::open_menu_on_press(&tray, controls.before_press());
                        _tray_icon = Some(tray);
                    }
                    // トレイにある操作は、どれもウィンドウの中からできるので、止めずに続ける。
                    Err(error) => tracing::error!(%error, "failed to show the tray icon"),
                }
                if window_before_restart
                    .unwrap_or_else(|| open_window_on_launch && !launched_at_login())
                {
                    windows.show(target, controls.locale());
                }
            }
            // OS の設定で変えられていることがあるので、メニューを開く前 (ポインタを載せた・押した) に読み直す。
            // 押したときの知らせはメニューが出た後に届くこともあるので、載せたときにも読む。
            // アクセシビリティから押されたときは、`reread_before_press` が読む。
            Event::UserEvent(UserEvent::Tray(
                TrayIconEvent::Enter { .. } | TrayIconEvent::Click { .. },
            )) => controls.reread_login_item(),
            Event::UserEvent(UserEvent::LoginState(read)) => {
                if controls.login_item_read(read) {
                    windows.settings_changed();
                }
            }
            #[cfg(target_os = "macos")]
            Event::UserEvent(UserEvent::LateLoginState { state, shown }) => {
                if controls.late_login_item_read(state, shown) {
                    windows.settings_changed();
                }
            }
            Event::UserEvent(UserEvent::Window(message)) => {
                let flow = windows.handle(message, target, controls.locale());
                if flow != Flow::Continue {
                    // `tao`は`ControlFlow::Exit`をセットすると事実上即座にプロセスを終了させる
                    // ため、先にサーバーを止めきっておかないと graceful shutdown が完走しない。
                    let log_guard = shut_down(&mut controls, &mut server);
                    if let Flow::Restart { window_open } = flow {
                        // Windows は、同じ GUID のアイコンを1つしか出せない (→ `TRAY_ICON_GUID`)。
                        _tray_icon = None;
                        restart::launch(controls.locale(), window_open, &restart_path);
                    }
                    drop(log_guard);
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::UserEvent(UserEvent::App(request)) => match request {
                AppRequest::ShowWindow(token) => {
                    send_window(&window_proxy, WindowMessage::Show(token));
                }
                AppRequest::Quit => {
                    tracing::info!("quit requested from the window");
                    send_window(&window_proxy, WindowMessage::QuitRequested(false));
                }
                AppRequest::Restart => {
                    tracing::info!("restart requested from the window");
                    send_window(&window_proxy, WindowMessage::RestartRequested);
                }
                AppRequest::PortSettled => {
                    controls.port_settled();
                    windows.settings_changed();
                }
                AppRequest::PortMoved { configured, actual } => {
                    controls.port_moved(configured, actual);
                    windows.settings_changed();
                }
                AppRequest::Settings(change, reply) => {
                    if controls.change(change, reply) {
                        windows.settings_changed();
                    }
                }
            },
            // Dock のアイコンを押したとき・動いている WebLAV を Finder などからもう一度開いたとき。
            #[cfg(target_os = "macos")]
            Event::Reopen { .. } => windows.show(target, controls.locale()),
            Event::WindowEvent {
                window_id,
                ref event,
                ..
            } => windows.window_event(window_id, event),
            // Windows のサインアウト・シャットダウンのとき。
            // tao はこのイベントを送った直後にプロセスを終えるので、ここでサーバーを止めきる。
            Event::LoopDestroyed => {
                // Windows は、消さずに終わったアイコンを触るまで残す。Store の更新で閉じられたときに残すと、
                // 起動し直した後に、押せないアイコンが並ぶ。
                _tray_icon = None;
                close_and_shut_down(&mut windows, &mut controls, &mut server);
            }
            // 窓を閉じるまでイベントループは止まる。窓はモーダルで、閉じるまでほかの操作を受けないため。
            #[cfg(not(target_os = "linux"))]
            Event::UserEvent(UserEvent::PickFolder(request)) => request.serve(),
            #[cfg(target_os = "linux")]
            Event::UserEvent(UserEvent::Terminate) => {
                tracing::info!("shutdown signal received");
                close_and_shut_down(&mut windows, &mut controls, &mut server);
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::ServerExited) => {
                tracing::error!("the server stopped unexpectedly");
                close_and_shut_down(&mut windows, &mut controls, &mut server);
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::Menu(event)) => match controls.press(&event.id) {
                Pressed::Open => windows.show(target, controls.locale()),
                Pressed::Manual => windows.open_manual(target, controls.locale()),
                Pressed::Quit => {
                    tracing::info!("quit menu item selected");
                    send_window(&window_proxy, WindowMessage::QuitRequested(false));
                }
                Pressed::Restart => {
                    tracing::info!("restart menu item selected");
                    send_window(&window_proxy, WindowMessage::RestartRequested);
                }
                Pressed::SettingsChanged => windows.settings_changed(),
                Pressed::Done => {}
                #[cfg(target_os = "macos")]
                Pressed::Action(action) => {
                    send_window(&window_proxy, WindowMessage::Action(None, action));
                }
            },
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

/// 終わる前に、選んだ設定を書き終え、サーバーを止めきる。
/// 返したものを drop すると、ログを書き出す (→ `Running::stop`)。
fn shut_down(controls: &mut Controls, server: &mut Option<Running>) -> Option<WorkerGuard> {
    controls.finish();
    server.take().map(Running::stop)
}

/// ウィンドウを閉じてから `shut_down` する。
fn close_and_shut_down(
    windows: &mut WindowSet,
    controls: &mut Controls,
    server: &mut Option<Running>,
) {
    windows.clear();
    drop(shut_down(controls, server));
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

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    /// 起動の理由が無い起動 (`open`・Finder) と、ほかの理由での起動 (Dock など) を、
    /// ログイン項目からの起動と取り違えない。理由を読めずに例外を出すと、起動の途中で
    /// イベントループが止まり、アプリが応えなくなる。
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
