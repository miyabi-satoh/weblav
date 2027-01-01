//! サーバー本体の起動と停止。トレイ (`weblav`) と、サーバーだけを動かす `weblav-service` の両方から使う。

use std::fs::File;
use std::io::ErrorKind;
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use tokio::sync::mpsc::UnboundedReceiver;
use tower_sessions::cookie::Key;
use tower_sessions::session_store::ExpiredDeletion;
use tower_sessions_sqlx_store::SqliteStore;
use tracing_appender::non_blocking::WorkerGuard;

use crate::config::{self, AppDirs, Config, TrayLanguage};
use crate::error::error_chain;
use crate::folder_picker::FolderPicker;
use crate::listen::ListenPort;
use crate::{build_app, db, logging, session, single_instance};

/// 停止を指示してから、処理中の応答を待つ上限。動画の再生などで接続が続くと、いつまでも止まらないため。
const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);
/// 停止のとき、DB の接続が返ってくるのを待つ上限。
const POOL_CLOSE_GRACE: Duration = Duration::from_secs(5);
/// 停止のとき、ランタイムに残ったタスクを待つ上限。
const RUNTIME_SHUTDOWN_GRACE: Duration = Duration::from_secs(1);
/// 重ねて起動したとき、動いているほうが止まる途中なら、ロックが外れるのを待つ上限。
/// 止まるまでに掛かりうる長さ (上の3つの合計) に、プロセスが終わるまでの余裕を足した値。
const STOPPING_WAIT: Duration = Duration::from_secs(20);
/// ロックが外れたかを確かめ直す間隔。
const STOPPING_RETRY_INTERVAL: Duration = Duration::from_millis(200);

/// 設定のポートが使えなかったときに、上へずらして試す数。
const PORT_FALLBACK_ATTEMPTS: u16 = 10;

/// 設定のポートが使えなかったときの扱い (→ docs/distribution.md「常駐 (Windows)」)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnPortUnavailable {
    /// 起動に失敗する。開発や e2e で動かすときに、黙って別のポートで動かないように。
    Fail,
    /// 上の番号へずらして起動する。トレイ版で使う。
    TryNext,
}

/// 起動の失敗。呼び出し元 (トレイ・コンソール) ごとに伝え方が違うので、文言だけを返す。
/// ログの初期化より後の失敗は、返す前にログへ書き出し済み。
#[derive(Debug)]
pub struct StartupError {
    pub message: String,
    /// 同じ置き場所を使うサーバーが既に動いていたとき。
    /// トレイは、これがあればエラーを出す代わりに、動いているほうのウィンドウを前に出す。
    /// ログを閉じる手綱を持つので大きい。`Result` の `Err` を小さく保つよう箱に入れる。
    pub already_running: Option<Box<AlreadyRunning>>,
}

/// 既に動いているサーバーの待ち受けのアドレスを知る手掛かり。
#[derive(Debug)]
pub struct AlreadyRunning {
    addr_path: PathBuf,
    /// 設定の待ち受けのアドレス。動いているほうが実際のアドレスをまだ書いていないときに使う。
    pub configured: SocketAddr,
    /// ログの書き出しを止めずに持つ。2つ目の起動は、動いているほうの画面を開いた先をログに残してから、これを drop して書き出す
    /// (`tray::show_running_window` の最後)。
    /// テストで作るときは `None`。
    _log_guard: Option<WorkerGuard>,
}

impl AlreadyRunning {
    /// 動いているほうが書いた、実際の待ち受けのアドレス。ポートをずらして起動していることがある。
    /// 応答できるようになってから書かれるので、起動の途中なら `None`。
    pub fn addr(&self) -> Option<SocketAddr> {
        std::fs::read_to_string(&self.addr_path)
            .ok()?
            .trim()
            .parse()
            .ok()
    }
}

impl StartupError {
    fn new(message: String) -> Self {
        Self {
            message,
            already_running: None,
        }
    }
}

