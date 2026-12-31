//! アーカイブ (索引型コンテンツ) の走査と索引の同期 (→ docs/archive.md「スキャン」)。
//!
//! `contents.path` 配下を再帰的に走査し、見つかったファイルを `archive_items` に
//! 同期する。軸の値・表示タイトルの導出もここに置き、`archive_axes`・`archive_items`
//! から使う。

use std::collections::{HashMap, HashSet};
use std::path::{Path as FsPath, PathBuf};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::auth::AuthUser;
use crate::error::{AppError, ErrorResponse, run_blocking};
use crate::state::AppState;

use super::archive_axes::{AxisMatchPosition, AxisSource};
use super::contents::ContentType;
use super::error_detail::ValidationDetail;
use super::operations::{Op, OpRecord, record_or_warn};
use super::schedule::{AutoMode, AutoRefresh};

/// `rel_path` の `dir_level` 段目のディレクトリ名を返す (→ docs/archive.md「軸の定義」)。
/// 最後の要素はファイル名なので対象外。階層が足りなければ `None` (「未設定」)。
///
/// 軸の値の辞書 (→ docs/archive.md「軸の値の辞書と導出」) と表示タイトルの導出の両方がこの定義を共有する必要がある
/// ため、純粋関数として切り出してある。
pub(super) fn dir_level_value(rel_path: &str, dir_level: i64) -> Option<&str> {
    let dir_level = usize::try_from(dir_level).ok()?;
    if dir_level == 0 {
        return None;
    }
    let parts: Vec<&str> = rel_path.split('/').collect();
    (parts.len() > dir_level).then(|| parts[dir_level - 1])
}

/// 拡張子を除いたファイル名。`filename_word` 軸の照合 (→ docs/archive.md「軸の定義」) と、
/// ファイル名によく出る語の集計が同じ取り方をするために共有する。
pub(super) fn file_stem(rel_path: &str) -> &str {
    FsPath::new(rel_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
}

/// コンテンツの索引をすべて消す。
pub(super) async fn delete_index(
    conn: &mut sqlx::SqliteConnection,
    id: i64,
) -> Result<(), AppError> {
    sqlx::query!("DELETE FROM archive_items WHERE archive_id = ?", id)
        .execute(&mut *conn)
        .await?;
    sqlx::query!("DELETE FROM archive_dirs WHERE archive_id = ?", id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// アーカイブの見えるアイテムの `rel_path`。並びは保証しない。
/// 索引にはパターンで外れるファイルも入っているので、読むときに外す (→ docs/archive.md「見せるアイテム」)。
pub(super) async fn load_item_rel_paths(
    pool: &sqlx::SqlitePool,
    archive_id: i64,
) -> Result<Vec<String>, AppError> {
    let filter = super::file_filter::FileFilter::load(pool, archive_id).await?;
    let rel_paths = sqlx::query_scalar!(
        "SELECT rel_path FROM archive_items WHERE archive_id = ?",
        archive_id
    )
    .fetch_all(pool)
    .await?;
    run_blocking(move || {
        rel_paths
            .into_iter()
            .filter(|rel| filter.allows_file(rel))
            .collect()
    })
    .await
}

/// 見えるアイテムの相対パスと、日付の軸が使う日付 (`dated_at`)。
pub(super) async fn load_item_facts(
    pool: &sqlx::SqlitePool,
    archive_id: i64,
) -> Result<Vec<(String, Option<i64>)>, AppError> {
    let filter = super::file_filter::FileFilter::load(pool, archive_id).await?;
    let rows = sqlx::query!(
        "SELECT rel_path, taken_at, modified_ns FROM archive_items WHERE archive_id = ?",
        archive_id
    )
    .fetch_all(pool)
    .await?;
    run_blocking(move || {
        rows.into_iter()
            .filter(|row| filter.allows_file(&row.rel_path))
            .map(|row| (row.rel_path, dated_at(row.taken_at, row.modified_ns)))
            .collect()
    })
    .await
}

/// 軸の値を導くのに使う、アイテム1件の手掛かり。
#[derive(Clone, Copy)]
pub(super) struct ItemFacts<'a> {
    pub(super) rel_path: &'a str,
    /// 撮影日 (無ければ更新日) の Unix 秒 (`dated_at`)。日付の軸が使う。
    pub(super) dated_at: Option<i64>,
}

impl<'a> From<&'a str> for ItemFacts<'a> {
    fn from(rel_path: &'a str) -> Self {
        Self {
            rel_path,
            dated_at: None,
        }
    }
}

/// 日付の軸が使う日付。写真の撮影日を先にし、無ければファイルの更新日にする (→ docs/archive.md「軸の定義」)。
/// 更新日はコピーし直すと変わるが、撮影日を持たないファイル (動画・文書) にも値を出すため。
///
/// 返すのは、その土地の暦の日時を UTC として数えた秒 (`date_value` はこれを UTC として年と月を取る)。
/// 撮影日 (EXIF) は時差を持たないので書かれたまま、更新日は WebLAV を動かす PC の時間帯に直す。
pub(super) fn dated_at(taken_at: Option<i64>, modified_ns: Option<i64>) -> Option<i64> {
    dated_at_with(taken_at, modified_ns, local_offset_seconds)
}

/// `dated_at` の本体。時差 (UTC からの秒) の引き方を渡せるようにして、PC の時間帯によらずに確かめる。
fn dated_at_with(
    taken_at: Option<i64>,
    modified_ns: Option<i64>,
    offset_at: impl Fn(i64) -> i64,
) -> Option<i64> {
    taken_at.or_else(|| {
        modified_ns.map(|ns| {
            let at = ns.div_euclid(1_000_000_000);
            at.saturating_add(offset_at(at))
        })
    })
}

/// `at` (Unix 秒) の時点の、PC の時間帯の UTC からの時差 (秒)。夏時間のある土地でも、その時点の時差を返す。
fn local_offset_seconds(at: i64) -> i64 {
    use chrono::TimeZone;
    chrono::DateTime::from_timestamp_secs(at).map_or(0, |utc| {
        i64::from(
            chrono::Local
                .offset_from_utc_datetime(&utc.naive_utc())
                .local_minus_utc(),
        )
    })
}

/// 日付の軸の生の値。年は `2024`、月は `06` (→ docs/archive.md「軸の定義」)。文字の順に並べると、年は時の順、月は1月から12月の順になる。
/// 表示名は、階層の軸と同じく値の辞書で付け直せる。
fn date_value(dated_at: i64, month: bool) -> Option<String> {
    let at = time::OffsetDateTime::from_unix_timestamp(dated_at).ok()?;
    Some(if month {
        format!("{:02}", u8::from(at.month()))
    } else {
        format!("{:04}", at.year())
    })
}

/// `dir_level` 軸の階層番号。保存時に必須にしてあるので、無ければデータの不整合。
fn require_dir_level(dir_level: Option<i64>) -> Result<i64, AppError> {
    dir_level.ok_or(AppError::DataIntegrity("dir_level axis without dir_level"))
}

/// 軸名をテンプレート中のプレースホルダーの書式 (`{軸名}`) にする (→ docs/archive.md「表示タイトル」)。
pub(super) fn placeholder(name: &str) -> String {
    format!("{{{name}}}")
}

/// 軸ではなく、アイテム自身から値が決まる予約プレースホルダー (→ docs/archive.md「表示タイトル」)。
/// 拡張子を除いたファイル名に展開する。
///
/// 軸名は利用者が自由に付けられるので、表示言語によらず一意になるASCIIの名前にする。
/// この名前の軸は作れない (`archive_axes::validate_axis_name`)。
pub(super) const FILE_NAME_PLACEHOLDER: &str = "fileName";

/// テンプレートが参照するプレースホルダーの名前の集合。テンプレートが無い・解析できない
/// ときは空 (どちらもタイトルはファイル名になり、軸を1つも使わないため)。
pub(super) fn template_placeholder_names(template: Option<&str>) -> HashSet<&str> {
    template
        .and_then(|template| parse_placeholders(template).ok())
        .unwrap_or_default()
        .into_iter()
        .collect()
}

/// 表示タイトルのテンプレート (`{軸名}` を含む文字列) からプレースホルダーの名前を
/// 取り出す。ネスト・閉じ忘れ・空の `{}` は422にする (→ docs/archive.md「表示タイトル」)。
fn parse_placeholders(template: &str) -> Result<Vec<&str>, AppError> {
    let mut placeholders = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let after_open = &rest[start + 1..];
        let end = after_open
            .find('}')
            .ok_or_else(|| AppError::Validation("unclosed { in the title template".to_string()))?;
        let name = &after_open[..end];
        if name.is_empty() {
            return Err(AppError::Validation(
                "empty {} in the title template".to_string(),
            ));
        }
        if name.contains('{') {
            return Err(AppError::Validation(
                "nested { in the title template".to_string(),
            ));
        }
        placeholders.push(name);
        rest = &after_open[end + 1..];
    }
    if rest.contains('}') {
        return Err(AppError::Validation(
            "unmatched } in the title template".to_string(),
        ));
    }
    Ok(placeholders)
}

/// `title_template` の保存時検証 (→ docs/archive.md「表示タイトル」)。空白のみ・空文字列は
/// `None` に正規化する (「ファイル名をそのまま表示する」の状態と同一に扱うため)。
///
/// `archive_id` が `None` のとき (コンテンツ作成時、軸がまだ1つも存在しえない) は
/// 実在する軸名の集合を空として扱う。プレースホルダーを含む値は常に422になる。
pub(super) async fn validate_title_template(
    pool: &sqlx::SqlitePool,
    archive_id: Option<i64>,
    template: Option<&str>,
) -> Result<Option<String>, AppError> {
    // テンプレートが無ければ軸名を読まずに済ませる (コンテンツの作成・更新のたびに通るため)。
    if super::validate::trimmed_or_none(template).is_none() {
        return Ok(None);
    }
    let axis_names: HashSet<String> = match archive_id {
        Some(archive_id) => sqlx::query_scalar!(
            "SELECT name FROM archive_axes WHERE archive_id = ?",
            archive_id
        )
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect(),
        None => HashSet::new(),
    };
    check_title_template(template, |name| axis_names.contains(name))
}

/// `validate_title_template` のうち、軸名の集合を受け取って確かめる部分。
/// 保存前の軸の定義 (外部の AI の答えの取り込み) でも同じ決まりで確かめるために分けている。
pub(super) fn check_title_template(
    template: Option<&str>,
    axis_exists: impl Fn(&str) -> bool,
) -> Result<Option<String>, AppError> {
    let Some(template) = super::validate::trimmed_or_none(template) else {
        return Ok(None);
    };

    let placeholders = parse_placeholders(template)?;
    if let Some(unknown) = placeholders
        .iter()
        .find(|name| **name != FILE_NAME_PLACEHOLDER && !axis_exists(name))
    {
        return Err(AppError::ValidationDetailed {
            message: format!("unknown axis '{unknown}' in the title template"),
            detail: ValidationDetail::TemplateUnknownAxis {
                name: unknown.to_string(),
            },
        });
    }

    Ok(Some(template.to_string()))
}

/// アーカイブの基本情報。走査・軸・アイテムの各処理が必要とする分をまとめて
/// 1回のSELECTで取る。
pub(super) struct ArchiveMeta {
    pub title: String,
    pub path: String,
    pub include_patterns: Option<String>,
    pub exclude_patterns: Option<String>,
    pub visibility: super::contents::Visibility,
    pub created_by: Option<i64>,
}

/// `id` が指す、一覧の表示を使うフォルダーの行を取得する。存在しない・フォルダーでない・
/// 一覧の表示を使っていなければ404。
pub(super) async fn load_archive(
    pool: &sqlx::SqlitePool,
    id: i64,
) -> Result<ArchiveMeta, AppError> {
    let row = sqlx::query!(
        r#"SELECT type as "content_type: ContentType", title, path, include_patterns, exclude_patterns,
                  visibility as "visibility: super::contents::Visibility", created_by,
                  list_view as "list_view: bool"
           FROM contents WHERE id = ?"#,
        id
    )
    .fetch_optional(pool)
    .await?
    .ok_or(AppError::NotFound)?;
    if row.content_type != ContentType::Folder || !row.list_view {
        return Err(AppError::NotFound);
    }
    let path = super::contents::folder_path(row.path)?;
    Ok(ArchiveMeta {
        title: row.title,
        path,
        include_patterns: row.include_patterns,
        exclude_patterns: row.exclude_patterns,
        visibility: row.visibility,
        created_by: row.created_by,
    })
}

/// 管理用の操作向けに `load_archive` する。`user` から見て他人の `private` なら404
/// (→ docs/access.md「ロールと操作」)。
pub(super) async fn load_manageable_archive(
    pool: &sqlx::SqlitePool,
    user: &AuthUser,
    id: i64,
) -> Result<ArchiveMeta, AppError> {
    let meta = load_archive(pool, id).await?;
    super::contents::ensure_manageable(user, meta.visibility, meta.created_by)?;
    Ok(meta)
}

/// 書き換える操作向けに `load_archive` する。`user` が書き換えられるのは自分が作ったもの
/// だけ (→ `contents::ensure_editable`)。
pub(super) async fn load_editable_archive(
    pool: &sqlx::SqlitePool,
    user: &AuthUser,
    id: i64,
) -> Result<ArchiveMeta, AppError> {
    let meta = load_archive(pool, id).await?;
    super::contents::ensure_editable(user, meta.visibility, meta.created_by)?;
    Ok(meta)
}

/// アーカイブの設定 (軸など) を変える操作向けの `ensure_editable_archive`。他人のものなら
/// パスワードの確かめ直しも求める (→ `contents::ensure_changeable`)。
pub(super) async fn ensure_changeable_archive(
    pool: &sqlx::SqlitePool,
    user: &AuthUser,
    id: i64,
) -> Result<(), AppError> {
    let meta = load_archive(pool, id).await?;
    super::contents::ensure_changeable(user, meta.visibility, meta.created_by).await
}

/// `load_editable_archive` の、存在確認だけで足りる呼び出し元向け。
pub(super) async fn ensure_editable_archive(
    pool: &sqlx::SqlitePool,
    user: &AuthUser,
    id: i64,
) -> Result<(), AppError> {
    load_editable_archive(pool, user, id).await?;
    Ok(())
}

/// `load_manageable_archive` の、存在確認だけで足りる呼び出し元向け。
pub(super) async fn ensure_manageable_archive(
    pool: &sqlx::SqlitePool,
    user: &AuthUser,
    id: i64,
) -> Result<(), AppError> {
    load_manageable_archive(pool, user, id).await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RescanResponse {
    /// 新しく索引に加えたアイテム数。
    added: usize,
    /// 索引から取り除いたアイテム数。実体が消えたもの。
    removed: usize,
    /// 同期後の索引の総数。
    total: usize,
    /// 途中で中止したか。中止したときは消えたファイルを外さず、読み終えた分だけを索引に書く。
    cancelled: bool,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
struct RescanQuery {
    /// 画面が要求ごとに付ける番号。応答を受け取れなかったとき、同じ番号を付けた `GET` で、その要求の結果を受け取る。
    request_id: Option<i64>,
}

/// 終わった再スキャンの結果。応答の代わりに受け取れるよう、応答と同じ形の `result` か `error` の一方だけを持つ。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FinishedRescanResponse {
    result: Option<RescanResponse>,
    error: Option<ErrorResponse>,
}

/// アーカイブの再スキャン。
///
/// 権限は `AuthUser`。`user` は自分が作ったものだけ (→ docs/access.md「ロールと操作」)。
/// 終わるまで応答しない。進み具合と、応答を受け取れなかったときの結果は `GET` の同じパスで見る。
#[utoipa::path(
    post,
    path = "/contents/{id}/rescan",
    params(("id" = i64, Path), RescanQuery),
    responses(
        (status = OK, body = RescanResponse, description = "同期した件数"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "`user` から見て他人が作ったもの"),
        (status = 404, body = crate::error::ErrorResponse, description = "存在しない・アーカイブでない"),
        (status = 409, body = crate::error::ErrorResponse, description = "同じアーカイブを走査中"),
        (status = 422, body = crate::error::ErrorResponse, description = "登録先が見つからない・読めない場所がある・大きすぎる"),
        (status = 503, body = crate::error::ErrorResponse, description = "フォルダーのある NAS やディスクにつながらない"),
    )
)]
async fn rescan(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<RescanQuery>,
) -> Result<Json<RescanResponse>, AppError> {
    // 他人の `private` かどうかは排他を取る前に確かめる。後にすると、走査中かどうか (409)
    // の差から存在を探れてしまう。
    ensure_editable_archive(&state.pool, &user, id).await?;

    // 走査中の場所の変更・削除と直列化する (→ docs/archive.md「スキャン」)。二重クリックで同じ
    // 走査が二重に走るのを防ぐと同時に、走査中に `path` が変わるのも防ぐ。
    let scan_guard = state.archive_scans.acquire(id)?;
    let progress = scan_guard.progress();
    // 走査の準備 (NAS につながるかの確かめなど) の間も走査中に見せる。開き直した画面が
    // 走っていないと読んで押させ、409 にしないため。
    progress.start_listing();

    // 排他を取る前の確認の後に公開範囲が変わっていた場合に備え、取り直した値で判定し直す。
    // `path` の変更は走査中なら409になるので、ここから先は変わらない。
    let archive = load_editable_archive(&state.pool, &user, id).await?;
    let record = OpRecord::new(Op::Rescan, &user).target(id, &archive.title);

    // 別のタスクで最後まで進める。画面を閉じられてハンドラが落とされても、ファイルを読む
    // スレッドは止められず読み続けるので、読んだ分を残し、その間は排他も外さない
    // (外すと、押し直した走査が同じフォルダーを同時に読む)。
    tokio::spawn(async move {
        let _scan_guard = scan_guard;
        let result = scan_and_sync(&state, id, archive, progress, None).await;
        if let Some(request_id) = query.request_id {
            let finished = FinishedRescanResponse {
                result: result.as_ref().ok().map(|Json(response)| response.clone()),
                error: result.as_ref().err().map(ErrorResponse::from),
            };
            state.archive_scans.finish(id, request_id, finished);
        }
        // 画面を閉じた後に失敗すると、応答を受ける相手がいないので、ログにも残す。
        if let Err(err) = &result {
            tracing::warn!(archive_id = id, error = %crate::error::error_chain(err), "archive rescan failed");
        }
        let record = match &result {
            Ok(_) => record,
            Err(err) => record.failed(err),
        };
        record_or_warn(&state.pool, &record).await;
        result
    })
    .await?
}

