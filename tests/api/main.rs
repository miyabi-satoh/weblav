//! `build_app` 経由でルーティング・セッションCookieの発行/検証まで含めて確認する
//! HTTPレベルの統合テスト。
//! 機能ごとのファイルに分け、2つ以上のファイルで使う補助だけをここに置く。

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode, header};
use axum::response::Response;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use sqlx::SqlitePool;
use tower::ServiceExt;
use tower_sessions::cookie::Key;
use weblav::api::TrashPolicy;
use weblav::computer::AppRequest;
use weblav::config::{AppDirs, Config, LogOutput};
use weblav::folder_picker::FolderPicker;
use weblav::listen::ListenPort;
use weblav::owner::{OwnerMode, WindowKeys};
use weblav::{auth, build_app};

mod anonymous;
mod archive;
mod axes;
mod backup;
mod contents;
mod file_filter;
mod guards;
mod hidden;
mod html_pages;
mod images;
mod inheritance;
mod items;
mod link_previews;
mod links_file;
mod login;
mod minimal_input;
mod operations;
mod owner;
mod password_confirmation;
mod private;
mod remote_files;
mod roots;
mod search;
mod settings;
mod shares;
mod shortcuts;
mod system;
mod users;

// 使うのは `TempDir`・`project_temp_dir`・`set_modified`・`Unreadable` だけで、残りは未使用になるため dead_code を許可する。
#[allow(dead_code)]
#[path = "../../src/test_support.rs"]
mod test_support;

#[path = "../../src/test_sqlite.rs"]
mod test_sqlite;

async fn insert_user(pool: &SqlitePool, username: &str, password: &str) {
    let hash = auth::hash_password(password).expect("failed to hash password");
    sqlx::query("INSERT INTO users (username, password_hash) VALUES (?, ?)")
        .bind(username)
        .bind(hash)
        .execute(pool)
        .await
        .expect("failed to insert test user");
}

async fn insert_admin(pool: &SqlitePool, username: &str, password: &str) {
    let hash = auth::hash_password(password).expect("failed to hash password");
    sqlx::query("INSERT INTO users (username, password_hash, role) VALUES (?, ?, 'admin')")
        .bind(username)
        .bind(hash)
        .execute(pool)
        .await
        .expect("failed to insert test admin");
}

/// グループを直接INSERTし、idを返す。
async fn insert_group_under(
    pool: &SqlitePool,
    title: &str,
    visibility: &str,
    parent_id: Option<i64>,
) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO contents (type, parent_id, title, visibility) \
         VALUES ('group', ?, ?, ?) RETURNING id",
    )
    .bind(parent_id)
    .bind(title)
    .bind(visibility)
    .fetch_one(pool)
    .await
    .expect("グループを挿入できなかった")
}

/// コンテンツの作成者を、API を通さずに変える。
async fn set_creator(pool: &SqlitePool, content: i64, user: i64) {
    sqlx::query("UPDATE contents SET created_by = ? WHERE id = ?")
        .bind(user)
        .bind(content)
        .execute(pool)
        .await
        .expect("作成者を変えられなかった");
}

/// 公開範囲と作成者を指定して link を直接INSERTし、idを返す。
async fn insert_link_by(
    pool: &SqlitePool,
    title: &str,
    visibility: &str,
    created_by: Option<i64>,
    parent_id: Option<i64>,
) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO contents (type, parent_id, title, url, visibility, created_by) \
         VALUES ('link', ?, ?, 'https://example.com', ?, ?) RETURNING id",
    )
    .bind(parent_id)
    .bind(title)
    .bind(visibility)
    .bind(created_by)
    .fetch_one(pool)
    .await
    .expect("linkを挿入できなかった")
}

/// folder を直接INSERTし、idを返す。
/// path は、API で登録したときと同じく Windows の `\\?\` を落として保存する。共有の中のパスとの突き合わせが綴りで行われるため。
async fn insert_folder_by(
    pool: &SqlitePool,
    title: &str,
    path: impl AsRef<std::path::Path>,
    visibility: &str,
    created_by: Option<i64>,
    parent_id: Option<i64>,
) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO contents (type, parent_id, title, path, visibility, created_by) \
         VALUES ('folder', ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(parent_id)
    .bind(title)
    .bind(canonical_path_as_api_returns_it(path.as_ref()))
    .bind(visibility)
    .bind(created_by)
    .fetch_one(pool)
    .await
    .expect("folderを挿入できなかった")
}

/// 一覧の表示を使うフォルダー (`list_view`) にする。
async fn show_as_list(pool: &SqlitePool, folder: i64) {
    sqlx::query("UPDATE contents SET list_view = 1 WHERE id = ?")
        .bind(folder)
        .execute(pool)
        .await
        .expect("一覧の表示にできなかった");
}

