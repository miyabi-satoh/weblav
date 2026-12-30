pub mod api;
pub mod auth;
pub mod cli;
#[cfg(windows)]
mod com;
pub mod computer;
pub mod config;
pub mod db;
pub mod error;
pub mod file_ext;
pub mod folder_access;
pub mod folder_picker;
pub mod folder_reach;
pub mod listen;
pub mod logging;
pub mod mdns;
mod origin_guard;
pub mod os_thumbnail;
pub mod owner;
pub mod server;
pub mod session;
pub mod single_instance;
pub mod state;
pub mod static_files;
mod sync;
#[cfg(test)]
mod test_sqlite;
#[cfg(test)]
#[path = "test_support.rs"]
mod test_support;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::{HeaderName, HeaderValue, header};
use sqlx::SqlitePool;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, Predicate};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;
use tower_sessions::cookie::Key;

use config::{AppDirs, Config};
use state::AppState;

/// アプリの版 (`Cargo.toml` の `version`)。
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// ビルド番号 (ビルドしたコミットまでのコミットの数。`build.rs` が数える)。
/// git の無い場所でビルドしたときは無い。
pub const APP_BUILD: Option<&str> = option_env!("WEBLAV_BUILD");

/// 全ての応答に付ける CSP (→ docs/architecture.md「応答のヘッダー」)。
/// スクリプトとスタイルの出どころは絞らない。画面の部品 (PDF・Office の表示) が `data:` の Worker や
/// wasm・差し込みのスタイルを使い、どこまで許せば壊れないかを自動の検査で確かめきれないため。
const CONTENT_SECURITY_POLICY: &str =
    "frame-ancestors 'none'; base-uri 'self'; object-src 'none'; form-action 'self'";

/// 圧縮しない応答の種類 (`Content-Type` の先頭)。
/// `ServeFile` で返すファイル (contents.rs) とバックアップの zip は、圧縮すると `Content-Length` と
/// `Accept-Ranges` が外れ、ダウンロードの残り時間が出ず、途中から再開もできなくなる。
/// 中身が既に圧縮されているので小さくもならず、CPU を使うだけになる。
const NOT_COMPRESSED_CONTENT_TYPES: &[&str] = &[
    "audio/",
    "video/",
    // 画面の書体 (woff2)。日本語の書体は1つ 1.3 MB あり、圧縮し直すと、混んだ機械ではその間ほかの応答まで遅れる。
    "font/woff",
    "application/pdf",
    "application/octet-stream",
    "application/zip",
    "application/x-zip-compressed",
    "application/x-7z-compressed",
    "application/x-rar-compressed",
    "application/vnd.rar",
    "application/gzip",
    "application/x-gzip",
    "application/x-bzip2",
    "application/x-xz",
    "application/zstd",
    // Office (docx・xlsx・pptx)・OpenDocument・EPUB は zip の入れ物。
    "application/epub+zip",
    "application/vnd.openxmlformats-officedocument.",
    "application/vnd.oasis.opendocument.",
];

/// 応答を圧縮してよいか (`CompressionLayer` の条件)。
fn compressible(
    _: axum::http::StatusCode,
    _: axum::http::Version,
    headers: &axum::http::HeaderMap,
    _: &axum::http::Extensions,
) -> bool {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    is_compressible_content_type(content_type)
}

fn is_compressible_content_type(content_type: &str) -> bool {
    let content_type = content_type.to_ascii_lowercase();
    !NOT_COMPRESSED_CONTENT_TYPES
        .iter()
        .any(|prefix| content_type.starts_with(prefix))
}

