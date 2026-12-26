//! 共有の中のフォルダーや、選んだいくつかを、1つの zip にまとめて落とす口 (→ docs/shares.md「まとめてダウンロード」)。
//!
//! 選んだもののパスは数が多いと URL に載らないので、先に `POST` で預けて引換券を受け取り、ブラウザーには券だけの
//! URL を開かせる。選んだものが無い・見られないといったエラーも、画面が受けられる `POST` のほうで返せる。

use std::collections::{HashMap, HashSet};
use std::fs::{File, Metadata};
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, UNIX_EPOCH};

use axum::Json;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::header;
use axum::response::IntoResponse;
use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};
use tokio_util::io::ReaderStream;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::api::completed_reader::CompletedReader;
use crate::api::contents::content_disposition_header;
use crate::api::fs::{join_rel, parent_rel};
use crate::api::hidden::{Hidden, HiddenRules};
use crate::auth::AuthUser;
use crate::error::{AppError, AppJson};
use crate::state::AppState;

use super::paths::resolve_chosen;
use super::{SELECTION_BODY_MAX_BYTES, ShareAccess};

/// ADR: 引換券を使える長さ。落とし始めるのは受け取ってすぐだが、途中で切れたときに、ブラウザーの「再試行」で
/// 同じ URL から取り直せるようにする。中身は落とすときに改めて権限を見て決めるので、一度きりにはしない。
const TICKET_TTL: Duration = Duration::from_secs(10 * 60);

/// zip を作る側と送る側の間に置くバッファの大きさ。
const DOWNLOAD_BUFFER_BYTES: usize = 256 * 1024;
/// ファイルを読む・zip を書くときの、まとめる大きさ。
const IO_BUFFER_BYTES: usize = 128 * 1024;

/// FIX: zip64 の形で書く大きさの境目。4GiB 以上のファイルは zip64 でないと書けないが、送りながら書くので後から
/// 直せず、先に決める必要がある。圧縮で縮まないものは元より少し大きくなるため、境目に 16MiB の余りを持たせる。
/// 小さいものまで zip64 にしないのは、zip64 を読めない古い展開のソフトで、ふつうの大きさのものを開けるようにするため。
const ZIP64_FROM_BYTES: u64 = 4 * 1024 * 1024 * 1024 - 16 * 1024 * 1024;

/// 預かっている、まとめて落とすものの選択。落とすまでの短い間だけ要るので、メモリの中にだけ持つ。
#[derive(Debug, Default)]
pub struct ShareZips(Mutex<HashMap<String, Selection>>);

#[derive(Debug, Clone)]
struct Selection {
    user_id: i64,
    root_id: i64,
    paths: Vec<String>,
    issued_at: Instant,
}

impl ShareZips {
    /// 預かって、引換券を返す。期限の切れたものはここで捨てる。
    fn issue(&self, selection: Selection) -> io::Result<String> {
        let ticket = crate::api::random_hex::<16>()?;
        let now = selection.issued_at;
        let mut selections = self.lock();
        selections.retain(|_, other| other.is_live(now));
        selections.insert(ticket.clone(), selection);
        Ok(ticket)
    }