/// フォルダーで見せるもののパターンを書き換える。
async fn set_patterns(pool: &SqlitePool, id: i64, include: Option<&str>, exclude: Option<&str>) {
    sqlx::query!(
        "UPDATE contents SET include_patterns = ?, exclude_patterns = ? WHERE id = ?",
        include,
        exclude,
        id
    )
    .execute(pool)
    .await
    .expect("設定を変えられなかった");
}

/// `test_app` の呼び出しごとに増える連番。テスト間で data_dir が衝突しないよう、
/// data_dir の名前に使う (スレッドIDは再利用され得るので使わない)。
static TEST_APP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// この実行の `test_app` の `data_dir` をまとめて置く場所。
///
/// 自動では片付けない。1回の実行で数十KBしか増えず、`cargo clean` で `target/` ごと消えるため。
/// 名前はプロセスIDと開始時刻。プロセスIDだけだと、再利用されたときに前回の分とぶつかる。
///
/// OS の一時ディレクトリに置かないのは、普段見ない場所に溜まり続けて気づけないため。
fn test_app_run_dir() -> &'static std::path::Path {
    static RUN_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    RUN_DIR.get_or_init(|| {
        let root =
            std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("weblav-api-app-data");
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("時計が1970年より前を指している")
            .as_nanos();
        let dir = root.join(format!("{}-{started}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("この実行の置き場所を作れなかった");
        // 実体のパスにしておく。共有は実体のパスで登録され、画面も一覧で受け取った実体のパスを送るので、
        // テストが送るパスもそれに揃える。junction を通った作業フォルダーから流すと、`CARGO_TARGET_TMPDIR` が
        // junction の綴りになり、共有の外として断られるため (→ `api::roots::lexically_contains`)。
        std::path::PathBuf::from(canonical_path_as_api_returns_it(
            &std::fs::canonicalize(&dir).expect("この実行の置き場所を canonicalize できなかった"),
        ))
    })
}

/// テスト用アプリの `data_dir` を、呼ぶたびに別の名前で返す (作りはしない)。
fn next_app_dir() -> std::path::PathBuf {
    let seq = TEST_APP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    test_app_run_dir().join(seq.to_string())
}

/// 既定のポートで待ち受けていることにする。`moved_from` は、ずらして起動したときの、設定のポート。
fn listen_port(moved_from: Option<u16>) -> ListenPort {
    ListenPort::detached(([127, 0, 0, 1], 8370).into(), moved_from)
}

/// 設定とデータの置き場を `dir` 1つにまとめたアプリを組み立てる。
/// 置き場の中身 (config.toml など) を直接確かめるテストで使う。
async fn app_in(pool: SqlitePool, config: &Config, dir: &std::path::Path) -> Router {
    app_with_picker(pool, config, dir, FolderPicker::new(|| Ok(None))).await
}

/// `app_in` の、フォルダー選択の窓 (→ `weblav::folder_picker`) を差し替えられる版。
async fn app_with_picker(
    pool: SqlitePool,
    config: &Config,
    dir: &std::path::Path,
    folder_picker: FolderPicker,
) -> Router {
    AppParts {
        config: config.clone(),
        folder_picker,
        ..AppParts::in_dir(dir)
    }
    .build(pool)
    .await
}

/// 設定とデータの置き場を `dir` 1つにまとめる。
fn app_dirs(dir: &std::path::Path) -> AppDirs {
    AppDirs {
        config_dir: dir.to_path_buf(),
        data_dir: dir.to_path_buf(),
    }
}

/// `build_app` に渡すもの。テストは `in_dir` の既定から、確かめたいことに関わるものだけを差し替える。
struct AppParts {
    config: Config,
    dirs: AppDirs,
    listen: ListenPort,
    folder_picker: FolderPicker,
    trash: TrashPolicy,
    owner: Option<OwnerMode>,
}

/// サーバーのエラー (5xx) の元の原因を、テストの出力に残す。応答には定型文しか入らないので、
/// まれに失敗したテストの原因を、出力だけから決められるようにするため。
fn log_errors() {
    // 2回目からは、もう入っているので失敗する。
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing_subscriber::filter::LevelFilter::ERROR)
        .with_ansi(false)
        .with_test_writer()
        .try_init();
}

impl AppParts {
    fn in_dir(dir: &std::path::Path) -> Self {
        Self {
            config: Config::default(),
            dirs: app_dirs(dir),
            listen: listen_port(None),
            folder_picker: FolderPicker::new(|| Ok(None)),
            // 利用者のごみ箱へ送らないよう、アプリごとの置き場へ動かす。
            trash: TrashPolicy::Folder(dir.join("trash")),
            owner: None,
        }
    }

    async fn build(self, pool: SqlitePool) -> Router {
        log_errors();
        build_app(
            pool,
            Key::generate(),
            &self.config,
            &self.dirs,
            self.listen,
            self.folder_picker,
            self.trash,
            self.owner,
        )
        .await
        .expect("アプリを組み立てられなかった")
    }
}

