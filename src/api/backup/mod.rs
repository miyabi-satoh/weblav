//! 管理画面からのバックアップとリストア (→ docs/access.md「バックアップとリストア」)。`admin` だけが使える。
//!
//! 戻すのは2段にする。受け取ったファイルをいったん置いて目録を返し、画面で日時と版を
//! 確かめてもらってから、置いたものの id を指して戻す。
//!
//! 落とすのも2段にする。画面が引換券を受け取り、ブラウザーがその券を付けて直接取りに行く
//! (→ docs/access.md「操作の前のパスワードの確認」)。

mod archive;
mod settings;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::Json;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Query, State};
use axum::http::header;
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;
use tower_sessions::Session;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::completed_reader::{CompletedReader, ZIP_BUFFER_BYTES};
use super::operations::{Op, OpRecord, record_or_warn, spawn_with_client_ip};
use crate::auth::{self, AdminUser, AuthUser, ConfirmedAdmin};
use crate::error::{AppError, AppJson, multipart_error_to_app_error, run_blocking};
use crate::state::AppState;

use archive::{Manifest, WorkDir};

pub(crate) use archive::{keep_before_migration, remove_work_root};

/// 受け取ったファイルの、作業用ディレクトリの中での名前。
const UPLOAD_FILE_NAME: &str = "upload.zip";

/// ADR: 受け取ったファイルを戻すまで置いておく時間。確認の画面で迷っても足りる長さにする。
/// 時間では掃除しない。期限を過ぎたものは、次に受け取るか戻すとき、または起動し直したときに消える。
/// 置くのは1つだけなので、残ってもディスクを占めるのは1つ分で済む。
const STAGED_TTL: Duration = Duration::from_secs(30 * 60);

/// ADR: 引換券を使える長さ。券を受け取った画面が、すぐにブラウザーへ取りに行かせる間 (ふつうはミリ秒) を
/// 遅いマシンでも覆い、アドレスが履歴から漏れても使えない短さにする。券は一度きりで、出したセッションでしか使えない。
const DOWNLOAD_TICKET_TTL: Duration = Duration::from_secs(60);

/// 引換券を覚えておくセッションのキー。
const SESSION_DOWNLOAD_TICKET_KEY: &str = "backup_download_ticket";

/// 受け取って、戻すのを待っているバックアップ。同時に置くのは最後に受け取った1つだけ。
///
/// `tokio::sync::Mutex` ではなく `std::sync::Mutex` を使う。保持するのは値を差し替える
/// 一瞬だけで、この鍵を持ったまま await しないため。
#[derive(Default)]
pub struct RestoreStaging {
    staged: Mutex<Option<Staged>>,
}

struct Staged {
    id: String,
    dir: WorkDir,
    manifest: Manifest,
    expires_at: Instant,
}

impl RestoreStaging {
    fn put(&self, id: String, dir: WorkDir, manifest: Manifest) {
        let previous = self.lock().replace(Staged {
            id,
            dir,
            manifest,
            expires_at: Instant::now() + STAGED_TTL,
        });
        // 前のファイルは鍵を放してから消す。
        drop(previous);
    }

    /// 戻すのに失敗したものを置き直す。期限は受け取ったときのまま。
    /// 間に新しく受け取っていれば、そちらを残す。
    fn put_back(&self, staged: Staged) {
        let mut slot = self.lock();
        let rejected = if slot.is_none() {
            slot.replace(staged)
        } else {
            Some(staged)
        };
        drop(slot);
        drop(rejected);
    }

    /// `id` のものが期限内に置かれていれば取り出す。期限切れのものは、ここで捨てる。
    fn take(&self, id: &str) -> Option<Staged> {
        let mut staged = self.lock();
        let matches = staged
            .as_ref()
            .is_some_and(|s| s.expires_at > Instant::now() && s.id == id);
        let expired = staged
            .as_ref()
            .is_some_and(|s| s.expires_at <= Instant::now());
        let taken = if matches || expired {
            staged.take()
        } else {
            None
        };
        drop(staged);
        taken.filter(|_| matches)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Staged>> {
        crate::sync::locked(&self.staged)
    }
}

/// 受け取ったバックアップの目録。確認の画面に出す。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct StagedBackupResponse {
    /// 戻すときに指す id。
    id: String,
    /// 作った日時 (UNIX 秒)。
    created_at: i64,
    /// 作った weblav の版。
    app_version: String,
    /// 戻すとポートが変わるときの、新しいポート。
    new_port: Option<u16>,
}