/// `scan_limit` は走査するエントリの数の上限。自動の再スキャンだけが渡す。
async fn scan_and_sync(
    state: &AppState,
    id: i64,
    archive: ArchiveMeta,
    progress: std::sync::Arc<crate::state::ScanProgress>,
    scan_limit: Option<usize>,
) -> Result<Json<RescanResponse>, AppError> {
    let filter = super::file_filter::FileFilter::parse(
        archive.include_patterns.as_deref(),
        archive.exclude_patterns.as_deref(),
    )?;
    // 見つからないと言う前に、NAS やディスクにつながらないのかを見分ける。
    super::roots::ensure_reachable(state, &archive.path).await?;
    let roots = super::roots::load_roots(state).await?;
    let known = load_known_files(&state.pool, id).await?;
    let scan_root = archive.path.clone();
    let scan_filter = filter.clone();
    let reader_progress = std::sync::Arc::clone(&progress);
    let items = super::hidden::with_hidden(state, move |hidden| {
        let progress = reader_progress;
        // `canonical_dir_within_roots` より先に見分ける (→ docs/archive.md「スキャン」)。
        if super::archive_items::folder_missing(std::path::Path::new(&scan_root)) {
            return Err(AppError::ValidationDetailed {
                message: "the archive folder was not found".to_string(),
                detail: ValidationDetail::ArchiveFolderMissing,
            });
        }
        // 「共有」の外は再走査でも拒む (理由は `contents::resolve_path` と同じ)。
        let root = super::fs::canonical_dir_within_roots(&scan_root, &roots, hidden)?;
        // 索引する件数では断らない (→ docs/archive.md「件数の上限」)。
        // パターンでは絞らない。見せるかは読むときに決める (→ docs/archive.md「スキャン」)。
        let result = super::fs::scan_files_until(
            &root,
            "",
            &super::file_filter::FileFilter::default(),
            scan_limit.unwrap_or(usize::MAX),
            usize::MAX,
            hidden,
            &|| progress.is_cancelled(),
        );
        // ファイルを集め終える前の中止は、読んだものが無いので何も書かない。
        if progress.is_cancelled() {
            return Ok(None);
        }
        // 辿る途中で NAS やディスクが外れても、読めないフォルダーがあるのと同じに見えるので、先に見分ける。
        if !root.is_dir() {
            return Err(AppError::FolderUnreachable);
        }
        // 途中までの結果で同期すると、残りが「消えた」と見なされるので同期しない。打ち切るのは自動の再スキャンだけ。
        if result.truncated {
            return Err(AppError::Validation(TOO_MANY_ENTRIES.to_string()));
        }
        // 見せる場所が読めなければ同期しない (→ docs/archive.md「スキャン」)。除外した場所は読めなくても続け、行はそのまま残す。
        if let Some(path) = result
            .unreadable
            .iter()
            .find(|rel| scan_filter.allows_dir(rel))
        {
            return Err(AppError::ValidationDetailed {
                message: "some folders could not be read".to_string(),
                detail: ValidationDetail::ArchiveFolderUnreadable { path: path.clone() },
            });
        }
        let (items, complete) = read_items(&root, result.rel_paths, &known, &progress);
        // 走査と読み取りは「見つからない」を消えたものとして扱う。途中で NAS やディスクが外れても同じに見えるので、
        // 登録先がまだ見えるかを確かめ、見えなければ同期しない (残りのファイルを全部外してしまうため)。
        if !root.is_dir() {
            return Err(AppError::FolderUnreachable);
        }
        Ok(Some((items, complete, result.dirs, result.unreadable)))
    })
    .await?;
    let Some((items, complete, dirs, kept_dirs)) = items else {
        return cancelled_before_reading(&state.pool, id, &filter).await;
    };

    // 読み終える前の中止では、読まなかったファイルを「消えた」と見なさないよう同期しない。
    // 読んだ分は残し、次のスキャンが読み直さずに済むようにする (→ docs/archive.md「スキャンの中止」)。
    // 読み終えた後に届いた中止は無視する。全部読めているので、同期した方が正しい索引になるため。
    if !complete {
        return save_read_items(&state.pool, id, &archive.path, &items, &filter).await;
    }
    sync_items(state, id, &archive.path, &items, &dirs, &kept_dirs, &filter).await
}