/// 設定とデータの置き場を `dir` にした、待ち受けるポートを実際に切り替えるアプリ。
/// 返した受け口を捨てると、切り替えた先の待ち受けを受け取る側がいなくなる。
async fn listening_app(
    dir: &std::path::Path,
    pool: SqlitePool,
) -> (
    Router,
    ListenPort,
    tokio::sync::mpsc::UnboundedReceiver<std::net::TcpListener>,
) {
    let (listen, added) = ListenPort::new(([127, 0, 0, 1], 8370).into(), None);
    let app = AppParts {
        listen: listen.clone(),
        ..AppParts::in_dir(dir)
    }
    .build(pool)
    .await;
    (app, listen, added)
}

/// `data_dir` は folder の登録先に使う `temp_test_dir` とは別のディレクトリの下に置くので、
/// その祖先にはならない (データ置き場を巻き込むパスは配れない。→ `api::roots::is_within_roots`)。
async fn test_app(pool: SqlitePool) -> Router {
    let data_dir = next_app_dir();
    register_content_root(&pool).await;
    app_in(pool, &Config::default(), &data_dir).await
}

async fn owner_app(pool: SqlitePool, os_name: &str) -> (Router, Arc<WindowKeys>) {
    owner_app_asking(pool, os_name, None, |_| false).await
}

/// `app` は、サーバーがトレイのイベントループに頼むときに呼ぶ (トレイの代わり)。
/// `moved_from_port` は、ずらして起動したときの、設定のポート。
async fn owner_app_asking(
    pool: SqlitePool,
    os_name: &str,
    moved_from_port: Option<u16>,
    app: impl Fn(AppRequest) -> bool + Send + Sync + 'static,
) -> (Router, Arc<WindowKeys>) {
    let dir = next_app_dir();
    let keys = Arc::new(WindowKeys::default());
    let router = AppParts {
        listen: listen_port(moved_from_port),
        owner: Some(OwnerMode {
            os_name: os_name.into(),
            keys: keys.clone(),
            app: Arc::new(app),
        }),
        ..AppParts::in_dir(&dir)
    }
    .build(pool)
    .await;
    (router, keys)
}

/// ウィンドウでログインし、セッションの Cookie と、鍵の再利用を試すための URI を返す。
async fn window_login(app: Router, keys: &WindowKeys, next: Option<&str>) -> (String, String) {
    let key = keys.issue().expect("鍵を発行できるはず");
    let mut uri = format!("/api/v1/auth/window?key={key}");
    if let Some(path) = next {
        uri.push_str("&next=");
        uri.push_str(&utf8_percent_encode(path, NON_ALPHANUMERIC).to_string());
    }
    let response = send_raw(app, from_loopback(build_request("GET", &uri, None, None))).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[header::LOCATION], next.unwrap_or("/"));
    (set_cookie(&response), uri)
}

/// 共有の中のファイル `file` を指すショートカットを直接INSERTし、idを返す。題は `title` にする
/// (画面から作るとファイル名になる)。`file` は土台の共有 (`temp_test_dir`) の中に作っておくこと。
async fn insert_shortcut(
    pool: &SqlitePool,
    title: &str,
    file: &std::path::Path,
    visibility: &str,
    parent_id: Option<i64>,
) -> i64 {
    let path = canonical_path_as_api_returns_it(
        &std::fs::canonicalize(file).expect("canonicalize できなかった"),
    );
    sqlx::query_scalar(
        "INSERT INTO contents (type, parent_id, title, path, visibility) \
         VALUES ('shortcut', ?, ?, ?, ?) RETURNING id",
    )
    .bind(parent_id)
    .bind(title)
    .bind(path)
    .bind(visibility)
    .fetch_one(pool)
    .await
    .expect("shortcutを挿入できなかった")
}

/// multipart/form-dataのリクエストを組み立てる(テスト用の最小実装。外部クレートを
/// 増やさないため手書きする)。`file_fields`の各要素は`(フィールド名, ファイル名, 内容)`。
fn multipart_request(
    method: &str,
    uri: &str,
    cookie: &str,
    text_fields: &[(&str, &str)],
    file_fields: &[(&str, &str, &[u8])],
) -> Request<Body> {
    const BOUNDARY: &str = "----weblavtestboundary0123456789";
    let mut body = Vec::new();
    for (name, value) in text_fields {
        body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(value.as_bytes());
        body.extend_from_slice(b"\r\n");
    }
    for (name, file_name, content) in file_fields {
        body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
        body.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{name}\"; filename=\"{file_name}\"\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(b"Content-Type: application/octet-stream\r\n\r\n");
        body.extend_from_slice(content);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());

    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(body))
        .expect("リクエストを組み立てられなかった")
}