/// 動いているサーバー。`stop` で止める。
pub struct Running {
    /// トレイと共有する WebLAV を実行しているユーザーの設定（docs/access.md「WebLAV を実行しているユーザー」）。
    pub owner: Option<crate::owner::OwnerMode>,
    /// 実際の待ち受けのアドレス。設定のポートが使えずにずらしたときは `configured` と違う。
    pub addr: SocketAddr,
    pub configured: SocketAddr,
    /// `config.toml` の `[tray] open_window_on_launch`。
    pub open_window_on_launch: bool,
    /// `config.toml` の `[tray] language`。
    pub tray_language: TrayLanguage,
    /// `config.toml` の置き場所。トレイかウィンドウで選んだ設定を書く。
    pub config_path: PathBuf,
    /// アプリのウィンドウの WebView のデータの置き場 (`AppDirs::webview_dir`)。
    pub webview_dir: PathBuf,
    /// アプリのウィンドウの大きさ・位置・拡大率を控えるファイル (`AppDirs::window_place_path`)。
    pub window_place_path: PathBuf,
    /// 再起動するとき、次の WebLAV にウィンドウを開くかを渡すファイル (`AppDirs::restart_path`)。
    pub restart_path: PathBuf,
    handle: std::thread::JoinHandle<()>,
    shutdown_tx: tokio::sync::oneshot::Sender<()>,
    log_guard: WorkerGuard,
    /// 実際の待ち受けのアドレスを書いたファイル (→ `AlreadyRunning`)。
    addr_path: PathBuf,
    // 保持しているあいだ二重起動を防ぐ。drop でロックが外れる。
    _instance_lock: File,
}

impl Running {
    /// サーバーに停止を伝え、DB を閉じるまで待つ。
    /// バッファ中のログは、返したものを drop すると書き出す。止めた後のこともログに残すなら、それまで持っておく。
    /// サーバーが既に自分で終わっていても安全に呼べる (停止の通知は無視され、join は即戻る)。
    pub fn stop(self) -> WorkerGuard {
        tracing::info!("stopping server");
        // 止まる途中に重ねて起動されたとき、止まりかけのほうの画面を開かず、止まるのを待って起動し直すための合図
        // (→ `acquire_instance_lock`)。
        remove_addr_file(&self.addr_path);
        let _ = self.shutdown_tx.send(());
        let _ = self.handle.join();
        self.log_guard
    }
}

/// サーバースレッドが終わったことを知らせる受け口。
/// こちらから停止を指示していないのに `wait` が返ったら、サーバーが自分で落ちたということ
/// (`axum::serve` の異常終了など)。呼び出し元 (トレイ・コンソール) は、これを検知して
/// プロセスを終わらせる。コンソールで動かしたときは 0 以外の終了コードで呼び出し元に知らせる (→ docs/distribution.md「常駐 (Windows)」)。
pub struct ServerExited(mpsc::Receiver<()>);

impl ServerExited {
    /// サーバースレッドが終わるまでブロックする。
    pub fn wait(self) {
        let _ = self.0.recv();
    }
}

/// 設定の読み込みからポートの bind までを済ませ、サーバーを動かし始める。
///
/// `folder_picker` は「共有」を選ぶ窓を出す手段 (→ `crate::folder_picker`)。
pub fn start(
    on_port_unavailable: OnPortUnavailable,
    folder_picker: FolderPicker,
) -> Result<(Running, ServerExited), StartupError> {
    start_with_owner(on_port_unavailable, folder_picker, None)
}