/// `rel` が `dirs` のどれかの中か。
fn is_inside_any(rel: &str, dirs: &[String]) -> bool {
    dirs.iter().any(|dir| {
        rel.strip_prefix(dir.as_str())
            .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// `rel_paths` のうち、絞り込みで見えるものの数。再スキャンの結果の件数は、見出しの件数と同じく見えるものだけを数える。
fn visible_count<'a>(
    rel_paths: impl Iterator<Item = &'a str>,
    filter: &super::file_filter::FileFilter,
) -> usize {
    rel_paths.filter(|rel| filter.allows_file(rel)).count()
}

/// 索引の読み方の版。読み方を変えたら上げ、古い版で読んだ行を、変わっていなくても読み直す。
/// 3 は HEIC・HEIF の撮影日も読む版。
const READ_VERSION: i64 = 3;

/// 読む途中で失敗した行に付ける版。どの版より古いので、次のスキャンで読み直す。
const UNREAD_VERSION: i64 = 0;

/// 前のスキャンで残した行の値。`rel_path` ごと。
type KnownFiles = HashMap<String, KnownFile>;

struct KnownFile {
    /// `None` なら、まだ中身を読んでいない。
    size: Option<i64>,
    modified_ns: Option<i64>,
    /// 大きさと更新日時が変わっていなくても読み直す行か。
    stale: bool,
}

impl KnownFile {
    /// 前に読んだときから変わっていないか。変わっていなければ読み直さない (→ docs/archive.md「スキャン」)。
    fn is_current(&self, size: i64, modified_ns: Option<i64>) -> bool {
        !self.stale && self.size == Some(size) && self.modified_ns == modified_ns
    }
}

async fn load_known_files(pool: &sqlx::SqlitePool, id: i64) -> Result<KnownFiles, AppError> {
    let rows = sqlx::query!(
        "SELECT rel_path, file_size, modified_ns, image_width, read_version FROM archive_items WHERE archive_id = ?",
        id
    )
    .fetch_all(pool)
    .await?;
    // 画像なのに大きさを読めなかった行は、変わっていなくても読み直す。NAS の読み取りが
    // 一時的に失敗しただけのことがあり、残すと次にファイルが変わるまでプレビューが出ないため。
    Ok(rows
        .into_iter()
        .map(|row| {
            let unsized_image = row.image_width.is_none()
                && super::thumbnails::is_image_file_name(super::fs::rel_file_name(&row.rel_path));
            let known = KnownFile {
                size: row.file_size,
                modified_ns: row.modified_ns,
                stale: row.read_version < READ_VERSION || unsized_image,
            };
            (row.rel_path, known)
        })
        .collect())
}

/// スキャンで見つけたファイル。
struct ScannedItem {
    rel_path: String,
    /// 読み直した値。前のスキャンから変わっていない・大きさを見られなかったものは `None` で、残した値をそのまま使う。
    file: Option<ScannedFile>,
}

struct ScannedFile {
    /// 中身を読んでいないもの (手元に無いファイル) は `None`。
    size: Option<i64>,
    modified_ns: Option<i64>,
    image: Option<super::thumbnails::ImageSize>,
    is_text: bool,
    taken_at: Option<i64>,
    read_version: i64,
}

impl ScannedFile {
    /// 中身が手元に無いファイル。読まずに、日付で分けるための更新日時だけを残す。大きさまで残すと、
    /// 手元に戻っても変わっていないとみなし、次のファイルの変更までテキストとして開けないため。
    fn online_only(modified_ns: Option<i64>) -> Self {
        Self {
            size: None,
            modified_ns,
            image: None,
            is_text: false,
            taken_at: None,
            read_version: READ_VERSION,
        }
    }
}

/// 見つけたファイルを1つずつ見て、変わったものだけプレビューの情報を読む。
/// 一覧と検索はここで読んだ値を返すだけにし、ファイルを開かない (→ docs/archive.md「スキャン」)。
/// 走査の後に消えたものは、見つからなかったものと同じに扱う。
/// 中止で途中で切り上げたら、2つ目に `false` を返す。
fn read_items(
    root: &FsPath,
    rel_paths: Vec<String>,
    known: &KnownFiles,
    progress: &crate::state::ScanProgress,
) -> (Vec<ScannedItem>, bool) {
    progress.start_reading(rel_paths.len() as u64);
    read_batch(root, rel_paths, known, progress)
}

/// `read_items` の、進み具合の全件数を決めずに読む部分。全件を区切って読むときに使う。
fn read_batch(
    root: &FsPath,
    rel_paths: Vec<String>,
    known: &KnownFiles,
    progress: &crate::state::ScanProgress,
) -> (Vec<ScannedItem>, bool) {
    let mut items = Vec::with_capacity(rel_paths.len());
    for rel_path in rel_paths {
        if progress.is_cancelled() {
            return (items, false);
        }
        let path = root.join(&rel_path);
        let file = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => {
                let size = i64::try_from(metadata.len()).unwrap_or(i64::MAX);
                let modified_ns = super::fs::modified_ns(&metadata);
                let known = known.get(&rel_path);
                if known.is_some_and(|known| known.is_current(size, modified_ns)) {
                    None
                } else if super::cloud_files::is_online_only(&metadata) {
                    known
                        .is_none_or(|known| known.modified_ns != modified_ns)
                        .then(|| ScannedFile::online_only(modified_ns))
                } else {
                    let name = super::fs::rel_file_name(&rel_path);
                    let scanned = super::thumbnails::scan_preview(name, &path, &metadata);
                    Some(ScannedFile {
                        size: Some(size),
                        modified_ns,
                        image: scanned.preview.image,
                        is_text: scanned.preview.is_text,
                        taken_at: scanned.taken_at,
                        read_version: if scanned.read_failed {
                            UNREAD_VERSION
                        } else {
                            READ_VERSION
                        },
                    })
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                progress.advance();
                continue;
            }
            Err(_) => None,
        };
        items.push(ScannedItem { rel_path, file });
        progress.advance();
    }
    (items, true)
}

/// 走査結果を `archive_items` へ反映する。
///
/// 走査開始時と `path` が変わっていないことを、DB更新と同じトランザクションで
/// 確認する。排他 (`archive_scans`) の取り漏らしに対する最終防御
/// (→ docs/archive.md「スキャン」)。
///
/// 行の追加・書き換え・削除は `WRITE_BATCH` 件ずつ別のトランザクションで書く。フォルダーの更新日時と
/// 最後のスキャンの時刻は、全部を書き終えてから最後にまとめて書く。途中で止まっても、中止したスキャンと
/// 同じ (読んだ分だけを書いた) 形で残るので、次のスキャンがやり直せる。
async fn sync_items(
    state: &AppState,
    id: i64,
    scanned_path: &str,
    items: &[ScannedItem],
    dirs: &[(String, Option<i64>)],
    kept_dirs: &[String],
    filter: &super::file_filter::FileFilter,
) -> Result<Json<RescanResponse>, AppError> {
    let existing = load_existing_items(&state.pool, id, scanned_path).await?;
    let found: HashSet<&str> = items.iter().map(|item| item.rel_path.as_str()).collect();

    write_items(&state.pool, id, scanned_path, items, &existing).await?;

    let added = visible_count(
        found.iter().copied().filter(|rel| !existing.contains(*rel)),
        filter,
    );
    // 読めなかった除外の場所の行は、見つからなくても消えたとは言えないので残す。
    let gone: Vec<&String> = existing
        .iter()
        .filter(|rel| !found.contains(rel.as_str()) && !is_inside_any(rel, kept_dirs))
        .collect();
    let removed = visible_count(gone.iter().map(|rel| rel.as_str()), filter);
    for batch in gone.chunks(WRITE_BATCH) {
        let mut tx = begin_scan_write(&state.pool, id, scanned_path).await?;
        for rel_path in batch {
            delete_item(&mut tx, id, rel_path).await?;
        }
        tx.commit().await?;
    }

    let mut tx = begin_scan_write(&state.pool, id, scanned_path).await?;
    replace_dirs(&mut tx, id, dirs).await?;
    sqlx::query!(
        "UPDATE contents SET last_scanned_at = unixepoch('subsec') * 1000 WHERE id = ?",
        id
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(Json(RescanResponse {
        added,
        removed,
        total: visible_count(found.iter().copied(), filter),
        cancelled: false,
    }))
}

/// 1つのトランザクションで書く索引の行の数。書く間は DB の書き込みの鍵を持ち続け、ほかの書き込み
/// (ログインした人のセッションの保存など) は `busy_timeout` (5秒) を過ぎると失敗する。数十万件を初めて
/// 読むときも鍵を手放す間を空けるため、1回を数十ミリ秒に収まる量にする。
const WRITE_BATCH: usize = 1_000;

/// スキャンの結果を書くトランザクションを始める。走査を始めたときと `path` が変わっていれば断る。
async fn begin_scan_write(
    pool: &sqlx::SqlitePool,
    id: i64,
    scanned_path: &str,
) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>, AppError> {
    let mut tx = crate::db::begin_write(pool).await?;
    ensure_scanned_path(&mut tx, id, scanned_path).await?;
    Ok(tx)
}

/// 走査を始めたときと `path` が変わっていないかを確かめる。
async fn ensure_scanned_path(
    conn: &mut SqliteConnection,
    id: i64,
    scanned_path: &str,
) -> Result<(), AppError> {
    let current_path = sqlx::query_scalar!("SELECT path FROM contents WHERE id = ?", id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(AppError::NotFound)?;
    if current_path.as_deref() != Some(scanned_path) {
        return Err(AppError::Conflict(
            "the target directory changed during the scan".to_string(),
        ));
    }
    Ok(())
}

/// 今の索引の相対パス。走査を始めたときと `path` が変わっていれば断る。
async fn load_existing_items(
    pool: &sqlx::SqlitePool,
    id: i64,
    scanned_path: &str,
) -> Result<HashSet<String>, AppError> {
    // 読むだけなので書き込みの鍵は取らない。書くときにも、トランザクションごとに `path` を確かめ直す。
    let mut conn = pool.acquire().await?;
    ensure_scanned_path(&mut conn, id, scanned_path).await?;
    Ok(sqlx::query_scalar!(
        "SELECT rel_path FROM archive_items WHERE archive_id = ?",
        id
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .collect())
}

/// ファイルを集め終える前に中止したスキャンの結果。読んだものが無いので何も書かない。
async fn cancelled_before_reading(
    pool: &sqlx::SqlitePool,
    id: i64,
    filter: &super::file_filter::FileFilter,
) -> Result<Json<RescanResponse>, AppError> {
    let rel_paths = sqlx::query_scalar!(
        "SELECT rel_path FROM archive_items WHERE archive_id = ?",
        id
    )
    .fetch_all(pool)
    .await?;
    Ok(Json(RescanResponse {
        added: 0,
        removed: 0,
        total: visible_count(rel_paths.iter().map(String::as_str), filter),
        cancelled: true,
    }))
}

/// 中止したスキャンの、読み終えた分だけを索引に書く。消えたファイルは外さず、
/// フォルダーの更新日時と最後のスキャンの時刻も書かない。どちらも全体を見たときにだけ正しいため。
async fn save_read_items(
    pool: &sqlx::SqlitePool,
    id: i64,
    scanned_path: &str,
    items: &[ScannedItem],
    filter: &super::file_filter::FileFilter,
) -> Result<Json<RescanResponse>, AppError> {
    let existing = load_existing_items(pool, id, scanned_path).await?;
    // 読めなかった新しいファイルは足さない。次のスキャンで読む。
    let read: Vec<&ScannedItem> = items
        .iter()
        .filter(|item| item.file.is_some() || existing.contains(&item.rel_path))
        .collect();
    let added = visible_count(
        read.iter()
            .map(|item| item.rel_path.as_str())
            .filter(|rel| !existing.contains(*rel)),
        filter,
    );
    write_items(pool, id, scanned_path, read, &existing).await?;
    Ok(Json(RescanResponse {
        added,
        removed: 0,
        total: visible_count(existing.iter().map(String::as_str), filter) + added,
        cancelled: true,
    }))
}

/// 読んだファイルを索引に書く。新しいものは足し、既にあるものは読み直した値で書き換える。
/// `WRITE_BATCH` 件ずつ別のトランザクションで書く (→ `sync_items`)。
async fn write_items<'a, I>(
    pool: &sqlx::SqlitePool,
    id: i64,
    scanned_path: &str,
    items: I,
    existing: &HashSet<String>,
) -> Result<(), AppError>
where
    I: IntoIterator<Item = &'a ScannedItem>,
{
    // 書き換えの無い既存の行は飛ばし、書く行だけで区切る。
    let writes: Vec<&ScannedItem> = items
        .into_iter()
        .filter(|item| item.file.is_some() || !existing.contains(&item.rel_path))
        .collect();
    for batch in writes.chunks(WRITE_BATCH) {
        let mut tx = begin_scan_write(pool, id, scanned_path).await?;
        for item in batch {
            write_item(&mut tx, id, item, existing.contains(&item.rel_path)).await?;
        }
        tx.commit().await?;
    }
    Ok(())
}

/// 消えたファイルを索引から消す。墓標は残さない (→ docs/archive.md「スキャン」)。
async fn delete_item(
    conn: &mut SqliteConnection,
    id: i64,
    rel_path: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "DELETE FROM archive_items WHERE archive_id = ? AND rel_path = ?",
        id,
        rel_path
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn write_item(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    id: i64,
    item: &ScannedItem,
    exists: bool,
) -> Result<(), AppError> {
    let rel_path = item.rel_path.as_str();
    let file = item.file.as_ref();
    let size = file.and_then(|file| file.size);
    let modified_ns = file.and_then(|file| file.modified_ns);
    let width = file
        .and_then(|file| file.image)
        .map(|image| i64::from(image.width));
    let height = file
        .and_then(|file| file.image)
        .map(|image| i64::from(image.height));
    let is_text = file.is_some_and(|file| file.is_text);
    let taken_at = file.and_then(|file| file.taken_at);
    let read_version = file.map_or(READ_VERSION, |file| file.read_version);
    if exists && size.is_none() {
        // 手元に無いまま、ほかの端末で変わったファイル。前に読んだプレビューの情報は残して更新日時だけを書き、
        // 手元に戻ったら読み直すように、読んでいない版にする。
        sqlx::query!(
            "UPDATE archive_items SET modified_ns = ?, read_version = ?
             WHERE archive_id = ? AND rel_path = ?",
            modified_ns,
            UNREAD_VERSION,
            id,
            rel_path
        )
        .execute(&mut **tx)
        .await?;
        return Ok(());
    }
    if exists {
        sqlx::query!(
            "UPDATE archive_items SET file_size = ?, modified_ns = ?, image_width = ?,
                 image_height = ?, is_text = ?, taken_at = ?, read_version = ?
             WHERE archive_id = ? AND rel_path = ?",
            size,
            modified_ns,
            width,
            height,
            is_text,
            taken_at,
            read_version,
            id,
            rel_path
        )
        .execute(&mut **tx)
        .await?;
        return Ok(());
    }
    sqlx::query!(
        "INSERT INTO archive_items
             (archive_id, rel_path, file_size, modified_ns, image_width, image_height, is_text,
              taken_at, read_version)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        id,
        rel_path,
        size,
        modified_ns,
        width,
        height,
        is_text,
        taken_at,
        read_version
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// 自動の再スキャンの時刻を見回る間隔。選べる間隔の最短 (1時間) と時刻の刻み (1分) に合わせ、遅れを小さくする。
const AUTO_RESCAN_CHECK: std::time::Duration = std::time::Duration::from_secs(60);

/// 自動の再スキャン (→ docs/archive.md「スキャン」)。時刻を決めたフォルダーを、前のスキャンから
/// 決めた時間が過ぎたら再スキャンする。同じ NAS を同時に読ませないよう、1件ずつ順に走らせる。
pub(crate) fn spawn_auto_rescan(state: AppState) {
    tokio::spawn(async move {
        // 試した時刻 (UNIX 秒)。
        let mut tried: HashMap<i64, i64> = HashMap::new();
        let mut failed: HashMap<i64, i64> = HashMap::new();
        let mut ticker = tokio::time::interval(AUTO_RESCAN_CHECK);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            if let Err(err) = run_due_rescans(&state, &mut tried, &mut failed).await {
                tracing::warn!(error = %crate::error::error_chain(&err), "automatic rescan check failed");
            }
        }
    });
}

async fn run_due_rescans(
    state: &AppState,
    tried: &mut HashMap<i64, i64>,
    failed: &mut HashMap<i64, i64>,
) -> Result<(), AppError> {
    let rows = sqlx::query!(
        r#"SELECT id as "id!", auto_rescan_mode as "auto_rescan_mode: AutoMode",
                  auto_rescan_hours, auto_rescan_time, last_scanned_at
           FROM contents
           WHERE type = 'folder' AND list_view = 1 AND auto_rescan_mode != 'off'"#
    )
    .fetch_all(&state.pool)
    .await?;
    // 中止の時刻と終わった結果の記録は、消したフォルダーの分だけ捨てる。自動や一覧の表示をやめているフォルダーも、後で戻したときに使うので残す。
    let folder_ids: HashSet<i64> =
        sqlx::query_scalar!(r#"SELECT id as "id!" FROM contents WHERE type = 'folder'"#)
            .fetch_all(&state.pool)
            .await?
            .into_iter()
            .collect();
    state
        .archive_scans
        .retain_records(|id| folder_ids.contains(&id));
    tried.retain(|id, _| folder_ids.contains(id));
    failed.retain(|id, _| folder_ids.contains(id));
    let now = crate::auth::unix_now();
    for row in rows {
        let auto = AutoRefresh::from_columns(
            row.auto_rescan_mode,
            row.auto_rescan_hours,
            row.auto_rescan_time,
        );
        let daily_mark = match auto.time.as_deref() {
            Some(time) if auto.mode == AutoMode::Daily => {
                Some(super::schedule::last_daily_mark(&state.pool, time).await?)
            }
            _ => None,
        };
        // 時間間隔の失敗は次の回まで待つ。毎日の時刻の失敗は30分後に試し直すが、直すまで同じ失敗になるものは次の日まで待つ。
        // 手で中止したスキャンも試したものとして数える。中止したのは読み方 (パターンなど) を直すためなので、
        // すぐ裏で、中止したばかりの同じスキャンを始めないため。
        let last = row
            .last_scanned_at
            .map(|at| at / 1000)
            .max(tried.get(&row.id).copied())
            .max(state.archive_scans.cancelled_at(row.id));
        if !rescan_due(&auto, last, now, daily_mark, failed.get(&row.id).copied()) {
            continue;
        }
        // ほかの処理 (手で始めたスキャン・一覧を開いたときの読み直し・裏で読む大きさ) が排他を持っていれば、
        // 試したことにせず次の見回りで試し直す。試したことにすると、毎日の時刻なら次の日まで飛ばすため。
        let Ok(scan_guard) = state.archive_scans.acquire(row.id) else {
            continue;
        };
        let progress = scan_guard.progress();
        progress.start_listing();
        let archive = load_archive(&state.pool, row.id).await?;
        // 人が見ていないので、巨大なツリーで長く居座っても止める人がいない。走査するエントリの数で打ち切る
        // (→ docs/archive.md「件数の上限」)。
        let limit = Some(super::fs::SCAN_LIMIT);
        if let Err(err) = scan_and_sync(state, row.id, archive, progress, limit).await {
            if auto.mode == AutoMode::Daily && !fails_until_fixed(&err) {
                failed.insert(row.id, now);
            } else {
                tried.insert(row.id, now);
                failed.remove(&row.id);
            }
            tracing::info!(archive_id = row.id, error = %crate::error::error_chain(&err), "automatic rescan skipped");
        } else {
            tried.insert(row.id, now);
            failed.remove(&row.id);
        }
        drop(scan_guard);
    }
    Ok(())
}

/// 自動の再スキャンで、走査するエントリの数を超えたときのメッセージ。
const TOO_MANY_ENTRIES: &str = "too many entries to scan automatically";

/// 利用者がフォルダーか設定を直すまで、同じ失敗になるか。その日のうちに試し直しても、全体を何度も読むだけになる。
fn fails_until_fixed(err: &AppError) -> bool {
    match err {
        AppError::Validation(message) => message == TOO_MANY_ENTRIES,
        AppError::ValidationDetailed { detail, .. } => matches!(
            detail,
            ValidationDetail::ArchiveFolderMissing
                | ValidationDetail::ArchiveFolderUnreadable { .. }
        ),
        _ => false,
    }
}

/// 毎日の時刻の再スキャンで、失敗したフォルダーを試し直すまでの間。
const DAILY_FAILURE_RETRY_SECS: i64 = 30 * 60;

fn rescan_due(
    auto: &AutoRefresh,
    last: Option<i64>,
    now: i64,
    daily_mark: Option<i64>,
    failed: Option<i64>,
) -> bool {
    super::schedule::is_due(auto, last, now, daily_mark)
        && (auto.mode != AutoMode::Daily
            || failed.is_none_or(|at| now.saturating_sub(at) >= DAILY_FAILURE_RETRY_SECS))
}

/// 一覧の表示を開いたときに、前のスキャンから中身が変わったフォルダーだけを読み直す (→ docs/archive.md「スキャン」)。
///
/// フォルダーは、中にファイルを足したり消したりすると更新日時が変わる。索引したフォルダーの更新日時だけを
/// 見て、変わったフォルダーは直下を、新しいフォルダーは中ごと読む。NAS でも全体を読み直すより軽く、
/// 置いたファイルが次の再スキャンを待たずに一覧に出る。ファイルの中身を書き換えただけではフォルダーの
/// 更新日時は変わらないので、それは再スキャンで拾う。
/// FAT・exFAT のディスクは更新日時が当てにならないので、索引したフォルダーをすべて読む (→ `volume::stamps_may_stay`)。
/// 新しく見つけたファイルと、前に読み終えられなかったファイルの大きさと撮影日は、一覧を待たせないよう裏で読む。
/// スキャンが走っている間・NAS につながらない間は何もしない (一覧は最後のスキャンの中身を出す)。
pub(super) async fn refresh_changed_dirs(state: &AppState, id: i64, archive: &ArchiveMeta) {
    if let Err(err) = try_refresh_changed_dirs(state, id, archive).await {
        tracing::warn!(archive_id = id, error = %crate::error::error_chain(&err), "refreshing changed folders failed");
    }
}

async fn try_refresh_changed_dirs(
    state: &AppState,
    id: i64,
    archive: &ArchiveMeta,
) -> Result<(), AppError> {
    let Ok(scan_guard) = state.archive_scans.acquire(id) else {
        return Ok(());
    };
    let known: HashMap<String, Option<i64>> = sqlx::query!(
        "SELECT rel_path, modified_ns FROM archive_dirs WHERE archive_id = ?",
        id
    )
    .fetch_all(&state.pool)
    .await?
    .into_iter()
    .map(|row| (row.rel_path, row.modified_ns))
    .collect();
    // まだスキャンしていない (フォルダーの更新日時を持っていない) なら、比べようがない。
    if known.is_empty()
        || super::roots::ensure_reachable(state, &archive.path)
            .await
            .is_err()
    {
        return Ok(());
    }
    let roots = super::roots::load_roots(state).await?;
    let filter = super::file_filter::FileFilter::parse(
        archive.include_patterns.as_deref(),
        archive.exclude_patterns.as_deref(),
    )?;
    let scan_root = archive.path.clone();
    let changes = super::hidden::with_hidden(state, move |hidden| {
        let root = super::fs::canonical_dir_within_roots(&scan_root, &roots, hidden)?;
        let read_all = super::volume::stamps_may_stay(&root);
        let changes = find_dir_changes(&root, &known, read_all, &filter, hidden);
        // 読み直しの途中で外れたなら、消えたと見たフォルダーも当てにならない (→ `scan_and_sync`)。
        if !root.is_dir() {
            return Ok(DirChanges::default());
        }
        Ok(changes)
    })
    .await?;
    let added = if changes.is_empty() {
        Vec::new()
    } else {
        apply_dir_changes(&state.pool, id, &archive.path, changes).await?
    };
    // 中止を頼んだ後は、足したものだけを読む。頼んだ人が、止めたばかりの続きをすぐ始められないようにするため。
    // 残りは、再スキャンか、WebLAV を起動し直した後に読む。
    let unread = if cancelled_since_last_scan(state, id).await? {
        added
    } else {
        // 読もうとして読めなかったものは、開くたびに読みに行かない。読む間は排他を持ち、手で押した再スキャンを断るため。
        let failed = state.archive_scans.unreadable_files(id);
        let added: HashSet<String> = added.into_iter().collect();
        let mut unread = load_unread_files(&state.pool, id).await?;
        unread.retain(|rel| added.contains(rel) || !failed.contains(rel));
        unread
    };
    if unread.is_empty() {
        return Ok(());
    }
    let state = state.clone();
    let path = archive.path.clone();
    tokio::spawn(async move {
        if let Err(err) = fill_previews(&state, id, &path, unread, scan_guard).await {
            tracing::warn!(archive_id = id, error = %crate::error::error_chain(&err), "reading new files failed");
        }
    });
    Ok(())
}

/// 最後のスキャンが終わった後に、読むのを中止したか。
async fn cancelled_since_last_scan(state: &AppState, id: i64) -> Result<bool, AppError> {
    let Some(cancelled_at) = state.archive_scans.cancelled_at(id) else {
        return Ok(false);
    };
    let last_scanned_at =
        sqlx::query_scalar!("SELECT last_scanned_at FROM contents WHERE id = ?", id)
            .fetch_optional(&state.pool)
            .await?
            .flatten();
    Ok(last_scanned_at.is_none_or(|at| at / 1000 <= cancelled_at))
}

/// 名前だけを索引に足して、まだ一度も読んでいないファイル。読む途中で WebLAV が終わると残る。
/// 読んだ行は更新日時を持つ (中身が手元に無いファイルも) ので、どちらも無いことで見分ける。
async fn load_unread_files(pool: &sqlx::SqlitePool, id: i64) -> Result<Vec<String>, AppError> {
    Ok(sqlx::query_scalar!(
        "SELECT rel_path FROM archive_items
         WHERE archive_id = ? AND file_size IS NULL AND modified_ns IS NULL
         ORDER BY rel_path",
        id
    )
    .fetch_all(pool)
    .await?)
}

/// 前のスキャンからの、フォルダーの変わり方。
#[derive(Default)]
struct DirChanges {
    /// 消えたフォルダー。中のものも索引から外す。
    removed_dirs: Vec<String>,
    /// 直下を読み直したフォルダーと、その直下の索引対象のファイル。
    read_dirs: Vec<(String, Vec<String>)>,
    /// 更新日時が変わったフォルダーと、新しい更新日時。
    stamps: Vec<(String, Option<i64>)>,
    /// 新しく見つかったフォルダーと更新日時。
    new_dirs: Vec<(String, Option<i64>)>,
    /// 新しく見つかったフォルダーの中のファイル。
    new_dir_files: Vec<String>,
}

impl DirChanges {
    fn is_empty(&self) -> bool {
        self.removed_dirs.is_empty() && self.read_dirs.is_empty() && self.new_dirs.is_empty()
    }
}

/// 相対パスを、親のフォルダーの相対パスごとに分ける。
fn group_by_parent<'a>(rels: impl Iterator<Item = &'a str>) -> HashMap<&'a str, Vec<&'a str>> {
    let mut by_parent: HashMap<&str, Vec<&str>> = HashMap::new();
    for rel in rels {
        by_parent
            .entry(super::fs::parent_rel(rel))
            .or_default()
            .push(rel);
    }
    by_parent
}

/// `read_all` なら、更新日時が前と同じフォルダーの直下も読む。
fn find_dir_changes(
    root: &FsPath,
    known: &HashMap<String, Option<i64>>,
    read_all: bool,
    filter: &super::file_filter::FileFilter,
    hidden: &super::hidden::Hidden,
) -> DirChanges {
    let mut changes = DirChanges::default();
    // 索引にあるフォルダーを、親ごとに引けるようにしておく。
    let known_children = group_by_parent(
        known
            .keys()
            .map(String::as_str)
            .filter(|rel| !rel.is_empty()),
    );
    for (rel, modified_ns) in known {
        let path = if rel.is_empty() {
            root.to_path_buf()
        } else {
            root.join(rel)
        };
        let metadata = match std::fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                changes.removed_dirs.push(rel.clone());
                continue;
            }
            // 読めないだけでは消えたとは言えない (上のフォルダーの権限を落とした NAS など)。行を残す。
            Err(_) => continue,
        };
        let now = super::fs::modified_ns(&metadata);
        if now == *modified_ns && !read_all {
            continue;
        }
        // 読めなければ、次の回か再スキャンに任せる。
        let Ok((files, subdirs)) = super::fs::list_dir_shallow(root, rel, hidden) else {
            continue;
        };
        // 索引にあるのに、親の中に同じ綴りで並ばなくなったフォルダーは消えたものとする。大文字・小文字を
        // 区別しないファイルシステム (Windows・macOS) で綴りの大小だけを変えると、古い綴りでも開けてしまい、
        // 新しい綴りのフォルダーと二重に索引されるため。
        let listed: HashSet<&str> = subdirs.iter().map(|(subdir, _)| subdir.as_str()).collect();
        for child in known_children.get(rel.as_str()).into_iter().flatten() {
            if !listed.contains(child) {
                changes.removed_dirs.push((*child).to_string());
            }
        }
        for (subdir, sub_modified) in subdirs {
            if known.contains_key(&subdir) {
                continue;
            }
            // 索引する件数では断らない (→ docs/archive.md「件数の上限」)。一覧を開いた人には止める手段が無いので、
            // 走査するエントリの数では打ち切り、その新しいフォルダーは再スキャンに任せる。
            let result = super::fs::scan_files(
                &root.join(&subdir),
                &subdir,
                &super::file_filter::FileFilter::default(),
                super::fs::SCAN_LIMIT,
                usize::MAX,
                hidden,
            );
            // 読めない場所が除外の中だけなら、再スキャンと同じく続ける。
            let unreadable_shown = result.unreadable.iter().any(|inner| {
                if inner.is_empty() {
                    filter.allows_dir(&subdir)
                } else {
                    filter.allows_dir(&super::fs::join_rel(&subdir, inner))
                }
            });
            if result.truncated || unreadable_shown {
                continue;
            }
            changes.new_dirs.push((subdir.clone(), sub_modified));
            for (inner, inner_modified) in result.dirs {
                if !inner.is_empty() {
                    changes
                        .new_dirs
                        .push((super::fs::join_rel(&subdir, &inner), inner_modified));
                }
            }
            changes.new_dir_files.extend(
                result
                    .rel_paths
                    .into_iter()
                    .map(|file| super::fs::join_rel(&subdir, &file)),
            );
        }
        changes.read_dirs.push((rel.clone(), files));
        if now != *modified_ns {
            changes.stamps.push((rel.clone(), now));
        }
    }
    // 消えたフォルダーの中を古い綴りで読んだ結果は捨てる。足し直すと、消した行が古い綴りのまま戻るため。
    if !changes.removed_dirs.is_empty() {
        let removed = changes.removed_dirs.clone();
        let outside =
            |rel: &str| !removed.iter().any(|dir| dir == rel) && !is_inside_any(rel, &removed);
        changes.read_dirs.retain(|(rel, _)| outside(rel));
        changes.stamps.retain(|(rel, _)| outside(rel));
        changes.new_dirs.retain(|(rel, _)| outside(rel));
        changes.new_dir_files.retain(|rel| outside(rel));
    }
    changes
}

/// フォルダーの変わり方を索引へ書く。新しく足したファイルを返す。
///
/// 途中で登録先が変わった・消えたときは、書くのをやめて何も足さなかったことにする。続きは次のスキャンに任せる。
async fn apply_dir_changes(
    pool: &sqlx::SqlitePool,
    id: i64,
    scanned_path: &str,
    changes: DirChanges,
) -> Result<Vec<String>, AppError> {
    match write_dir_changes(pool, id, scanned_path, changes).await {
        Err(AppError::Conflict(_) | AppError::NotFound) => Ok(Vec::new()),
        result => result,
    }
}

/// `apply_dir_changes` の本体。`WRITE_BATCH` 件ずつ別のトランザクションで書き、ほかの書き込みを長く待たせない。
async fn write_dir_changes(
    pool: &sqlx::SqlitePool,
    id: i64,
    scanned_path: &str,
    changes: DirChanges,
) -> Result<Vec<String>, AppError> {
    let existing = load_existing_items(pool, id, scanned_path).await?;
    let (changes, gone, added) = run_blocking(move || {
        let (gone, added) = plan_dir_changes(&existing, &changes);
        (changes, gone, added)
    })
    .await?;

    for dir in &changes.removed_dirs {
        let (prefix, end) = index_range(dir);
        let limit = WRITE_BATCH as i64;
        loop {
            let mut tx = begin_scan_write(pool, id, scanned_path).await?;
            let items = sqlx::query!("DELETE FROM archive_items WHERE rowid IN (SELECT rowid FROM archive_items WHERE archive_id = ? AND (rel_path = ? OR (rel_path >= ? AND rel_path < ?)) LIMIT ?)", id, dir, prefix, end, limit).execute(&mut *tx).await?.rows_affected();
            let dirs = sqlx::query!("DELETE FROM archive_dirs WHERE rowid IN (SELECT rowid FROM archive_dirs WHERE archive_id = ? AND (rel_path = ? OR (rel_path >= ? AND rel_path < ?)) LIMIT ?)", id, dir, prefix, end, limit).execute(&mut *tx).await?.rows_affected();
            tx.commit().await?;
            if items == 0 && dirs == 0 {
                break;
            }
        }
    }
    for batch in gone.chunks(WRITE_BATCH) {
        let mut tx = begin_scan_write(pool, id, scanned_path).await?;
        for rel_path in batch {
            delete_item(&mut tx, id, rel_path).await?;
        }
        tx.commit().await?;
    }
    for batch in added.chunks(WRITE_BATCH) {
        let mut tx = begin_scan_write(pool, id, scanned_path).await?;
        for rel_path in batch {
            sqlx::query!("INSERT OR IGNORE INTO archive_items (archive_id, rel_path, read_version) VALUES (?, ?, ?)", id, rel_path, READ_VERSION).execute(&mut *tx).await?;
        }
        tx.commit().await?;
    }
    for batch in changes.new_dirs.chunks(WRITE_BATCH) {
        let mut tx = begin_scan_write(pool, id, scanned_path).await?;
        for (dir, modified_ns) in batch {
            sqlx::query!("INSERT OR REPLACE INTO archive_dirs (archive_id, rel_path, modified_ns) VALUES (?, ?, ?)", id, dir, modified_ns).execute(&mut *tx).await?;
        }
        tx.commit().await?;
    }
    // 更新日時は他の書き込みが終わってから残し、中断時は次の読み直しで再試行する。
    for batch in changes.stamps.chunks(WRITE_BATCH) {
        let mut tx = begin_scan_write(pool, id, scanned_path).await?;
        for (dir, modified_ns) in batch {
            sqlx::query!(
                "UPDATE archive_dirs SET modified_ns = ? WHERE archive_id = ? AND rel_path = ?",
                modified_ns,
                id,
                dir
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
    }
    Ok(added)
}

/// 読み直したフォルダーの直下で消えたファイルと、新しく足すファイル。
fn plan_dir_changes(
    existing: &HashSet<String>,
    changes: &DirChanges,
) -> (Vec<String>, Vec<String>) {
    let by_parent = group_by_parent(existing.iter().map(String::as_str));
    let mut gone = Vec::new();
    let mut added = Vec::new();
    for (dir, files) in &changes.read_dirs {
        let found: HashSet<&str> = files.iter().map(String::as_str).collect();
        gone.extend(
            by_parent
                .get(dir.as_str())
                .into_iter()
                .flatten()
                .filter(|rel| !found.contains(*rel))
                .map(|rel| (*rel).to_string()),
        );
        added.extend(
            files
                .iter()
                .filter(|file| !existing.contains(file.as_str()))
                .cloned(),
        );
    }
    added.extend(
        changes
            .new_dir_files
            .iter()
            .filter(|file| !existing.contains(file.as_str()))
            .cloned(),
    );
    (gone, added)
}

/// 名前だけを足したファイルの大きさ・撮影日などを読んで書く。読む間は排他を持ち、進み具合を出す。
/// `WRITE_BATCH` 件ごとに書き、途中で終わっても読んだ分を残す。
async fn fill_previews(
    state: &AppState,
    id: i64,
    scanned_path: &str,
    rel_paths: Vec<String>,
    scan_guard: crate::state::ArchiveScanGuard,
) -> Result<(), AppError> {
    let progress = scan_guard.progress();
    progress.start_reading(rel_paths.len() as u64);
    for batch in rel_paths.chunks(WRITE_BATCH) {
        let root = PathBuf::from(scanned_path);
        let batch = batch.to_vec();
        let reader_progress = std::sync::Arc::clone(&progress);
        let (items, complete, reachable) = run_blocking(move || {
            let (items, complete) = read_batch(&root, batch, &KnownFiles::new(), &reader_progress);
            (items, complete, root.is_dir())
        })
        .await?;
        let mut tx = begin_scan_write(&state.pool, id, scanned_path).await?;
        for item in items.iter().filter(|item| item.file.is_some()) {
            write_item(&mut tx, id, item, true).await?;
        }
        tx.commit().await?;
        // 途中で NAS やディスクが外れたら、残りを読めなかったものとして覚えずに止める。つながったら続きを読むため。
        if !reachable {
            return Err(AppError::FolderUnreachable);
        }
        let failed = items.into_iter().filter(|item| item.file.is_none());
        state
            .archive_scans
            .add_unreadable_files(id, failed.map(|item| item.rel_path));
        if !complete {
            break;
        }
    }
    drop(scan_guard);
    Ok(())
}

/// 頭の一致はバイト順の範囲で照らす。LIKE は ASCII の大文字・小文字を区別しないので、
/// 大文字・小文字を区別するファイルシステムで、綴りの違う隣のものまで巻き込まないため。
/// `a` と `ab` を取り違えないよう、頭は `a/` で照らす。
fn index_range(rel: &str) -> (String, String) {
    (format!("{rel}/"), format!("{rel}0"))
}

/// `rel` とその中の索引の行を消す。消したフォルダー・動かしたものに使う。残すと読み直しが既知のファイルとして飛ばし、前の大きさや日付が残るため。
///
/// `rel` は空にしない。空だと登録先そのもののフォルダーの行 (`rel_path = ''`) を消し、次の再スキャンが一度も読んでいない扱いで何もしなくなるため。
pub(super) async fn delete_index_under(
    conn: &mut SqliteConnection,
    id: i64,
    rel: &str,
) -> Result<(), AppError> {
    let (prefix, end) = index_range(rel);
    sqlx::query!(
        "DELETE FROM archive_items WHERE archive_id = ?1 AND (rel_path = ?2 OR (rel_path >= ?3 AND rel_path < ?4))",
        id,
        rel,
        prefix,
        end
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "DELETE FROM archive_dirs WHERE archive_id = ?1 AND (rel_path = ?2 OR (rel_path >= ?3 AND rel_path < ?4))",
        id,
        rel,
        prefix,
        end
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// 辿ったフォルダーとその更新日時を、今回の走査の結果で置き換える。
async fn replace_dirs(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    id: i64,
    dirs: &[(String, Option<i64>)],
) -> Result<(), AppError> {
    sqlx::query!("DELETE FROM archive_dirs WHERE archive_id = ?", id)
        .execute(&mut **tx)
        .await?;
    for (rel_path, modified_ns) in dirs {
        sqlx::query!(
            "INSERT INTO archive_dirs (archive_id, rel_path, modified_ns) VALUES (?, ?, ?)",
            id,
            rel_path,
            modified_ns
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// 再スキャンの段階 (→ `crate::state::ScanPhase`)。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
enum RescanPhase {
    /// ファイルを集めている。件数はまだ分からない。
    Listing,
    /// 集めたファイルを読んでいる。`done` / `total` が進み具合。
    Reading,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RescanProgressResponse {
    /// 走査していなければ `None`。
    phase: Option<RescanPhase>,
    done: u64,
    total: u64,
    /// 走査を始めてからの秒数。走査していなければ 0。
    elapsed_seconds: u64,
    /// `requestId` を付けた再スキャンの、終わった結果。終わっていない・もう持っていないときは `null`。
    finished: Option<FinishedRescanResponse>,
}

/// 再スキャンの進み具合と、終わった結果。画面は再スキャンの応答を待つ間、進み具合を繰り返し見て出し、
/// 応答を受け取れなかったら、終わるまで見て結果を受け取る (→ docs/archive.md「スキャン」)。
#[utoipa::path(
    get,
    path = "/contents/{id}/rescan",
    params(("id" = i64, Path), RescanQuery),
    responses(
        (status = OK, body = RescanProgressResponse, description = "進み具合"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "`user` から見て他人が作ったもの"),
        (status = 404, body = crate::error::ErrorResponse, description = "存在しない・アーカイブでない"),
    )
)]
async fn rescan_progress(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<RescanQuery>,
) -> Result<Json<RescanProgressResponse>, AppError> {
    ensure_editable_archive(&state.pool, &user, id).await?;
    // 結果は排他を外す前に覚えるので、進み具合を先に見る。逆にすると、間に終わったとき、走っていないのに結果が無いと返す。
    let progress = state.archive_scans.progress(id);
    let finished = query
        .request_id
        .and_then(|request_id| state.archive_scans.finished(id, request_id));
    let response = match progress {
        Some(progress) => RescanProgressResponse {
            phase: Some(match progress.phase {
                crate::state::ScanPhase::Listing => RescanPhase::Listing,
                crate::state::ScanPhase::Reading => RescanPhase::Reading,
            }),
            done: progress.done,
            total: progress.total,
            elapsed_seconds: progress.elapsed.as_secs(),
            finished,
        },
        None => RescanProgressResponse {
            phase: None,
            done: 0,
            total: 0,
            elapsed_seconds: 0,
            finished,
        },
    };
    Ok(Json(response))
}

/// 走っている再スキャンの中止。止まると、再スキャンの応答が `cancelled` で返る
/// (→ docs/archive.md「スキャンの中止」)。走っていなければ何もしない。押したときに終わっていることがあるため。
#[utoipa::path(
    delete,
    path = "/contents/{id}/rescan",
    params(("id" = i64, Path)),
    responses(
        (status = NO_CONTENT, description = "中止を頼んだ (走っていなければ何もしない)"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "`user` から見て他人が作ったもの"),
        (status = 404, body = crate::error::ErrorResponse, description = "存在しない・アーカイブでない"),
    )
)]
async fn cancel_rescan(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, AppError> {
    ensure_editable_archive(&state.pool, &user, id).await?;
    state.archive_scans.cancel(id);
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(rescan, rescan_progress, cancel_rescan))
}

// --- 軸の値の導出と表示タイトルの組み立て (→ docs/archive.md「軸の値の辞書と導出」・「表示タイトル」)。
// アイテムの一覧・配信 (`archive_items`) と軸の値の辞書 (`archive_axes`) の
// 両方から使う。

/// アイテムの並び順・選択肢の並びの比較キー (→ docs/archive.md「軸の値の辞書と導出」)。
/// 軸1本ぶんの値を表す。宣言順が3段の優先順位そのもの
/// (表示名が辞書にある → 辞書に無い生の値 → 未設定)。
/// 段の中の名前は、タイトルと同じく数字を数として比べる (`第2回` を `第10回` の前に。→ docs/ui.md)。
///
/// 表示名が同じ値は同じキーになる。選択肢をまとめる単位と並べる単位を揃えるため。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ValueKey {
    /// 表示名が一致する辞書の行がある。その行たちの最小 `position`、同値なら表示名の昇順。
    Dict(i64, String),
    /// 表示名が一致する辞書の行が無い生の値。生の値の昇順 (`dir_level` 軸のみ発生。
    /// `filename_word` 軸は辞書の行そのものが値の集合なのでこの段は無い)。
    Raw(String),
    /// 未設定。常に最後。
    Unset,
}

impl ValueKey {
    fn rank(&self) -> u8 {
        match self {
            Self::Dict(..) => 0,
            Self::Raw(_) => 1,
            Self::Unset => 2,
        }
    }
}

/// 名前の比べ方が `Eq` と食い違わないよう、数として同じなら文字の順で決める (`2` と `２`、大文字と小文字)。
fn name_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    super::sort::title_cmp(a, b).then_with(|| a.cmp(b))
}

impl Ord for ValueKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match (self, other) {
            (Self::Dict(a_pos, a), Self::Dict(b_pos, b)) => {
                a_pos.cmp(b_pos).then_with(|| name_cmp(a, b))
            }
            (Self::Raw(a), Self::Raw(b)) => name_cmp(a, b),
            _ => self.rank().cmp(&other.rank()),
        }
    }
}

impl PartialOrd for ValueKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// 軸1本・アイテム1件ぶんの導出結果。
#[derive(Debug, Clone)]
pub(super) struct DerivedAxisValue {
    /// 表示名。選択肢をまとめる単位で、絞り込みクエリの値もこれと比べる (→ docs/archive.md「エンドポイント一覧」)。
    pub display: String,
    pub key: ValueKey,
}

/// 値の辞書 (`archive_axis_values`) の1行。
#[derive(Clone, PartialEq)]
pub(super) struct AxisDictRow {
    pub raw_value: String,
    pub display_name: Option<String>,
    pub position: i64,
    /// 照合語をファイル名のどこで照合するか。`filename_word` 軸だけが使う (→ docs/archive.md「軸の定義」)。
    pub match_position: AxisMatchPosition,
}

impl AxisDictRow {
    /// 辞書で付けた表示名。空文字は付けていないものとみなす (→ docs/archive.md「軸の値の辞書と導出」)。
    fn own_display_name(&self) -> Option<&str> {
        self.display_name.as_deref().filter(|name| !name.is_empty())
    }

    /// この行の値の表示名。付けていなければ生の値。
    pub(super) fn display(&self) -> &str {
        self.own_display_name().unwrap_or(&self.raw_value)
    }
}

/// 表示名ごとの、軸の辞書の全行での最小 `position`。
struct DisplayPositions(HashMap<String, i64>);

impl DisplayPositions {
    fn new(rows: &[AxisDictRow]) -> Self {
        let mut positions: HashMap<String, i64> = HashMap::new();
        for row in rows {
            positions
                .entry(row.display().to_string())
                .and_modify(|position| *position = (*position).min(row.position))
                .or_insert(row.position);
        }
        Self(positions)
    }

    /// 表示名の比較キー。一致する行が無ければ「辞書に無い生の値」の段に入る
    /// (その場合、表示名は生の値そのもの)。
    fn key(&self, display: &str) -> ValueKey {
        match self.0.get(display) {
            Some(position) => ValueKey::Dict(*position, display.to_string()),
            None => ValueKey::Raw(display.to_string()),
        }
    }
}

/// 軸1本ぶんの値の辞書を `position` 順で読む。
pub(super) async fn load_axis_dict(
    executor: impl sqlx::SqliteExecutor<'_>,
    axis_id: i64,
) -> Result<Vec<AxisDictRow>, AppError> {
    let rows = sqlx::query_as!(
        AxisDictRow,
        r#"SELECT raw_value, display_name, position,
                  match_position as "match_position: AxisMatchPosition"
           FROM archive_axis_values WHERE axis_id = ? ORDER BY position, id"#,
        axis_id
    )
    .fetch_all(executor)
    .await?;
    Ok(rows)
}

/// `dir_level` 軸の値の辞書。生の値で引く。
pub(super) struct DirLevelDict {
    /// 生の値 → 辞書で付けた表示名 (付けていなければ `None`)。
    display_names: HashMap<String, Option<String>>,
    positions: DisplayPositions,
}

impl DirLevelDict {
    pub(super) fn new(mut rows: Vec<AxisDictRow>) -> Self {
        for row in &mut rows {
            row.raw_value = super::file_filter::nfc(&row.raw_value).into_owned();
        }
        let positions = DisplayPositions::new(&rows);
        let display_names = rows
            .iter()
            .map(|row| {
                (
                    row.raw_value.clone(),
                    row.own_display_name().map(str::to_string),
                )
            })
            .collect();
        Self {
            display_names,
            positions,
        }
    }

    /// 生の値の比較キーと、辞書で付けた表示名を返す。表示名を付けていなければ
    /// 生の値を表示名として比較キーを決める。
    pub(super) fn lookup(&self, raw: &str) -> (ValueKey, Option<&str>) {
        let display_name = self.display_names.get(raw).and_then(Option::as_deref);
        (
            self.positions.key(display_name.unwrap_or(raw)),
            display_name,
        )
    }
}

/// 軸1本ぶんの、導出に使う定義と値の辞書。
pub(super) enum AxisDict {
    DirLevel {
        dir_level: i64,
        values: DirLevelDict,
    },
    /// 日付の軸。辞書は階層の軸と同じく、表示名と並び順の上書き。
    Date {
        /// 年を問わない月で分けるか。偽なら年で分ける。
        month: bool,
        values: DirLevelDict,
    },
    FilenameWord {
        /// 辞書の行そのものが照合語リスト。`position` 順 (読み込み時にソート済み)。
        entries: Vec<FilenameWordEntry>,
    },
}

pub(super) struct FilenameWordEntry {
    /// 大文字小文字を無視した部分一致で使う、小文字化済みの照合語。
    word_lower: String,
    /// 照合語の文字数。最長一致で比べる (→ docs/archive.md「軸の定義」)。
    len: usize,
    match_position: AxisMatchPosition,
    display: String,
    key: ValueKey,
}

/// 照合語リストを導出用に組み立てる。`rows` はリストの順 (`position`, `id`)。
fn filename_word_entries(rows: Vec<AxisDictRow>) -> Vec<FilenameWordEntry> {
    let positions = DisplayPositions::new(&rows);
    rows.iter()
        .map(|row| {
            // ファイル名と同じく NFC にそろえる (→ `file_filter::nfc`)。
            let word = super::file_filter::nfc(&row.raw_value);
            FilenameWordEntry {
                word_lower: word.to_lowercase(),
                len: word.chars().count(),
                match_position: row.match_position,
                display: row.display().to_string(),
                key: positions.key(row.display()),
            }
        })
        .collect()
}

impl AxisDict {
    /// 軸の定義と辞書の行 (リストの順) から組み立てる。保存済みの辞書でも、保存前の
    /// 辞書 (値の辞書のプレビュー) でも、同じ組み立てを通して導出を食い違わせない。
    pub(super) fn new(
        source: AxisSource,
        dir_level: Option<i64>,
        rows: Vec<AxisDictRow>,
    ) -> Result<Self, AppError> {
        Ok(match source {
            AxisSource::DirLevel => Self::DirLevel {
                dir_level: require_dir_level(dir_level)?,
                values: DirLevelDict::new(rows),
            },
            AxisSource::FilenameWord => Self::FilenameWord {
                entries: filename_word_entries(rows),
            },
            AxisSource::DateYear | AxisSource::DateMonth => Self::Date {
                month: source == AxisSource::DateMonth,
                values: DirLevelDict::new(rows),
            },
        })
    }
}

/// 軸1本の定義と値の辞書。導出に必要な分だけを持つ (`archive_axes::AxisResponse`
/// とは別に持つ: あちらはAPIレスポンス、こちらは導出計算専用の内部表現)。
pub(super) struct AxisIndex {
    pub name: String,
    /// 閲覧側の絞り込みに出すか (→ docs/archive.md「軸の定義」)。出さなくても並び順と表示タイトルには使う。
    pub filterable: bool,
    /// 値が無くても表示タイトルを組み立てるか (→ docs/archive.md「表示タイトル」)。
    optional_in_title: bool,
    dict: AxisDict,
}

impl AxisIndex {
    /// 保存前の軸の定義から組み立てる (外部の AI の答えの取り込みの予告)。保存済みのものは `load_axis_index` で読む。
    pub(super) fn new(
        name: String,
        filterable: bool,
        optional_in_title: bool,
        dict: AxisDict,
    ) -> Self {
        Self {
            name,
            filterable,
            optional_in_title,
            dict,
        }
    }
}

/// アーカイブの軸定義と値の辞書を、導出計算に使える形でまとめて読み込む。
/// `position` 順 (アイテムの既定の並び順の軸の優先順位、→ docs/archive.md「エンドポイント一覧」) で返す。
pub(super) async fn load_axis_index(
    pool: &sqlx::SqlitePool,
    archive_id: i64,
) -> Result<Vec<AxisIndex>, AppError> {
    struct AxisRow {
        id: i64,
        name: String,
        source: AxisSource,
        dir_level: Option<i64>,
        optional_in_title: bool,
        filterable: bool,
    }
    let axes = sqlx::query_as!(
        AxisRow,
        r#"SELECT id as "id!", name, source as "source: AxisSource",
                  dir_level,
                  optional_in_title as "optional_in_title: bool",
                  filterable as "filterable: bool"
           FROM archive_axes WHERE archive_id = ? ORDER BY position, id"#,
        archive_id
    )
    .fetch_all(pool)
    .await?;

    let mut result = Vec::with_capacity(axes.len());
    for axis in axes {
        let dict_rows = load_axis_dict(pool, axis.id).await?;
        let dict = AxisDict::new(axis.source, axis.dir_level, dict_rows)?;

        result.push(AxisIndex {
            name: axis.name,
            filterable: axis.filterable,
            optional_in_title: axis.optional_in_title,
            dict,
        });
    }
    Ok(result)
}

/// 照合語が、指定の位置でファイル名 (小文字化済み) に現れるか (→ docs/archive.md「軸の定義」)。
/// `name` は拡張子を含むファイル名、`stem` は拡張子を除いたもの。
fn word_matches(name: &str, stem: &str, word: &str, match_position: AxisMatchPosition) -> bool {
    match match_position {
        AxisMatchPosition::Anywhere => name.contains(word),
        // 拡張子の前の末尾 (`2024_answer.pdf` の `answer`) にも、ファイル名全体の末尾 (`.pdf`) にも当てる。
        AxisMatchPosition::End => stem.ends_with(word) || name.ends_with(word),
        // 直前が英数字でない位置。文字種の変わり目は含めない (`1kyu` の `kyu` を語の頭にしないため)。
        // `match_indices` は重ならない出現しか返さず、`xa_a_a` の `a_a` のように語の途中の出現に
        // 語の頭の出現が重なると見落とすので、出現の開始位置をすべて見る。
        AxisMatchPosition::WordStart => name
            .char_indices()
            .filter(|(index, _)| name[*index..].starts_with(word))
            .any(|(index, _)| {
                name[..index]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_ascii_alphanumeric())
            }),
    }
}

/// 階層の軸と日付の軸の、辞書を引く前の生の値。照合語の軸は辞書の行で決まるので `None`。
pub(super) fn raw_axis_value(dict: &AxisDict, item: ItemFacts<'_>) -> Option<String> {
    match dict {
        AxisDict::DirLevel { dir_level, .. } => dir_level_value(item.rel_path, *dir_level)
            .map(|value| super::file_filter::nfc(value).into_owned()),
        AxisDict::Date { month, .. } => date_value(item.dated_at?, *month),
        AxisDict::FilenameWord { .. } => None,
    }
}

/// 軸1本・アイテム1件の値を導出する (→ docs/archive.md「軸の定義」・「軸の値の辞書と導出」のアルゴリズム)。
fn derive_axis_value<'a>(
    dict: &AxisDict,
    item: impl Into<ItemFacts<'a>>,
) -> Option<DerivedAxisValue> {
    let item = item.into();
    match dict {
        AxisDict::DirLevel { values, .. } | AxisDict::Date { values, .. } => {
            let raw = raw_axis_value(dict, item)?;
            let (key, display_name) = values.lookup(&raw);
            Some(DerivedAxisValue {
                display: display_name.map_or_else(|| raw.clone(), str::to_string),
                key,
            })
        }
        AxisDict::FilenameWord { entries } => {
            let (_, entry) = match_filename_word(entries, item.rel_path)?;
            Some(DerivedAxisValue {
                display: entry.display.clone(),
                key: entry.key.clone(),
            })
        }
    }
}

/// ファイル名に当たる照合語の行と、リストの中での位置。
fn match_filename_word<'a>(
    entries: &'a [FilenameWordEntry],
    rel_path: &str,
) -> Option<(usize, &'a FilenameWordEntry)> {
    let name = super::file_filter::nfc(super::fs::rel_file_name(rel_path)).to_lowercase();
    let stem = super::file_filter::nfc(file_stem(rel_path)).to_lowercase();
    // 位置で候補を絞ってから最長一致。`min_by_key` は同値なら先の要素を返すので、
    // 同じ長さはリストの上が残る。
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| word_matches(&name, &stem, &entry.word_lower, entry.match_position))
        .min_by_key(|(_, entry)| std::cmp::Reverse(entry.len))
}