    /// `user_id` が共有 `root_id` で受け取った、期限の内の券なら、選んだもの。
    fn paths(&self, ticket: &str, user_id: i64, root_id: i64, now: Instant) -> Option<Vec<String>> {
        self.lock()
            .get(ticket)
            .filter(|selection| {
                selection.user_id == user_id
                    && selection.root_id == root_id
                    && selection.is_live(now)
            })
            .map(|selection| selection.paths.clone())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Selection>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Selection {
    fn is_live(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.issued_at) < TICKET_TTL
    }
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ShareZipRequest {
    /// まとめるものの、共有からの相対パス。
    paths: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ShareZipTicketResponse {
    /// `GET /shares/{id}/zip` の `ticket` に付ける値。
    ticket: String,
}

#[derive(Debug, Deserialize, IntoParams)]
struct ShareZipQuery {
    /// `POST /shares/{id}/zip` で受け取った引換券。無いときも、違う券と同じく 404 にする。
    #[serde(default)]
    #[param(required = true)]
    ticket: String,
}

/// zip の一番上に置く1つ。
#[derive(Debug)]
struct TopEntry {
    path: PathBuf,
    name: String,
}

/// 選んだものを zip にする準備。
struct Prepared {
    /// zip の一番上に置く並び。
    entries: Vec<TopEntry>,
    zip_name: String,
    /// 選んだものの、共有からの相対パス。同じものの重なりを除いてある。
    paths: Vec<String>,
}

/// 選んだものを解決し、zip の一番上に置く並びと、zip の名前を決める。
async fn prepare(
    state: &AppState,
    user: &AuthUser,
    id: i64,
    paths: &[String],
) -> Result<Prepared, AppError> {
    let resolved = resolve_chosen(state, user, id, paths).await?;
    // 見られない場所は、無いものと同じに答える (→ `browse::resolve_readable`)。
    if resolved
        .iter()
        .any(|entry| entry.access < ShareAccess::Read)
    {
        return Err(AppError::NotFound);
    }
    let Some(first) = resolved.first() else {
        return Err(AppError::Validation("no entry was chosen".to_string()));
    };
    let zip_name = zip_name(&first.root_name, &first.rel, resolved.len());
    let entries: Vec<TopEntry> = resolved
        .iter()
        .map(|entry| TopEntry {
            path: entry.canonical.clone(),
            name: entry_name(&entry.root_name, &entry.rel),
        })
        .collect();
    // 画面は同じフォルダーの中のものだけを選ばせる。別のフォルダーの同じ名前は、zip の中で見分けられないので断る。
    let mut names = HashSet::new();
    if !entries.iter().all(|entry| names.insert(&entry.name)) {
        return Err(AppError::Validation(
            "entries with the same name cannot be put in one zip".to_string(),
        ));
    }
    Ok(Prepared {
        entries,
        zip_name,
        paths: resolved.into_iter().map(|entry| entry.rel).collect(),
    })
}

/// 共有からの相対パスの最後の名前。共有そのもの (空) なら共有の名前。
fn entry_name(root_name: &str, rel: &str) -> String {
    match rel.rsplit('/').next() {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => root_name.to_string(),
    }
}

/// zip の名前。1つなら選んだものの名前、いくつもなら入っているフォルダーの名前にする。
fn zip_name(root_name: &str, first_rel: &str, count: usize) -> String {
    let rel = if count == 1 {
        first_rel
    } else {
        parent_rel(first_rel)
    };
    format!("{}.zip", entry_name(root_name, rel))
}

/// 選んだものを `out` に zip で書く。書き終えたら `out` を返す。
///
/// 中のものは一覧と同じ規則で選ぶ (表示しないもの・シンボリックリンク・UTF-8 でない名前は入れない)。読めないものがあれば、
/// 飛ばさずに失敗させる。欠けた zip を、全部入ったものとして渡さないため。
///
/// ブロッキングI/Oを行うため、呼び出し側は `spawn_blocking` の中で呼ぶこと。
fn write_zip<W: Write>(entries: &[TopEntry], hidden: &Hidden, out: W) -> io::Result<W> {
    let mut zip = ZipWriter::new_stream(BufWriter::with_capacity(IO_BUFFER_BYTES, out));
    for top in entries {
        let walk = WalkDir::new(&top.path)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| entry.file_name().to_str().is_some() && hidden.walkable(entry));
        for entry in walk {
            let entry = entry?;
            let metadata = entry.metadata().map_err(io::Error::from)?;
            let name = name_in_zip(top, entry.path())?;
            if metadata.is_dir() {
                zip.add_directory(name, options(&metadata))?;
            } else if metadata.is_file() {
                let file = File::open(entry.path())?;
                zip.start_file(name, options(&metadata))?;
                io::copy(
                    &mut BufReader::with_capacity(IO_BUFFER_BYTES, file),
                    &mut zip,
                )?;
            }
        }
    }
    zip.finish()?
        .into_inner()
        .into_inner()
        .map_err(io::IntoInnerError::into_error)
}

/// `path` (`top` かその中) の、zip の中の名前。
fn name_in_zip(top: &TopEntry, path: &FsPath) -> io::Result<String> {
    let rel = path.strip_prefix(&top.path).map_err(io::Error::other)?;
    rel.components()
        .try_fold(top.name.clone(), |dir, component| {
            Some(join_rel(&dir, component.as_os_str().to_str()?))
        })
        .ok_or_else(|| io::Error::other("the name is not UTF-8"))
}

fn options(metadata: &Metadata) -> SimpleFileOptions {
    // 写真や動画のように縮まないものが多いので、縮めることより速さを採る。
    // 無圧縮にしないのは、送りながら書くと大きさが後ろに付き、無圧縮のものの終わりを見つけられない展開のソフトがあるため。
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(1))
        .large_file(metadata.len() >= ZIP64_FROM_BYTES);
    match modified_time(metadata) {
        Some(modified) => options.last_modified_time(modified),
        None => options,
    }
}

/// 更新日時を zip の形 (時差を持たない、この PC の時刻) にする。zip で表せない日時 (1980 年より前など) は `None`。
fn modified_time(metadata: &Metadata) -> Option<zip::DateTime> {
    let since_epoch = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    let modified = chrono::DateTime::from_timestamp(i64::try_from(since_epoch.as_secs()).ok()?, 0)?
        .with_timezone(&Local);
    zip::DateTime::from_date_and_time(
        u16::try_from(modified.year()).ok()?,
        u8::try_from(modified.month()).ok()?,
        u8::try_from(modified.day()).ok()?,
        u8::try_from(modified.hour()).ok()?,
        u8::try_from(modified.minute()).ok()?,
        u8::try_from(modified.second()).ok()?,
    )
    .ok()
}

/// まとめて落とすものを預かり、引換券を返す。
#[utoipa::path(
    post,
    path = "/shares/{id}/zip",
    params(("id" = i64, Path)),
    request_body = ShareZipRequest,
    responses(
        (status = OK, body = ShareZipTicketResponse, description = "引換券"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 404, body = crate::error::ErrorResponse, description = "共有・選んだものが無い、見られない"),
        (status = 422, body = crate::error::ErrorResponse, description = "何も選んでいない、同じ名前のものがある"),
        (status = 503, body = crate::error::ErrorResponse, description = "共有のある NAS やディスクにつながらない"),
    )
)]
async fn issue_share_zip(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    AppJson(payload): AppJson<ShareZipRequest>,
) -> Result<Json<ShareZipTicketResponse>, AppError> {
    let prepared = prepare(&state, &user, id, &payload.paths).await?;
    let ticket = state.share_zips.issue(Selection {
        user_id: user.id,
        root_id: id,
        paths: prepared.paths,
        issued_at: Instant::now(),
    })?;
    Ok(Json(ShareZipTicketResponse { ticket }))
}