pub fn start_with_owner(
    on_port_unavailable: OnPortUnavailable,
    folder_picker: FolderPicker,
    owner: Option<crate::owner::OwnerMode>,
) -> Result<(Running, ServerExited), StartupError> {
    // ログはまだ有効化していない (出力先が設定に依存するため)。ここまでの失敗は
    // ログに残せないので、呼び出し元が伝える。
    let dirs = AppDirs::resolve().map_err(|err| StartupError::new(error_chain(&err)))?;
    let config = Config::load(&dirs).map_err(|err| StartupError::new(error_chain(&err)))?;
    let open_window_on_launch = config.tray.open_window_on_launch;
    let webview_dir = dirs.webview_dir();
    let window_place_path = dirs.window_place_path();
    let restart_path = dirs.restart_path();
    let tray_language = config.tray.language;
    let config_path = dirs.config_path();
    let log_guard = logging::init(&config, &dirs)
        .map_err(|err| StartupError::new(format!("failed to initialize logging: {err}")))?;

    // ここから先の失敗はログにも残す。`log_guard` を drop してから返すので、書き出しは済んでいる。
    let fail = |message: String, log_guard: WorkerGuard| {
        tracing::error!("{message}");
        drop(log_guard);
        StartupError::new(message)
    };

    // `config.toml` を手で置けるよう、無ければ置き場所を作っておく (マニュアルは、メモ帳でここへ保存する手順を案内している)。
    // 作れなくてもサーバーは動くので、止めない。
    if let Err(err) = config::create_owner_only_dir(&dirs.config_dir) {
        tracing::warn!(%err, path = %dirs.config_dir.display(), "failed to create the config directory");
    }

    let addr = config.server.socket_addr();
    tracing::info!(
        version = crate::APP_VERSION,
        bind = %addr,
        config_dir = %dirs.config_dir.display(),
        log_dir = %dirs.log_dir().display(),
        "starting"
    );

    // DB へ同時アクセスさせないよう、DB 接続より前に二重起動を検知する。
    let instance_lock =
        match acquire_instance_lock(&dirs.lock_path(), &dirs.addr_path(), STOPPING_WAIT) {
            Ok(Some(lock)) => lock,
            Ok(None) => {
                tracing::info!("another instance is already running");
                return Err(StartupError {
                    message: "another instance is already running".into(),
                    already_running: Some(Box::new(AlreadyRunning {
                        addr_path: dirs.addr_path(),
                        configured: addr,
                        _log_guard: Some(log_guard),
                    })),
                });
            }
            Err(err) => {
                return Err(fail(
                    format!("failed to acquire single-instance lock: {err}"),
                    log_guard,
                ));
            }
        };

    // 前に動いていたときのものが残っていれば消す。重ねて起動したほうが、古いアドレスを開かないように。
    remove_addr_file(&dirs.addr_path());

    // 設定不備 (secret の base64 長不正等) なら、DB に触れる前に失敗させる。
    let session_key = match session::resolve_key(&config.session, &dirs.session_key_path()) {
        Ok(key) => key,
        Err(err) => return Err(fail(error_chain(&err), log_guard)),
    };

    // DB の準備より先に待ち受けを決める。ずらしたポートを他の端末に案内するため (→ `listen::ListenPort`)。
    // 準備が済むまでに届いた接続は、OS の待ち行列で待つ。
    let listener = match bind(addr, on_port_unavailable) {
        Ok(listener) => listener,
        Err(err) => return Err(fail(error_chain(&err), log_guard)),
    };
    let configured = addr;
    let addr = match listener.local_addr() {
        Ok(actual) => actual,
        Err(err) => {
            return Err(fail(
                format!("failed to read the listening address: {err}"),
                log_guard,
            ));
        }
    };
    if addr != configured {
        tracing::warn!(%configured, %addr, "the configured port was unavailable; listening on another port");
    }

    let addr_path = dirs.addr_path();
    let (ready_tx, ready_rx) = mpsc::channel();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let (exited_tx, exited_rx) = mpsc::channel();
    let handle = spawn(
        listener,
        session_key,
        config,
        dirs,
        folder_picker,
        owner.clone(),
        Lifecycle {
            ready_tx,
            shutdown_rx,
            exited_tx,
        },
    );

    match ready_rx.recv() {
        Ok(Ok(())) => {
            // 重ねて起動したほうが、動いているほうの画面を開くのに読む (→ `AlreadyRunning`)。
            // 応答できるようになってから書くので、ファイルがあることを起動が済んだ合図にも使える
            // (待ち受け自体は DB の準備より前に始まっていて、つながるだけでは見分けられない)。
            // ロックファイルに書かないのは、Windows のロックがほかのプロセスからの読み取りも止めるため。
            if let Err(err) = std::fs::write(&addr_path, addr.to_string()) {
                tracing::warn!(%err, "failed to write the listening address");
            }
            Ok((
                Running {
                    owner,
                    addr,
                    configured,
                    open_window_on_launch,
                    tray_language,
                    config_path,
                    webview_dir,
                    window_place_path,
                    restart_path,
                    handle,
                    shutdown_tx,
                    log_guard,
                    addr_path,
                    _instance_lock: instance_lock,
                },
                ServerExited(exited_rx),
            ))
        }
        Ok(Err(err)) => {
            let _ = handle.join();
            Err(fail(error_chain(err.as_ref()), log_guard))
        }
        Err(_) => {
            let _ = handle.join();
            Err(fail(
                "server thread exited before startup".into(),
                log_guard,
            ))
        }
    }
}

type StartupResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

/// サーバースレッドと呼び出し元のやり取り (→ `spawn`)。
struct Lifecycle {
    /// 起動が成功したか (DB接続からサーバーの組み立てまで) を呼び出し元に伝える。
    ready_tx: mpsc::Sender<StartupResult>,
    /// graceful shutdown の通知を受ける。
    shutdown_rx: tokio::sync::oneshot::Receiver<()>,
    /// スレッドが終わったことを伝える (→ `ServerExited`)。
    exited_tx: mpsc::Sender<()>,
}