/// アイテムの値が決まるか、決まるならどの辞書の行でか (値の辞書の予告用)。
pub(super) enum AxisRowMatch {
    Unset,
    /// 階層の軸か日付の軸で値が決まる。辞書に無い生の値もあるので、行は特定しない。
    DirLevel,
    /// `filename_word` 軸で、値を決めた辞書の行の位置 (辞書の行の順)。
    FilenameWordRow(usize),
}

/// `derive_axis_value` と同じ照合で、値が決まるかと、決めた行を返す。
/// 予告でアイテムごとに照合を1回で済ませるため、導出結果の組み立ては省く。
pub(super) fn match_axis_row(dict: &AxisDict, item: ItemFacts<'_>) -> AxisRowMatch {
    match dict {
        AxisDict::DirLevel { .. } | AxisDict::Date { .. } => match raw_axis_value(dict, item) {
            Some(_) => AxisRowMatch::DirLevel,
            None => AxisRowMatch::Unset,
        },
        AxisDict::FilenameWord { entries } => match match_filename_word(entries, item.rel_path) {
            Some((index, _)) => AxisRowMatch::FilenameWordRow(index),
            None => AxisRowMatch::Unset,
        },
    }
}

/// アイテム1件の導出結果。
pub(super) struct DerivedItem {
    pub title: String,
    /// `axes` と同じ順・同じ本数。`None` は「未設定」。
    pub axis_values: Vec<Option<DerivedAxisValue>>,
    /// タイトルをテンプレートで組み立てたか。ファイル名に落ちた行では、テンプレートの軸も
    /// タイトルで読めないので、行の2段目に出す (→ docs/ui.md「アーカイブの一覧画面」)。
    pub title_from_template: bool,
}