/// 戻した結果。データは戻っている。
#[derive(Debug, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct RestoreBackupResponse {
    /// バックアップにあったが、サイト設定では保存できない番号なので戻さなかったポート。
    unusable_port: Option<u16>,
    /// 設定ファイルを読み書きできないなどで、設定を戻せなかったか。
    settings_failed: bool,
}

/// utoipa の OpenAPI ドキュメント用のダミー構造体 (実際は `axum::extract::Multipart` で受け取る)。
#[derive(Debug, Deserialize, ToSchema)]
#[allow(dead_code)]
pub(super) struct StageBackupRequest {
    #[schema(value_type = String, format = Binary)]
    file: Vec<u8>,
}

/// セッションに覚えておく引換券。
#[derive(Debug, Serialize, Deserialize)]
struct DownloadTicket {
    id: String,
    /// 出した時刻 (UNIX 秒)。
    issued_at: i64,
}

impl DownloadTicket {
    /// `id` の券で、`now` から見て使える長さの内か。時計が戻って未来の時刻になったものは通さない。
    fn admits(&self, id: &str, now: i64) -> bool {
        self.id == id && auth::is_within(self.issued_at, DOWNLOAD_TICKET_TTL, now)
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct DownloadTicketResponse {
    /// `GET /admin/backup` の `ticket` に付ける値。
    ticket: String,
}

#[derive(Debug, Deserialize, IntoParams)]
struct DownloadQuery {
    /// `POST /admin/backup/ticket` で受け取った引換券。無いときも、違う券と同じく 404 にする。
    #[serde(default)]
    #[param(required = true)]
    ticket: String,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct RestoreBackupRequest {
    /// 受け取ったときに返した id。
    id: String,
}

/// バックアップを落とすための引換券を出す。パスワードの確かめ直しはここで求め、落とす口では求めない。
/// ブラウザーが直接開く口は、断られても画面で受けて確かめ直しのダイアログを出せないため。
#[utoipa::path(
    post,
    path = "/admin/backup/ticket",
    responses(
        (status = OK, body = DownloadTicketResponse, description = "引換券"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "admin以外・パスワードの確かめ直しが要る"),
    )
)]
async fn issue_download_ticket(
    admin: ConfirmedAdmin,
) -> Result<Json<DownloadTicketResponse>, AppError> {
    let ticket = DownloadTicket {
        id: super::random_hex::<16>()?,
        issued_at: auth::unix_now(),
    };
    let response = DownloadTicketResponse {
        ticket: ticket.id.clone(),
    };
    admin
        .user_session()?
        .session
        .insert(SESSION_DOWNLOAD_TICKET_KEY, ticket)
        .await
        .map_err(auth::Error::Session)?;
    Ok(Json(response))
}

/// 今の DB と、画面で変えられる設定を zip にして返す。作りながら送る。
/// 引換券は、合っていてもいなくても使い済みにする。
#[utoipa::path(
    get,
    path = "/admin/backup",
    params(DownloadQuery),
    responses(
        (status = OK, content_type = "application/zip", description = "バックアップの zip"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "admin以外"),
        (status = 404, body = crate::error::ErrorResponse, description = "引換券が無い・違う・期限切れ"),
    )
)]
async fn download_backup(
    admin: AdminUser,
    State(state): State<AppState>,
    Query(query): Query<DownloadQuery>,
) -> Result<impl IntoResponse, AppError> {
    let ticket: Option<DownloadTicket> = admin
        .user_session()?
        .session
        .remove(SESSION_DOWNLOAD_TICKET_KEY)
        .await
        .map_err(auth::Error::Session)?;
    if !ticket.is_some_and(|t| t.admits(&query.ticket, auth::unix_now())) {
        return Err(AppError::NotFound);
    }
    let snapshot = archive::snapshot(&state.pool, &state.backup_work_dir).await?;
    let manifest = Manifest {
        settings: settings::collect(&state).await,
        ..Manifest::now()
    };
    // 全員の非公開のものまで持ち出せる操作なので、誰がいつ取ったかを残す。
    record_or_warn(&state.pool, &OpRecord::new(Op::DownloadBackup, &admin)).await;

    let reader = CompletedReader::spawn_writer(
        ZIP_BUFFER_BYTES,
        "the backup was not completed",
        move |writer| archive::write_zip(&snapshot, &manifest, writer),
        // 受け取る側が途中で切った場合もここに来る。
        |err| tracing::warn!(%err, "failed to write the backup"),
    );

    Ok((
        [
            (header::CONTENT_TYPE, "application/zip"),
            // ファイル名は画面が付ける (`download` 属性)。作った日時を利用者の時刻で入れるため。
            (header::CONTENT_DISPOSITION, "attachment"),
        ],
        Body::from_stream(ReaderStream::new(reader)),
    ))
}