/// 起動失敗の本文は起動失敗の表示にそのまま出るので、OS のエラーだけでなく
/// どのアドレスで待ち受けに失敗したかを添える (使用中・予約済みのポートを利用者が直せるように)。
#[derive(Debug, thiserror::Error)]
#[error("failed to listen on {addr}")]
struct BindError {
    addr: SocketAddr,
    source: std::io::Error,
}

/// `addr` で待ち受ける。`TryNext` なら、ポートが使えないときに上の番号を順に試す。
/// すべて使えなければ、設定のポートでの失敗を返す (利用者が直すのはそちらなので)。
fn bind(
    addr: SocketAddr,
    on_port_unavailable: OnPortUnavailable,
) -> Result<TcpListener, BindError> {
    let first_err = match TcpListener::bind(addr) {
        Ok(listener) => return Ok(listener),
        Err(err) => err,
    };
    if on_port_unavailable == OnPortUnavailable::Fail || !port_unavailable(&first_err) {
        return Err(BindError {
            addr,
            source: first_err,
        });
    }
    tracing::warn!(%addr, err = %first_err, "the configured port is unavailable; trying the next ports");
    for port in fallback_ports(addr.port()) {
        let next = SocketAddr::new(addr.ip(), port);
        match TcpListener::bind(next) {
            Ok(listener) => return Ok(listener),
            Err(err) if port_unavailable(&err) => continue,
            Err(err) => {
                return Err(BindError {
                    addr: next,
                    source: err,
                });
            }
        }
    }
    Err(BindError {
        addr,
        source: first_err,
    })
}

/// 設定のポートが使えないときに試す、上の番号。ブラウザーが断るポートは飛ばす。
/// 待ち受けられても、トレイの「開く」やほかの端末からは開けないため。
/// 飛ばした分は数に入れず、試すのは使える番号で `PORT_FALLBACK_ATTEMPTS` 個まで。
fn fallback_ports(port: u16) -> impl Iterator<Item = u16> {
    (1..=u16::MAX)
        .map_while(move |offset| port.checked_add(offset))
        .filter(|port| !crate::api::server_settings::BROWSER_BLOCKED_PORTS.contains(port))
        .take(usize::from(PORT_FALLBACK_ATTEMPTS))
}

/// ほかの番号なら待ち受けられる見込みのある失敗か。使用中のほか、Windows では
/// Hyper-V などが予約した範囲のポートが「アクセス拒否」(10013) になる。
fn port_unavailable(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        ErrorKind::AddrInUse | ErrorKind::PermissionDenied
    )
}

/// 二重起動のロックを取る。ほかのプロセスが持っていれば `Ok(None)`。
///
/// 持っているほうが止まる途中 (「終了」のあと、動画の再生の接続を待っているあいだなど) なら、
/// 止まるのを `wait` まで待って取り直す。そのまま `None` を返すと、重ねて起動したほうは止まりかけのほうの
/// 画面を開いて終え、どちらも動いていない状態が残るため。
/// 止まる途中かは、アドレスのファイルが無いことで見分ける (`Running::stop` が最初に消す)。
/// 起動の途中でもファイルは無いが、そのときは応答できるようになった時点で書かれるので、そこで待つのをやめる。
fn acquire_instance_lock(
    lock_path: &std::path::Path,
    addr_path: &std::path::Path,
    wait: Duration,
) -> std::io::Result<Option<File>> {
    let deadline = std::time::Instant::now() + wait;
    loop {
        if let Some(lock) = single_instance::acquire(lock_path)? {
            return Ok(Some(lock));
        }
        if addr_path.exists() || std::time::Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(STOPPING_RETRY_INTERVAL);
    }
}

fn remove_addr_file(path: &std::path::Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => tracing::warn!(%err, "failed to remove the stale listening address"),
    }
}