/// テンプレートのプレースホルダーを表示値で置き換えて組み立てる。
///
/// `parse_placeholders` と同じ走査で1回だけ組み立てる。全プレースホルダーを
/// 逐次 `String::replace` すると、ある軸の表示値がたまたま `{別軸名}` という
/// 文字列を含んでいた場合に、その値の中身まで後続の置換対象になってしまう
/// (`String::replace` は置換後の文字列全体を毎回再スキャンするため)。値は
/// 一度だけ、それ以上展開されない形で埋め込む必要がある。
///
/// `template` はプレースホルダーが全て `display_by_name` に存在することを
/// 呼び出し側が確認済みである前提 (`derive_item` 参照)。
fn assemble_title(template: &str, display_by_name: &HashMap<&str, &str>) -> String {
    let mut result = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        result.push_str(&rest[..start]);
        let after_open = &rest[start + 1..];
        // `parse_placeholders` が既に検証済みなので、閉じ括弧は必ず見つかる。
        let end = after_open
            .find('}')
            .expect("a validated template must have a closing brace");
        let name = &after_open[..end];
        result.push_str(display_by_name[name]);
        rest = &after_open[end + 1..];
    }
    result.push_str(rest);
    result
}

/// テンプレートが軸を1つ以上参照していて、そのどれにも値が無いか。
/// 軸を参照しない (`{fileName}` だけの) テンプレートは該当しない。
fn all_axis_placeholders_unset(
    placeholders: &[&str],
    axes: &[AxisIndex],
    axes_with_value: &HashSet<&str>,
) -> bool {
    let mut axis_placeholders = placeholders
        .iter()
        .filter(|name| axes.iter().any(|axis| axis.name == **name))
        .peekable();
    axis_placeholders.peek().is_some()
        && axis_placeholders.all(|name| !axes_with_value.contains(name))
}