/// 戻すバックアップを受け取り、目録を返す。まだ何も置き換えない。
#[utoipa::path(
    post,
    path = "/admin/backup/restore/stage",
    request_body(content = StageBackupRequest, content_type = "multipart/form-data"),
    responses(
        (status = OK, body = StagedBackupResponse, description = "受け取ったバックアップの目録"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "admin以外・パスワードの確かめ直しが要る"),
        (status = 422, body = crate::error::ErrorResponse, description = "バックアップではない・新しい版で作られた"),
    )
)]
async fn stage_restore(
    _admin: ConfirmedAdmin,
    State(state): State<AppState>,
    multipart: Multipart,
) -> Result<Json<StagedBackupResponse>, AppError> {
    stage(&state, multipart).await.map(Json)
}

/// 受け取ったバックアップで、今のデータを置き換え、入っていれば設定も戻す。全員のセッションを消すので、この要求の送り手もログインし直す。
#[utoipa::path(
    post,
    path = "/admin/backup/restore",
    request_body = RestoreBackupRequest,
    responses(
        (status = OK, body = RestoreBackupResponse, description = "データを戻した。設定に戻せないものがあれば、それも返す"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "admin以外・パスワードの確かめ直しが要る"),
        (status = 404, body = crate::error::ErrorResponse, description = "受け取ったものが無い・期限切れ"),
        (status = 409, body = crate::error::ErrorResponse, description = "アーカイブの走査中"),
        (status = 422, body = crate::error::ErrorResponse, description = "バックアップが壊れている"),
    )
)]
async fn restore(
    admin: ConfirmedAdmin,
    State(state): State<AppState>,
    AppJson(payload): AppJson<RestoreBackupRequest>,
) -> Result<Json<RestoreBackupResponse>, AppError> {
    // 別のタスクで動かす。画面を閉じるか読み込み直して要求が捨てられても、データだけが戻った途中の状態で止めず、
    // 設定を戻してセッションを消し終えるため。
    spawn_with_client_ip(async move { restore_all(&admin, &state, &payload.id).await })
        .await?
        .map(Json)
}

/// データと設定を戻し、この要求のセッションを消す。
async fn restore_all(
    admin: &AuthUser,
    state: &AppState,
    id: &str,
) -> Result<RestoreBackupResponse, AppError> {
    let manifest = {
        let _users_guard = state.users_write_lock.lock().await;
        restore_staged(state, id).await?
    };
    tracing::info!(user_id = admin.id, "restored data from a backup");
    // 戻した後のデータに書く。ユーザーの id は戻す前のもので、戻した後では別の人を指しうるので残さない。
    record_or_warn(
        &state.pool,
        &OpRecord::by(Op::RestoreBackup, None, &admin.username),
    )
    .await;
    // ADR: データを戻し終えてから戻す。データは1つのトランザクションで入れ替わるので、設定ファイルの読み書きに失敗しても、
    // 戻ったデータが半端にならない。先に設定を変えると、データを戻せなかったときに設定だけが変わって残る。
    let response = match &manifest.settings {
        Some(settings) => settings::restore(state, settings).await,
        None => RestoreBackupResponse::default(),
    };
    end_session(&admin.user_session()?.session).await?;
    Ok(response)
}