/// 預けたものを1つの zip にして返す。作りながら送る。ブラウザーが直接開く。
#[utoipa::path(
    get,
    path = "/shares/{id}/zip",
    params(("id" = i64, Path), ShareZipQuery),
    responses(
        (status = OK, content_type = "application/zip", description = "選んだものの zip"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 404, body = crate::error::ErrorResponse, description = "引換券が無い・違う・期限切れ、選んだものが無い、見られない"),
        (status = 503, body = crate::error::ErrorResponse, description = "共有のある NAS やディスクにつながらない"),
    )
)]
async fn download_share_zip(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<ShareZipQuery>,
) -> Result<impl IntoResponse, AppError> {
    let paths = state
        .share_zips
        .paths(&query.ticket, user.id, id, Instant::now())
        .ok_or(AppError::NotFound)?;
    // 預けた後に権限や中身が変わりうるので、落とすときに改めて解決する。
    let Prepared {
        entries, zip_name, ..
    } = prepare(&state, &user, id, &paths).await?;
    let rules = HiddenRules::load(&state).await?;

    let reader = CompletedReader::spawn_writer(
        DOWNLOAD_BUFFER_BYTES,
        "the zip was not completed",
        move |writer| write_zip(&entries, &rules.resolve(), writer),
        // 受け取る側が途中で切った場合もここに来る。
        |err| tracing::warn!(%err, "failed to write the zip of a share"),
    );
    Ok((
        [
            (
                header::CONTENT_TYPE,
                header::HeaderValue::from_static("application/zip"),
            ),
            (
                header::CONTENT_DISPOSITION,
                content_disposition_header("attachment", &zip_name),
            ),
            // 同じ URL のまま中身が変わりうるので、残させない。
            (
                header::CACHE_CONTROL,
                header::HeaderValue::from_static("no-store"),
            ),
        ],
        Body::from_stream(ReaderStream::new(reader)),
    ))
}