/// アイテム1件を導出する。`axes` は `load_axis_index` の結果 (`position` 順)。
///
/// タイトルの組み立ては、テンプレート中の軸が1つでも「未設定」なら行わず
/// ファイル名をそのまま返す (→ docs/archive.md「表示タイトル」)。ただし値が無くても組み立てる軸は、
/// 未設定の部分を空にする。テンプレート中の軸がすべて未設定ならファイル名を返す。プレースホルダーが指す軸が
/// (通常は起こらないが) 見つからない場合、テンプレート自体が解析できない場合
/// (保存時に検証済みのため通常は起こらない) も同様にファイル名へ落とす。
/// テンプレートが原因でこの関数がエラーになることは無い。
pub(super) fn derive_item<'a>(
    item: impl Into<ItemFacts<'a>>,
    axes: &[AxisIndex],
    template: Option<&str>,
) -> DerivedItem {
    let item = item.into();
    let rel_path = item.rel_path;
    let file_name = super::fs::rel_file_name(rel_path).to_string();

    let axis_values: Vec<Option<DerivedAxisValue>> = axes
        .iter()
        .map(|axis| derive_axis_value(&axis.dict, item))
        .collect();

    // 拡張子を除いたファイル名。軸が全て埋まっていても同じタイトルに潰れる
    // (同じフォルダーに複数のファイルがある) ケースを、テンプレート側で区別できるようにする。
    let file_stem = file_stem(&file_name);

    let mut display_by_name: HashMap<&str, &str> = axes
        .iter()
        .zip(&axis_values)
        .filter_map(|(axis, value)| match value {
            Some(value) => Some((axis.name.as_str(), value.display.as_str())),
            None => axis.optional_in_title.then_some((axis.name.as_str(), "")),
        })
        .collect();
    // テンプレート中の軸がすべて未設定のときに、固定文字だけのタイトルを出さないために使う。
    let axes_with_value: HashSet<&str> = axes
        .iter()
        .zip(&axis_values)
        .filter(|(_, value)| value.is_some())
        .map(|(axis, _)| axis.name.as_str())
        .collect();
    // 予約プレースホルダー。同名の軸は作れないので、軸の値とはぶつからない。
    display_by_name.insert(FILE_NAME_PLACEHOLDER, file_stem);

    let assembled = match template.and_then(|t| parse_placeholders(t).ok().map(|p| (t, p))) {
        Some((template, placeholders))
            if placeholders
                .iter()
                .all(|name| display_by_name.contains_key(name))
                && !all_axis_placeholders_unset(&placeholders, axes, &axes_with_value) =>
        {
            Some(assemble_title(template, &display_by_name))
        }
        _ => None,
    };
    let title_from_template = assembled.is_some();
    let title = assembled.unwrap_or(file_name);

    DerivedItem {
        title,
        axis_values,
        title_from_template,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::shares::repoint::tests::insert_folder;

    #[sqlx::test]
    async fn a_scan_cancelled_at_the_start_keeps_the_existing_rows(pool: sqlx::SqlitePool) {
        let tmp = crate::test_support::project_temp_dir("archive-tests", "scan-cancelled");
        let root = tmp.path().join("root");
        std::fs::create_dir_all(&root).expect("フォルダーを作れなかった");
        let root = std::fs::canonicalize(root).expect("パスを読めなかった");
        let path = root.to_str().expect("パスを読めなかった");
        sqlx::query("INSERT INTO roots (name, path) VALUES ('root', ?)")
            .bind(path)
            .execute(&pool)
            .await
            .expect("共有を作れなかった");
        let id = insert_folder(&pool, &root, true).await;
        sqlx::query("INSERT INTO archive_items (archive_id, rel_path) VALUES (?, 'old.txt')")
            .bind(id)
            .execute(&pool)
            .await
            .expect("行を作れなかった");
        std::fs::write(root.join("new.txt"), b"new").expect("書けなかった");
        let state = crate::state::test_state(pool.clone(), tmp.path());
        let guard = state
            .archive_scans
            .acquire(id)
            .expect("走査を始められなかった");
        let progress = guard.progress();
        progress.start_listing();
        state.archive_scans.cancel(id);
        let archive = load_archive(&pool, id)
            .await
            .expect("フォルダーを読めなかった");
        let result = scan_and_sync(&state, id, archive, progress, None)
            .await
            .expect("走査に失敗した")
            .0;
        assert!(result.cancelled);
        assert_eq!(result.total, 1);
        let rows: Vec<String> =
            sqlx::query_scalar("SELECT rel_path FROM archive_items WHERE archive_id = ?")
                .bind(id)
                .fetch_all(&pool)
                .await
                .expect("行を読めなかった");
        assert_eq!(rows, ["old.txt"]);
    }

    #[sqlx::test]
    async fn due_rescan_skips_locked_archive_then_indexes_new_file(pool: sqlx::SqlitePool) {
        let tmp = crate::test_support::project_temp_dir("archive-tests", "due-rescan");
        let root = tmp.path().join("root");
        std::fs::create_dir_all(&root).expect("フォルダーを作れなかった");
        let root = std::fs::canonicalize(root).expect("パスを読めなかった");
        let path = root.to_str().expect("パスを読めなかった");
        sqlx::query("INSERT INTO roots (name, path) VALUES ('root', ?)")
            .bind(path)
            .execute(&pool)
            .await
            .expect("共有を作れなかった");
        let id: i64 = sqlx::query_scalar("INSERT INTO contents (type, title, path, visibility, list_view, auto_rescan_mode, auto_rescan_hours, last_scanned_at) VALUES ('folder', 'f', ?, 'public', 1, 'interval', 1, 0) RETURNING id").bind(path).fetch_one(&pool).await.expect("フォルダーを作れなかった");
        std::fs::write(root.join("new.txt"), b"new").expect("書けなかった");
        let state = crate::state::test_state(pool.clone(), tmp.path());
        let guard = state
            .archive_scans
            .acquire(id)
            .expect("走査を始められなかった");
        let mut tried = HashMap::new();
        let mut failed = HashMap::new();
        run_due_rescans(&state, &mut tried, &mut failed)
            .await
            .expect("見回れなかった");
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM archive_items WHERE archive_id = ?")
                .bind(id)
                .fetch_one(&pool)
                .await
                .expect("行を読めなかった");
        assert_eq!(count, 0);
        assert!(!tried.contains_key(&id));
        drop(guard);
        run_due_rescans(&state, &mut tried, &mut failed)
            .await
            .expect("見回れなかった");
        let rows: Vec<String> =
            sqlx::query_scalar("SELECT rel_path FROM archive_items WHERE archive_id = ?")
                .bind(id)
                .fetch_all(&pool)
                .await
                .expect("行を読めなかった");
        assert_eq!(rows, ["new.txt"]);
    }

    /// 毎日の時刻の再スキャンは、失敗を30分後に試し直す。フォルダーが無いような、直すまで同じ失敗は次の日まで待つ。
    /// Windows では `/Volumes/...` が外れたボリュームの形にならないので外す。
    #[cfg(not(windows))]
    #[sqlx::test]
    async fn a_failed_daily_rescan_waits_until_the_next_day_only_when_the_folder_needs_fixing(
        pool: sqlx::SqlitePool,
    ) {
        let tmp = crate::test_support::project_temp_dir("archive-tests", "daily-rescan-failures");
        let missing = std::fs::canonicalize(tmp.path())
            .expect("パスを読めなかった")
            .join("missing");
        let mut ids = Vec::new();
        for (name, path) in [
            ("missing", missing.as_path()),
            (
                "nas",
                FsPath::new("/Volumes/weblav-test-disconnected/daily"),
            ),
        ] {
            sqlx::query("INSERT INTO roots (name, path) VALUES (?, ?)")
                .bind(name)
                .bind(path.display().to_string())
                .execute(&pool)
                .await
                .expect("共有を作れなかった");
            let id = insert_folder(&pool, path, true).await;
            sqlx::query("UPDATE contents SET auto_rescan_mode = 'daily', auto_rescan_time = '00:00', last_scanned_at = 0 WHERE id = ?")
                .bind(id)
                .execute(&pool)
                .await
                .expect("自動の再スキャンを設定できなかった");
            ids.push(id);
        }
        let state = crate::state::test_state(pool.clone(), tmp.path());
        let mut tried = HashMap::new();
        let mut failed = HashMap::new();

        run_due_rescans(&state, &mut tried, &mut failed)
            .await
            .expect("見回れなかった");

        assert_eq!(tried.keys().collect::<Vec<_>>(), [&ids[0]]);
        assert_eq!(failed.keys().collect::<Vec<_>>(), [&ids[1]]);
    }

    #[test]
    fn only_failures_the_user_must_fix_wait_until_the_next_day() {
        let detailed = |detail| AppError::ValidationDetailed {
            message: String::new(),
            detail,
        };
        for err in [
            detailed(ValidationDetail::ArchiveFolderMissing),
            detailed(ValidationDetail::ArchiveFolderUnreadable {
                path: "a".to_string(),
            }),
            AppError::Validation(TOO_MANY_ENTRIES.to_string()),
        ] {
            assert!(fails_until_fixed(&err), "{err}");
        }
        for err in [
            AppError::FolderUnreachable,
            AppError::Conflict("changed".to_string()),
            AppError::from(sqlx::Error::PoolTimedOut),
        ] {
            assert!(!fails_until_fixed(&err), "{err}");
        }
    }

    /// 裏の読み取りが終わるのを待つ。
    async fn wait_until_scans_finish(state: &AppState) {
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            while !state.archive_scans.is_idle() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("裏の読み取りが終わらなかった");
    }

    /// 名前だけを足して読み終えられなかったファイルは、次に一覧を開いたときに読む。読むのを中止した後は読まない。
    #[sqlx::test]
    async fn files_left_unread_are_read_later_unless_the_user_cancelled(pool: sqlx::SqlitePool) {
        let tmp = crate::test_support::project_temp_dir("archive-tests", "unread-files");
        let root = tmp.path().join("root");
        std::fs::create_dir_all(&root).expect("フォルダーを作れなかった");
        let root = std::fs::canonicalize(root).expect("パスを読めなかった");
        sqlx::query("INSERT INTO roots (name, path) VALUES ('root', ?)")
            .bind(root.display().to_string())
            .execute(&pool)
            .await
            .expect("共有を作れなかった");
        let id = insert_folder(&pool, &root, true).await;
        std::fs::write(root.join("a.txt"), b"abc").expect("書けなかった");
        let state = crate::state::test_state(pool.clone(), tmp.path());
        let archive = load_archive(&pool, id)
            .await
            .expect("フォルダーを読めなかった");
        let guard = state
            .archive_scans
            .acquire(id)
            .expect("走査を始められなかった");
        let progress = guard.progress();
        let _ = scan_and_sync(&state, id, archive, progress, None)
            .await
            .expect("走査に失敗した");
        drop(guard);
        let archive = load_archive(&pool, id)
            .await
            .expect("フォルダーを読めなかった");
        let forget_size = || async {
            sqlx::query("UPDATE archive_items SET file_size = NULL, modified_ns = NULL")
                .execute(&pool)
                .await
                .expect("読んだ値を消せなかった");
        };
        let size_after_refresh = || async {
            try_refresh_changed_dirs(&state, id, &archive)
                .await
                .expect("変わった所を見られなかった");
            wait_until_scans_finish(&state).await;
            sqlx::query_scalar::<_, Option<i64>>("SELECT file_size FROM archive_items")
                .fetch_one(&pool)
                .await
                .expect("行を読めなかった")
        };

        forget_size().await;
        assert_eq!(size_after_refresh().await, Some(3));

        // 読もうとして読めなかったファイルは、開くたびに読みに行かない。
        forget_size().await;
        state
            .archive_scans
            .add_unreadable_files(id, ["a.txt".to_string()]);
        assert_eq!(size_after_refresh().await, None);
        state.archive_scans.retain_records(|_| false);

        forget_size().await;
        let guard = state
            .archive_scans
            .acquire(id)
            .expect("走査を始められなかった");
        guard.progress().start_listing();
        state.archive_scans.cancel(id);
        drop(guard);
        assert_eq!(size_after_refresh().await, None);
    }

    /// Mac で付けた名前 (濁点を分けた NFD) にも、画面で打った照合語が当たる。
    #[test]
    fn filename_words_match_names_written_on_a_mac() {
        let entries = filename_word_entries(vec![AxisDictRow {
            raw_value: "リスニング".to_string(),
            display_name: None,
            position: 0,
            match_position: AxisMatchPosition::Anywhere,
        }]);
        assert!(
            match_filename_word(&entries, "リス\u{30CB}\u{30F3}\u{30AF}\u{3099}_2024.mp3")
                .is_some()
        );
    }

    /// 並び順を付けていない値も、数字を数として並べる (→ docs/ui.md)。段の順は変えない。
    #[test]
    fn value_keys_compare_numbers_as_numbers() {
        let raw = |value: &str| ValueKey::Raw(value.to_string());
        let mut keys = vec![
            ValueKey::Unset,
            raw("2024/第10回"),
            raw("2024/第2回"),
            ValueKey::Dict(0, "第1回".to_string()),
        ];
        keys.sort();
        assert_eq!(
            keys,
            vec![
                ValueKey::Dict(0, "第1回".to_string()),
                raw("2024/第2回"),
                raw("2024/第10回"),
                ValueKey::Unset,
            ]
        );
    }

    #[sqlx::test]
    async fn changed_dirs_remove_only_the_deleted_tree_and_index_new_tree(pool: sqlx::SqlitePool) {
        let tmp = crate::test_support::project_temp_dir("archive-tests", "changed-dirs");
        let root = tmp.path();
        std::fs::create_dir_all(root.join("a/b")).expect("フォルダーを作れなかった");
        std::fs::create_dir_all(root.join("ab")).expect("フォルダーを作れなかった");
        for path in ["a/x", "a/b/y", "a.txt", "ab/z"] {
            std::fs::write(root.join(path), b"").expect("書けなかった");
        }
        let path = root.to_str().expect("パスを読めなかった");
        let id = insert_folder(&pool, root, true).await;
        for rel in ["a/x", "a/b/y", "a.txt", "ab/z"] {
            sqlx::query("INSERT INTO archive_items (archive_id, rel_path) VALUES (?, ?)")
                .bind(id)
                .bind(rel)
                .execute(&pool)
                .await
                .expect("行を作れなかった");
        }
        for rel in ["", "a", "a/b", "ab"] {
            sqlx::query(
                "INSERT INTO archive_dirs (archive_id, rel_path, modified_ns) VALUES (?, ?, 0)",
            )
            .bind(id)
            .bind(rel)
            .execute(&pool)
            .await
            .expect("行を作れなかった");
        }
        std::fs::remove_dir_all(root.join("a")).expect("消せなかった");
        std::fs::create_dir_all(root.join("n/m")).expect("フォルダーを作れなかった");
        std::fs::write(root.join("n/m/f"), b"").expect("書けなかった");
        let known = ["", "a", "a/b", "ab"]
            .into_iter()
            .map(|rel| (rel.to_string(), Some(0)))
            .collect();
        let hidden = super::super::hidden::Hidden::for_test(&[], &[]);
        let changes = find_dir_changes(
            root,
            &known,
            false,
            &super::super::file_filter::FileFilter::default(),
            &hidden,
        );
        write_dir_changes(&pool, id, path, changes)
            .await
            .expect("変更を書けなかった");
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT rel_path FROM archive_items WHERE archive_id = ? ORDER BY rel_path",
        )
        .bind(id)
        .fetch_all(&pool)
        .await
        .expect("行を読めなかった");
        assert_eq!(rows, ["a.txt", "ab/z", "n/m/f"]);
        let dirs: Vec<String> = sqlx::query_scalar(
            "SELECT rel_path FROM archive_dirs WHERE archive_id = ? ORDER BY rel_path",
        )
        .bind(id)
        .fetch_all(&pool)
        .await
        .expect("行を読めなかった");
        assert_eq!(dirs, ["", "ab", "n", "n/m"]);
    }

    fn read_file() -> Option<ScannedFile> {
        Some(ScannedFile {
            size: Some(1),
            modified_ns: Some(1),
            image: None,
            is_text: false,
            taken_at: None,
            read_version: READ_VERSION,
        })
    }

    #[test]
    fn read_items_stops_reading_once_cancelled() {
        let tmp = crate::test_support::project_temp_dir("archive-tests", "read-cancel");
        std::fs::write(tmp.path().join("a.mp3"), b"").expect("ファイルを作れなかった");
        let scans = std::sync::Arc::new(crate::state::ArchiveScans::default());
        let guard = scans.acquire(1).expect("走査を始められるはず");
        let progress = guard.progress();
        progress.start_listing();
        scans.cancel(1);

        let (items, complete) = read_items(
            tmp.path(),
            vec!["a.mp3".to_string()],
            &KnownFiles::new(),
            &progress,
        );
        assert!(items.is_empty(), "中止の後は読まないはず");
        assert!(!complete, "読み終えていないと返すはず");
    }

    /// 最後まで読んだら読み終えたと返す。呼び出し側はこれで同期を選ぶので、読み終えた後に届いた中止は効かない (→ docs/archive.md「スキャンの中止」)。
    #[test]
    fn read_items_reports_complete_when_it_reads_every_file() {
        let tmp = crate::test_support::project_temp_dir("archive-tests", "read-complete");
        std::fs::write(tmp.path().join("a.mp3"), b"").expect("ファイルを作れなかった");
        let scans = std::sync::Arc::new(crate::state::ArchiveScans::default());
        let guard = scans.acquire(1).expect("走査を始められるはず");
        let progress = guard.progress();
        progress.start_listing();

        let (items, complete) = read_items(
            tmp.path(),
            vec!["a.mp3".to_string()],
            &KnownFiles::new(),
            &progress,
        );
        assert_eq!(items.len(), 1);
        assert!(complete, "読み終えたと返すはず");
    }

    /// 前のスキャンで読めなかった行と古い版の行は、大きさと更新日時が同じでも読み直す。
    #[test]
    fn known_files_are_skipped_only_when_read_and_unchanged() {
        let known = |size, stale| KnownFile {
            size,
            modified_ns: Some(5),
            stale,
        };
        assert!(known(Some(3), false).is_current(3, Some(5)));
        assert!(!known(Some(3), false).is_current(4, Some(5)));
        assert!(!known(Some(3), false).is_current(3, Some(6)));
        assert!(!known(Some(3), true).is_current(3, Some(5)));
        assert!(!known(None, false).is_current(3, Some(5)));
    }

    /// 途中で読めなかったファイルは、次のスキャンで読み直す版で残す。
    #[cfg(unix)]
    #[test]
    fn read_items_marks_files_it_could_not_read() {
        let tmp = crate::test_support::project_temp_dir("archive-tests", "read-failed");
        for name in ["ok.txt", "locked.txt"] {
            std::fs::write(tmp.path().join(name), b"text").expect("ファイルを作れなかった");
        }
        let locked = tmp.path().join("locked.txt");
        let _unreadable = crate::test_support::Unreadable::new(locked.clone());
        if std::fs::File::open(&locked).is_ok() {
            // root で流すと、権限を落としても読める。
            return;
        }
        let scans = std::sync::Arc::new(crate::state::ArchiveScans::default());
        let guard = scans.acquire(1).expect("走査を始められるはず");
        let progress = guard.progress();
        progress.start_listing();

        let (items, _) = read_items(
            tmp.path(),
            vec!["ok.txt".to_string(), "locked.txt".to_string()],
            &KnownFiles::new(),
            &progress,
        );
        let versions: Vec<_> = items
            .iter()
            .map(|item| {
                let file = item.file.as_ref().expect("大きさは見られるはず");
                (file.size, file.is_text, file.read_version)
            })
            .collect();
        assert_eq!(
            versions,
            [
                (Some(4), true, READ_VERSION),
                (Some(4), false, UNREAD_VERSION)
            ]
        );
    }

    /// 中身が手元に無いファイルは、更新日時だけを残す。手元に戻った後のスキャンで読むため。
    #[cfg(windows)]
    #[test]
    fn read_items_leaves_online_only_files_unread() {
        let root = super::super::cloud_files::placeholders::SyncRoot::new(
            "archive-online-only",
            &[("notes.txt", b"hello")],
        );
        let scans = std::sync::Arc::new(crate::state::ArchiveScans::default());
        let guard = scans.acquire(1).expect("走査を始められるはず");
        let progress = guard.progress();
        progress.start_listing();

        let (items, _) = read_items(
            root.path(),
            vec!["notes.txt".to_string()],
            &KnownFiles::new(),
            &progress,
        );
        assert_eq!(items.len(), 1);
        let file = items[0].file.as_ref().expect("更新日時を残すはず");
        assert_eq!(file.size, None, "読んだ値を残した");
        assert!(file.modified_ns.is_some());

        // 前に読んだ行は、更新日時が変わったときだけ書く。
        for (known_modified, writes) in [(file.modified_ns, false), (Some(0), true)] {
            let known = KnownFiles::from([(
                "notes.txt".to_string(),
                KnownFile {
                    size: Some(1),
                    modified_ns: known_modified,
                    stale: false,
                },
            )]);
            let (again, _) = read_items(
                root.path(),
                vec!["notes.txt".to_string()],
                &known,
                &progress,
            );
            assert_eq!(again[0].file.is_some(), writes, "{known_modified:?}");
        }
        assert_eq!(root.fetches(), 0, "スキャンで中身を取りに来た");
    }

    /// フォルダーの綴りの大小だけを変えたら、古い綴りのフォルダーは消えたものとし、新しい綴りで読み直す。
    /// 大文字・小文字を区別しないファイルシステムでは古い綴りでも開けるので、親の並びで見分ける。
    #[test]
    fn find_dir_changes_treats_a_case_only_rename_as_remove_and_add() {
        let tmp = crate::test_support::project_temp_dir("archive-tests", "case-rename");
        let root = tmp.path().to_path_buf();
        std::fs::create_dir_all(root.join("2024/foo")).expect("フォルダーを作れなかった");
        std::fs::write(root.join("2024/foo/a.mp3"), b"").expect("ファイルを作れなかった");
        let foo_modified = std::fs::metadata(root.join("2024/foo"))
            .ok()
            .as_ref()
            .and_then(super::super::fs::modified_ns);
        // 前のスキャンでは `Foo` の綴りだった。親の更新日時は、名前を変えたので前と違う。
        let known: HashMap<String, Option<i64>> = [
            (String::new(), None),
            ("2024".to_string(), Some(0)),
            ("2024/Foo".to_string(), foo_modified),
        ]
        .into_iter()
        .collect();
        let hidden = super::super::hidden::Hidden::for_test(&[], &[]);

        let changes = find_dir_changes(
            &root,
            &known,
            false,
            &super::super::file_filter::FileFilter::default(),
            &hidden,
        );

        assert!(
            changes.removed_dirs.iter().any(|dir| dir == "2024/Foo"),
            "古い綴りのフォルダーは消えたものとするはず: {:?}",
            changes.removed_dirs
        );
        assert!(changes.new_dirs.iter().any(|(dir, _)| dir == "2024/foo"));
        assert_eq!(changes.new_dir_files, vec!["2024/foo/a.mp3".to_string()]);
        assert!(
            changes
                .read_dirs
                .iter()
                .all(|(dir, _)| !dir.starts_with("2024/Foo")),
            "古い綴りで読んだ結果を残さないはず"
        );
    }

    /// 更新日時が変わらないディスク (FAT・exFAT) では、前と同じ更新日時のフォルダーも読んで、足したもの・消したものを見つける。
    #[test]
    fn find_dir_changes_reads_dirs_whose_stamp_stays_on_fat() {
        let tmp = crate::test_support::project_temp_dir("archive-tests", "fat-stamps");
        let root = tmp.path().to_path_buf();
        std::fs::create_dir_all(root.join("a/new")).expect("フォルダーを作れなかった");
        std::fs::write(root.join("a/added.txt"), b"").expect("ファイルを作れなかった");
        std::fs::write(root.join("a/new/inner.txt"), b"").expect("ファイルを作れなかった");
        let stamp = |rel: &str| {
            std::fs::metadata(root.join(rel))
                .ok()
                .as_ref()
                .and_then(super::super::fs::modified_ns)
        };
        let known: HashMap<String, Option<i64>> =
            [(String::new(), stamp("")), ("a".to_string(), stamp("a"))]
                .into_iter()
                .collect();
        let hidden = super::super::hidden::Hidden::for_test(&[], &[]);
        let filter = super::super::file_filter::FileFilter::default();

        assert!(find_dir_changes(&root, &known, false, &filter, &hidden).is_empty());

        let changes = find_dir_changes(&root, &known, true, &filter, &hidden);
        let existing = HashSet::from(["a/gone.txt".to_string()]);
        let (gone, mut added) = plan_dir_changes(&existing, &changes);
        added.sort();
        assert_eq!(gone, ["a/gone.txt"]);
        assert_eq!(added, ["a/added.txt", "a/new/inner.txt"]);
        assert_eq!(changes.new_dirs.len(), 1);
        assert!(changes.stamps.is_empty(), "同じ更新日時は書き直さない");
    }

    /// 消したフォルダーの索引を消すとき、大文字・小文字だけが違う隣のフォルダーや、頭が同じ名前のフォルダーは残す。
    #[sqlx::test]
    async fn delete_index_under_keeps_differently_cased_and_longer_siblings(
        pool: sqlx::SqlitePool,
    ) {
        let id = insert_folder(&pool, FsPath::new("/f"), true).await;
        for rel_path in ["Foo/a.mp3", "Foo/sub/b.mp3", "foo/c.mp3", "Foo2/d.mp3"] {
            sqlx::query("INSERT INTO archive_items (archive_id, rel_path) VALUES (?, ?)")
                .bind(id)
                .bind(rel_path)
                .execute(&pool)
                .await
                .expect("アイテムを足せるはず");
        }

        for rel_path in ["Foo", "Foo/sub", "foo", "Foo2"] {
            sqlx::query(
                "INSERT INTO archive_dirs (archive_id, rel_path, modified_ns) VALUES (?, ?, 0)",
            )
            .bind(id)
            .bind(rel_path)
            .execute(&pool)
            .await
            .expect("フォルダーを足せるはず");
        }

        let mut conn = pool.acquire().await.expect("接続を取れるはず");
        delete_index_under(&mut conn, id, "Foo")
            .await
            .expect("消せるはず");

        let mut rel_paths: Vec<String> =
            sqlx::query_scalar("SELECT rel_path FROM archive_items WHERE archive_id = ?")
                .bind(id)
                .fetch_all(&pool)
                .await
                .expect("アイテムを読めるはず");
        rel_paths.sort();
        assert_eq!(rel_paths, ["Foo2/d.mp3", "foo/c.mp3"]);
        let mut dirs: Vec<String> =
            sqlx::query_scalar("SELECT rel_path FROM archive_dirs WHERE archive_id = ?")
                .bind(id)
                .fetch_all(&pool)
                .await
                .expect("フォルダーを読めるはず");
        dirs.sort();
        assert_eq!(dirs, ["Foo2", "foo"]);
    }

    /// 中身が手元に無いまま更新日時が変わったら、前に読んだ値を残して日付だけを変え、手元に戻ったら読み直す。
    #[sqlx::test]
    async fn an_online_only_change_updates_only_the_date(pool: sqlx::SqlitePool) {
        let id = insert_folder(&pool, FsPath::new("/f"), true).await;
        let write = |file, existing: HashSet<String>| {
            let items = [ScannedItem {
                rel_path: "a.txt".to_string(),
                file: Some(file),
            }];
            let pool = pool.clone();
            async move {
                write_items(&pool, id, "/f", &items, &existing)
                    .await
                    .expect("書けるはず");
            }
        };
        let read = ScannedFile {
            size: Some(3),
            modified_ns: Some(5),
            image: None,
            is_text: true,
            taken_at: Some(7),
            read_version: READ_VERSION,
        };
        write(read, HashSet::new()).await;
        write(
            ScannedFile::online_only(Some(6)),
            HashSet::from(["a.txt".to_string()]),
        )
        .await;

        let kept: (Option<i64>, bool, Option<i64>) = sqlx::query_as(
            "SELECT file_size, is_text, taken_at FROM archive_items WHERE archive_id = ?",
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .expect("行を読めるはず");
        assert_eq!(kept, (Some(3), true, Some(7)), "前に読んだ値を残すはず");
        let known = load_known_files(&pool, id).await.expect("行を読めるはず");
        let row = &known["a.txt"];
        assert_eq!(row.modified_ns, Some(6));
        assert!(
            !row.is_current(3, Some(6)),
            "手元に戻ったら、大きさが同じでも読み直すはず"
        );
    }

    /// 中止したスキャンは、読んだ分だけを足し、読まなかったファイルを消さない (→ docs/archive.md「スキャンの中止」)。
    #[sqlx::test]
    async fn save_read_items_adds_read_files_and_keeps_the_rest(pool: sqlx::SqlitePool) {
        let id = insert_folder(&pool, FsPath::new("/f"), true).await;
        for rel_path in ["old.mp3", "unread.mp3"] {
            sqlx::query("INSERT INTO archive_items (archive_id, rel_path) VALUES (?, ?)")
                .bind(id)
                .bind(rel_path)
                .execute(&pool)
                .await
                .expect("アイテムを足せるはず");
        }
        let items = [
            ScannedItem {
                rel_path: "old.mp3".to_string(),
                file: None,
            },
            ScannedItem {
                rel_path: "new.mp3".to_string(),
                file: read_file(),
            },
            // 大きさを見られなかった新しいファイルは、次のスキャンに任せる。
            ScannedItem {
                rel_path: "failed.mp3".to_string(),
                file: None,
            },
        ];

        let Json(result) = save_read_items(
            &pool,
            id,
            "/f",
            &items,
            &crate::api::file_filter::FileFilter::default(),
        )
        .await
        .expect("読んだ分を書けるはず");
        assert!(result.cancelled);
        assert_eq!((result.added, result.removed, result.total), (1, 0, 3));

        let mut rel_paths: Vec<String> =
            sqlx::query_scalar("SELECT rel_path FROM archive_items WHERE archive_id = ?")
                .bind(id)
                .fetch_all(&pool)
                .await
                .expect("アイテムを読めるはず");
        rel_paths.sort();
        assert_eq!(rel_paths, ["new.mp3", "old.mp3", "unread.mp3"]);
        let last_scanned_at: Option<i64> =
            sqlx::query_scalar("SELECT last_scanned_at FROM contents WHERE id = ?")
                .bind(id)
                .fetch_one(&pool)
                .await
                .expect("フォルダーを読めるはず");
        assert_eq!(
            last_scanned_at, None,
            "全体を見ていないので、スキャンした時刻は書かないはず"
        );
    }

    #[test]
    fn failed_daily_rescan_retries_after_thirty_minutes() {
        let auto = AutoRefresh {
            mode: AutoMode::Daily,
            hours: None,
            time: Some("03:00".into()),
        };
        assert!(!rescan_due(&auto, Some(1), 2799, Some(1000), Some(1000)));
        assert!(rescan_due(&auto, Some(1), 2800, Some(1000), Some(1000)));
        assert!(!rescan_due(&auto, Some(2800), 5000, Some(1000), None));
    }

    #[test]
    fn dir_level_value_skips_the_filename_and_missing_levels() {
        assert_eq!(dir_level_value("2024/第1回/listening.mp3", 1), Some("2024"));
        assert_eq!(
            dir_level_value("2024/第1回/listening.mp3", 2),
            Some("第1回")
        );
        // 最後の要素はファイル名なので対象外。
        assert_eq!(dir_level_value("2024/第1回/listening.mp3", 3), None);
        // 階層が足りない。
        assert_eq!(dir_level_value("listening.mp3", 1), None);
        assert_eq!(dir_level_value("listening.mp3", 0), None);
    }

    #[test]
    fn modified_date_is_read_in_the_time_zone_of_the_pc_but_the_shooting_date_is_not_shifted() {
        const JST: i64 = 9 * 60 * 60;
        // 2025-01-01 08:30 (日本時間) = 2024-12-31 23:30 UTC。
        let new_year_morning = 1_735_687_800;
        let dated = dated_at_with(None, Some(new_year_morning * 1_000_000_000), |_| JST)
            .expect("更新日から日付が決まるはず");
        assert_eq!(date_value(dated, false).as_deref(), Some("2025"));
        assert_eq!(date_value(dated, true).as_deref(), Some("01"));
        // 西の時間帯では、UTC の年明けの直後がまだ前の年になる。
        let utc_new_year = 1_735_689_600; // 2025-01-01 00:00 UTC
        let dated = dated_at_with(None, Some(utc_new_year * 1_000_000_000), |_| -5 * 60 * 60)
            .expect("更新日から日付が決まるはず");
        assert_eq!(date_value(dated, false).as_deref(), Some("2024"));
        assert_eq!(date_value(dated, true).as_deref(), Some("12"));
        // 撮影日は書かれた日時のまま数えるので、時差を足さない。
        assert_eq!(
            dated_at_with(Some(new_year_morning), Some(0), |_| JST),
            Some(new_year_morning)
        );
    }

    #[test]
    fn date_axis_value_groups_by_year_or_month_of_any_year_and_prefers_the_shooting_date() {
        // 2024-06-15 12:00:00 UTC
        let june = 1_718_452_800;
        assert_eq!(date_value(june, false).as_deref(), Some("2024"));
        assert_eq!(date_value(june, true).as_deref(), Some("06"));
        assert_eq!(
            dated_at(Some(june), Some(0)),
            Some(june),
            "撮影日があれば更新日より先に使うはず"
        );
        assert_eq!(
            dated_at_with(None, Some(june * 1_000_000_000), |_| 0),
            Some(june),
            "撮影日が無ければ更新日に落とすはず"
        );
        let dict =
            AxisDict::new(AxisSource::DateMonth, None, Vec::new()).expect("組み立てられるはず");
        let item = ItemFacts {
            rel_path: "IMG_0001.JPG",
            dated_at: Some(june),
        };
        assert_eq!(
            derive_axis_value(&dict, item).map(|value| value.display),
            Some("06".to_string())
        );
        assert!(
            derive_axis_value(&dict, "IMG_0001.JPG").is_none(),
            "日付が無ければ未設定のはず"
        );
    }

    #[test]
    fn parse_placeholders_extracts_names_and_rejects_malformed_templates() {
        assert_eq!(
            parse_placeholders("固定文字のみ").expect("書式を読めるはず"),
            Vec::<&str>::new()
        );
        assert_eq!(
            parse_placeholders("{科目}（{資料種別}）").expect("書式を読めるはず"),
            vec!["科目", "資料種別"]
        );
        assert!(parse_placeholders("{未閉鎖").is_err());
        assert!(parse_placeholders("対応しない}").is_err());
        assert!(parse_placeholders("{{入れ子}}").is_err());
        assert!(parse_placeholders("{}").is_err());
    }

    /// 空白だけは未設定。プレースホルダーは実在する軸名か `fileName` に限る。形の誤りは `parse_placeholders` で見る。
    #[test]
    fn check_title_template_requires_known_axes() {
        let axis_exists = |name: &str| name == "科目";

        assert_eq!(
            check_title_template(None, axis_exists).expect("通るはず"),
            None
        );
        assert_eq!(
            check_title_template(Some("  "), axis_exists).expect("通るはず"),
            None
        );
        assert_eq!(
            check_title_template(Some(" {科目} {fileName} "), axis_exists)
                .expect("通るはず")
                .as_deref(),
            Some("{科目} {fileName}")
        );
        assert!(matches!(
            check_title_template(Some("{教科}"), axis_exists),
            Err(AppError::ValidationDetailed {
                detail: ValidationDetail::TemplateUnknownAxis { name },
                ..
            }) if name == "教科"
        ));
        assert!(matches!(
            check_title_template(Some("{科目"), axis_exists),
            Err(AppError::Validation(_))
        ));
    }

    /// 3段の優先順位 (辞書あり → 辞書なしの生の値 → 未設定) が
    /// 派生 `Ord` の宣言順・フィールド順どおりになることを確認する (→ docs/archive.md「軸の値の辞書と導出」)。
    #[test]
    fn value_key_orders_dict_before_raw_before_unset() {
        let mut keys = vec![
            ValueKey::Unset,
            ValueKey::Raw("b".to_string()),
            ValueKey::Dict(1, "国語".to_string()),
            ValueKey::Raw("a".to_string()),
            ValueKey::Dict(0, "数学".to_string()),
        ];
        keys.sort();
        assert_eq!(
            keys,
            vec![
                ValueKey::Dict(0, "数学".to_string()),
                ValueKey::Dict(1, "国語".to_string()),
                ValueKey::Raw("a".to_string()),
                ValueKey::Raw("b".to_string()),
                ValueKey::Unset,
            ]
        );
    }

    fn dict_rows(dict: &[(&str, Option<&str>, i64)]) -> Vec<AxisDictRow> {
        dict.iter()
            .map(|(raw, display, position)| AxisDictRow {
                raw_value: raw.to_string(),
                display_name: display.map(str::to_string),
                position: *position,
                match_position: AxisMatchPosition::Anywhere,
            })
            .collect()
    }

    fn dir_level_axis(name: &str, dir_level: i64, dict: &[(&str, Option<&str>, i64)]) -> AxisIndex {
        AxisIndex {
            name: name.to_string(),
            filterable: true,
            optional_in_title: false,
            dict: AxisDict::DirLevel {
                dir_level,
                values: DirLevelDict::new(dict_rows(dict)),
            },
        }
    }

    /// `words` はリストの順 (`position`, `id`) に並べて渡す。
    fn filename_word_axis(name: &str, words: &[(&str, Option<&str>, i64)]) -> AxisIndex {
        filename_word_axis_at(name, AxisMatchPosition::Anywhere, words)
    }

    fn filename_word_axis_at(
        name: &str,
        match_position: AxisMatchPosition,
        words: &[(&str, Option<&str>, i64)],
    ) -> AxisIndex {
        AxisIndex {
            name: name.to_string(),
            filterable: true,
            optional_in_title: false,
            dict: AxisDict::FilenameWord {
                entries: filename_word_entries(
                    dict_rows(words)
                        .into_iter()
                        .map(|row| AxisDictRow {
                            match_position,
                            ..row
                        })
                        .collect(),
                ),
            },
        }
    }

    fn optional_in_title(axis: AxisIndex) -> AxisIndex {
        AxisIndex {
            optional_in_title: true,
            ..axis
        }
    }

    /// 語の頭はファイル名の先頭か直前が英数字でない位置、末尾は拡張子の前かファイル名全体の末尾
    /// (→ docs/archive.md「軸の定義」)。
    #[test]
    fn derive_axis_value_filename_word_respects_the_match_position() {
        let axis = filename_word_axis_at(
            "課程",
            AxisMatchPosition::WordStart,
            &[("kyuu", Some("旧"), 0)],
        );
        assert!(derive_axis_value(&axis.dict, "r7/2025_op_13_kyuunihonshiB.pdf").is_some());
        assert!(derive_axis_value(&axis.dict, "kyuusugaku1.pdf").is_some());
        assert!(derive_axis_value(&axis.dict, "【kyuu】数学.pdf").is_some());
        // 英数字の途中からは始まらない。文字種の変わり目 (数字→英字) も語の頭にしない。
        assert!(derive_axis_value(&axis.dict, "2025_op_02_chirisougouchiritankyuu.pdf").is_none());
        assert!(derive_axis_value(&axis.dict, "2025-2-1kyuu.pdf").is_none());
        // 語の途中の出現があっても、別の語の頭に現れれば一致する。
        assert!(derive_axis_value(&axis.dict, "tankyuu_kyuu.pdf").is_some());
        // 語の途中の出現と語の頭の出現が重なっても、語の頭の方を見落とさない。
        let axis = filename_word_axis_at(
            "記号",
            AxisMatchPosition::WordStart,
            &[("a_a", Some("A"), 0)],
        );
        assert!(derive_axis_value(&axis.dict, "xa_a_a.pdf").is_some());

        // 位置で候補を絞ってから最長一致を採る。長い語でも位置が合わなければ候補にならない。
        let axis = filename_word_axis_at(
            "表紙",
            AxisMatchPosition::End,
            &[("hyoshi", Some("表紙"), 0), ("shi", Some("誤り"), 1)],
        );
        let matched = derive_axis_value(&axis.dict, "2024_or_00_kokugohyoshi.pdf")
            .expect("値が導出されなかった");
        assert_eq!(matched.display, "表紙");
        let matched =
            derive_axis_value(&axis.dict, "2024_hyoshi_shi.pdf").expect("値が導出されなかった");
        assert_eq!(matched.display, "誤り");
        assert!(derive_axis_value(&axis.dict, "2024_hyoshi_kokugo.pdf").is_none());
    }

    /// 拡張子も照らす。拡張子だけで分けたいときは `.md` のように書く (→ docs/archive.md「軸の定義」)。
    #[test]
    fn derive_axis_value_filename_word_matches_the_extension() {
        for position in [AxisMatchPosition::Anywhere, AxisMatchPosition::End] {
            let axis = filename_word_axis_at("種類", position, &[(".md", Some("文書"), 0)]);
            assert!(derive_axis_value(&axis.dict, "docs/01-intro.md").is_some());
            assert!(derive_axis_value(&axis.dict, "docs/01-intro.png").is_none());
        }
        // `.` の直後は語の頭なので、点を付けない拡張子も語の頭で当たる。
        let axis = filename_word_axis_at("種類", AxisMatchPosition::WordStart, &[("png", None, 0)]);
        assert!(derive_axis_value(&axis.dict, "assets/a.png").is_some());
    }

    /// 照合する位置は照合語の行ごとに持つ。同じ軸の中で、行ごとに違う位置で照合する (→ docs/archive.md「軸の定義」)。
    #[test]
    fn derive_axis_value_filename_word_uses_each_row_match_position() {
        let row = |raw: &str, display: &str, position: i64, match_position| AxisDictRow {
            raw_value: raw.to_string(),
            display_name: Some(display.to_string()),
            position,
            match_position,
        };
        let dict = AxisDict::FilenameWord {
            entries: filename_word_entries(vec![
                row("kyuu", "旧", 0, AxisMatchPosition::WordStart),
                row("hyoshi", "表紙", 1, AxisMatchPosition::End),
                row("kaisetsu", "解説", 2, AxisMatchPosition::Anywhere),
            ]),
        };
        let display = |rel_path| derive_axis_value(&dict, rel_path).map(|value| value.display);

        assert_eq!(display("2025_kyuu_sugaku.pdf").as_deref(), Some("旧"));
        assert_eq!(display("2025_tankyuu.pdf"), None);
        assert_eq!(display("2025_kokugohyoshi.pdf").as_deref(), Some("表紙"));
        assert_eq!(display("2025_hyoshi_kokugo.pdf"), None);
        assert_eq!(display("2025_sugakukaisetsu2.pdf").as_deref(), Some("解説"));
    }

    /// 値が無くても組み立てる軸は、未設定の部分を空にする。テンプレート中の軸が
    /// すべて未設定ならファイル名に落ちる (→ docs/archive.md「表示タイトル」)。
    #[test]
    fn derive_item_blanks_unset_axes_that_are_optional_in_title() {
        let axes = vec![
            optional_in_title(filename_word_axis_at(
                "課程",
                AxisMatchPosition::WordStart,
                &[("kyuu", Some("旧"), 0)],
            )),
            filename_word_axis("科目", &[("sugaku1", Some("数学Ⅰ"), 0)]),
            optional_in_title(filename_word_axis_at(
                "表紙",
                AxisMatchPosition::End,
                &[("hyoshi", Some("（表紙）"), 0)],
            )),
        ];
        let template = Some("{課程}{科目}{表紙}");

        let item = derive_item("2025_op_00_kyuusugaku1hyoshi.pdf", &axes, template);
        assert_eq!(item.title, "旧数学Ⅰ（表紙）");

        let item = derive_item("2025_op_29_sugaku1.pdf", &axes, template);
        assert_eq!(item.title, "数学Ⅰ");
        assert!(item.title_from_template);

        // 値が無いと組み立てない軸 (科目) が未設定なら、これまでどおりファイル名。
        let item = derive_item("2025_op_00_kyuukokugohyoshi.pdf", &axes, template);
        assert_eq!(item.title, "2025_op_00_kyuukokugohyoshi.pdf");

        // テンプレート中の軸がすべて未設定なら、固定文字だけのタイトルにせずファイル名。
        let item = derive_item("2025_op_29_sugaku1.pdf", &axes, Some("{課程}の{表紙}"));
        assert_eq!(item.title, "2025_op_29_sugaku1.pdf");
        assert!(!item.title_from_template);
    }

    #[test]
    fn derive_axis_value_dir_level_prefers_dict_then_falls_back_to_raw_or_unset() {
        let axis = dir_level_axis("年度", 1, &[("2024", Some("2024年度"), 0)]);

        let dicted =
            derive_axis_value(&axis.dict, "2024/listening.mp3").expect("値が導出されなかった");
        assert_eq!(dicted.display, "2024年度");
        assert_eq!(dicted.key, ValueKey::Dict(0, "2024年度".to_string()));

        // 辞書に無い生の値は、そのまま表示し「辞書なしの生の値」段に入る。
        let undicted =
            derive_axis_value(&axis.dict, "2023/listening.mp3").expect("値が導出されなかった");
        assert_eq!(undicted.display, "2023");
        assert_eq!(undicted.key, ValueKey::Raw("2023".to_string()));

        // 階層が足りなければ未設定。
        assert!(derive_axis_value(&axis.dict, "listening.mp3").is_none());
    }

    /// 比較キーは表示名単位で、辞書の全行のうちその表示名を持つ行の最小 `position`
    /// (→ docs/archive.md「軸の値の辞書と導出」)。
    #[test]
    fn derive_axis_value_dir_level_keys_by_display_name() {
        let axis = dir_level_axis(
            "年度",
            1,
            &[
                ("R6", Some("令和6年度"), 1),
                ("2024", Some("令和6年度"), 3),
                ("別名", Some("2023"), 5),
                ("2022", Some(""), 2),
            ],
        );

        // 表示名が同じ行のうち、最小の position を採る。
        let value = derive_axis_value(&axis.dict, "2024/a.mp3").expect("値が導出されなかった");
        assert_eq!(value.key, ValueKey::Dict(1, "令和6年度".to_string()));

        // 自分の行が無くても、生の値が別の行の表示名と一致すれば辞書の段に入る。
        let value = derive_axis_value(&axis.dict, "2023/a.mp3").expect("値が導出されなかった");
        assert_eq!(value.display, "2023");
        assert_eq!(value.key, ValueKey::Dict(5, "2023".to_string()));

        // 空文字の表示名は付けていないものとみなす。
        let value = derive_axis_value(&axis.dict, "2022/a.mp3").expect("値が導出されなかった");
        assert_eq!(value.display, "2022");
        assert_eq!(value.key, ValueKey::Dict(2, "2022".to_string()));
    }

    /// 部分一致・大文字小文字を区別しない・複数一致時は最長の語を採用
    /// (→ docs/archive.md「軸の定義」)。
    #[test]
    fn derive_axis_value_filename_word_prefers_the_longest_match() {
        // 短い語がリストの上にあっても、長い語が勝つ。
        let axis = filename_word_axis("科目", &[("数学", None, 0), ("数学I", None, 1)]);

        let matched = derive_axis_value(&axis.dict, "2024/2024_数学I_問題.pdf")
            .expect("値が導出されなかった");
        assert_eq!(matched.display, "数学I");

        let matched =
            derive_axis_value(&axis.dict, "2024/2024_数学_問題.pdf").expect("値が導出されなかった");
        assert_eq!(matched.display, "数学");

        assert!(derive_axis_value(&axis.dict, "2024/2024_英語_問題.pdf").is_none());

        // 大文字小文字を区別しない (→ docs/archive.md「軸の定義」)。
        let axis = filename_word_axis("種別", &[("Listening", None, 0)]);
        let matched =
            derive_axis_value(&axis.dict, "2024/01_LISTENING.mp3").expect("値が導出されなかった");
        assert_eq!(matched.display, "Listening");
    }

    /// 同じ長さの語が複数一致したら、リストの上 (position が同じなら先に並ぶ行) を採る。
    #[test]
    fn derive_axis_value_filename_word_breaks_ties_by_list_order() {
        let axis = filename_word_axis("種別", &[("ab", None, 0), ("bc", None, 1)]);
        let matched = derive_axis_value(&axis.dict, "abc.mp3").expect("値が導出されなかった");
        assert_eq!(matched.display, "ab");

        let axis = filename_word_axis("種別", &[("bc", None, 0), ("ab", None, 0)]);
        let matched = derive_axis_value(&axis.dict, "abc.mp3").expect("値が導出されなかった");
        assert_eq!(matched.display, "bc");
    }

    /// 表示名が同じ照合語は、同じ比較キー (その表示名の最小 position) になる。
    #[test]
    fn derive_axis_value_filename_word_shares_the_key_among_the_same_display_name() {
        let axis = filename_word_axis(
            "教科",
            &[
                ("化学", Some("理科"), 0),
                ("国語", None, 1),
                ("物理", Some("理科"), 2),
            ],
        );

        let value = derive_axis_value(&axis.dict, "2024_物理.pdf").expect("値が導出されなかった");
        assert_eq!(value.display, "理科");
        assert_eq!(value.key, ValueKey::Dict(0, "理科".to_string()));
    }

    /// 予約プレースホルダーは軸が無くても使えて、拡張子を除いたファイル名になる。
    #[test]
    fn derive_item_expands_the_file_name_placeholder() {
        let axes = vec![dir_level_axis("年度", 1, &[])];

        let item = derive_item("2024/part1.mp3", &axes, Some("{年度}年度 {fileName}"));
        assert_eq!(item.title, "2024年度 part1");

        // 拡張子が無いファイル名はそのまま。
        let item = derive_item("2024/README", &axes, Some("{fileName}"));
        assert_eq!(item.title, "README");

        // 軸が「未設定」ならテンプレートを使わずファイル名へ落ちる規則は変わらない。
        let item = derive_item("part1.mp3", &axes, Some("{年度} {fileName}"));
        assert_eq!(item.title, "part1.mp3");
    }

    #[test]
    fn derive_item_falls_back_to_file_name_when_any_placeholder_axis_is_unset() {
        let axes = vec![
            dir_level_axis("年度", 1, &[]),
            filename_word_axis("科目", &[("国語", None, 0)]),
        ];

        // 両方設定済み: 組み立てる。
        let item = derive_item("2024/2024_国語.pdf", &axes, Some("{年度}年度の{科目}"));
        assert_eq!(item.title, "2024年度の国語");

        // 科目が未設定(どの語にも一致しない): ファイル名にフォールバックする。
        let item = derive_item("2024/2024_英語.pdf", &axes, Some("{年度}年度の{科目}"));
        assert_eq!(item.title, "2024_英語.pdf");

        // テンプレートが無い: ファイル名をそのまま表示する。
        let item = derive_item("2024/2024_国語.pdf", &axes, None);
        assert_eq!(item.title, "2024_国語.pdf");
    }

    /// 軸の表示値がたまたま `{別軸名}` という文字列を含んでいても、それ自体は
    /// プレースホルダーとして再展開されない。逐次 `String::replace` で組み立てると
    /// この値の中身まで書き換わってしまう (→ `assemble_title` のコメント)。
    #[test]
    fn derive_item_does_not_re_expand_placeholder_like_display_values() {
        let axes = vec![
            filename_word_axis("A", &[("a", Some("{B}"), 0)]),
            filename_word_axis("B", &[("b", Some("b"), 0)]),
        ];

        let item = derive_item("a_b.mp3", &axes, Some("{A}{B}"));
        assert_eq!(item.title, "{B}b");
    }
}