/// 別スレッド・専用tokioランタイムでDB接続からHTTPサーバーの提供までを行う。
/// 呼び出し元のスレッドはシステムトレイのイベントループやシグナルの待ち受けに使うため、
/// サーバーは別スレッドに逃がす。
///
/// DB接続・マイグレーション・Router組み立てもこのランタイムの中で行う(呼び出し元で
/// 一時的なランタイムを使って済ませない)。sqlxのプール保守タスクや、下で spawn する
/// 期限切れセッション削除タスクは `tokio::spawn` した時点のランタイムに紐付き、
/// そのランタイムが破棄されると一緒に消える。サーバーの寿命と同じランタイムの中で
/// 行わないと、これらのタスクが起動直後に死んだ状態になってしまう。
///
/// 呼び出し元とのやり取りは `Lifecycle` で行う。
fn spawn(
    listener: TcpListener,
    session_key: Key,
    config: Config,
    dirs: AppDirs,
    folder_picker: FolderPicker,
    owner: Option<crate::owner::OwnerMode>,
    lifecycle: Lifecycle,
) -> std::thread::JoinHandle<()> {
    let Lifecycle {
        ready_tx,
        shutdown_rx,
        exited_tx,
    } = lifecycle;
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().expect("failed to build tokio runtime");
        rt.block_on(async move {
            let addr = match listener.local_addr() {
                Ok(addr) => addr,
                Err(err) => {
                    let _ = ready_tx.send(Err(err.into()));
                    return;
                }
            };
            let pool = match db::connect(&dirs.db_path()).await {
                Ok(pool) => pool,
                Err(err) => {
                    let _ = ready_tx.send(Err(err.into()));
                    return;
                }
            };
            // ずらして起動したことを、ウィンドウの中でも知らせる (→ docs/distribution.md「システムトレイ (`weblav`)」)。
            let moved_from = (addr.port() != config.server.port).then_some(config.server.port);
            let (listen, added_listeners) = ListenPort::new(addr, moved_from);

            // ここから先で起動に失敗して返るときは、必ずプールを閉じてから返る。開いたままだと、
            // Windows では DB ファイルを消せない (呼び出し元が片付けられない)。
            let setup: Result<_, Box<dyn std::error::Error + Send + Sync>> = async {
                // 前に動いていたときに、バックアップの作成や戻しの途中で止まった残りを消す。
                // 更新の前の写しも同じディスクに作るので、残りのせいで空きが足りなくならないよう、先に消す。
                let work_dir = dirs.backup_work_dir();
                tokio::task::spawn_blocking(move || {
                    crate::api::backup::remove_work_root(&work_dir)
                })
                .await?;
                db::update(&pool, &dirs).await?;
                crate::folder_access::restore(&pool).await;
                build_app(
                    pool.clone(),
                    session_key,
                    &config,
                    &dirs,
                    listen,
                    folder_picker,
                    crate::api::TrashPolicy::System,
                    owner,
                )
                .await
            }
            .await;

            let app = match setup {
                // 特定のアドレスだけで待ち受けているとき、この PC からの要求を見分けるのに要る (→ `api::local`)。
                Ok(app) => match crate::api::local::OwnAddress::of(addr) {
                    Some(own) => app.layer(axum::Extension(own)),
                    None => app,
                },
                Err(err) => {
                    pool.close().await;
                    let _ = ready_tx.send(Err(err));
                    return;
                }
            };

            // bind は呼び出し元で済ませてある。tokio へ渡すには非ブロッキングにする。
            let listener = match listener
                .set_nonblocking(true)
                .and_then(|()| tokio::net::TcpListener::from_std(listener))
            {
                Ok(listener) => listener,
                Err(err) => {
                    pool.close().await;
                    let _ = ready_tx.send(Err(Box::new(BindError { addr, source: err })));
                    return;
                }
            };
            let _ = ready_tx.send(Ok(()));
            tracing::info!(%addr, "server started");

            // 期限切れセッションの定期削除(1分毎)。`SqliteStore`は期限切れの行を
            // 自分では消さないため、削除タスクをこちらで回す。
            let session_store = SqliteStore::new(pool.clone());
            // `continuously_delete_expired`はDBエラーでループを終了しうる(Result<()>を
            // 返す)。JoinHandleを握り潰すと、以後ずっと削除が止まっていても気づけない
            // ため、ここでawaitしてログに残す。
            tokio::spawn(async move {
                if let Err(err) = session_store
                    .continuously_delete_expired(Duration::from_secs(60))
                    .await
                {
                    tracing::error!(%err, "expired session cleanup task stopped");
                }
            });

            serve_until_stopped(app, listener, added_listeners, shutdown_rx).await;

            // 打ち切った接続のタスクがまだ DB 接続を握っていると、close は返ってこない。
            if tokio::time::timeout(POOL_CLOSE_GRACE, pool.close())
                .await
                .is_err()
            {
                tracing::warn!("database connections did not close in time");
            }
            tracing::info!("server stopped");
        });
        // 打ち切った接続のタスクが残っていても待たない (ランタイムの drop は待ち続けうる)。
        rt.shutdown_timeout(RUNTIME_SHUTDOWN_GRACE);
        // block_on を抜けた = サーバーが終わった。停止指示によるものでも、異常終了でも
        // ここに来る。停止指示を出したかどうかは呼び出し元 (`ServerExited`) が知っている。
        let _ = exited_tx.send(());
    })
}