/// CookieとJSON本文を必要なときだけ付けて要求を組み立てる。
fn build_request(
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    json: Option<&str>,
) -> Request<Body> {
    let request = Request::builder().method(method).uri(uri);
    let request = match cookie {
        Some(cookie) => request.header(header::COOKIE, cookie),
        None => request,
    };
    match json {
        Some(json) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json.to_string()))
            .expect("リクエストを組み立てられなかった"),
        None => request
            .body(Body::empty())
            .expect("リクエストを組み立てられなかった"),
    }
}

/// 応答をそのまま返す。ヘッダーを見るテストで使う。
async fn send_raw(app: Router, request: Request<Body>) -> Response {
    app.oneshot(request)
        .await
        .expect("リクエストの実行に失敗した")
}

/// JSON要求を送り、`(ステータス, レスポンスボディ)`を返す。
async fn send_json(
    app: Router,
    method: &str,
    uri: &str,
    cookie: &str,
    json: &str,
) -> (StatusCode, String) {
    send(app, build_request(method, uri, Some(cookie), Some(json))).await
}

/// Cookieを付けずにJSON要求を送り、`(ステータス, レスポンスボディ)`を返す。
async fn send_anon_json(app: Router, method: &str, uri: &str, json: &str) -> (StatusCode, String) {
    send(app, build_request(method, uri, None, Some(json))).await
}

/// 組み立て済みのリクエストを送り、`(ステータス, レスポンスボディ)` を返す。
async fn send(app: Router, request: Request<Body>) -> (StatusCode, String) {
    let response = send_raw(app, request).await;
    let status = response.status();
    (status, body_string(response).await)
}

async fn get_with_headers(
    app: Router,
    uri: &str,
    headers: &[(header::HeaderName, &str)],
) -> Response {
    let mut request = Request::get(uri);
    for (name, value) in headers {
        request = request.header(name, *value);
    }
    send_raw(
        app,
        request
            .body(Body::empty())
            .expect("リクエストを組み立てられなかった"),
    )
    .await
}

/// 転送の先。
fn location(response: &Response) -> &str {
    response.headers()[header::LOCATION]
        .to_str()
        .expect("Location を文字列にできるはず")
}

async fn body_string(response: Response) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("レスポンスボディを読み取れなかった");
    String::from_utf8(bytes.to_vec()).expect("レスポンスボディがUTF-8ではなかった")
}

fn extract_id(body: &str) -> i64 {
    parse_json(body)["id"].as_i64().expect("idが返らなかった")
}

/// クッキーのみ付けたボディ無しリクエストを送る(GET/DELETE用)。
async fn send_empty(app: Router, method: &str, uri: &str, cookie: &str) -> (StatusCode, String) {
    send(app, build_request(method, uri, Some(cookie), None)).await
}

/// Cookieを付けずにボディ無し要求を送り、`(ステータス, レスポンスボディ)`を返す。
async fn send_anon(app: Router, method: &str, uri: &str) -> (StatusCode, String) {
    send(app, build_request(method, uri, None, None)).await
}

/// ログインしてセッションCookieを返す。`contents` 系テストで
/// 「まずログインする」を毎回書かずに済ませるためのヘルパー。
async fn login(app: Router, username: &str, password: &str) -> String {
    let response = send_raw(
        app,
        build_request(
            "POST",
            "/api/v1/auth/login",
            None,
            Some(&format!(
                r#"{{"username":"{username}","password":"{password}"}}"#
            )),
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    set_cookie(&response)
}

/// 管理者を1人作ってログインし、セッションCookieを返す。
/// 管理者の名前を検証に使わないテスト向け。
async fn admin_cookie(app: Router, pool: &SqlitePool) -> String {
    insert_admin(pool, "admin-alice", "correct-password").await;
    login(app, "admin-alice", "correct-password").await
}

/// 管理者でログイン済みのアプリとセッションCookieを用意する。
async fn admin_app(pool: &SqlitePool) -> (Router, String) {
    let app = test_app(pool.clone()).await;
    let cookie = admin_cookie(app.clone(), pool).await;
    (app, cookie)
}

/// `username` の一般ユーザーを1人作り、ログイン済みのアプリとセッションCookieを用意する。
async fn user_app(pool: &SqlitePool, username: &str) -> (Router, String) {
    insert_user(pool, username, "correct-password").await;
    let app = test_app(pool.clone()).await;
    let cookie = login(app.clone(), username, "correct-password").await;
    (app, cookie)
}

/// 語で当てる分類の軸を1つ入れ、idを返す。
async fn insert_word_axis(pool: &SqlitePool, archive_id: i64) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO archive_axes (archive_id, name, source, position) \
         VALUES (?, '科目', 'filename_word', 0) RETURNING id",
    )
    .bind(archive_id)
    .fetch_one(pool)
    .await
    .expect("分類を入れられなかった")
}