/// アプリケーション全体の `Router` を組み立てる。セッションストア用テーブルの作成もここで
/// 行う。`main.rs` と統合テスト(`tests/api/`)の両方から共通で呼べるように公開している。
///
/// `dirs` から、画像の縮小画像 (`thumbnails_dir`)・管理画面から書き換える設定ファイル
/// (`config_path`) の置き場を取る。
/// どれもディレクトリの作成は最初に書くときまで遅らせる (DB・セッション鍵と同じ方針)。
/// 設定とデータの置き場そのものは、共有の中でも見せない場所として判定に使う
/// (→ `api::roots::OwnDirs`)。
///
/// `config` は、動いている設定 (`api::server_settings::RunningSettings`) の初めの値にする。
/// `listen` は待ち受けのポート。管理画面から切り替える。
///
/// `folder_picker` は「共有」を選ぶ窓を出す手段 (→ `folder_picker`)。
/// `trash` は共有の中で消したものの行き先 (→ `api::TrashPolicy`)。テストでは本物のごみ箱を使わないものを渡す。
/// `owner` は、このコンピューターのユーザーを使うときだけ渡す（docs/access.md「このコンピューターのユーザー」）。
#[allow(clippy::too_many_arguments)]
pub async fn build_app(
    pool: SqlitePool,
    session_key: Key,
    config: &Config,
    dirs: &AppDirs,
    listen: listen::ListenPort,
    folder_picker: folder_picker::FolderPicker,
    trash: api::TrashPolicy,
    owner: Option<owner::OwnerMode>,
) -> Result<Router, Box<dyn std::error::Error + Send + Sync>> {
    let apps = build_apps(
        pool,
        session_key,
        config,
        dirs,
        listen,
        folder_picker,
        trash,
        owner,
    )
    .await?;
    Ok(apps.main)
}

/// 待ち受けるポートごとの `Router`。
pub struct Apps {
    /// WebLAV の画面と API。
    pub main: Router,
    /// フォルダーを Web サイトとして開くポート (→ `api::sites`)。
    pub sites: Router,
    /// `sites` を提供する待ち受け。使うコンテンツができたときに届く。
    pub site_listeners: tokio::sync::mpsc::UnboundedReceiver<std::net::TcpListener>,
}