/// multipart の `file` を受け取って置き、目録を返す。
pub(super) async fn stage(
    state: &AppState,
    mut multipart: Multipart,
) -> Result<StagedBackupResponse, AppError> {
    let root = state.backup_work_dir.clone();
    let dir = run_blocking(move || WorkDir::create(&root)).await??;
    let path = dir.path().join(UPLOAD_FILE_NAME);

    let mut received = false;
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(multipart_error_to_app_error)?
    {
        if field.name() != Some("file") {
            continue;
        }
        if received {
            return Err(AppError::Validation("file is given twice".to_string()));
        }
        let mut file = tokio::fs::File::create_new(&path).await?;
        while let Some(chunk) = field.chunk().await.map_err(multipart_error_to_app_error)? {
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        received = true;
    }
    if !received {
        return Err(AppError::Validation("file is required".to_string()));
    }

    let manifest = run_blocking(move || archive::read_manifest(&path)).await??;
    let id = super::random_hex::<16>()?;
    let response = StagedBackupResponse {
        id: id.clone(),
        created_at: manifest.created_at,
        app_version: manifest.app_version.clone(),
        new_port: match &manifest.settings {
            Some(settings) => settings::new_port(state, settings).await,
            None => None,
        },
    };
    state.restore_staging.put(id, dir, manifest);
    Ok(response)
}

/// 置いておいたバックアップ `id` で、今のデータを置き換え、その目録を返す。
///
/// 呼び出し側は `users_write_lock` を持っていること (鍵の順は `users_write_lock` が先、
/// → `AppState::users_write_lock`)。
async fn restore_staged(state: &AppState, id: &str) -> Result<Manifest, AppError> {
    let _contents_guard = state.contents_write_lock.lock().await;
    // 走査は `contents_write_lock` を取らずに結果を書き込むので、走っている間は戻さない。
    if !state.archive_scans.is_idle() {
        return Err(AppError::Conflict(
            "an archive is being scanned".to_string(),
        ));
    }
    let staged = state.restore_staging.take(id).ok_or(AppError::NotFound)?;
    let result = archive::restore(
        &state.pool,
        &state.backup_work_dir,
        &staged.dir.path().join(UPLOAD_FILE_NAME),
        &staged.manifest,
    )
    .await;
    // DB が丸ごと替わるので、版の数も当てにならない。失敗しても途中まで書いたかもしれないので、どちらでも捨てる。
    state.archive_index.clear();
    match result {
        // 戻した DB の公開フォルダーを読めるようにする (→ docs/distribution.md「ビルド・配布の方法」)。
        Ok(()) => {
            crate::folder_access::restore(&state.pool).await;
            // 戻した DB に、WebLAV を実行しているユーザーが無ければ作る (→ docs/access.md「WebLAV を実行しているユーザー」)。
            // 戻すのはもう済んでいるので、作れなくても戻しは失敗にしない。次に起動したときに作り直す。
            if let Some(owner) = &state.owner
                && let Err(error) =
                    crate::owner::ensure_owner_account(&state.pool, &owner.os_name).await
            {
                tracing::warn!(%error, "failed to create the user running WebLAV after a restore");
            }
            Ok(staged.manifest.clone())
        }
        // ディスクの空き不足のような一時的な失敗で、大きなファイルを送り直させないため。
        Err(err) => {
            state.restore_staging.put_back(staged);
            Err(err)
        }
    }
}

/// 戻した後で、この要求のセッションを消す。
/// 戻した DB では、このセッションの利用者 id が別の人を指しうるため。
async fn end_session(session: &Session) -> Result<(), AppError> {
    session.flush().await.map_err(auth::Error::Session)?;
    Ok(())
}

pub(crate) fn router() -> OpenApiRouter<AppState> {
    // ADR: 受け取る大きさに上限を設けない。DB が丸ごと入り、その大きさは使い方しだいなので、
    // 決まった上限では足りなくなりうる。使えるのは admin だけ。
    let upload_routes = OpenApiRouter::new()
        .routes(routes!(stage_restore))
        .layer(DefaultBodyLimit::disable());

    OpenApiRouter::new()
        .routes(routes!(issue_download_ticket))
        .routes(routes!(download_backup))
        .routes(routes!(restore))
        .merge(upload_routes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn staged_dir(tmp: &TempDir) -> WorkDir {
        WorkDir::create(tmp.path()).expect("作業用のディレクトリを作れなかった")
    }

    fn manifest() -> Manifest {
        Manifest::now()
    }

    #[test]
    fn download_ticket_admits_only_its_own_id_within_the_ttl() {
        let ttl = DOWNLOAD_TICKET_TTL.as_secs() as i64;
        let ticket = DownloadTicket {
            id: "a".to_string(),
            issued_at: 1_000,
        };

        assert!(ticket.admits("a", 1_000));
        assert!(ticket.admits("a", 1_000 + ttl - 1));
        assert!(!ticket.admits("b", 1_000), "違う券は通さない");
        assert!(!ticket.admits("a", 1_000 + ttl), "期限を過ぎたら通さない");
        assert!(!ticket.admits("a", 999), "時計が戻ったら通さない");
    }

    #[test]
    fn staged_backup_is_taken_only_by_its_own_id() {
        let tmp = TempDir::new("staged_backup_is_taken_only_by_its_own_id");
        let staging = RestoreStaging::default();
        staging.put("a".to_string(), staged_dir(&tmp), manifest());

        assert!(staging.take("b").is_none());
        assert!(staging.take("a").is_some());
        assert!(staging.take("a").is_none(), "取り出したものは残らない");
    }

    /// 一時的な失敗で戻せなかったものは、送り直さずにもう一度戻せる。
    #[test]
    fn put_back_backup_can_be_taken_again() {
        let tmp = TempDir::new("put_back_backup_can_be_taken_again");
        let staging = RestoreStaging::default();
        staging.put("a".to_string(), staged_dir(&tmp), manifest());
        let staged = staging.take("a").expect("取り出せなかった");

        staging.put_back(staged);

        assert!(staging.take("a").is_some());
    }

    /// 戻している間に新しく受け取ったものがあれば、そちらを残す。
    #[test]
    fn put_back_keeps_a_newer_backup() {
        let tmp = TempDir::new("put_back_keeps_a_newer_backup");
        let staging = RestoreStaging::default();
        staging.put("a".to_string(), staged_dir(&tmp), manifest());
        let staged = staging.take("a").expect("取り出せなかった");
        let old_path = staged.dir.path().to_path_buf();
        staging.put("b".to_string(), staged_dir(&tmp), manifest());

        staging.put_back(staged);

        assert!(staging.take("a").is_none());
        assert!(!old_path.exists(), "置き直せなかったものは消す");
        assert!(staging.take("b").is_some());
    }

    #[test]
    fn staging_a_new_backup_removes_the_previous_file() {
        let tmp = TempDir::new("staging_a_new_backup_removes_the_previous_file");
        let staging = RestoreStaging::default();
        let first = staged_dir(&tmp);
        let first_path = first.path().to_path_buf();
        staging.put("a".to_string(), first, manifest());

        staging.put("b".to_string(), staged_dir(&tmp), manifest());

        assert!(!first_path.exists());
        assert!(staging.take("a").is_none());
    }

    #[test]
    fn expired_backup_is_not_taken_and_its_file_is_removed() {
        let tmp = TempDir::new("expired_backup_is_not_taken_and_its_file_is_removed");
        let staging = RestoreStaging::default();
        let dir = staged_dir(&tmp);
        let path = dir.path().to_path_buf();
        staging.put("a".to_string(), dir, manifest());
        staging
            .lock()
            .as_mut()
            .expect("置いたものが無い")
            .expires_at = Instant::now();

        assert!(staging.take("b").is_none());
        assert!(
            !path.exists(),
            "期限切れのものは、違う id で問い合わせても捨てる"
        );
    }
}
