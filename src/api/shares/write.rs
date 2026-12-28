//! 共有の中に足す・名前を変える口 (アップロード・新しいフォルダー・名前の変更) と、ホームに載せる口。
//!
//! 足すには、その場所で `ShareAccess::Add` 以上、名前の変更には `ShareAccess::All` が要る。
//! 見られるが足りないときは 403、見られなければ 404 (→ `browse`)。

use std::path::{Path as FsPath, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::multipart::MultipartRejection;
use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use http_body::{Body as HttpBody, Frame};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::contents::{
    AdminContentResponse, RestoredContent, Visibility, find_restorable, path_content_type,
};
use crate::api::hidden::HiddenRules;
use crate::auth::AuthUser;
use crate::error::{AppError, AppJson, multipart_error_to_app_error, run_blocking};
use crate::state::AppState;

use super::fsops;
use super::paths::{
    Resolved, ensure_not_protected, ensure_placed_shown, resolve_existing, resolve_parent_for_new,
    validate_name,
};
use super::repoint;
use super::{ShareAccess, require};
use crate::api::fs::{join_rel, parent_rel};
use crate::api::operations::{LoggedPlace, Op, OpRecord, record_or_warn};

/// 拡張子を直すかを決めるのに読む、ファイルの頭の大きさ (→ `fsops::sniff_image`)。
const SNIFF_BYTES: usize = 64;

/// 要求の大きさ (`Content-Length`) がこの分を足した上限を超えていたら、受け取り始める前に断る。
/// 区切りの文字列などの分の余裕。厳密な上限は受け取りながら確かめる (`write_field`)。
const UPLOAD_BODY_OVERHEAD_BYTES: u64 = 1024 * 1024;

/// アップロードの本体。始まったときの上限を、受け取り終えるまで使う。
/// 途中で設定を変えても、続いているアップロードの扱いを変えないため。
struct UploadBody {
    multipart: Multipart,
    /// `multipart` が読んでいる要求の本体。断るときに、残りをここから読み捨てる。
    raw: SharedBody,
    /// 1つのファイルの上限。`None` なら上限なし。
    max_file_bytes: Option<u64>,
}

impl FromRequest<AppState> for UploadBody {
    type Rejection = MultipartRejection;

    /// 要求の大きさの上限は、1つのファイルの上限に multipart の区切りの分を足す。
    /// 上限なしなら、要求の大きさの上限 (axum の既定は 2MB) も外す。
    async fn from_request(req: Request, state: &AppState) -> Result<Self, Self::Rejection> {
        let max_file_bytes = state.running_settings.upload_max_bytes();
        let body_limit = match max_file_bytes {
            Some(max) => DefaultBodyLimit::max(
                usize::try_from(max.saturating_add(UPLOAD_BODY_OVERHEAD_BYTES))
                    .unwrap_or(usize::MAX),
            ),
            None => DefaultBodyLimit::disable(),
        };
        let (parts, body) = req.into_parts();
        let raw = SharedBody(Arc::new(Mutex::new(body)));
        let mut req = Request::from_parts(parts, Body::new(raw.clone()));
        body_limit.apply(&mut req);
        Ok(Self {
            multipart: Multipart::from_request(req, state).await?,
            raw,
            max_file_bytes,
        })
    }
}

/// 要求の本体。`Multipart` に渡した後も、続きを直に読める。
#[derive(Clone)]
struct SharedBody(Arc<Mutex<Body>>);

impl HttpBody for SharedBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let mut body = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Pin::new(&mut *body).poll_frame(cx)
    }
}

#[derive(Debug, Deserialize, IntoParams)]
struct UploadQuery {
    /// 置き先のフォルダーの、共有からの相対パス。省略時 (空文字列) は共有そのもの。
    #[serde(default)]
    path: String,
}

/// OpenAPI のための形。実際は `Multipart` で受け取る。
#[derive(Debug, Deserialize, ToSchema)]
#[allow(dead_code)]
struct ShareUploadRequest {
    /// 置くファイル。いくつでも並べられる。
    #[schema(value_type = Vec<String>, format = Binary)]
    file: Vec<Vec<u8>>,
}

/// 置いたファイル。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UploadedFile {
    /// 置いた名前。
    name: String,
    /// 同じ名前があったので、番号を付けた。
    renamed: bool,
    /// 中身が画像なのに拡張子が合っていなかったので、直した。
    extension_fixed: bool,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UploadResponse {
    /// 送った順。
    files: Vec<UploadedFile>,
}