/// `build_app` に、フォルダーを Web サイトとして開くポートの分を加えたもの。
#[allow(clippy::too_many_arguments)]
pub async fn build_apps(
    pool: SqlitePool,
    session_key: Key,
    config: &Config,
    dirs: &AppDirs,
    listen: listen::ListenPort,
    folder_picker: folder_picker::FolderPicker,
    trash: api::TrashPolicy,
    owner: Option<owner::OwnerMode>,
) -> Result<Apps, Box<dyn std::error::Error + Send + Sync>> {
    let session_store = session::Store::new(pool.clone());
    session_store.migrate().await?;

    // secure_cookie無効のまま非loopbackで待ち受けると、非HTTPS環境ではCookieが
    // ネットワーク上を平文で流れる。secretの有無はこのリスクを変えない(永続化された
    // ランダム64バイト鍵で足りる、session.rs参照)ため、起動は止めず記録だけ残す。
    //
    // 既定の構成 (bind = 0.0.0.0・HTTPS終端なし) でも必ず通るので warn にはしない。
    // 推奨どおりに設置した管理者が毎回警告を見ることになり、ログ全体を無視させる。
    // 前段にHTTPS終端を置いた運用者だけが true にするものなので、その案内に留める。
    if !config.session.secure_cookie && !config.server.bind.is_loopback() {
        tracing::info!(
            bind = %config.server.bind,
            "serving plain HTTP on a non-loopback address; session cookies are not marked Secure. \
             Set session.secure_cookie = true only if HTTPS is terminated in front of the server"
        );
    }

    // 前に動いていたときに途中で止まった操作を失敗にし、古い記録を消す。記録の片付けで起動は止めない。
    if let Err(err) = api::operations_on_startup(&pool).await {
        tracing::warn!(error = %error::error_chain(&err), "cleaning up operations failed");
    }

    let session_layer = session::layer(session_store, session_key, &config.session);

    // ログイン試行のレートリミット: 端末とユーザー名の組ごとに1分間に5回まで。
    // 異なるユーザー名を使った回避・CPU枯渇DoSを防ぐため、端末ごとにもユーザー名によらず
    // 1分間に30回までの上限を課す。
    let login_rate_limiter = Arc::new(auth::LoginRateLimiter::new(5, 30, Duration::from_secs(60)));
    // リカバリコードでの再設定も同じ回数で絞る。枠はログインと分ける (→ docs/access.md「リカバリコード」)。
    let recovery_rate_limiter =
        Arc::new(auth::LoginRateLimiter::new(5, 30, Duration::from_secs(60)));

    let running_settings = api::server_settings::RunningSettings::from_config(config);
    let (router, _openapi) = api::routed().split_for_parts();
    let app = router
        .fallback(static_files::handler)
        .layer(TraceLayer::new_for_http())
        // 既定の除外 (gRPC・画像・SSE・32B未満) を残したまま、圧縮済みの形式を外す (→ `compressible`)。
        .layer(CompressionLayer::new().compress_when(DefaultPredicate::new().and(compressible)))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        // ほかのサイトの枠 (iframe) に入れて、見えない画面を押させること (クリックジャッキング) を防ぐ
        // (→ docs/architecture.md「応答のヘッダー」)。
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CONTENT_SECURITY_POLICY),
        ))
        // `route_layer`は登録済みルートにしか掛からず`fallback`には掛からない
        // (axum 0.8 route_layer.md)。静的ファイル配信への不要なDBアクセスを避けるため
        // `layer`ではなくこちらを使う。
        .route_layer(axum::middleware::from_fn_with_state(
            running_settings.clone(),
            session::apply_running_expiry,
        ))
        .route_layer(session_layer.clone())
        // ほかのポートのページから操作させず、画像などとしても埋め込ませない (→ `origin_guard`)。
        .layer(axum::middleware::from_fn(
            origin_guard::reject_cross_origin_writes,
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            HeaderName::from_static("cross-origin-resource-policy"),
            HeaderValue::from_static("same-origin"),
        ));
    let app = if config.session.secure_cookie {
        app.route_layer(axum::middleware::from_fn(
            session::allow_plain_http_on_this_computer,
        ))
    } else {
        app
    };
    let users_write_lock = Arc::new(tokio::sync::Mutex::new(()));
    if let Some(owner) = &owner {
        let _guard = users_write_lock.lock().await;
        owner::ensure_owner_account(&pool, &owner.os_name).await?;
    }
    let (site_port, site_listeners) = listen::SitePort::new(listen.clone(), config);
    let state = AppState {
        pool,
        login_rate_limiter,
        recovery_rate_limiter,
        thumbnails: Arc::new(api::thumbnails::Thumbnails::new(dirs.thumbnails_dir())),
        link_previews: Arc::new(api::link_preview::LinkPreviews::new(
            dirs.link_previews_dir(),
        )),
        own_dirs: dirs.own_dirs(),
        folder_reach: Arc::default(),
        config_path: dirs.config_path(),
        running_settings,
        log: logging::LogControl::current_or_detached(config, dirs),
        config_write_lock: Arc::new(tokio::sync::Mutex::new(())),
        contents_write_lock: Arc::new(tokio::sync::Mutex::new(())),
        archive_scans: Arc::new(crate::state::ArchiveScans::default()),
        share_dir_locks: Arc::default(),
        share_jobs: Arc::default(),
        share_zips: Arc::default(),
        share_trash: trash,
        archive_index: Arc::default(),
        users_write_lock,
        owner,
        backup_work_dir: dirs.backup_work_dir(),
        restore_staging: Arc::new(api::backup::RestoreStaging::default()),
        listen,
        folder_picker,
        root_picks: Arc::default(),
        site_port,
    };
    api::spawn_auto_rescan(state.clone());
    api::spawn_operations_purge(state.pool.clone());
    api::spawn_thumbnails_sweep(state.thumbnails.clone());
    if sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM contents WHERE web_site = 1) as "exists!: bool""#
    )
    .fetch_one(&state.pool)
    .await?
    {
        state.site_port.ensure_open();
    }
    let sites = Router::new()
        .fallback(api::sites::serve_site)
        .layer(TraceLayer::new_for_http())
        .layer(CompressionLayer::new().compress_when(DefaultPredicate::new().and(compressible)))
        .layer(axum::middleware::from_fn_with_state(
            state.running_settings.clone(),
            session::apply_running_expiry,
        ))
        .layer(session_layer)
        .with_state(state.clone());
    Ok(Apps {
        main: app.with_state(state),
        sites,
        site_listeners,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn already_compressed_formats_are_not_compressed() {
        for content_type in [
            "application/zip",
            "application/x-7z-compressed",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "application/epub+zip",
            "Application/GZIP",
            "video/mp4",
            "font/woff2",
            "application/pdf",
        ] {
            assert!(
                !is_compressible_content_type(content_type),
                "{content_type} は圧縮しないはず"
            );
        }
    }

    #[test]
    fn text_formats_are_compressed() {
        for content_type in [
            "text/html; charset=utf-8",
            "application/json",
            "text/javascript",
            "application/msword",
            "",
        ] {
            assert!(
                is_compressible_content_type(content_type),
                "{content_type} は圧縮するはず"
            );
        }
    }
}