pub(super) fn router() -> OpenApiRouter<AppState> {
    // ブラウザーが直接開くルートだけ、エラーを画面へのリダイレクトに変える (→ `api::browser`)。
    let download_routes = OpenApiRouter::new()
        .routes(routes!(download_share_zip))
        .layer(axum::middleware::from_fn(
            crate::api::browser::redirect_errors_for_browsers,
        ));
    OpenApiRouter::new()
        .routes(routes!(issue_share_zip))
        .layer(DefaultBodyLimit::max(SELECTION_BODY_MAX_BYTES))
        .merge(download_routes)
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    fn temp_dir(name: &str) -> crate::test_support::TempDir {
        crate::test_support::project_temp_dir("shares-zip", name)
    }

    fn selection(issued_at: Instant) -> Selection {
        Selection {
            user_id: 1,
            root_id: 2,
            paths: vec!["教材".to_string()],
            issued_at,
        }
    }

    /// 券は、受け取った人が、受け取った共有で、期限の内だけ使える。期限の内なら何度でも使える。
    #[test]
    fn a_ticket_works_only_for_its_user_and_share_until_it_expires() {
        let zips = ShareZips::default();
        let issued = Instant::now();
        let ticket = zips.issue(selection(issued)).expect("券を出せなかった");
        let last = issued + TICKET_TTL - Duration::from_secs(1);

        for now in [issued, last] {
            assert_eq!(
                zips.paths(&ticket, 1, 2, now),
                Some(vec!["教材".to_string()])
            );
        }
        assert_eq!(zips.paths(&ticket, 9, 2, issued), None);
        assert_eq!(zips.paths(&ticket, 1, 9, issued), None);
        assert_eq!(zips.paths("x", 1, 2, issued), None);
        assert_eq!(zips.paths(&ticket, 1, 2, issued + TICKET_TTL), None);

        zips.issue(selection(issued + TICKET_TTL))
            .expect("券を出せなかった");
        assert_eq!(zips.lock().len(), 1, "期限の切れたものは捨てる");
    }

    #[test]
    fn a_zip_is_named_after_the_entry_or_the_folder_holding_the_entries() {
        assert_eq!(zip_name("共有", "教材/英検", 1), "英検.zip");
        assert_eq!(zip_name("共有", "教材/英検", 2), "教材.zip");
        assert_eq!(zip_name("共有", "教材", 2), "共有.zip");
        assert_eq!(zip_name("共有", "", 1), "共有.zip");
    }

    /// 中のフォルダー (空のものも) とファイルが、選んだものの名前から下の並びで入る。表示しないものは入らない。
    #[test]
    fn the_zip_holds_what_the_list_shows_under_the_chosen_names() {
        let dir = temp_dir("share-zip");
        let root = std::fs::canonicalize(&*dir).expect("canonicalize できなかった");
        std::fs::create_dir_all(root.join("教材").join("空")).expect("フォルダーを作れなかった");
        for (name, body) in [
            ("教材/音声.txt", "listen"),
            ("教材/.DS_Store", "hidden"),
            ("memo.txt", "memo"),
            ("other.txt", "選んでいない"),
        ] {
            std::fs::write(root.join(name), body).expect("書けなかった");
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("other.txt"), root.join("教材").join("link.txt"))
            .expect("リンクを作れなかった");
        let entries = ["教材", "memo.txt"].map(|name| TopEntry {
            path: root.join(name),
            name: name.to_string(),
        });
        let hidden = Hidden::for_test(&[], std::slice::from_ref(&root));

        let bytes = write_zip(&entries, &hidden, Vec::new()).expect("書けなかった");

        let mut archive = zip::ZipArchive::new(io::Cursor::new(bytes)).expect("zip でなかった");
        let mut found = Vec::new();
        for index in 0..archive.len() {
            let mut file = archive.by_index(index).expect("読めなかった");
            let name = file.name().expect("名前があるはず").into_owned();
            let mut body = String::new();
            file.read_to_string(&mut body).expect("読めなかった");
            found.push((name, body));
        }
        assert_eq!(
            found,
            [
                ("教材/", ""),
                ("教材/空/", ""),
                ("教材/音声.txt", "listen"),
                ("memo.txt", "memo"),
            ]
            .map(|(name, body)| (name.to_string(), body.to_string()))
        );
        assert!(
            archive
                .by_name("memo.txt")
                .expect("入っているはず")
                .last_modified()
                .is_some_and(|modified| modified.year() >= 2026),
            "ファイルの更新日時が入る"
        );
    }

    /// 選んだものが無くなっていたら、欠けたまま終えずに失敗させる。
    #[test]
    fn a_missing_entry_fails_the_zip() {
        let dir = temp_dir("share-zip-missing");
        let entries = [TopEntry {
            path: dir.join("gone.txt"),
            name: "gone.txt".to_string(),
        }];

        assert!(write_zip(&entries, &Hidden::for_test(&[], &[]), Vec::new()).is_err());
    }
}
