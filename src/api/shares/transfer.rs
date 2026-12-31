//! 共有の中のコピー・移動・削除の口と、その進み具合の口。
//!
//! どれも裏で続く処理 (→ `jobs`) として走らせ、すぐに 202 で返す。始める前の確かめ (`.../check`) で、
//! 置き先の同じ名前・大きさ・空き、消すと開けなくなるコンテンツを画面に伝えられる。
//!
//! できることは、コピーが元で「見る」以上、移動・削除が元で「すべて」、置き先で「追加できる」以上。
//! 置き先の同じ名前を上書きするには、置き先でも「すべて」が要る (「追加できる」は、今あるものを消せないため)。

use std::collections::{BTreeSet, HashMap};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use axum::Json;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::error_detail::ValidationDetail;
use crate::api::hidden::HiddenRules;
use crate::auth::AuthUser;
use crate::error::{AppError, AppJson, run_blocking};
use crate::state::AppState;

use super::browse::{ListedAs, load_registered};
use super::fsops::{self, TrashPolicy};
use super::jobs::{Completion, Job, JobOp, ShareJobResponse};
use super::paths::{
    Resolved, canonical_paths, ensure_not_protected, ensure_nothing_hidden_inside,
    ensure_placed_shown, resolve_chosen, resolve_existing,
};
use super::repoint::{self, Change};
use super::{SELECTION_BODY_MAX_BYTES, ShareAccess, nothing_chosen_error, require};
use crate::api::fs::join_rel;
use crate::api::operations::{self, LoggedPlace, Op, OpRecord, OpResult, record_or_warn};

/// コピーか移動か。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum TransferOp {
    Copy,
    Move,
}

/// 置き先に同じ名前があるときの扱い。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum OnConflict {
    /// 新しいものを用意できてから、今あるものを消して (ごみ箱があればごみ箱へ) 置く。置き先で「すべて」が要る。
    Overwrite,
    /// 番号を付けた名前で置く。
    Rename,
    /// 置かない。
    Skip,
}

/// 動かす・写すもの。どれも同じ共有の中。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TransferFrom {
    share_id: i64,
    /// 共有からの相対パス。
    paths: Vec<String>,
}