/// 共有の中のフォルダーにファイルを置く。同じ名前があれば、番号を付けた名前で置く (上書きしない)。
///
/// 中身が画像なのに拡張子が合っていなければ直す (→ `fsops::fixed_extension`)。
/// いくつか送って途中で失敗したら、それまでに置いたものは残る (画面は1つずつ送る)。
#[utoipa::path(
    post,
    path = "/shares/{id}/upload",
    params(("id" = i64, Path), UploadQuery),
    request_body(content = ShareUploadRequest, content_type = "multipart/form-data"),
    responses(
        (status = CREATED, body = UploadResponse, description = "置いた"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "この場所に足せない"),
        (status = 404, body = crate::error::ErrorResponse, description = "共有・フォルダーが無い、見られない"),
        (status = 409, body = crate::error::ErrorResponse, description = "共有に書き込めない (`share_read_only`)"),
        (status = 413, body = crate::error::ErrorResponse, description = "1つのファイルが上限を超えた"),
        (status = 422, body = crate::error::ErrorResponse, description = "ファイルが無い、名前が使えない (`entryNameInvalid`)・表示しない名前 (`entryNameHidden`)"),
        (status = 507, body = crate::error::ErrorResponse, description = "置き先の空きが足りない"),
        (status = 503, body = crate::error::ErrorResponse, description = "共有のある NAS やディスクにつながらない"),
    )
)]
async fn upload_to_share(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<UploadQuery>,
    headers: HeaderMap,
    UploadBody {
        mut multipart,
        raw,
        max_file_bytes,
    }: UploadBody,
) -> Result<(StatusCode, Json<UploadResponse>), AppError> {
    let result = receive_upload(
        &user,
        &state,
        id,
        &query,
        &headers,
        &mut multipart,
        max_file_bytes,
    )
    .await;
    if result.is_err() {
        drop(multipart);
        discard_rest(raw).await;
    }
    result
}

/// 断ったアップロードの残りを読み捨てる時間の上限。
const DISCARD_LIMIT: Duration = Duration::from_secs(30);

/// 断る前に、送られてくる残りを読み捨てる。読まずに応答すると接続が切れ、ブラウザーは断った理由 (大きすぎる・
/// 空きが無いなど) を受け取れずに、通信の失敗とみなすため。時間を区切るのは、大きなファイルの残りを
/// 最後まで送らせ続けないため。間に合わなければ、理由は届かない。
///
/// `Multipart` を通さずに読む。`Multipart` は区切りを見つけるまでメモリに溜めるので、区切りの無いものを
/// 送り続けられると、断った要求のためにメモリを使い切るため。
async fn discard_rest(mut raw: SharedBody) {
    let rest = async {
        while let Some(Ok(_)) = std::future::poll_fn(|cx| Pin::new(&mut raw).poll_frame(cx)).await {
        }
    };
    let _ = tokio::time::timeout(DISCARD_LIMIT, rest).await;
}

async fn receive_upload(
    user: &AuthUser,
    state: &AppState,
    id: i64,
    query: &UploadQuery,
    headers: &HeaderMap,
    multipart: &mut Multipart,
    max_file_bytes: Option<u64>,
) -> Result<(StatusCode, Json<UploadResponse>), AppError> {
    let dir = resolve_existing(state, user, id, &query.path).await?;
    require(&dir, ShareAccess::Add)?;
    // 送られてくる大きさは、受け取り始める前に要求の大きさで見積もる (multipart の区切りの分だけ多めになる)。
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    if max_file_bytes.is_some_and(|max| declared > max.saturating_add(UPLOAD_BODY_OVERHEAD_BYTES)) {
        return Err(AppError::FileTooLarge);
    }
    let path = dir.canonical.clone();
    run_blocking(move || {
        fsops::ensure_dir(&path)?;
        fsops::remove_stale_temps(&path);
        fsops::ensure_space(&path, declared)
    })
    .await??;

    let rules = HiddenRules::load(state).await?;
    let mut files = Vec::new();
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(multipart_error_to_app_error)?
    {
        if field.name() != Some("file") {
            continue;
        }
        // 古いブラウザーは、送るファイルの場所まで名前に入れてくることがある。
        let sent = field.file_name().unwrap_or_default();
        let sent = sent.rsplit(['/', '\\']).next().unwrap_or_default();
        let name = validate_name(sent)?;
        ensure_placed_shown(&rules, &dir.canonical, &name, false, None).await?;
        let received = receive_file(&mut field, &dir.canonical, max_file_bytes).await?;
        let file = place_upload(state, &dir, &name, received).await?;
        record_or_warn(
            &state.pool,
            &OpRecord::in_share(
                Op::Upload,
                user,
                dir.root_id,
                &dir.root_name,
                vec![join_rel(&dir.rel, &file.0.name)],
            )
            .counts(1, Some(file.1)),
        )
        .await;
        files.push(file.0);
    }
    if files.is_empty() {
        return Err(AppError::Validation("no file was sent".to_string()));
    }
    // 置いたものが、一覧の表示を使うフォルダーの一覧に次の再スキャンを待たずに出るようにする。
    repoint::refresh_list_views(state, &dir.canonical, "an upload").await;
    Ok((StatusCode::CREATED, Json(UploadResponse { files })))
}