/// 分類 `axis_id` に値「国語」を入れる。
async fn insert_word_value(pool: &SqlitePool, axis_id: i64) {
    sqlx::query(
        "INSERT INTO archive_axis_values (axis_id, raw_value, position) VALUES (?, '国語', 0)",
    )
    .bind(axis_id)
    .execute(pool)
    .await
    .expect("分類の値を入れられなかった");
}

/// 索引にファイルの行を入れ、idを返す。
async fn insert_archive_item(pool: &SqlitePool, archive_id: i64, rel_path: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO archive_items (archive_id, rel_path) VALUES (?, ?) RETURNING id",
    )
    .bind(archive_id)
    .bind(rel_path)
    .fetch_one(pool)
    .await
    .expect("索引を入れられなかった")
}

/// 管理者でログインし、アーカイブを作成・再走査してidを返す。
async fn setup_archive(
    pool: &SqlitePool,
    dir: &std::path::Path,
    extensions: Option<&str>,
) -> (Router, String, i64) {
    let (app, cookie) = admin_app(pool).await;
    let id = create_archive(app.clone(), &cookie, dir, extensions).await;
    let (status, body) = rescan(app.clone(), &cookie, id).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (app, cookie, id)
}

/// folderコンテンツのテスト用の一時ディレクトリを作る。Drop で消えるので、テストが途中で
/// 落ちても残らない。存在しないパスやファイルのパスが要るなら `temp_test_path` を使う。
///
/// この実行の置き場所 (`test_app_run_dir`) の下に置く。data_dir (`<連番>`) とは
/// 別のディレクトリの下なので、その祖先にはならない。
///
/// この親そのものが「共有」として登録される (→ `register_content_root`)。
fn temp_test_dir(name: &str) -> test_support::TempDir {
    test_support::TempDir::at(temp_test_path(name))
}

/// `temp_test_dir` の場所。作らずにパスだけ返す (存在しないパスやファイルを渡すテスト用)。
fn temp_test_path(name: &str) -> std::path::PathBuf {
    content_root().join(format!("{name}-{:?}", std::thread::current().id()))
}

/// 共有の中の写す・移す・消すを `uri` に頼み、成功して終わるまで待って、最後の進み具合を返す。
async fn run_job(app: Router, cookie: &str, uri: &str, json: &str) -> serde_json::Value {
    let (status, body) = send_json(app.clone(), "POST", uri, cookie, json).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let job = wait_job(app, cookie, &body).await;
    assert_eq!(job["state"], "succeeded", "{job}");
    job
}