/// 置き先のフォルダー。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TransferTo {
    share_id: i64,
    /// 共有からの相対パス。空文字列は共有そのもの。
    #[serde(default)]
    path: String,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TransferCheckRequest {
    op: TransferOp,
    from: TransferFrom,
    to: TransferTo,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TransferRequest {
    op: TransferOp,
    from: TransferFrom,
    to: TransferTo,
    on_conflict: OnConflict,
}

/// 置き先に既にある同じ名前のもの。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TransferConflict {
    name: String,
    /// 置き先にあるものがフォルダーか。
    is_dir: bool,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TransferCheckResponse {
    /// 置き先に同じ名前があるもの。同じフォルダーの中へのコピー (番号を付けて写す) と、
    /// 同じフォルダーの中への移動 (何もしない) は含めない。
    conflicts: Vec<TransferConflict>,
    /// 動かす・写すファイルの大きさの合計。
    total_bytes: u64,
    /// 置き先のディスクの空き。
    available_bytes: u64,
    /// 上書きで消える置き先のものを、OS のごみ箱へ送れるか。偽なら、上書きすると元に戻せない。
    trash: bool,
    /// 上書きすると、中身が変わるか開けなくなるコンテンツ (フォルダーの登録先かショートカットの先が、`conflicts` のものかその中)。
    /// 見ている人の管理画面の一覧に出ないもの (他人の「作成者のみ」) は含めない。
    listed: Vec<ListedAs>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JobStartedResponse {
    /// 進み具合を `GET /shares/jobs/{id}` で読む。
    job_id: String,
}

/// 動かす・写す1つ。
struct Source {
    resolved: Resolved,
    name: String,
    is_dir: bool,
    bytes: u64,
    items: u64,
}

struct PreparedTransfer {
    sources: Vec<Source>,
    dest: Resolved,
}

impl PreparedTransfer {
    fn total(&self) -> (u64, u64) {
        self.sources.iter().fold((0, 0), |(items, bytes), source| {
            (items + source.items, bytes + source.bytes)
        })
    }
}

/// 選んだものと置き先を解決し、できることを確かめる。
async fn prepare_transfer(
    state: &AppState,
    user: &AuthUser,
    op: TransferOp,
    from: &TransferFrom,
    to: &TransferTo,
) -> Result<PreparedTransfer, AppError> {
    if from.paths.is_empty() {
        return Err(nothing_chosen_error());
    }
    let dest = resolve_existing(state, user, to.share_id, &to.path).await?;
    require(&dest, ShareAccess::Add)?;
    let resolved = resolve_chosen(state, user, from.share_id, &from.paths).await?;
    let needed = match op {
        TransferOp::Copy => ShareAccess::Read,
        TransferOp::Move => ShareAccess::All,
    };
    for source in &resolved {
        require(source, needed)?;
    }
    match op {
        TransferOp::Copy => ensure_nothing_hidden_inside(state, &resolved).await?,
        TransferOp::Move => ensure_not_protected(state, &resolved).await?,
    }
    let dest_dir = dest.canonical.clone();
    let sources = run_blocking(move || {
        fsops::ensure_dir(&dest_dir)?;
        resolved
            .into_iter()
            .map(|resolved| {
                fsops::ensure_not_into_itself(&resolved.canonical, &dest_dir)?;
                let (bytes, items) = fsops::tree_size(&resolved.canonical)?;
                Ok(Source {
                    name: fsops::file_name(&resolved.canonical),
                    is_dir: std::fs::symlink_metadata(&resolved.canonical)
                        .map_err(fsops::map_io_error)?
                        .is_dir(),
                    resolved,
                    bytes,
                    items,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()
    })
    .await??;
    let rules = HiddenRules::load(state).await?;
    for source in &sources {
        ensure_placed_shown(
            &rules,
            &dest.canonical,
            &source.name,
            source.is_dir,
            Some(&source.resolved.canonical),
        )
        .await?;
    }
    Ok(PreparedTransfer { sources, dest })
}

/// 置き先にある、`source` と同じ名前の別のもの。
fn conflict_of(source: &Source, dest_dir: &FsPath) -> Option<TransferConflict> {
    let target = dest_dir.join(&source.name);
    if !fsops::exists(&target) || fsops::same_entry(&source.resolved.canonical, &target) {
        return None;
    }
    Some(TransferConflict {
        name: source.name.clone(),
        is_dir: std::fs::symlink_metadata(&target).is_ok_and(|metadata| metadata.is_dir()),
    })
}

/// コピー・移動を始める前の確かめ。置き先の同じ名前・大きさ・空きと、上書きで響くコンテンツを返す。何も変えない。
#[utoipa::path(
    post,
    path = "/shares/transfer/check",
    request_body = TransferCheckRequest,
    responses(
        (status = OK, body = TransferCheckResponse, description = "始める前の確かめ"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "元か置き先で、この操作ができない"),
        (status = 404, body = crate::error::ErrorResponse, description = "共有・ファイル・置き先が無い、見られない"),
        (status = 422, body = crate::error::ErrorResponse, description = "何も選んでいない・フォルダーをそれ自身の中へ (`transferIntoItself`)・共有そのものや共有を含むもの (`entryProtected`)・置き先で表示しない名前になる (`entryNameHidden`)・共有の除外で隠したものを中に含む (`entryContainsHidden`)・中に読めない所がある (`folderUnreadable`)"),
        (status = 503, body = crate::error::ErrorResponse, description = "共有のある NAS やディスクにつながらない"),
    )
)]
async fn check_transfer(
    user: AuthUser,
    State(state): State<AppState>,
    AppJson(payload): AppJson<TransferCheckRequest>,
) -> Result<Json<TransferCheckResponse>, AppError> {
    let prepared = prepare_transfer(&state, &user, payload.op, &payload.from, &payload.to).await?;
    let (_, total_bytes) = prepared.total();
    let share_trash = state.share_trash.clone();
    let dest_dir = prepared.dest.canonical.clone();
    let (conflicts, available_bytes, trash) = run_blocking(move || {
        let dest_dir = &prepared.dest.canonical;
        let conflicts: Vec<TransferConflict> = prepared
            .sources
            .iter()
            .filter_map(|source| conflict_of(source, dest_dir))
            .collect();
        let available_bytes = fs4::available_space(dest_dir).map_err(fsops::map_io_error)?;
        Ok::<_, AppError>((conflicts, available_bytes, share_trash.available(dest_dir)))
    })
    .await??;
    let doomed: Vec<PathBuf> = conflicts
        .iter()
        .map(|conflict| dest_dir.join(&conflict.name))
        .collect();
    let listed = listed_under(&state, &user, &doomed).await?;
    Ok(Json(TransferCheckResponse {
        conflicts,
        total_bytes,
        available_bytes,
        trash,
        listed,
    }))
}

/// コピー・移動を始める。進み具合は `GET /shares/jobs/{id}` で読む。
///
/// 置き先の同じ名前は `onConflict` で扱う。上書きは、新しいものを用意できてから、今あるものをごみ箱へ送って置く
/// (ごみ箱を使えない場所では完全に消す)。同じフォルダーの中へのコピーは、番号を付けた名前で写す。
#[utoipa::path(
    post,
    path = "/shares/transfer",
    request_body = TransferRequest,
    responses(
        (status = ACCEPTED, body = JobStartedResponse, description = "始めた"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "元か置き先で、この操作ができない (上書きには置き先で「すべて」が要る)"),
        (status = 404, body = crate::error::ErrorResponse, description = "共有・ファイル・置き先が無い、見られない"),
        (status = 422, body = crate::error::ErrorResponse, description = "何も選んでいない・フォルダーをそれ自身の中へ (`transferIntoItself`)・共有そのものや共有を含むもの (`entryProtected`)・置き先で表示しない名前になる (`entryNameHidden`)・共有の除外で隠したものを中に含む (`entryContainsHidden`)・中に読めない所がある (`folderUnreadable`)"),
        (status = 507, body = crate::error::ErrorResponse, description = "置き先の空きが足りない (コピー)"),
        (status = 503, body = crate::error::ErrorResponse, description = "共有のある NAS やディスクにつながらない"),
    )
)]
async fn start_transfer(
    user: AuthUser,
    State(state): State<AppState>,
    AppJson(payload): AppJson<TransferRequest>,
) -> Result<(StatusCode, Json<JobStartedResponse>), AppError> {
    let prepared = prepare_transfer(&state, &user, payload.op, &payload.from, &payload.to).await?;
    if payload.on_conflict == OnConflict::Overwrite {
        ensure_overwritable(&state, &user, &prepared, payload.to.share_id).await?;
    }
    let (total_items, total_bytes) = prepared.total();
    if payload.op == TransferOp::Copy {
        let dest_dir = prepared.dest.canonical.clone();
        run_blocking(move || fsops::ensure_space(&dest_dir, total_bytes)).await??;
    }
    let (job_op, share_op) = match payload.op {
        TransferOp::Copy => (JobOp::Copy, Op::Copy),
        TransferOp::Move => (JobOp::Move, Op::Move),
    };
    let job = state
        .share_jobs
        .start(user.id, job_op, total_items, total_bytes)?;
    let first = &prepared.sources[0].resolved;
    let log_id = record_or_warn(
        &state.pool,
        &OpRecord::in_share(
            share_op,
            &user,
            first.root_id,
            &first.root_name,
            prepared
                .sources
                .iter()
                .map(|source| source.resolved.rel.clone())
                .collect(),
        )
        .dest(LoggedPlace {
            root_id: prepared.dest.root_id,
            root_name: prepared.dest.root_name.clone(),
            path: prepared.dest.rel.clone(),
        })
        .result(OpResult::Running),
    )
    .await;
    let job_id = job.id.clone();
    operations::spawn_with_client_ip(run_transfer(
        state,
        job,
        log_id,
        prepared,
        payload.op,
        payload.on_conflict,
        user,
    ));
    Ok((StatusCode::ACCEPTED, Json(JobStartedResponse { job_id })))
}

/// 上書きしてよいか。置き先で「すべて」ができ、上書きされるものが共有でも共有を含むものでもなく、
/// 動かす・写すものを含んでいない (含んでいれば、消すと元も消える) こと。
async fn ensure_overwritable(
    state: &AppState,
    user: &AuthUser,
    prepared: &PreparedTransfer,
    dest_share_id: i64,
) -> Result<(), AppError> {
    require(&prepared.dest, ShareAccess::All)?;
    for source in &prepared.sources {
        let target = prepared.dest.canonical.join(&source.name);
        let source_path = source.resolved.canonical.clone();
        let check = target.clone();
        let taken =
            run_blocking(move || fsops::exists(&check) && !fsops::same_entry(&source_path, &check))
                .await?;
        if !taken {
            continue;
        }
        let target = resolve_existing(
            state,
            user,
            dest_share_id,
            &join_rel(&prepared.dest.rel, &source.name),
        )
        .await?;
        ensure_not_protected(state, std::slice::from_ref(&target)).await?;
        if source.resolved.canonical.starts_with(&target.canonical) {
            return Err(AppError::ValidationDetailed {
                message: "cannot overwrite a folder that holds what is being moved or copied"
                    .to_string(),
                detail: ValidationDetail::TransferIntoItself,
            });
        }
    }
    Ok(())
}

/// 実際に済んだこと。進み具合の表示 (飛ばしたものも済んだものに数えて全体まで進める) とは別に持つ。
#[derive(Default)]
struct Applied {
    /// DB に映したコンテンツ。一覧の表示は最後にまとめて読み直す。
    repointed: BTreeSet<i64>,
    /// 置いたものの数と大きさ。操作の記録に書く。
    items: u64,
    bytes: u64,
}

/// コピー・移動を1つずつ進め、終わったら DB に映して記録を閉じる。
async fn run_transfer(
    state: AppState,
    job: Arc<Job>,
    log_id: Option<i64>,
    prepared: PreparedTransfer,
    op: TransferOp,
    on_conflict: OnConflict,
    user: AuthUser,
) {
    let mut applied = Applied::default();
    let result = transfer_all(
        &state,
        &job,
        &prepared,
        op,
        on_conflict,
        &user,
        &mut applied,
    )
    .await;
    // 移動は、入れた先の一覧の表示の読み直しまで `repoint` が受け持つ。
    repoint::refresh_after_change(&state, std::mem::take(&mut applied.repointed));
    if op == TransferOp::Copy {
        repoint::refresh_list_views(&state, &prepared.dest.canonical, "a file operation").await;
    }
    finish(
        &state,
        &job,
        log_id,
        &result,
        (applied.items, Some(applied.bytes)),
    )
    .await;
}

async fn transfer_all(
    state: &AppState,
    job: &Arc<Job>,
    prepared: &PreparedTransfer,
    op: TransferOp,
    on_conflict: OnConflict,
    user: &AuthUser,
    applied: &mut Applied,
) -> Result<Completion, AppError> {
    let mut completion = Completion::Done;
    let mut progress_items = 0;
    let mut progress_bytes = 0;
    // 元が残ったもの。後で止まったときに、ログから辿れるようにする。
    let mut source_left: Vec<&str> = Vec::new();
    // この処理で置いたもの。大文字・小文字だけが違う名前は、置き先によって同じものになるので、まとめて引く。
    let mut placed_here: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for source in &prepared.sources {
        if job.progress.is_cancelled() {
            completion = Completion::Stopped;
            break;
        }
        let step = Step {
            src: source.resolved.canonical.clone(),
            dest_dir: prepared.dest.canonical.clone(),
            name: source.name.clone(),
            op,
            on_conflict,
            placed_here: placed_here
                .get(&folded(&source.name))
                .cloned()
                .unwrap_or_default(),
        };
        let job_in = Arc::clone(job);
        let trash = state.share_trash.clone();
        let (outcome, result) = run_blocking(move || {
            let mut outcome = StepOutcome::default();
            let result = step.run(&job_in, &trash, &mut outcome);
            (outcome, result)
        })
        .await?;
        // 置くのに失敗しても、消してしまったものは記録に残す。
        if outcome
            .changes
            .iter()
            .any(|change| matches!(change, Change::Overwritten(_) | Change::Deleted(_)))
        {
            log_overwritten(
                state,
                user,
                &prepared.dest,
                &source.name,
                outcome.removed_bytes,
            )
            .await;
        }
        // 1つ動かすごとに DB に映す。最後にまとめて映すと、途中で WebLAV を終了したときに、動かし終えたものの
        // 登録が古い場所を指したまま残るため。
        applied
            .repointed
            .extend(repoint::apply_to_db(state, &outcome.changes).await);
        // 置き先は完全なので、済んだものとして数え、残りも続けて移す。元に残ったことは最後に伝える。
        match result {
            Ok(Completion::Done) => {}
            Ok(Completion::Stopped) => {
                completion = Completion::Stopped;
                break;
            }
            Err(AppError::MoveSourceLeft) => source_left.push(&source.name),
            Err(err) => {
                // 先に元が残ったものがあっても、ここで止まった理由を伝える。止まったものは元が残っている (写し終えるまで消さない)。
                if !source_left.is_empty() {
                    tracing::warn!(job = %job.id, left = ?source_left, "a share job stopped after leaving part of moved sources");
                }
                return Err(err);
            }
        }
        if let Some(placed) = outcome.placed {
            // 番号を付けて置いたものも守れるよう、選んだ名前でなく、実際に置いた名前で覚える。
            placed_here
                .entry(folded(&fsops::file_name(&placed)))
                .or_default()
                .push(placed);
            applied.items += source.items;
            applied.bytes += source.bytes;
        }
        // 移動 (名前の付け替え) と飛ばしたものは中を数えないので、済んだ分を選んだものごとにそろえる。
        progress_items += source.items;
        progress_bytes += source.bytes;
        job.progress
            .items
            .fetch_max(progress_items, Ordering::Relaxed);
        job.progress
            .bytes
            .fetch_max(progress_bytes, Ordering::Relaxed);
    }
    // 中止しても、元が残ったことのほうを伝える。元を消してもらわないと、同じものが2か所に残るため。
    if !source_left.is_empty() {
        return Err(AppError::MoveSourceLeft);
    }
    Ok(completion)
}

/// 上書きで消したものを、削除の1行として残す。誰が何を消したかを記録から辿れるようにするため。
async fn log_overwritten(
    state: &AppState,
    user: &AuthUser,
    dest: &Resolved,
    name: &str,
    bytes: Option<u64>,
) {
    record_or_warn(
        &state.pool,
        &OpRecord::in_share(
            Op::Delete,
            user,
            dest.root_id,
            &dest.root_name,
            vec![join_rel(&dest.rel, name)],
        )
        .counts(1, bytes),
    )
    .await;
}

/// 1つ分のコピー・移動でしたこと。途中で失敗しても、それまでにした分が入る。
#[derive(Default)]
struct StepOutcome {
    /// DB に映す変更。
    changes: Vec<Change>,
    /// 実際に置いた場所。飛ばした・同じフォルダーの中への移動・中止なら `None`。
    placed: Option<PathBuf>,
    /// 上書きで消した、置き先にあったものの大きさ。
    removed_bytes: Option<u64>,
}

/// 1つ分のコピー・移動。
struct Step {
    src: PathBuf,
    dest_dir: PathBuf,
    name: String,
    op: TransferOp,
    on_conflict: OnConflict,
    /// 同じ処理で先に置いたもののうち、置き先によっては `name` と同じものになる名前のもの。
    placed_here: Vec<PathBuf>,
}

/// 大文字・小文字と、濁点の付け方の違いを除いた名前。
fn folded(name: &str) -> String {
    crate::api::file_filter::nfc(name).to_lowercase()
}

impl Step {
    /// ブロッキングI/Oを行うため、`run_blocking` の中で呼ぶこと。
    fn run(
        self,
        job: &Job,
        trash: &TrashPolicy,
        outcome: &mut StepOutcome,
    ) -> Result<Completion, AppError> {
        let mut taken = fsops::TakenName::Refuse;
        let target = self.dest_dir.join(&self.name);
        if fsops::exists(&target) {
            if fsops::same_entry(&self.src, &target) {
                match self.op {
                    // 同じフォルダーの中への移動は、何もしない。
                    TransferOp::Move => return Ok(Completion::Done),
                    TransferOp::Copy => taken = fsops::TakenName::Number,
                }
            } else {
                match self.on_conflict {
                    OnConflict::Skip => {
                        job.skip();
                        return Ok(Completion::Done);
                    }
                    OnConflict::Rename => taken = fsops::TakenName::Number,
                    // 上書きしてよいと選んだのは、前からあるもの。一緒に選んだものどうしがぶつかったら
                    // (大文字・小文字を区別しない置き先など)、先に置いたものを消さずに番号を付ける。
                    OnConflict::Overwrite
                        if self
                            .placed_here
                            .iter()
                            .any(|placed| fsops::same_entry(placed, &target)) =>
                    {
                        taken = fsops::TakenName::Number;
                    }
                    OnConflict::Overwrite => {
                        return self.overwrite(target, job, trash, outcome);
                    }
                }
            }
        }
        match self.op {
            TransferOp::Copy => {
                outcome.placed =
                    fsops::copy_tree(&self.src, &self.dest_dir, &self.name, taken, &job.progress)?;
                Ok(if outcome.placed.is_some() {
                    Completion::Done
                } else {
                    Completion::Stopped
                })
            }
            TransferOp::Move => {
                let Some(moved) =
                    fsops::move_entry(&self.src, &self.dest_dir, &self.name, taken, &job.progress)?
                else {
                    return Ok(Completion::Stopped);
                };
                outcome.placed = Some(moved.to.clone());
                // 元が残っても置き先は完全なので、コンテンツは置き先へ付け替える。
                outcome.changes.push(Change::Moved {
                    from: self.src,
                    to: moved.to,
                });
                if moved.source_left {
                    Err(AppError::MoveSourceLeft)
                } else {
                    Ok(Completion::Done)
                }
            }
        }
    }

    /// 今ある `target` と置き換える。消すのは新しいものを用意できてからなので、中止しても、用意するのに
    /// 失敗しても `target` は残る (→ `fsops::copy_over`・`fsops::move_over`)。
    fn overwrite(
        self,
        target: PathBuf,
        job: &Job,
        trash: &TrashPolicy,
        outcome: &mut StepOutcome,
    ) -> Result<Completion, AppError> {
        outcome.removed_bytes = size_to_record(&target);
        let mut replaced = fsops::OverwriteOutcome::default();
        let result = match self.op {
            TransferOp::Copy => {
                fsops::copy_over(&self.src, &target, &job.progress, trash, &mut replaced)
            }
            TransferOp::Move => {
                fsops::move_over(&self.src, &target, &job.progress, trash, &mut replaced)
            }
        };
        if replaced.placed {
            outcome.changes.push(Change::Overwritten(target.clone()));
        } else if replaced.target_removed {
            // 置けなかったときは、ふつうの削除と同じ。
            outcome.changes.push(Change::Deleted(target.clone()));
        }
        if matches!(result, Ok(true) | Err(AppError::MoveSourceLeft)) {
            outcome.placed = Some(target.clone());
        }
        if self.op == TransferOp::Move && outcome.placed.is_some() {
            outcome.changes.push(Change::Moved {
                from: self.src,
                to: target,
            });
        }
        result.map(|placed| {
            if placed {
                Completion::Done
            } else {
                Completion::Stopped
            }
        })
    }
}

/// 消すものの大きさ。消した後には測れないので、先に測る。記録に書くだけのものなので、中に読めない所があって
/// 測れなくても、消すのは止めない。
fn size_to_record(path: &FsPath) -> Option<u64> {
    fsops::tree_size(path).ok().map(|(bytes, _)| bytes)
}

/// 処理と記録を閉じる。`done` は、記録に書く実際に済んだものの数と大きさ (測れなかったときは `None`)。
async fn finish(
    state: &AppState,
    job: &Job,
    log_id: Option<i64>,
    result: &Result<Completion, AppError>,
    done: (u64, Option<u64>),
) {
    if let Err(err) = result {
        tracing::info!(job = %job.id, error = %crate::error::error_chain(err), "a share job failed");
    }
    // 記録を閉じてから処理を終わったことにする。終わったのを見た画面やテストが記録を読んだとき、
    // まだ途中のままになっていないように。
    if let Some(log_id) = log_id {
        close_log(state, log_id, result, done).await;
    }
    job.finish(result);
}

async fn close_log(
    state: &AppState,
    log_id: i64,
    result: &Result<Completion, AppError>,
    (items, bytes): (u64, Option<u64>),
) {
    let (state_code, error) = match result {
        Ok(Completion::Stopped) => (OpResult::Cancelled, None),
        Ok(Completion::Done) => (OpResult::Succeeded, None),
        Err(err) => (OpResult::Failed, Some(err.code().to_string())),
    };
    operations::finish(
        &state.pool,
        log_id,
        state_code,
        items,
        bytes,
        error.as_deref(),
    )
    .await;
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeleteCheckRequest {
    /// 消すものの、共有からの相対パス。
    paths: Vec<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeleteRequest {
    paths: Vec<String>,
    /// 完全に消す。偽なら、ごみ箱へ送る (使えない場所では 409 `trash_unavailable`)。
    #[serde(default)]
    permanent: bool,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeleteCheckResponse {
    /// 消すものをどれもごみ箱へ送れるか。偽なら、消すと元に戻せない。
    trash: bool,
    /// 消すと開けなくなるコンテンツ (フォルダーの登録先かショートカットの先が、消すものかその中)。
    /// 見ている人の管理画面の一覧に出ないもの (他人の「作成者のみ」) は含めない。
    listed: Vec<ListedAs>,
}

/// 登録先か先が `doomed` (実体のパス) のどれかかその中である、フォルダーのコンテンツとショートカット。
/// `user` の管理画面の一覧に出ないもの (他人の「作成者のみ」) は含めない。「非表示」は、戻せば開くものなので含める。
async fn listed_under(
    state: &AppState,
    user: &AuthUser,
    doomed: &[PathBuf],
) -> Result<Vec<ListedAs>, AppError> {
    let doomed = doomed
        .iter()
        .map(|path| crate::api::fs::stored_path(path))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(load_registered(&state.pool, user)
        .await?
        .into_iter()
        .filter(|row| {
            doomed
                .iter()
                .any(|path| FsPath::new(&row.path).starts_with(path))
        })
        .map(|row| row.listed_as)
        .collect())
}

/// 消すものを解決し、できることを確かめる。
async fn prepare_delete(
    state: &AppState,
    user: &AuthUser,
    id: i64,
    paths: &[String],
) -> Result<Vec<Resolved>, AppError> {
    if paths.is_empty() {
        return Err(nothing_chosen_error());
    }
    let resolved = resolve_chosen(state, user, id, paths).await?;
    for entry in &resolved {
        require(entry, ShareAccess::All)?;
    }
    ensure_not_protected(state, &resolved).await?;
    Ok(resolved)
}

/// 消すものがどれもごみ箱へ送れるか。
async fn all_trashable(state: &AppState, entries: &[Resolved]) -> Result<bool, AppError> {
    let trash = state.share_trash.clone();
    let paths = canonical_paths(entries);
    run_blocking(move || paths.iter().all(|path| trash.available(path))).await
}

/// 消す前の確かめ。ごみ箱へ送れるかと、消すと開けなくなるコンテンツを返す。何も変えない。
#[utoipa::path(
    post,
    path = "/shares/{id}/delete/check",
    params(("id" = i64, Path)),
    request_body = DeleteCheckRequest,
    responses(
        (status = OK, body = DeleteCheckResponse, description = "消す前の確かめ"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "この場所で消せない"),
        (status = 404, body = crate::error::ErrorResponse, description = "共有・ファイルが無い、見られない"),
        (status = 422, body = crate::error::ErrorResponse, description = "何も選んでいない・共有そのものや共有を含むもの (`entryProtected`)・共有の除外で隠したものを中に含む (`entryContainsHidden`)"),
        (status = 503, body = crate::error::ErrorResponse, description = "共有のある NAS やディスクにつながらない"),
    )
)]
async fn check_delete(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    AppJson(payload): AppJson<DeleteCheckRequest>,
) -> Result<Json<DeleteCheckResponse>, AppError> {
    let entries = prepare_delete(&state, &user, id, &payload.paths).await?;
    let trash = all_trashable(&state, &entries).await?;
    let listed = listed_under(&state, &user, &canonical_paths(&entries)).await?;
    Ok(Json(DeleteCheckResponse { trash, listed }))
}

/// 消し始める。進み具合は `GET /shares/jobs/{id}` で読む。
#[utoipa::path(
    post,
    path = "/shares/{id}/delete",
    params(("id" = i64, Path)),
    request_body = DeleteRequest,
    responses(
        (status = ACCEPTED, body = JobStartedResponse, description = "始めた"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "この場所で消せない"),
        (status = 404, body = crate::error::ErrorResponse, description = "共有・ファイルが無い、見られない"),
        (status = 409, body = crate::error::ErrorResponse, description = "ごみ箱を使えない場所 (`trash_unavailable`)"),
        (status = 422, body = crate::error::ErrorResponse, description = "何も選んでいない・共有そのものや共有を含むもの (`entryProtected`)・共有の除外で隠したものを中に含む (`entryContainsHidden`)"),
        (status = 503, body = crate::error::ErrorResponse, description = "共有のある NAS やディスクにつながらない"),
    )
)]
async fn start_delete(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    AppJson(payload): AppJson<DeleteRequest>,
) -> Result<(StatusCode, Json<JobStartedResponse>), AppError> {
    let entries = prepare_delete(&state, &user, id, &payload.paths).await?;
    if !payload.permanent && !all_trashable(&state, &entries).await? {
        return Err(AppError::TrashUnavailable);
    }
    let job = state.share_jobs.start(
        user.id,
        JobOp::Delete,
        u64::try_from(entries.len()).unwrap_or(u64::MAX),
        0,
    )?;
    let log_id = record_or_warn(
        &state.pool,
        &OpRecord::in_share(
            Op::Delete,
            &user,
            entries[0].root_id,
            &entries[0].root_name,
            entries.iter().map(|entry| entry.rel.clone()).collect(),
        )
        .result(OpResult::Running),
    )
    .await;
    let job_id = job.id.clone();
    let paths = entries.into_iter().map(|entry| entry.canonical).collect();
    operations::spawn_with_client_ip(run_delete(state, job, log_id, paths, payload.permanent));
    Ok((StatusCode::ACCEPTED, Json(JobStartedResponse { job_id })))
}

/// 選んだもの1つを消した結果。
enum Deletion {
    /// 消し終えた。消す前に測った大きさ (測れなかったら `None`) を持つ。
    Done(Option<u64>),
    /// 中止で、何も消していない。
    NotStarted,
    /// 完全に消す途中で止まり、一部だけ消えたかもしれない。失敗で止まったなら、その理由を持つ。
    Partial(Option<AppError>),
}

async fn run_delete(
    state: AppState,
    job: Arc<Job>,
    log_id: Option<i64>,
    paths: Vec<PathBuf>,
    permanent: bool,
) {
    let mut changes = Vec::new();
    let mut result = Ok(Completion::Done);
    let mut bytes = Some(0_u64);
    // 中を消す途中で止まり、一部だけ消えたかもしれないフォルダー。
    let mut partly_deleted = None;
    for path in paths {
        if job.progress.is_cancelled() {
            result = Ok(Completion::Stopped);
            break;
        }
        let trash = state.share_trash.clone();
        let target = path.clone();
        let measuring = Arc::clone(&job);
        let deleted = run_blocking(move || -> Result<Deletion, AppError> {
            let size = size_to_record(&target);
            // 大きなフォルダーは測るのに時間がかかるので、その間の中止も効かせる。
            if measuring.progress.is_cancelled() {
                return Ok(Deletion::NotStarted);
            }
            if !permanent {
                fsops::send_to_trash(&[target], &trash)?;
                return Ok(Deletion::Done(size));
            }
            let is_dir = target.is_dir();
            match fsops::delete_permanently(&target, &measuring.progress) {
                Ok(true) => Ok(Deletion::Done(size)),
                Ok(false) if is_dir => Ok(Deletion::Partial(None)),
                Ok(false) => Ok(Deletion::NotStarted),
                Err(err) if is_dir => Ok(Deletion::Partial(Some(err))),
                Err(err) => Err(err),
            }
        })
        .await;
        match deleted {
            Ok(Ok(Deletion::NotStarted)) => {
                result = Ok(Completion::Stopped);
                break;
            }
            Ok(Ok(Deletion::Partial(err))) => {
                result = err.map_or(Ok(Completion::Stopped), Err);
                partly_deleted = Some(path);
                // どこまで消えたかは測っていないので、大きさは分からないものにする。
                bytes = None;
                break;
            }
            Ok(Ok(Deletion::Done(size))) => {
                bytes = bytes.zip(size).map(|(sum, size)| sum + size);
                changes.push(Change::Deleted(path));
                job.progress.add_item();
            }
            Ok(Err(err)) | Err(err) => {
                result = Err(err);
                break;
            }
        }
    }
    repoint::apply(&state, &changes).await;
    if let Some(path) = partly_deleted {
        repoint::refresh_after_partial_deletion(&state, &path).await;
    }
    let deleted = job.progress.items.load(Ordering::Relaxed);
    finish(&state, &job, log_id, &result, (deleted, bytes)).await;
}

/// 自分のコピー・移動・削除の処理。走っているものと、終わってから少しの間のもの。
#[utoipa::path(
    get,
    path = "/shares/jobs",
    responses(
        (status = OK, body = Vec<ShareJobResponse>, description = "処理の一覧"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
    )
)]
async fn list_jobs(user: AuthUser, State(state): State<AppState>) -> Json<Vec<ShareJobResponse>> {
    Json(
        state
            .share_jobs
            .list(user.id)
            .iter()
            .map(|job| job.snapshot())
            .collect(),
    )
}