/// 受け取り終えた作業用のファイル。drop で消す (置いた後は、もう無いので何もしない)。
struct ReceivedFile {
    temp: PathBuf,
    head: Vec<u8>,
    size: u64,
}

impl Drop for ReceivedFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.temp);
    }
}

/// `field` を `dir` の中の作業用のファイルに書き込む。`max_bytes` を超えたら 413 (`None` なら上限なし)。
///
/// 作業用のファイルは置き先と同じフォルダーに作る。同じディスクの中なら、置くときに写し直さずに済むため。
/// 一覧に出ない名前で、無いときだけ作る (同じ名前の何かを書き換えないため)。
async fn receive_file(
    field: &mut axum::extract::multipart::Field<'_>,
    dir: &FsPath,
    max_bytes: Option<u64>,
) -> Result<ReceivedFile, AppError> {
    let temp = dir.join(format!(
        "{}{}.part",
        fsops::UPLOAD_TEMP_PREFIX,
        crate::api::random_hex::<8>()?
    ));
    let mut file = tokio::fs::File::create_new(&temp)
        .await
        .map_err(fsops::map_io_error)?;
    // 書き込みを待つ前に片付けの番を作る。接続が切れて途中で捨てられても、作業用のファイルを残さないため。
    let mut received = ReceivedFile {
        temp,
        head: Vec::new(),
        size: 0,
    };
    let written = write_field(field, &mut file, max_bytes).await;
    // 消す前に閉じる。Windows では開いたままのファイルを消せないため。
    drop(file);
    (received.head, received.size) = written?;
    Ok(received)
}

/// `field` を `file` に書き込み、頭の `SNIFF_BYTES` と大きさを返す。
async fn write_field(
    field: &mut axum::extract::multipart::Field<'_>,
    file: &mut tokio::fs::File,
    max_bytes: Option<u64>,
) -> Result<(Vec<u8>, u64), AppError> {
    let mut head = Vec::with_capacity(SNIFF_BYTES);
    let mut size: u64 = 0;
    while let Some(chunk) = field.chunk().await.map_err(multipart_error_to_app_error)? {
        size += chunk.len() as u64;
        if max_bytes.is_some_and(|max| size > max) {
            return Err(AppError::FileTooLarge);
        }
        if head.len() < SNIFF_BYTES {
            let take = (SNIFF_BYTES - head.len()).min(chunk.len());
            head.extend_from_slice(&chunk[..take]);
        }
        file.write_all(&chunk).await.map_err(fsops::map_io_error)?;
    }
    file.flush().await.map_err(fsops::map_io_error)?;
    Ok((head, size))
}