/// 処理が終わるまで待ち、最後の進み具合を返す。
async fn wait_job(app: Router, cookie: &str, body: &str) -> serde_json::Value {
    let id = parse_json(body)["jobId"]
        .as_str()
        .expect("jobId が返るはず")
        .to_string();
    let uri = format!("/api/v1/shares/jobs/{id}");
    for _ in 0..200 {
        let (status, body) = send_empty(app.clone(), "GET", &uri, cookie).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let job = parse_json(&body);
        if job["state"] != "running" {
            return job;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("処理が終わらなかった");
}

/// `temp_test_dir` の親。テストの土台として、ここを「共有」に登録する。
fn content_root() -> std::path::PathBuf {
    let parent = test_app_run_dir().join("folders");
    std::fs::create_dir_all(&parent).expect("一時ディレクトリの親を作れなかった");
    parent
}

/// パスを使う操作が通るように、`temp_test_dir` の親を「共有」へ入れておく
/// (→ docs/folders.md「共有」)。登録が1件も無いと、`folder`/`archive` は何も登録できない。
///
/// 「共有」そのものの登録・削除を試すテストは、この外 (`temp_root_dir`) を
/// 使う。件数や起点が、ここの登録に左右されないようにするため。
async fn register_content_root(pool: &SqlitePool) {
    let canonical = std::fs::canonicalize(content_root()).expect("canonicalize できなかった");
    register_root(pool, &canonical).await;
}

/// 「共有」へ直接入れる。登録の口はループバック限定なので、土台を
/// 用意するだけのテストは API を通さない。**canonicalize 済みのパスを渡すこと**。
///
/// 名前はパスと同じにする。名前は重なりを拒むので、パスごとに違う値にしておく。
async fn register_root(pool: &SqlitePool, canonical: &std::path::Path) {
    let path = canonical_path_as_api_returns_it(canonical);
    sqlx::query("INSERT OR IGNORE INTO roots (name, path) VALUES (?, ?)")
        .bind(&path)
        .bind(&path)
        .execute(pool)
        .await
        .expect("共有を登録できなかった");
}

/// 「共有」の登録を試すテスト用の一時ディレクトリ (Drop で消える)。`temp_test_dir` とは別の親に置く。
fn temp_root_dir(name: &str) -> test_support::TempDir {
    test_support::TempDir::at(temp_root_path(name))
}

/// `temp_root_dir` の場所。作らずにパスだけ返す。
fn temp_root_path(name: &str) -> std::path::PathBuf {
    let parent = test_app_run_dir().join("roots");
    std::fs::create_dir_all(&parent).expect("一時ディレクトリの親を作れなかった");
    parent.join(format!("{name}-{:?}", std::thread::current().id()))
}

/// パスを、APIが保存して返す形の文字列にする。
///
/// Windows の `canonicalize()` は verbatim 形式 (`\\?\C:\...`) を返すが、APIは保存時に
/// その接頭辞を落とす (→ `api::fs::simplify_verbatim`)。本体の関数は非公開モジュールに
/// あって統合テストからは呼べないため、ここではテストが渡すドライブパスに限って同じ
/// 処理をする (UNC と 260 文字超はテストに出てこない)。
///
/// **接頭辞を落としたうえで文字列として比較する**。両辺を `canonicalize()` に通す形だと、
/// APIが呼び出し側の生の入力をそのまま返しても通ってしまい、
/// 「正規化して保存している」ことの検証にならない。
fn canonical_path_as_api_returns_it(path: &std::path::Path) -> String {
    let text = path.display().to_string();
    match text.strip_prefix(r"\\?\") {
        Some(rest) => rest.to_string(),
        None => text,
    }
}

fn set_cookie(response: &Response) -> String {
    response
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("login should set a cookie")
        .split(';')
        .next()
        .expect("splitは少なくとも1要素を返す")
        .to_string()
}

const RECOVERY_CODE_URI: &str = "/api/v1/auth/recovery-code";

/// DB上のユーザーidを引く。作成者を直接INSERTで入れるテストで使う。
async fn db_user_id(pool: &SqlitePool, username: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM users WHERE username = ?")
        .bind(username)
        .fetch_one(pool)
        .await
        .expect("ユーザーのidを取得できなかった")
}

/// 一覧の表示を使うフォルダー (前のアーカイブにあたる) を1件作り、そのidを返す。
/// `dir` は登録先の絶対パス。`extensions` (`mp3,pdf` の形) は、`*.mp3` のような対象のパターンにして入れる。
async fn create_archive(
    app: Router,
    cookie: &str,
    dir: &std::path::Path,
    extensions: Option<&str>,
) -> i64 {
    let path_json = json_string(&dir.display().to_string());
    let (status, body) = send_json(
        app.clone(),
        "POST",
        "/api/v1/contents",
        cookie,
        &format!(r#"{{"type":"folder","title":"英検 過去問","path":{path_json}}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = extract_id(&body);
    let extensions_json = match extensions {
        Some(ext) => {
            let patterns: Vec<String> = ext.split(',').map(|ext| format!("*.{ext}")).collect();
            format!(
                r#","includePatterns":{}"#,
                serde_json::to_string(&patterns.join("\n"))
                    .expect("パターンをJSON文字列にできなかった")
            )
        }
        None => String::new(),
    };
    let (status, body) = send_json(
        app,
        "PUT",
        &format!("/api/v1/contents/{id}"),
        cookie,
        &format!(
            r#"{{"title":"英検 過去問","path":{path_json},"listView":true{extensions_json}}}"#
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    id
}

async fn rescan(app: Router, cookie: &str, id: i64) -> (StatusCode, String) {
    send_empty(
        app,
        "POST",
        &format!("/api/v1/contents/{id}/rescan"),
        cookie,
    )
    .await
}

fn parse_json(body: &str) -> serde_json::Value {
    serde_json::from_str(body).expect("レスポンスをJSONとして読めなかった")
}

/// フォルダー・共有の一覧の応答から、エントリの名前を並び順のまま取り出す。
fn entry_names(body: &str) -> Vec<String> {
    entry_names_of(&parse_json(body))
}

/// `entry_names` の、読み終えた JSON から取り出す版。
fn entry_names_of(json: &serde_json::Value) -> Vec<String> {
    json["entries"]
        .as_array()
        .unwrap_or_else(|| panic!("entries が配列でなかった: {json}"))
        .iter()
        .map(|entry| {
            entry["name"]
                .as_str()
                .unwrap_or_else(|| panic!("name が文字列でなかった: {entry}"))
                .to_string()
        })
        .collect()
}

/// 1行に1つの JSON (NDJSON) の応答を、並びとして読む。
fn parse_ndjson(body: &str) -> serde_json::Value {
    serde_json::Value::Array(
        body.lines()
            .map(|line| {
                serde_json::from_str::<serde_json::Value>(line)
                    .expect("応答の行をJSONとして読めなかった")
            })
            .collect(),
    )
}

/// 軸を1本作り、その id を返す。
async fn create_axis(app: Router, cookie: &str, archive_id: i64, json: &str) -> i64 {
    let (status, body) = send_json(
        app,
        "POST",
        &format!("/api/v1/contents/{archive_id}/axes"),
        cookie,
        json,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    extract_id(&body)
}

/// 軸の値の辞書を一括更新する。
async fn put_axis_values(app: Router, cookie: &str, archive_id: i64, axis_id: i64, json: &str) {
    let (status, body) = send_json(
        app,
        "PUT",
        &format!("/api/v1/contents/{archive_id}/axes/{axis_id}/values"),
        cookie,
        json,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// 閲覧用のアーカイブ一覧を取得する。`query` は軸名を含みうるため、キー・値とも
/// パーセントエンコードする (`http::Uri` は非ASCIIを受け付けないため)。
async fn view_archive(
    app: Router,
    cookie: &str,
    archive_id: i64,
    query: &[(&str, &str)],
) -> (StatusCode, String) {
    let query_string: String = query
        .iter()
        .map(|(key, value)| {
            format!(
                "{}={}",
                utf8_percent_encode(key, NON_ALPHANUMERIC),
                utf8_percent_encode(value, NON_ALPHANUMERIC)
            )
        })
        .collect::<Vec<_>>()
        .join("&");
    let uri = if query_string.is_empty() {
        format!("/api/v1/contents/{archive_id}/archive")
    } else {
        format!("/api/v1/contents/{archive_id}/archive?{query_string}")
    };
    send(
        app,
        build_request("GET", &uri, (!cookie.is_empty()).then_some(cookie), None),
    )
    .await
}

/// 管理用の一覧の先頭の区切りの行。テストのアーカイブは区切りの大きさより小さいので、全件が入る。
async fn manage_items(app: Router, cookie: &str, archive_id: i64) -> Vec<serde_json::Value> {
    let (status, body) = send_empty(
        app,
        "GET",
        &format!("/api/v1/contents/{archive_id}/manage-archive"),
        cookie,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse_json(&body)["items"]
        .as_array()
        .expect("items が配列でなかった")
        .clone()
}

/// 一覧APIから`username`のidを引く。ユーザー管理APIはid採番をレスポンスで返すが、
/// テスト側は作成時のusernameしか持たないため、以降の操作(role変更等)はこれで引いたidを使う。
async fn user_id(app: Router, cookie: &str, username: &str) -> i64 {
    let (status, body) = send_empty(app, "GET", "/api/v1/admin/users", cookie).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let json = parse_json(&body);
    json.as_array()
        .expect("配列でない")
        .iter()
        .find(|u| u["username"] == username)
        .unwrap_or_else(|| panic!("{username}が見つからない: {json}"))["id"]
        .as_i64()
        .expect("idが数値でない")
}

/// 接続元を載せる。実サーバーは `into_make_service_with_connect_info` で載せるが、
/// `oneshot` では付かないため、テスト側で入れる (→ `api::local`)。
fn from_peer(mut request: Request<Body>, addr: &str) -> Request<Body> {
    request.extensions_mut().insert(ConnectInfo(
        addr.parse::<SocketAddr>()
            .expect("アドレスを解釈できなかった"),
    ));
    request
}

/// トレイ・ブラウザーが開くのと同じ、ループバック宛の要求にする。
fn from_loopback(request: Request<Body>) -> Request<Body> {
    with_host(from_peer(request, "127.0.0.1:50000"), "127.0.0.1:3000")
}

fn with_host(mut request: Request<Body>, host: &str) -> Request<Body> {
    request.headers_mut().insert(
        header::HOST,
        host.parse().expect("Host を組み立てられなかった"),
    );
    request
}

const ROOTS_URI: &str = "/api/v1/admin/roots";

/// サーバーの PC の管理者として、登録・一覧・削除の要求を作る。
fn roots_request(method: &str, uri: &str, cookie: &str, body: Option<&str>) -> Request<Body> {
    from_loopback(build_request(method, uri, Some(cookie), body))
}

/// 登録できる場所を1つ作る。`data_dir` の祖先にならない場所に置く。
fn root_dir(name: &str) -> test_support::TempDir {
    let path = temp_root_path(name);
    std::fs::create_dir_all(&path).expect("フォルダーを作れなかった");
    test_support::TempDir::at(std::fs::canonicalize(&path).expect("canonicalize できなかった"))
}

fn json_path(path: &str) -> String {
    format!(r#"{{"path":{}}}"#, json_string(path))
}

/// JSON の文字列リテラル (引用符付き) にする。Windows の `\` も逃がす。
fn json_string(path: &str) -> String {
    serde_json::to_string(path).expect("パスをJSON文字列にできなかった")
}

/// エラーの応答の状態と `code` を確かめる。
#[track_caller]
fn assert_error(status: StatusCode, body: &str, expected_status: StatusCode, expected_code: &str) {
    assert_error_case(status, body, expected_status, expected_code, "");
}

/// `assert_error` の、表で回すときの版。`label` でどの場合に落ちたかを出す。
#[track_caller]
fn assert_error_case(
    status: StatusCode,
    body: &str,
    expected_status: StatusCode,
    expected_code: &str,
    label: &str,
) {
    assert_eq!(status, expected_status, "{label}: {body}");
    let code = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|json| json["error"]["code"].as_str().map(str::to_string));
    assert_eq!(code.as_deref(), Some(expected_code), "{label}: {body}");
}

/// 422 の内訳の種類 (`error.detail.kind`)。内訳が無ければ null を返す。
fn detail_kind(body: &str) -> serde_json::Value {
    parse_json(body)["error"]["detail"]["kind"].clone()
}

/// 期限の切れていないリンクのカードの情報を入れる。取り直しで外へつながないようにするため。
async fn insert_fresh_preview(pool: &SqlitePool, url: &str, image_file: Option<&str>) {
    sqlx::query(
        "INSERT INTO link_previews (url, title, site_name, image_file, fresh_until, checked_at) \
         VALUES (?, 'Example', 'Example Site', ?, 9999999999, 9999999999)",
    )
    .bind(url)
    .bind(image_file)
    .execute(pool)
    .await
    .expect("カードの情報を入れられるはず");
}

// 共有のテストの補助。

fn access_uri(root_id: i64) -> String {
    format!("{ROOTS_URI}/{root_id}/access")
}

/// 共有の権限を管理者として置き換える。
async fn set_access(app: Router, cookie: &str, root_id: i64, json: &str) {
    let (status, body) = send_json(app, "PUT", &access_uri(root_id), cookie, json).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn root_id_of(pool: &SqlitePool, path: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM roots WHERE path = ?")
        .bind(path)
        .fetch_one(pool)
        .await
        .expect("共有の行を引けなかった")
}

/// `dir` を共有に登録し、その id を返す。
async fn registered_root_id(pool: &SqlitePool, dir: &std::path::Path) -> i64 {
    register_root(pool, dir).await;
    root_id_of(pool, &canonical_path_as_api_returns_it(dir)).await
}

/// テストの土台の共有 (→ `register_content_root`) の id。
async fn content_root_id(pool: &SqlitePool) -> i64 {
    let path = canonical_path_as_api_returns_it(
        &std::fs::canonicalize(content_root()).expect("canonicalize できなかった"),
    );
    root_id_of(pool, &path).await
}

const TRANSFER_URI: &str = "/api/v1/shares/transfer";
const TRANSFER_CHECK_URI: &str = "/api/v1/shares/transfer/check";

/// 共有の中の写す・移す (`TRANSFER_URI`) の JSON。
fn transfer_json(
    op: &str,
    from: i64,
    paths: &[&str],
    to: i64,
    path: &str,
    on_conflict: Option<&str>,
) -> String {
    let mut value = serde_json::json!({
        "op": op,
        "from": {"shareId": from, "paths": paths},
        "to": {"shareId": to, "path": path},
    });
    if let Some(on_conflict) = on_conflict {
        value["onConflict"] = serde_json::json!(on_conflict);
    }
    value.to_string()
}

/// 共有を1つ用意し、`taro` (一般ユーザー) と管理者でログインしておく。
struct ShareFixture {
    app: Router,
    admin: String,
    taro: String,
    dir: test_support::TempDir,
    id: i64,
}

async fn share_fixture(pool: &SqlitePool, name: &str) -> ShareFixture {
    let (app, admin) = admin_app(pool).await;
    insert_user(pool, "taro", "password").await;
    let dir = root_dir(name);
    let id = registered_root_id(pool, &dir).await;
    let taro = login(app.clone(), "taro", "password").await;
    ShareFixture {
        app,
        admin,
        taro,
        dir,
        id,
    }
}

/// フォルダー選択の一覧 (`/api/v1/fs/dirs`) の、`path` を符号化した URI。
fn fs_dirs_uri(path: &str) -> String {
    format!(
        "/api/v1/fs/dirs?path={}",
        utf8_percent_encode(path, NON_ALPHANUMERIC)
    )
}

fn browse_uri(id: i64, path: &str) -> String {
    share_path_uri(id, "browse", path)
}

/// 共有の中の場所を `path` で受ける口 (`browse`・`download` など) の、`path` を符号化した URI。
fn share_path_uri(id: i64, action: &str, path: &str) -> String {
    format!(
        "{}?path={}",
        json_uri(id, action),
        utf8_percent_encode(path, NON_ALPHANUMERIC)
    )
}

/// 共有の既定を変える。
async fn set_editor_access(share: &ShareFixture, access: &str) {
    set_access(
        share.app.clone(),
        &share.admin,
        share.id,
        &format!(r#"{{"editorAccess":"{access}","users":[]}}"#),
    )
    .await;
}

/// 共有の中の操作の口の URI。
fn json_uri(id: i64, action: &str) -> String {
    format!("/api/v1/shares/{id}/{action}")
}