/// 処理の進み具合。
#[utoipa::path(
    get,
    path = "/shares/jobs/{id}",
    params(("id" = String, Path)),
    responses(
        (status = OK, body = ShareJobResponse, description = "進み具合"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 404, body = crate::error::ErrorResponse, description = "無い (ほかの人の処理、終わってから時間がたったもの)"),
    )
)]
async fn get_job(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ShareJobResponse>, AppError> {
    let job = state
        .share_jobs
        .get(user.id, &id)
        .ok_or(AppError::NotFound)?;
    Ok(Json(job.snapshot()))
}

/// 処理を中止する。済んだ分はそのまま残り、途中のファイル (写しかけ) は残さない。上書きの途中なら、今あるものも残る。
/// 終わっていれば何もしない。
#[utoipa::path(
    delete,
    path = "/shares/jobs/{id}",
    params(("id" = String, Path)),
    responses(
        (status = NO_CONTENT, description = "中止を頼んだ"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 404, body = crate::error::ErrorResponse, description = "無い"),
    )
)]
async fn cancel_job(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, AppError> {
    let job = state
        .share_jobs
        .get(user.id, &id)
        .ok_or(AppError::NotFound)?;
    job.progress.cancel();
    Ok(StatusCode::NO_CONTENT)
}

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(check_transfer))
        .routes(routes!(start_transfer))
        .routes(routes!(check_delete))
        .routes(routes!(start_delete))
        .layer(DefaultBodyLimit::max(SELECTION_BODY_MAX_BYTES))
        .routes(routes!(list_jobs))
        .routes(routes!(get_job, cancel_job))
}