/// 受け取ったファイルに名前を付けて置く。置いたファイルと大きさを返す。
async fn place_upload(
    state: &AppState,
    dir: &Resolved,
    name: &str,
    received: ReceivedFile,
) -> Result<(UploadedFile, u64), AppError> {
    let wanted = fsops::fixed_extension(name, &received.head);
    let extension_fixed = wanted.is_some();
    let wanted = wanted.unwrap_or_else(|| name.to_string());
    let lock = state.share_dir_locks.get(&dir.canonical);
    let dir_path = dir.canonical.clone();
    let size = received.size;
    let placed = run_blocking(move || {
        let _guard = lock
            .lock()
            .map_err(|_| AppError::Io(std::io::Error::other("the folder lock is poisoned")))?;
        let placed = fsops::place_new_file(&received.temp, &dir_path, &wanted)?;
        Ok::<_, AppError>((placed, wanted))
    })
    .await??;
    let (placed, wanted) = placed;
    Ok((
        UploadedFile {
            renamed: placed != wanted,
            name: placed,
            extension_fixed,
        },
        size,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateShareFolderRequest {
    /// 作る場所 (フォルダー) の、共有からの相対パス。空文字列は共有そのもの。
    #[serde(default)]
    path: String,
    name: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SharePathResponse {
    /// 作った・名前を変えた後の場所の、共有からの相対パス。
    path: String,
}

/// 共有の中に新しいフォルダーを作る。
#[utoipa::path(
    post,
    path = "/shares/{id}/folders",
    params(("id" = i64, Path)),
    request_body = CreateShareFolderRequest,
    responses(
        (status = CREATED, body = SharePathResponse, description = "作った"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "この場所に足せない"),
        (status = 404, body = crate::error::ErrorResponse, description = "共有・フォルダーが無い、見られない"),
        (status = 409, body = crate::error::ErrorResponse, description = "共有に書き込めない (`share_read_only`)"),
        (status = 422, body = crate::error::ErrorResponse, description = "名前が使えない (`entryNameInvalid`)・同じ名前がある (`entryNameTaken`)・表示しない名前 (`entryNameHidden`)"),
        (status = 503, body = crate::error::ErrorResponse, description = "共有のある NAS やディスクにつながらない"),
    )
)]
async fn create_share_folder(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    AppJson(payload): AppJson<CreateShareFolderRequest>,
) -> Result<(StatusCode, Json<SharePathResponse>), AppError> {
    let new = resolve_parent_for_new(&state, &user, id, &payload.path, &payload.name).await?;
    require(&new.dir, ShareAccess::Add)?;
    let target = new.target.clone();
    run_blocking(move || fsops::create_dir_new(&target)).await??;
    let path = join_rel(&new.dir.rel, &new.name);
    record_or_warn(
        &state.pool,
        &OpRecord::in_share(
            Op::Mkdir,
            &user,
            new.dir.root_id,
            &new.dir.root_name,
            vec![path.clone()],
        ),
    )
    .await;
    Ok((StatusCode::CREATED, Json(SharePathResponse { path })))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RenameShareEntryRequest {
    /// 名前を変えるものの、共有からの相対パス。
    path: String,
    /// 新しい名前。
    name: String,
}

/// 共有の中のファイル・フォルダーの名前を変える。大文字・小文字だけの変更もできる。
/// 共有そのものと、中に別の共有を含むフォルダーは変えられない。
#[utoipa::path(
    post,
    path = "/shares/{id}/rename",
    params(("id" = i64, Path)),
    request_body = RenameShareEntryRequest,
    responses(
        (status = OK, body = SharePathResponse, description = "名前を変えた"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "この場所で名前を変えられない"),
        (status = 404, body = crate::error::ErrorResponse, description = "共有・ファイルが無い、見られない"),
        (status = 409, body = crate::error::ErrorResponse, description = "共有に書き込めない・ほかのアプリが開いている"),
        (status = 422, body = crate::error::ErrorResponse, description = "名前が使えない (`entryNameInvalid`)・同じ名前がある (`entryNameTaken`)・表示しない名前 (`entryNameHidden`)・共有そのものや共有を含むもの (`entryProtected`)・共有の除外で隠したものを中に含む (`entryContainsHidden`)"),
        (status = 503, body = crate::error::ErrorResponse, description = "共有のある NAS やディスクにつながらない"),
    )
)]
async fn rename_share_entry(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    AppJson(payload): AppJson<RenameShareEntryRequest>,
) -> Result<Json<SharePathResponse>, AppError> {
    let entry = resolve_existing(&state, &user, id, &payload.path).await?;
    require(&entry, ShareAccess::All)?;
    ensure_not_protected(&state, std::slice::from_ref(&entry)).await?;
    let name = validate_name(&payload.name)?;
    let parent_dir = entry
        .canonical
        .parent()
        .ok_or(AppError::NotFound)?
        .to_path_buf();
    let entry_path = entry.canonical.clone();
    let is_dir = run_blocking(move || entry_path.is_dir()).await?;
    let rules = HiddenRules::load(&state).await?;
    ensure_placed_shown(&rules, &parent_dir, &name, is_dir, Some(&entry.canonical)).await?;
    let from = entry.canonical.clone();
    let to = run_blocking(move || fsops::rename_entry(&from, &name)).await??;
    let parent = parent_rel(&entry.rel);
    let path = join_rel(parent, &fsops::file_name(&to));
    repoint::apply(
        &state,
        &[repoint::Change::Moved {
            from: entry.canonical.clone(),
            to,
        }],
    )
    .await;
    record_or_warn(
        &state.pool,
        &OpRecord::in_share(
            Op::Rename,
            &user,
            entry.root_id,
            &entry.root_name,
            vec![entry.rel.clone()],
        )
        .dest(LoggedPlace {
            root_id: entry.root_id,
            root_name: entry.root_name.clone(),
            path: path.clone(),
        }),
    )
    .await;
    Ok(Json(SharePathResponse { path }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListOnHomeRequest {
    /// 載せるフォルダーかファイルの、共有からの相対パス。空文字列は共有そのもの。
    #[serde(default)]
    path: String,
    /// 公開範囲。省略時は既定値。
    #[serde(default)]
    visibility: Option<Visibility>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListOnHomeCheckRequest {
    /// 載せるフォルダーかファイルの、共有からの相対パス。空文字列は共有そのもの。
    #[serde(default)]
    path: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListOnHomeCheckResponse {
    /// 「作成者のみ」以外で載せると、新しく作る代わりに戻すコンテンツ。無ければ `null`。
    restores: Option<RestoredContent>,
    /// 「作成者のみ」で載せるときの同じもの。管理者では、ほかの人のものを含まない。
    restores_as_private: Option<RestoredContent>,
}

/// ホームに載せる前の確かめ。新しく作る代わりに、ホームに出ていないコンテンツを戻すことになるかを返す。何も変えない。
#[utoipa::path(
    post,
    path = "/shares/{id}/list-on-home/check",
    params(("id" = i64, Path)),
    request_body = ListOnHomeCheckRequest,
    responses(
        (status = OK, body = ListOnHomeCheckResponse, description = "載せる前の確かめ"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 404, body = crate::error::ErrorResponse, description = "共有・フォルダー・ファイルが無い、見られない"),
        (status = 503, body = crate::error::ErrorResponse, description = "共有のある NAS やディスクにつながらない"),
    )
)]
async fn check_list_on_home(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    AppJson(payload): AppJson<ListOnHomeCheckRequest>,
) -> Result<Json<ListOnHomeCheckResponse>, AppError> {
    let entry = resolve_existing(&state, &user, id, &payload.path).await?;
    require(&entry, ShareAccess::Read)?;
    let path = crate::api::fs::path_to_string(entry.canonical)?;
    let content_type = path_content_type(&path).await?;
    Ok(Json(ListOnHomeCheckResponse {
        restores: find_restorable(&state.pool, &user, &path, content_type, false).await?,
        restores_as_private: find_restorable(&state.pool, &user, &path, content_type, true).await?,
    }))
}

/// 共有の中のフォルダーかファイルを、それを指すショートカットとしてホームに載せる。タイトルは名前から付ける。
/// 見られる場所なら載せられる (コンテンツの作成と同じ)。ホームに出ていないコンテンツで自分が戻せるものがその場所にあれば、
/// 新しく作らずにそれを戻す (→ docs/shares.md「ホームに載せる」)。
#[utoipa::path(
    post,
    path = "/shares/{id}/list-on-home",
    params(("id" = i64, Path)),
    request_body = ListOnHomeRequest,
    responses(
        (status = CREATED, body = AdminContentResponse, description = "載せた"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "admin が他人の非表示のものを戻すときのパスワードの確かめ直しが要る"),
        (status = 404, body = crate::error::ErrorResponse, description = "共有・フォルダー・ファイルが無い、見られない"),
        (status = 422, body = crate::error::ErrorResponse, description = "公開範囲が合わない"),
        (status = 503, body = crate::error::ErrorResponse, description = "共有のある NAS やディスクにつながらない"),
    )
)]
async fn list_on_home(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    AppJson(payload): AppJson<ListOnHomeRequest>,
) -> Result<(StatusCode, Json<AdminContentResponse>), AppError> {
    let dir = resolve_existing(&state, &user, id, &payload.path).await?;
    require(&dir, ShareAccess::Read)?;
    let path = crate::api::fs::path_to_string(dir.canonical.clone())?;
    let record = OpRecord::in_share(
        Op::ListOnHome,
        &user,
        dir.root_id,
        &dir.root_name,
        vec![dir.rel.clone()],
    );
    let created =
        crate::api::contents::list_path_on_home(&state, &user, path, payload.visibility, &record)
            .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(create_share_folder))
        .routes(routes!(rename_share_entry))
        .routes(routes!(check_list_on_home))
        .routes(routes!(list_on_home))
        .routes(routes!(upload_to_share))
}