/// `listener` と、後から `added` に届いた待ち受け (→ `ListenPort::switch_to`) のすべてで `app` を提供し、
/// `shutdown` が届いたら、まとめて止める。
async fn serve_until_stopped(
    app: axum::Router,
    listener: tokio::net::TcpListener,
    mut added: UnboundedReceiver<TcpListener>,
    mut shutdown: tokio::sync::oneshot::Receiver<()>,
) {
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let serve = |listener: tokio::net::TcpListener| {
        let mut stop = stop_rx.clone();
        // 接続元のアドレスをハンドラに渡す (`ConnectInfo`)。この PC の中からだけの口が
        // ループバックからの要求だけを通すのに要る (→ `api::local`)。
        axum::serve(
            listener,
            app.clone()
                .into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            let _ = stop.wait_for(|stop| *stop).await;
        })
        .into_future()
    };
    let mut serving = tokio::task::JoinSet::new();
    serving.spawn(serve(listener));
    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            Some(listener) = added.recv() => match tokio::net::TcpListener::from_std(listener) {
                Ok(listener) => {
                    serving.spawn(serve(listener));
                }
                Err(err) => tracing::error!(%err, "failed to serve on the new port"),
            },
            // 停止を指示していないのに終わった。
            Some(result) = serving.join_next() => {
                tracing::error!(?result, "server exited unexpectedly");
                break;
            }
        }
    }
    // 処理中の応答が終わるのを待つ。
    let _ = stop_tx.send(true);
    let stopped = async { while serving.join_next().await.is_some() {} };
    if tokio::time::timeout(SHUTDOWN_GRACE, stopped).await.is_err() {
        tracing::warn!("connections did not close in time; stopping anyway");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TempDir, unused_loopback_addr};

    /// `handle.join()`が想定通り終わることを確認する。`spawn`の実装が
    /// graceful shutdownを正しく処理できていない場合、テストが無期限にハングする
    /// 代わりに明確に失敗させたい。
    fn join_with_timeout(handle: std::thread::JoinHandle<()>, timeout: Duration) {
        let (done_tx, done_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = handle.join();
            let _ = done_tx.send(());
        });
        done_rx
            .recv_timeout(timeout)
            .expect("server thread did not shut down in time");
    }

    #[test]
    fn acquire_instance_lock_waits_for_a_stopping_instance_to_release_the_lock() {
        let tmp = TempDir::new("acquire_instance_lock_waits_for_stopping");
        let lock_path = tmp.path().join("weblav.lock");
        let addr_path = tmp.path().join("weblav.addr");
        // 止まる途中のほう: ロックは持ったまま、アドレスのファイルは消してある。
        let held = single_instance::acquire(&lock_path)
            .expect("ロックを取れるはず")
            .expect("最初の取得は成功するはず");
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });

        let lock = acquire_instance_lock(&lock_path, &addr_path, Duration::from_secs(10))
            .expect("ロックを取れるはず");
        assert!(lock.is_some(), "止まったあとにロックを取り直せるはず");
        release.join().expect("ロックを外すスレッドが終わるはず");
    }

    #[test]
    fn acquire_instance_lock_returns_none_at_once_when_the_other_instance_is_running() {
        let tmp = TempDir::new("acquire_instance_lock_running");
        let lock_path = tmp.path().join("weblav.lock");
        let addr_path = tmp.path().join("weblav.addr");
        let _held = single_instance::acquire(&lock_path)
            .expect("ロックを取れるはず")
            .expect("最初の取得は成功するはず");
        std::fs::write(&addr_path, "127.0.0.1:8370").expect("アドレスを書けるはず");

        let started = std::time::Instant::now();
        let lock = acquire_instance_lock(&lock_path, &addr_path, Duration::from_secs(10))
            .expect("ロックを取れるはず");
        assert!(lock.is_none(), "動いているほうがあればロックは取れないはず");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "動いているほうがあれば待たずに返るはず"
        );
    }

    /// `spawn` で起こしたサーバー。受け口は、サーバーが送る前に閉じないよう一緒に持つ。
    struct Spawned {
        handle: std::thread::JoinHandle<()>,
        ready_rx: mpsc::Receiver<StartupResult>,
        shutdown_tx: tokio::sync::oneshot::Sender<()>,
        _exited_rx: mpsc::Receiver<()>,
    }

    fn spawn_for_test(config_dir: &std::path::Path, data_dir: PathBuf) -> Spawned {
        let (ready_tx, ready_rx) = mpsc::channel();
        let (exited_tx, _exited_rx) = mpsc::channel();
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
        let addr = unused_loopback_addr();
        let handle = spawn(
            TcpListener::bind(addr).expect("空いているはずのポートで待ち受けられなかった"),
            Key::generate(),
            Config::default(),
            AppDirs {
                config_dir: config_dir.to_path_buf(),
                data_dir,
            },
            FolderPicker::new(|| Ok(None)),
            None,
            Lifecycle {
                ready_tx,
                shutdown_rx,
                exited_tx,
            },
        );
        Spawned {
            handle,
            ready_rx,
            shutdown_tx,
            _exited_rx,
        }
    }

    #[test]
    fn spawn_reports_error_via_ready_channel_on_db_connect_failure() {
        let tmp = TempDir::new("connect-failure");
        // 親ディレクトリになるべき場所が既に(ディレクトリではなく)ファイルだと、
        // create_dir_all が失敗する。DB接続失敗を再現するための手軽な方法。
        let blocker = tmp.path().join("blocker");
        std::fs::write(&blocker, b"").expect("ファイルを書けなかった");

        let spawned = spawn_for_test(tmp.path(), blocker);

        let result = spawned
            .ready_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("ready_txから応答が来なかった");
        assert!(result.is_err(), "DB接続失敗のはずがOkだった");

        join_with_timeout(spawned.handle, Duration::from_secs(10));
    }

    /// `Fail` では、設定のポートが使えなければずらさずに失敗する。
    #[test]
    fn bind_fails_on_occupied_port_without_fallback() {
        let addr = unused_loopback_addr();
        let _occupied = TcpListener::bind(addr).expect("ふさぐためのポートを取れなかった");

        let err = bind(addr, OnPortUnavailable::Fail).expect_err("使用中のポートで待ち受けられた");
        // 起動失敗の本文はメッセージボックスにそのまま出る。どのポートかが分からないと利用者が直せない。
        let message = error_chain(&err);
        assert!(
            message.contains(&addr.to_string()),
            "本文に待ち受けのアドレスが無い: {message}"
        );
        // 包んだあとも OS のエラーを source として残す (マニュアルは `os error 10048` を手がかりに案内している)。
        let source = std::error::Error::source(&err).expect("OS のエラーが source に無い");
        assert!(
            message.contains(&source.to_string()),
            "本文に OS のエラーが無い: {message}"
        );
    }

    #[test]
    fn fallback_ports_skip_ports_that_browsers_refuse() {
        let ports: Vec<u16> = fallback_ports(5998).collect();
        assert_eq!(ports.first(), Some(&5999));
        assert!(!ports.contains(&6000), "{ports:?}");
        assert_eq!(
            ports.len(),
            usize::from(PORT_FALLBACK_ATTEMPTS),
            "{ports:?}"
        );
        assert_eq!(fallback_ports(u16::MAX - 1).collect::<Vec<_>>(), [u16::MAX]);
    }

    /// ふさいだポートと、そのアドレス。上の番号 (`fallback_ports`) のどれかで待ち受けられるものを選ぶ。
    /// Windows では、Hyper-V などが予約した範囲 (`netsh int ipv4 show excludedportrange tcp`) の
    /// すぐ手前のポートを OS が選ぶと、上の番号がすべて使えないことがあるため。
    fn occupied_addr_with_open_fallback() -> (SocketAddr, TcpListener) {
        const ATTEMPTS: usize = 50;
        // 外れたポートは、選び終わるまでふさいでおく。放すと、OS が同じものをまた選ぶことがある。
        let mut rejected = Vec::new();
        for _ in 0..ATTEMPTS {
            let occupied =
                TcpListener::bind("127.0.0.1:0").expect("ふさぐためのポートを取れなかった");
            let addr = occupied
                .local_addr()
                .expect("ふさいだポートのアドレスを読めなかった");
            if fallback_ports(addr.port())
                .any(|port| TcpListener::bind(SocketAddr::new(addr.ip(), port)).is_ok())
            {
                return (addr, occupied);
            }
            rejected.push(occupied);
        }
        panic!("上の番号で待ち受けられるポートが、{ATTEMPTS} 回選んでも出なかった");
    }

    /// `TryNext` では、設定のポートが使えなければ上の番号で待ち受ける。
    #[test]
    fn bind_moves_to_a_higher_port_when_occupied() {
        let (addr, _occupied) = occupied_addr_with_open_fallback();

        let listener =
            bind(addr, OnPortUnavailable::TryNext).expect("ずらして待ち受けられなかった");
        let actual = listener
            .local_addr()
            .expect("待ち受けのアドレスを読めなかった");
        assert_eq!(actual.ip(), addr.ip());
        assert!(
            fallback_ports(addr.port()).any(|port| port == actual.port()),
            "ずらした先が試す番号の外: {actual}"
        );
    }

    #[test]
    fn already_running_reads_the_written_address() {
        let tmp = TempDir::new("already-running-addr");
        let running = AlreadyRunning {
            addr_path: tmp.path().join("weblav.addr"),
            configured: "0.0.0.0:8370"
                .parse()
                .expect("アドレスの書き方が正しくない"),
            _log_guard: None,
        };
        assert_eq!(running.addr(), None, "書かれる前は None のはず");

        std::fs::write(&running.addr_path, "0.0.0.0:8371").expect("weblav.addr を書けなかった");
        assert_eq!(
            running.addr(),
            Some(
                "0.0.0.0:8371"
                    .parse()
                    .expect("アドレスの書き方が正しくない")
            )
        );
    }

    #[test]
    fn spawn_reports_ready_then_shuts_down_gracefully_on_signal() {
        let tmp = TempDir::new("graceful-shutdown");

        let spawned = spawn_for_test(tmp.path(), tmp.path().to_path_buf());

        let result = spawned
            .ready_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("ready_txから応答が来なかった");
        assert!(result.is_ok(), "起動に成功したはずがErrだった: {result:?}");

        // シャットダウン通知後、pool.close()まで含めてスレッドが終了することを確認する。
        // ここでハングするなら with_graceful_shutdown の配線が壊れている。
        spawned.shutdown_tx.send(()).expect("停止を送れるはず");
        join_with_timeout(spawned.handle, Duration::from_secs(10));
    }

    /// ポートを切り替えると新しいポートでも応答し、前のポートでも応答し続け、停止で両方が止まる。
    #[tokio::test]
    async fn an_added_listener_is_served_beside_the_first_until_stopped() {
        let bind = || {
            let listener = TcpListener::bind("127.0.0.1:0").expect("待ち受けられるはず");
            listener
                .set_nonblocking(true)
                .expect("非ブロッキングにできるはず");
            let addr = listener.local_addr().expect("アドレスを読めるはず");
            (listener, addr)
        };
        let get = |addr: SocketAddr| async move {
            tokio::task::spawn_blocking(move || {
                ureq::get(format!("http://{addr}/"))
                    .config()
                    .proxy(None)
                    .timeout_global(Some(Duration::from_secs(10)))
                    .build()
                    .call()
                    .map(|response| response.status().as_u16())
            })
            .await
            .expect("要求のスレッドが終わるはず")
        };
        let app = axum::Router::new().route("/", axum::routing::get(|| async { "ok" }));
        let (first, first_addr) = bind();
        let (second, second_addr) = bind();
        let (added_tx, added_rx) = tokio::sync::mpsc::unbounded_channel();
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
        let first = tokio::net::TcpListener::from_std(first).expect("tokio に渡せるはず");
        let server = tokio::spawn(serve_until_stopped(app, first, added_rx, shutdown_rx));

        added_tx.send(second).expect("待ち受けを渡せるはず");
        for addr in [second_addr, first_addr] {
            assert_eq!(get(addr).await.expect("応答するはず"), 200, "{addr}");
        }

        shutdown_tx.send(()).expect("停止を送れるはず");
        tokio::time::timeout(Duration::from_secs(20), server)
            .await
            .expect("止まるはず")
            .expect("サーバーのタスクが落ちないはず");
        for addr in [second_addr, first_addr] {
            assert!(
                get(addr).await.is_err(),
                "止まった後は応答しないはず: {addr}"
            );
        }
    }
}
