//! アーカイブの属性軸の定義と、軸の値の辞書 (→ docs/archive.md「軸の定義」・「軸の値の辞書と導出」)。
//!
//! アイテムごとの属性値はどこにも保存しない。`archive_items.rel_path` から
//! 読み出し時に導出する (→ `archive::dir_level_value`)。この2エンドポイント群は
//! その導出に使う「軸そのものの定義」と「値の表示名・並び順の上書き」を管理する。

use std::collections::HashSet;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqliteExecutor, SqlitePool};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::archive::{AxisDictRow, AxisRowMatch};
use super::error_detail::ValidationDetail;
use super::operations::{FieldChange, Op, OpRecord, record_or_warn};
use crate::auth::AuthUser;
use crate::error::{AppError, AppJson, run_blocking};
use crate::state::AppState;

/// `archive_axes.source`。正規表現は受け付けない (→ docs/archive.md「軸の定義」)。
///
/// DB上は `dir_level` などの snake_case。
/// JSONはプロジェクト全体の慣例 (camelCase) に合わせるため、表現をそれぞれ別に持つ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "snake_case")]
pub enum AxisSource {
    /// アーカイブの登録先フォルダーを起点にした第N階層のディレクトリ名。
    DirLevel,
    /// 拡張子を含むファイル名に対する部分一致。
    FilenameWord,
    /// 写真の撮影日 (無ければ更新日) の年。
    DateYear,
    /// 写真の撮影日 (無ければ更新日) の月。年は問わない。
    DateMonth,
}

/// `archive_axis_values.match_position`。照合語をファイル名のどこで照合するか (→ docs/archive.md「軸の定義」)。
/// `filename_word` 軸の行だけが `anywhere` 以外を持てる。
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type,
)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "snake_case")]
pub enum AxisMatchPosition {
    /// ファイル名のどこでもよい。
    #[default]
    Anywhere,
    /// 語の頭。ファイル名の先頭か、直前が英数字でない位置。
    WordStart,
    /// 拡張子の前の末尾か、ファイル名全体の末尾。
    End,
}

/// 軸名の前後の空白を落とし、非空・`{` `}` を含まないことを検証する
/// (→ docs/archive.md「軸の定義」)。プレースホルダーとして参照するための制約。
fn validate_axis_name(name: &str) -> Result<String, AppError> {
    let name = super::validate::trimmed_non_empty(name, "axis name is required")?;
    if name.contains('{') || name.contains('}') {
        return Err(AppError::ValidationDetailed {
            message: "axis name must not contain { or }".to_string(),
            detail: ValidationDetail::AxisNameHasBraces,
        });
    }
    // 予約プレースホルダーと同じ名前の軸を作れると、テンプレートでどちらを指すのか
    // 決まらなくなる (→ docs/archive.md「表示タイトル」)。
    if name == super::archive::FILE_NAME_PLACEHOLDER {
        return Err(AppError::ValidationDetailed {
            message: format!("axis name '{name}' is reserved"),
            detail: ValidationDetail::AxisNameReserved { name },
        });
    }
    // `sort` は並び順のクエリキーで予約している (→ docs/archive.md「エンドポイント一覧」, docs/ui.md「ホーム・グループ・フォルダー・アーカイブの並び順」)。
    // 画面の URL は軸の名前をそのままクエリのキーにする (`?科目=国語`) ので、並び順 (`sort`)・名前の語 (`filter`)・
    // 開いているプレビュー (`preview`) と同じ名前の軸は、画面がそのキーを軸として読めず絞り込めない
    // (→ docs/ui.md「一覧の絞り込み」「PDF・動画・テキストのビューアー」)。
    if matches!(name.as_str(), "sort" | "filter" | "preview") {
        return Err(AppError::ValidationDetailed {
            message: format!("axis name '{name}' is reserved"),
            detail: ValidationDetail::AxisNameReserved { name },
        });
    }
    Ok(name)
}

/// `source` と `dir_level` の組み合わせを検証する。`dir_level` 軸には1始まりの
/// 階層番号が必須で、`filename_word` 軸には持たせない (無関係な値が紛れ込むのを防ぐ)。
fn validate_axis_source(source: AxisSource, dir_level: Option<i64>) -> Result<(), AppError> {
    match source {
        AxisSource::DirLevel if dir_level.is_none_or(|level| level < 1) => Err(
            AppError::Validation("dirLevel axis requires dirLevel >= 1".to_string()),
        ),
        AxisSource::FilenameWord | AxisSource::DateYear | AxisSource::DateMonth
            if dir_level.is_some() =>
        {
            Err(AppError::Validation(
                "only a dirLevel axis may have dirLevel".to_string(),
            ))
        }
        _ => Ok(()),
    }
}

fn axis_name_taken(name: String) -> AppError {
    AppError::ValidationDetailed {
        message: format!("axis name '{name}' is already taken"),
        detail: ValidationDetail::AxisNameTaken { name },
    }
}

/// 同じアーカイブ内で軸名が重複していないことを確認する (→ docs/archive.md「軸の定義」)。
/// `exclude_axis_id` は更新時、自分自身を重複判定から除くために使う。
async fn ensure_axis_name_available(
    pool: &SqlitePool,
    archive_id: i64,
    name: &str,
    exclude_axis_id: Option<i64>,
) -> Result<(), AppError> {
    // `exclude_axis_id` が `None` なら `id IS NOT NULL` になり、全行が対象になる。
    let exists = sqlx::query_scalar!(
        r#"SELECT EXISTS(
           SELECT 1 FROM archive_axes WHERE archive_id = ? AND name = ? AND id IS NOT ?
       ) as "exists!: bool""#,
        archive_id,
        name,
        exclude_axis_id
    )
    .fetch_one(pool)
    .await?;
    if exists {
        return Err(axis_name_taken(name.to_string()));
    }
    Ok(())
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AxisResponse {
    id: i64,
    name: String,
    source: AxisSource,
    dir_level: Option<i64>,
    /// 値が無くても表示タイトルを組み立てるか (→ docs/archive.md「表示タイトル」)。
    optional_in_title: bool,
    /// 閲覧側の絞り込みに出すか (→ docs/archive.md「軸の定義」)。
    filterable: bool,
    position: i64,
}

fn default_filterable() -> bool {
    true
}

/// 軸の追加と変更で共通の要求ボディ。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AxisRequest {
    name: String,
    source: AxisSource,
    #[serde(default)]
    dir_level: Option<i64>,
    #[serde(default)]
    optional_in_title: bool,
    #[serde(default = "default_filterable")]
    #[schema(default = true)]
    filterable: bool,
    #[serde(default)]
    position: i64,
}

/// 軸の一覧。並び替えUIでの左からの順番 (`position`) 順に返す。
#[utoipa::path(
    get,
    path = "/contents/{id}/axes",
    params(("id" = i64, Path)),
    responses(
        (status = OK, body = Vec<AxisResponse>, description = "軸の一覧"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 404, body = crate::error::ErrorResponse, description = "存在しない・アーカイブでない"),
    )
)]
async fn list_axes(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<AxisResponse>>, AppError> {
    super::archive::ensure_manageable_archive(&state.pool, &user, id).await?;

    let rows = sqlx::query_as!(
        AxisResponse,
        r#"SELECT id as "id!", name, source as "source: AxisSource", dir_level,
                  optional_in_title as "optional_in_title: bool",
                  filterable as "filterable: bool", position
           FROM archive_axes WHERE archive_id = ? ORDER BY position, id"#,
        id
    )
    .fetch_all(&state.pool)
    .await?;

    Ok(Json(rows))
}

/// 軸の追加。`user` は自分が作ったアーカイブだけ (→ docs/access.md「ロールと操作」)。
#[utoipa::path(
    post,
    path = "/contents/{id}/axes",
    params(("id" = i64, Path)),
    request_body = AxisRequest,
    responses(
        (status = 201, body = AxisResponse, description = "作成した軸"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "`user` から見て他人が作ったもの・admin が他人のものを変えるときのパスワードの確かめ直しが要る"),
        (status = 404, body = crate::error::ErrorResponse, description = "存在しない・アーカイブでない"),
        (status = 422, body = crate::error::ErrorResponse, description = "軸名が空・重複・使えない文字を含む、階層番号の指定が不正"),
    )
)]
async fn create_axis(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    AppJson(payload): AppJson<AxisRequest>,
) -> Result<(StatusCode, Json<AxisResponse>), AppError> {
    // アーカイブの存在確認からINSERTまでを直列化する (→ `AppState::contents_write_lock`)。
    // この鍵は`title_template`のリネーム時の書き換え (→ update_axis) とも共有する。
    let _write_guard = state.contents_write_lock.lock().await;
    super::archive::ensure_changeable_archive(&state.pool, &user, id).await?;
    // 入力の検証は存在の判定 (404) の後に行う。軸 API とコンテンツの更新で順を揃える。
    let name = validate_axis_name(&payload.name)?;
    validate_axis_source(payload.source, payload.dir_level)?;
    ensure_axis_name_available(&state.pool, id, &name, None).await?;

    let row = insert_axis(
        &state.pool,
        id,
        NewAxis {
            name: &name,
            source: payload.source,
            dir_level: payload.dir_level,
            optional_in_title: payload.optional_in_title,
            filterable: payload.filterable,
            position: payload.position,
        },
    )
    .await?;
    record_or_warn(
        &state.pool,
        &axis_record(&state, &user, Op::CreateAxis, id, Some(&row.name)).await,
    )
    .await;

    Ok((StatusCode::CREATED, Json(row)))
}

/// 追加する軸。検証を済ませた値を渡す。
struct NewAxis<'a> {
    name: &'a str,
    source: AxisSource,
    dir_level: Option<i64>,
    optional_in_title: bool,
    filterable: bool,
    position: i64,
}

async fn insert_axis(
    db: impl SqliteExecutor<'_>,
    archive_id: i64,
    axis: NewAxis<'_>,
) -> Result<AxisResponse, AppError> {
    let row = sqlx::query_as!(
        AxisResponse,
        r#"INSERT INTO archive_axes
               (archive_id, name, source, dir_level, optional_in_title, filterable, position)
           VALUES (?, ?, ?, ?, ?, ?, ?)
           RETURNING id as "id!", name, source as "source: AxisSource", dir_level,
                     optional_in_title as "optional_in_title: bool",
                     filterable as "filterable: bool", position"#,
        archive_id,
        axis.name,
        axis.source,
        axis.dir_level,
        axis.optional_in_title,
        axis.filterable,
        axis.position,
    )
    .fetch_one(db)
    .await?;
    Ok(row)
}

/// 軸 `axis_id` の値の辞書に `rows` を足す。今の行を消すのは呼び出し側。
async fn insert_axis_values(
    conn: &mut SqliteConnection,
    axis_id: i64,
    rows: &[AxisDictRow],
) -> Result<(), AppError> {
    for row in rows {
        sqlx::query!(
            "INSERT INTO archive_axis_values (axis_id, raw_value, display_name, position, match_position)
             VALUES (?, ?, ?, ?, ?)",
            axis_id,
            row.raw_value,
            row.display_name,
            row.position,
            row.match_position,
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// 軸の名前・抽出元・階層番号・表示タイトルでの扱い・並び順の変更。権限は `create_axis` と同じ。
///
/// 名前を変えた場合、`contents.title_template` 中の該当プレースホルダーを
/// 同一トランザクションで書き換える (→ docs/archive.md「表示タイトル」)。別々のコミットに
/// 分けると、書き換え漏れの状態 (旧名のまま残ったプレースホルダー) が観測されうる。
#[utoipa::path(
    put,
    path = "/contents/{id}/axes/{axis_id}",
    params(("id" = i64, Path), ("axis_id" = i64, Path)),
    request_body = AxisRequest,
    responses(
        (status = OK, body = AxisResponse, description = "更新後の軸"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "`user` から見て他人が作ったもの・admin が他人のものを変えるときのパスワードの確かめ直しが要る"),
        (status = 404, body = crate::error::ErrorResponse, description = "所属しない・存在しない軸"),
        (status = 422, body = crate::error::ErrorResponse, description = "軸名が空・重複・使えない文字を含む、階層番号の指定が不正"),
    )
)]
async fn update_axis(
    user: AuthUser,
    State(state): State<AppState>,
    Path((id, axis_id)): Path<(i64, i64)>,
    AppJson(payload): AppJson<AxisRequest>,
) -> Result<Json<AxisResponse>, AppError> {
    let _write_guard = state.contents_write_lock.lock().await;
    super::archive::ensure_changeable_archive(&state.pool, &user, id).await?;

    // 所属条件 (`WHERE id = ? AND archive_id = ?`) を通ったものだけを対象にする
    // (→ docs/archive.md「エンドポイント一覧」)。別アーカイブの軸idを渡されても404にする。
    let existing = fetch_axis(&state.pool, id, axis_id).await?;
    let existing_name = existing.name;

    // 入力の検証は存在の判定 (404) の後に行う (→ create_axis)。
    let name = validate_axis_name(&payload.name)?;
    validate_axis_source(payload.source, payload.dir_level)?;
    ensure_axis_name_available(&state.pool, id, &name, Some(axis_id)).await?;

    let mut tx = crate::db::begin_write(&state.pool).await?;

    let row = sqlx::query_as!(
        AxisResponse,
        r#"UPDATE archive_axes
           SET name = ?, source = ?, dir_level = ?, optional_in_title = ?,
               filterable = ?, position = ?
           WHERE id = ? AND archive_id = ?
           RETURNING id as "id!", name, source as "source: AxisSource", dir_level,
                     optional_in_title as "optional_in_title: bool",
                     filterable as "filterable: bool", position"#,
        name,
        payload.source,
        payload.dir_level,
        payload.optional_in_title,
        payload.filterable,
        payload.position,
        axis_id,
        id,
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AppError::NotFound)?;

    // 抽出元か階層番号が変わると、辞書の行は別の値の集まりに向けたものになる。
    // 残すと表示名が照合語に化けたり並び順に効いたりするため消す (→ docs/archive.md「軸の値の辞書と導出」)。
    if payload.source != existing.source || payload.dir_level != existing.dir_level {
        sqlx::query!("DELETE FROM archive_axis_values WHERE axis_id = ?", axis_id)
            .execute(&mut *tx)
            .await?;
    }

    if name != existing_name {
        // `{` `}` は軸名に使えないため、置換対象は一意に決まる (→ validate_axis_name)。
        let old_placeholder = super::archive::placeholder(&existing_name);
        let new_placeholder = super::archive::placeholder(&name);
        sqlx::query!(
            "UPDATE contents SET title_template = REPLACE(title_template, ?, ?) WHERE id = ?",
            old_placeholder,
            new_placeholder,
            id,
        )
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    let mut fields = Vec::new();
    if name != existing_name {
        fields.push(FieldChange::changed("name", &existing_name, &name));
    }
    if payload.source != existing.source {
        fields.push(FieldChange::changed(
            "source",
            existing.source,
            payload.source,
        ));
    }
    if payload.dir_level != existing.dir_level {
        fields.push(FieldChange::changed(
            "dirLevel",
            existing.dir_level,
            payload.dir_level,
        ));
    }
    if payload.optional_in_title != existing.optional_in_title {
        fields.push(FieldChange::changed(
            "optionalInTitle",
            existing.optional_in_title,
            payload.optional_in_title,
        ));
    }
    if payload.filterable != existing.filterable {
        fields.push(FieldChange::changed(
            "filterable",
            existing.filterable,
            payload.filterable,
        ));
    }
    // 並び順は、何番目かの数を見ても分からないので名前だけにする。
    if payload.position != existing.position {
        fields.push(FieldChange::named("position"));
    }
    if !fields.is_empty() {
        let record = axis_record(&state, &user, Op::UpdateAxis, id, Some(&existing_name))
            .await
            .fields(fields);
        record_or_warn(&state.pool, &record).await;
    }

    Ok(Json(row))
}

/// 軸の操作の記録。対象はアーカイブのコンテンツで、軸の名前を部分として添える。
async fn axis_record(
    state: &AppState,
    user: &AuthUser,
    op: Op,
    archive_id: i64,
    axis_name: Option<&str>,
) -> OpRecord {
    let title = sqlx::query_scalar!("SELECT title FROM contents WHERE id = ?", archive_id)
        .fetch_optional(&state.pool)
        .await;
    let title = match title {
        Ok(title) => title.unwrap_or_default(),
        Err(err) => {
            tracing::warn!(error = %crate::error::error_chain(&err), "looking up an archive for the operation log failed");
            String::new()
        }
    };
    let record = OpRecord::new(op, user).target(archive_id, &title);
    match axis_name {
        Some(name) => record.part(name),
        None => record,
    }
}

/// 軸の削除。権限は `create_axis` と同じ。`archive_axis_values` は `ON DELETE CASCADE` で
/// 一緒に消える。表示タイトルのテンプレートがこの軸を参照している場合は422で拒否する
/// (→ docs/archive.md「表示タイトル」)。
#[utoipa::path(
    delete,
    path = "/contents/{id}/axes/{axis_id}",
    params(("id" = i64, Path), ("axis_id" = i64, Path)),
    responses(
        (status = 204, description = "削除した"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "`user` から見て他人が作ったもの・admin が他人のものを変えるときのパスワードの確かめ直しが要る"),
        (status = 404, body = crate::error::ErrorResponse, description = "所属しない・存在しない軸"),
        (status = 422, body = crate::error::ErrorResponse, description = "テンプレートで使用中"),
    )
)]
async fn delete_axis(
    user: AuthUser,
    State(state): State<AppState>,
    Path((id, axis_id)): Path<(i64, i64)>,
) -> Result<StatusCode, AppError> {
    let _write_guard = state.contents_write_lock.lock().await;
    super::archive::ensure_changeable_archive(&state.pool, &user, id).await?;

    let name = fetch_axis(&state.pool, id, axis_id).await?.name;

    let template = sqlx::query_scalar!("SELECT title_template FROM contents WHERE id = ?", id)
        .fetch_optional(&state.pool)
        .await?
        .flatten();
    let placeholder = super::archive::placeholder(&name);
    if template.is_some_and(|template| template.contains(&placeholder)) {
        return Err(AppError::ValidationDetailed {
            message: format!("axis '{name}' is used by the title template"),
            detail: ValidationDetail::AxisInUseByTemplate { name },
        });
    }

    sqlx::query!(
        "DELETE FROM archive_axes WHERE id = ? AND archive_id = ?",
        axis_id,
        id
    )
    .execute(&state.pool)
    .await?;
    record_or_warn(
        &state.pool,
        &axis_record(&state, &user, Op::DeleteAxis, id, Some(&name)).await,
    )
    .await;

    Ok(StatusCode::NO_CONTENT)
}

struct AxisInfo {
    name: String,
    source: AxisSource,
    dir_level: Option<i64>,
    optional_in_title: bool,
    filterable: bool,
    position: i64,
}

/// 所属条件を通した軸の定義を取得する。存在しない・所属しない軸は404
/// (→ docs/archive.md「エンドポイント一覧」)。別アーカイブの軸idを渡されても404にする。
async fn fetch_axis(
    pool: &SqlitePool,
    archive_id: i64,
    axis_id: i64,
) -> Result<AxisInfo, AppError> {
    sqlx::query_as!(
        AxisInfo,
        r#"SELECT name, source as "source: AxisSource", dir_level,
                  optional_in_title as "optional_in_title: bool",
                  filterable as "filterable: bool", position
           FROM archive_axes WHERE id = ? AND archive_id = ?"#,
        axis_id,
        archive_id
    )
    .fetch_optional(pool)
    .await?
    .ok_or(AppError::NotFound)
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AxisValueResponse {
    raw_value: String,
    display_name: Option<String>,
    /// 照合語をファイル名のどこで照合するか (→ docs/archive.md「軸の定義」)。階層の軸では常に `anywhere`。
    match_position: AxisMatchPosition,
}

impl From<super::archive::AxisDictRow> for AxisValueResponse {
    fn from(row: super::archive::AxisDictRow) -> Self {
        Self {
            raw_value: row.raw_value,
            display_name: row.display_name,
            match_position: row.match_position,
        }
    }
}

/// 軸の値の辞書。`dir_level` 軸では、現在のアイテムに現れる生の値と辞書を
/// 突き合わせて返す (→ docs/archive.md「軸の値の辞書と導出」)。`filename_word` 軸は辞書の行そのものが
/// 照合語リストなので、辞書をそのまま返す。
#[utoipa::path(
    get,
    path = "/contents/{id}/axes/{axis_id}/values",
    params(("id" = i64, Path), ("axis_id" = i64, Path)),
    responses(
        (status = OK, body = Vec<AxisValueResponse>, description = "軸の値の一覧"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 404, body = crate::error::ErrorResponse, description = "所属しない・存在しない軸"),
    )
)]
async fn list_axis_values(
    user: AuthUser,
    State(state): State<AppState>,
    Path((id, axis_id)): Path<(i64, i64)>,
) -> Result<Json<Vec<AxisValueResponse>>, AppError> {
    super::archive::ensure_manageable_archive(&state.pool, &user, id).await?;
    let axis = fetch_axis(&state.pool, id, axis_id).await?;
    let dict = super::archive::load_axis_dict(&state.pool, axis_id).await?;

    let values = match axis.source {
        // 辞書行そのものが照合語リストなので、そのまま返す (→ docs/archive.md「軸の値の辞書と導出」)。
        AxisSource::FilenameWord => dict.into_iter().map(AxisValueResponse::from).collect(),
        AxisSource::DirLevel | AxisSource::DateYear | AxisSource::DateMonth => {
            // 生の値を取り出すだけなので、辞書は空で組み立てる。
            let source = super::archive::AxisDict::new(axis.source, axis.dir_level, Vec::new())?;
            let facts = super::archive::load_item_facts(&state.pool, id).await?;
            // 走査と並べ替えはアイテム数に比例するので、非同期のワーカーを塞がない (→ docs/archive.md「軸の設定を助ける表示」)。
            run_blocking(move || {
                let raw_values: HashSet<String> = facts
                    .iter()
                    .filter_map(|(rel_path, dated_at)| {
                        super::archive::raw_axis_value(
                            &source,
                            super::archive::ItemFacts {
                                rel_path,
                                dated_at: *dated_at,
                            },
                        )
                    })
                    .collect();

                // 並び順はアイテムの並び替えと同じ `ValueKey` の順序 (→ docs/archive.md「軸の値の辞書と導出」)。
                let dict = super::archive::DirLevelDict::new(dict);
                let mut entries: Vec<(super::archive::ValueKey, AxisValueResponse)> = raw_values
                    .into_iter()
                    .map(|raw_value| {
                        let (key, display_name) = dict.lookup(&raw_value);
                        let value = AxisValueResponse {
                            raw_value: raw_value.clone(),
                            display_name: display_name.map(str::to_string),
                            match_position: AxisMatchPosition::Anywhere,
                        };
                        (key, value)
                    })
                    .collect();
                // 表示名が同じ値は比較キーも同じになるので、生の値で順を決める。
                entries.sort_by(|a, b| {
                    a.0.cmp(&b.0)
                        .then_with(|| a.1.raw_value.cmp(&b.1.raw_value))
                });

                entries.into_iter().map(|(_, value)| value).collect()
            })
            .await?
        }
    };

    Ok(Json(values))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct AxisValueInput {
    raw_value: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    match_position: AxisMatchPosition,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceAxisValuesRequest {
    values: Vec<AxisValueInput>,
}

/// 軸の値の辞書の一括更新。追加・削除・表示名・並び順をまとめて送る
/// (→ docs/archive.md「エンドポイント一覧」)。送られてきた配列の順番をそのまま `position` にする
/// (行を1件ずつ動かすAPIを持たない代わりに、D&Dで並べ替えたリスト全体を送る運用)。
///
/// 既存の辞書行を全削除してから入れ直す。階層と日付の軸では、送られてこなかった行 (今のパターンで見えるアイテムに
/// 現れないので、画面に出なかった値) を残す (→ `keep_unsent_rows`)。
#[utoipa::path(
    put,
    path = "/contents/{id}/axes/{axis_id}/values",
    params(("id" = i64, Path), ("axis_id" = i64, Path)),
    request_body = ReplaceAxisValuesRequest,
    responses(
        (status = OK, body = Vec<AxisValueResponse>, description = "更新後の値の辞書"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "`user` から見て他人が作ったもの・admin が他人のものを変えるときのパスワードの確かめ直しが要る"),
        (status = 404, body = crate::error::ErrorResponse, description = "所属しない・存在しない軸"),
        (status = 422, body = crate::error::ErrorResponse, description = "値が空・重複・上限超え、階層の軸に anywhere 以外の照合位置"),
    )
)]
async fn replace_axis_values(
    user: AuthUser,
    State(state): State<AppState>,
    Path((id, axis_id)): Path<(i64, i64)>,
    AppJson(payload): AppJson<ReplaceAxisValuesRequest>,
) -> Result<Json<Vec<AxisValueResponse>>, AppError> {
    // 軸の削除と直列化する (`contents_write_lock` のドキュメント参照)。これが無いと、
    // 所属確認からINSERTまでの間に軸が削除され、外部キー制約違反 (500) になりうる。
    // 公開範囲の判定も鍵の内側で行い、判定の後に他人の`private`へ変わっても書き込まない。
    let _write_guard = state.contents_write_lock.lock().await;
    super::archive::ensure_changeable_archive(&state.pool, &user, id).await?;
    let axis = fetch_axis(&state.pool, id, axis_id).await?;
    let rows = normalize_axis_values(axis.source, payload.values)?;

    let mut tx = crate::db::begin_write(&state.pool).await?;
    // 同じ値の辞書で保存したものは記録に残さないため、前の辞書を取っておく。
    let before = super::archive::load_axis_dict(&mut *tx, axis_id).await?;
    let stored = if axis.source == AxisSource::FilenameWord {
        rows.clone()
    } else {
        keep_unsent_rows(&before, &rows)
    };
    sqlx::query!("DELETE FROM archive_axis_values WHERE axis_id = ?", axis_id)
        .execute(&mut *tx)
        .await?;
    insert_axis_values(&mut tx, axis_id, &stored).await?;
    tx.commit().await?;
    if before != stored {
        record_or_warn(
            &state.pool,
            &axis_record(&state, &user, Op::ReplaceAxisValues, id, Some(&axis.name)).await,
        )
        .await;
    }

    Ok(Json(
        rows.into_iter().map(AxisValueResponse::from).collect(),
    ))
}

/// 階層と日付の軸の辞書に、送られてこなかった前の行を残して並べ直す。
///
/// 画面はそれらの軸の値を、今のパターンで見えるアイテムから並べるので、パターンで一時的に外した値の行は送られない。
/// 全部を入れ替えると、外している間にほかの値を直して保存しただけで、その値の表示名と並び順が消えるため。
/// 残す行は、前の並びで直前にあった (送られてきたか残した) 行の後ろに置き、前と同じ並びを保つ。
/// ただし、同じ表示名の行が送られてきていれば、そのすぐ後ろに置く。同じ表示名の値は1つにまとめ、いちばん上の行の位置で
/// 並べる (→ `archive::ValueKey`) ので、上に残すと、画面に出ない行が、並べ直した値を前の位置へ引き戻すため。
/// 値は画面から消せない (アイテムに現れる限り並ぶ) ので、送られてこない行を消す意図とは読まない。
///
/// 値は、導出 (`archive::DirLevelDict`) と同じく NFC に揃えて比べる。画面が送るのは NFC なので、濁点の分かれた形 (NFD) で
/// 保存した前の行をそのまま比べると、同じ値の古い行が残り、導出でそちらの表示名が効くことがある。
fn keep_unsent_rows(before: &[AxisDictRow], sent: &[AxisDictRow]) -> Vec<AxisDictRow> {
    let nfc = super::file_filter::nfc;
    let label = |row: &AxisDictRow| nfc(row.display()).into_owned();
    let sent_values: HashSet<_> = sent.iter().map(|row| nfc(&row.raw_value)).collect();
    let sent_labels: HashSet<String> = sent.iter().map(label).collect();
    let mut merged: Vec<AxisDictRow> = sent.to_vec();
    let mut before = before.to_vec();
    before.sort_by_key(|row| row.position);
    // 前の並びで直前にあった行の生の値。
    let mut previous: Option<&str> = None;
    for row in &before {
        if !sent_values.contains(&nfc(&row.raw_value)) {
            let row_label = label(row);
            if sent_labels.contains(&row_label) {
                let last = merged
                    .iter()
                    .rposition(|kept| label(kept) == row_label)
                    .expect("同じ表示名の行が送られてきている");
                merged.insert(last + 1, row.clone());
                continue;
            }
            let mut at = previous
                .and_then(|previous| {
                    merged
                        .iter()
                        .position(|kept| nfc(&kept.raw_value) == nfc(previous))
                })
                .map_or(0, |index| index + 1);
            // 同じ表示名でまとめて直前の行の後ろに移した行は、前の並びでこの行より上にあったので、その後ろに置く。
            while at > 0
                && merged.get(at).is_some_and(|kept| {
                    !sent_values.contains(&nfc(&kept.raw_value))
                        && label(kept) == label(&merged[at - 1])
                })
            {
                at += 1;
            }
            merged.insert(at, row.clone());
        }
        previous = Some(row.raw_value.as_str());
    }
    for (position, row) in merged.iter_mut().enumerate() {
        row.position = i64::try_from(position).expect("辞書の行数がi64に収まらない");
    }
    merged
}

/// ファイル名の語の軸の、照合語の行数の上限。階層の軸には掛けない (→ docs/archive.md「軸の設定を助ける表示」)。
const FILENAME_WORD_VALUES_LIMIT: usize = 1_000;

/// 値の辞書の要求ボディを検証し、保存する形の行にする。一括更新とプレビューで共有し、
/// プレビューで通った辞書が保存でも同じ行になるようにする。
///
/// 送られてきた配列の順番をそのまま `position` にする。照合する位置は `filename_word` 軸の行だけが
/// `anywhere` 以外を持てる (無関係な値が紛れ込むのを防ぐ)。
fn normalize_axis_values(
    source: AxisSource,
    values: Vec<AxisValueInput>,
) -> Result<Vec<AxisDictRow>, AppError> {
    if source == AxisSource::FilenameWord && values.len() > FILENAME_WORD_VALUES_LIMIT {
        return Err(AppError::Validation(format!(
            "too many values (limit {FILENAME_WORD_VALUES_LIMIT})"
        )));
    }
    let mut seen = HashSet::new();
    let mut rows = Vec::with_capacity(values.len());
    for (position, entry) in values.into_iter().enumerate() {
        // 階層と日付の軸の生の値は、フォルダーの名前・導いた値とそのまま照らすので、前後の空白も落とさない。
        // 落とすと、前後に空白のある名前のフォルダーに表示名や並び順を付けられないため。
        let raw_value = if source == AxisSource::FilenameWord {
            super::validate::trimmed_non_empty(&entry.raw_value, "value must not be empty")?
        } else {
            super::validate::non_empty(&entry.raw_value, "value must not be empty")?;
            entry.raw_value
        };
        let raw_value = if source == AxisSource::DirLevel {
            super::file_filter::nfc(&raw_value).into_owned()
        } else {
            raw_value
        };
        if !seen.insert(raw_value.clone()) {
            return Err(AppError::Validation(format!(
                "duplicate value '{raw_value}'"
            )));
        }
        if source != AxisSource::FilenameWord && entry.match_position != AxisMatchPosition::Anywhere
        {
            return Err(AppError::Validation(
                "only filenameWord axis values may use a matchPosition other than anywhere"
                    .to_string(),
            ));
        }
        let display_name =
            super::validate::trimmed_or_none(entry.display_name.as_deref()).map(str::to_string);
        rows.push(AxisDictRow {
            raw_value,
            display_name,
            position: i64::try_from(position).expect("要求ボディの件数がi64に収まらない"),
            match_position: entry.match_position,
        });
    }
    Ok(rows)
}

/// 未設定のアイテムや、辞書の行ごとに当たるアイテムの例として返す件数。
/// どう照合語を足せばよいか、語が何を指すかの見当が付けば足りる。
const EXAMPLE_LIMIT: usize = 5;

/// 例として返すアイテム。管理画面から開けるよう `id` も返す。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AxisValuesPreviewItem {
    id: i64,
    rel_path: String,
}

/// 辞書の1行で値が決まるアイテム (→ docs/archive.md「軸の定義」)。
#[derive(Debug, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AxisValuesPreviewRow {
    /// この行で値が決まるアイテム数。ほかの行のほうが長く一致したアイテムは数えない。
    matched: usize,
    /// その `rel_path` 昇順の最大5件。
    examples: Vec<AxisValuesPreviewItem>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AxisValuesPreviewResponse {
    /// アーカイブの全アイテム数。`matched + unset` と等しい。
    item_count: usize,
    /// 値が決まったアイテム数。
    matched: usize,
    /// 未設定のアイテム数。
    unset: usize,
    /// 未設定のアイテムの `rel_path`。昇順で最大5件。
    unset_examples: Vec<String>,
    /// 送られてきた辞書の行ごとの結果。行と同じ順・同じ数。
    /// `filename_word` 軸だけが返し、`dir_level` 軸では空。
    rows: Vec<AxisValuesPreviewRow>,
}

/// 保存前の値の辞書で、全アイテムの軸の値を導出した結果の集計。書き込みはしない。
///
/// 軸の定義は保存済みのものを使い、辞書だけを送られてきたものに差し替える。
/// 導出は表示と同じ `archive::derive_axis_value` を通すので、保存後の結果と食い違わない。
#[utoipa::path(
    post,
    path = "/contents/{id}/axes/{axis_id}/values/preview",
    params(("id" = i64, Path), ("axis_id" = i64, Path)),
    request_body = ReplaceAxisValuesRequest,
    responses(
        (status = OK, body = AxisValuesPreviewResponse, description = "一致した件数・未設定の件数と例、辞書の行ごとの件数と例"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 404, body = crate::error::ErrorResponse, description = "所属しない・存在しない軸"),
        (status = 422, body = crate::error::ErrorResponse, description = "値が空・重複・上限超え、階層の軸に anywhere 以外の照合位置"),
    )
)]
async fn preview_axis_values(
    user: AuthUser,
    State(state): State<AppState>,
    Path((id, axis_id)): Path<(i64, i64)>,
    AppJson(payload): AppJson<ReplaceAxisValuesRequest>,
) -> Result<Json<AxisValuesPreviewResponse>, AppError> {
    super::archive::ensure_manageable_archive(&state.pool, &user, id).await?;
    let axis = fetch_axis(&state.pool, id, axis_id).await?;
    let rows = normalize_axis_values(axis.source, payload.values)?;
    let row_count = match axis.source {
        AxisSource::FilenameWord => rows.len(),
        AxisSource::DirLevel | AxisSource::DateYear | AxisSource::DateMonth => 0,
    };
    let dict = super::archive::AxisDict::new(axis.source, axis.dir_level, rows)?;

    let filter = super::file_filter::FileFilter::load(&state.pool, id).await?;
    let rows = sqlx::query!(
        r#"SELECT id as "id!", rel_path, taken_at, modified_ns FROM archive_items WHERE archive_id = ?"#,
        id
    )
    .fetch_all(&state.pool)
    .await?;
    // 絞り込み・導出・並べ替えも含めて件数に比例して重いので、非同期のワーカーを塞がない
    // (→ docs/archive.md「軸の設定を助ける表示」)。
    let response = run_blocking(move || {
        // 導出の例に、パターンで外れるファイルを出さない (→ docs/archive.md「見せるアイテム」)。
        let mut items: Vec<(AxisValuesPreviewItem, Option<i64>)> = rows
            .into_iter()
            .filter(|row| filter.allows_file(&row.rel_path))
            .map(|row| {
                let dated_at = super::archive::dated_at(row.taken_at, row.modified_ns);
                let item = AxisValuesPreviewItem {
                    id: row.id,
                    rel_path: row.rel_path,
                };
                (item, dated_at)
            })
            .collect();
        // 例を `rel_path` の昇順で取るため、先に並べておく。
        items.sort_unstable_by(|a, b| a.0.rel_path.cmp(&b.0.rel_path));
        let item_count = items.len();
        let mut unset_examples = Vec::new();
        let mut unset = 0;
        let mut rows: Vec<AxisValuesPreviewRow> =
            std::iter::repeat_with(AxisValuesPreviewRow::default)
                .take(row_count)
                .collect();
        for (item, dated_at) in items {
            let facts = super::archive::ItemFacts {
                rel_path: &item.rel_path,
                dated_at,
            };
            match super::archive::match_axis_row(&dict, facts) {
                AxisRowMatch::Unset => {
                    unset += 1;
                    if unset_examples.len() < EXAMPLE_LIMIT {
                        unset_examples.push(item.rel_path);
                    }
                }
                AxisRowMatch::DirLevel => {}
                AxisRowMatch::FilenameWordRow(index) => {
                    let row = &mut rows[index];
                    row.matched += 1;
                    if row.examples.len() < EXAMPLE_LIMIT {
                        row.examples.push(item);
                    }
                }
            }
        }

        AxisValuesPreviewResponse {
            item_count,
            matched: item_count - unset,
            unset,
            unset_examples,
            rows,
        }
    })
    .await?;
    Ok(Json(response))
}

/// 外部の AI が考えた軸1本ぶんの定義 (→ docs/archive.md「軸の定義を外部の AI で作成する」)。
/// 形は軸の追加・値の辞書の更新の要求ボディを1つにまとめたもの。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportAxisInput {
    name: String,
    source: AxisSource,
    #[serde(default)]
    dir_level: Option<i64>,
    #[serde(default)]
    optional_in_title: bool,
    #[serde(default = "default_filterable")]
    #[schema(default = true)]
    filterable: bool,
    #[serde(default)]
    values: Vec<AxisValueInput>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportAxesRequest {
    axes: Vec<ImportAxisInput>,
    #[serde(default)]
    title_template: Option<String>,
}

/// 確かめ終えた、取り込む軸1本。
struct ImportAxis {
    name: String,
    source: AxisSource,
    dir_level: Option<i64>,
    optional_in_title: bool,
    filterable: bool,
    rows: Vec<AxisDictRow>,
}

/// 取り込む定義を、軸の追加・値の辞書の更新・テンプレートの保存と同じ決まりで確かめる。
/// 予告と取り込みで共有し、予告で通った定義が取り込みでも通るようにする。
fn validate_import(
    payload: ImportAxesRequest,
) -> Result<(Vec<ImportAxis>, Option<String>), AppError> {
    let mut names = HashSet::new();
    let mut axes = Vec::with_capacity(payload.axes.len());
    for axis in payload.axes {
        let name = validate_axis_name(&axis.name)?;
        if !names.insert(name.clone()) {
            return Err(axis_name_taken(name));
        }
        // 値が無いまま返る決まり (階層の番号・値の空や重複) は、どの軸かを添えて返す。
        let in_axis = |error: AppError| match error {
            AppError::Validation(message) => AppError::ValidationDetailed {
                message: format!("axis '{name}': {message}"),
                detail: ValidationDetail::ImportAxisInvalid { name: name.clone() },
            },
            other => other,
        };
        validate_axis_source(axis.source, axis.dir_level).map_err(in_axis)?;
        let rows = normalize_axis_values(axis.source, axis.values).map_err(in_axis)?;
        axes.push(ImportAxis {
            name,
            source: axis.source,
            dir_level: axis.dir_level,
            optional_in_title: axis.optional_in_title,
            filterable: axis.filterable,
            rows,
        });
    }
    let template =
        super::archive::check_title_template(payload.title_template.as_deref(), |name| {
            names.contains(name)
        })?;
    Ok((axes, template))
}

/// 予告で表示タイトルと値を見せるアイテムの数。決まりが思ったとおりに当たるかの見当が付けば足りる。
const IMPORT_EXAMPLE_LIMIT: usize = 10;

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreviewAxis {
    name: String,
    /// 値が決まったアイテム数。
    matched: usize,
    /// 未設定のアイテム数。
    unset: usize,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreviewItem {
    rel_path: String,
    /// 取り込んだ後の表示タイトル。
    title: String,
    /// 軸ごとの値の表示名。`axes` と同じ順。`None` は未設定。
    values: Vec<Option<String>>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreviewResponse {
    item_count: usize,
    axes: Vec<ImportPreviewAxis>,
    /// `rel_path` の順に、全体から間を空けて選んだアイテム。別のフォルダーのものも入るように。
    examples: Vec<ImportPreviewItem>,
    /// 取り込むと置き換わる、今の軸か表示タイトルのテンプレートがあるか。
    replaces_existing: bool,
}

/// 外部の AI が考えた軸の定義を、取り込む前に全アイテムで導出して見せる。書き込みはしない。
/// 導出は表示と同じ `archive::derive_item` を通すので、取り込んだ後の結果と食い違わない。
#[utoipa::path(
    post,
    path = "/contents/{id}/axes/import/preview",
    params(("id" = i64, Path)),
    request_body = ImportAxesRequest,
    responses(
        (status = OK, body = ImportPreviewResponse, description = "軸ごとの件数と、アイテムの例の表示タイトル・値"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "`user` から見て他人が作ったもの"),
        (status = 404, body = crate::error::ErrorResponse, description = "存在しない・アーカイブでない"),
        (status = 422, body = crate::error::ErrorResponse, description = "軸名・階層番号・値・テンプレートが決まりに合わない"),
    )
)]
async fn preview_import_axes(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    AppJson(payload): AppJson<ImportAxesRequest>,
) -> Result<Json<ImportPreviewResponse>, AppError> {
    super::archive::ensure_editable_archive(&state.pool, &user, id).await?;
    let (axes, template) = validate_import(payload)?;
    let index = axes
        .into_iter()
        .map(|axis| {
            let dict = super::archive::AxisDict::new(axis.source, axis.dir_level, axis.rows)?;
            Ok(super::archive::AxisIndex::new(
                axis.name,
                axis.filterable,
                axis.optional_in_title,
                dict,
            ))
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    let replaces_existing = sqlx::query_scalar!(
        r#"SELECT (EXISTS(SELECT 1 FROM archive_axes WHERE archive_id = ?1)
                   OR title_template IS NOT NULL) as "replaces!: bool"
           FROM contents WHERE id = ?1"#,
        id
    )
    .fetch_one(&state.pool)
    .await?;
    let mut rel_paths = super::archive::load_item_facts(&state.pool, id).await?;

    // 並べ替えも含めて件数に比例して重くなるので、非同期のワーカーを塞がない。
    let response = run_blocking(move || {
        rel_paths.sort_unstable();
        let item_count = rel_paths.len();
        let mut counts = vec![0usize; index.len()];
        // 全体から間を空けて、ちょうど上限の件数を選ぶ (画面のプロンプトのパスの選び方と同じ)。
        let example_positions: HashSet<usize> =
            super::fs::spread_positions(item_count, IMPORT_EXAMPLE_LIMIT).collect();
        let mut examples = Vec::new();
        for (position, (rel_path, dated_at)) in rel_paths.iter().enumerate() {
            let facts = super::archive::ItemFacts {
                rel_path,
                dated_at: *dated_at,
            };
            let derived = super::archive::derive_item(facts, &index, template.as_deref());
            for (count, value) in counts.iter_mut().zip(&derived.axis_values) {
                if value.is_some() {
                    *count += 1;
                }
            }
            if example_positions.contains(&position) {
                examples.push(ImportPreviewItem {
                    rel_path: rel_path.clone(),
                    title: derived.title,
                    values: derived
                        .axis_values
                        .into_iter()
                        .map(|value| value.map(|value| value.display))
                        .collect(),
                });
            }
        }
        ImportPreviewResponse {
            item_count,
            axes: index
                .iter()
                .zip(counts)
                .map(|(axis, matched)| ImportPreviewAxis {
                    name: axis.name.clone(),
                    matched,
                    unset: item_count - matched,
                })
                .collect(),
            examples,
            replaces_existing,
        }
    })
    .await?;
    Ok(Json(response))
}

/// 外部の AI が考えた軸の定義で、今の軸・値の辞書・表示タイトルのテンプレートをまとめて置き換える。
/// 権限は `create_axis` と同じ。1つのトランザクションで行い、途中の状態を見せない。
#[utoipa::path(
    put,
    path = "/contents/{id}/axes",
    params(("id" = i64, Path)),
    request_body = ImportAxesRequest,
    responses(
        (status = OK, body = Vec<AxisResponse>, description = "置き換えた後の軸の一覧"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "`user` から見て他人が作ったもの・admin が他人のものを変えるときのパスワードの確かめ直しが要る"),
        (status = 404, body = crate::error::ErrorResponse, description = "存在しない・アーカイブでない"),
        (status = 422, body = crate::error::ErrorResponse, description = "軸名・階層番号・値・テンプレートが決まりに合わない"),
    )
)]
async fn replace_axes(
    user: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    AppJson(payload): AppJson<ImportAxesRequest>,
) -> Result<Json<Vec<AxisResponse>>, AppError> {
    let _write_guard = state.contents_write_lock.lock().await;
    super::archive::ensure_changeable_archive(&state.pool, &user, id).await?;
    let (axes, template) = validate_import(payload)?;

    let mut tx = crate::db::begin_write(&state.pool).await?;
    // 値の辞書は `ON DELETE CASCADE` で一緒に消える。
    sqlx::query!("DELETE FROM archive_axes WHERE archive_id = ?", id)
        .execute(&mut *tx)
        .await?;
    let mut created = Vec::with_capacity(axes.len());
    for (position, axis) in axes.into_iter().enumerate() {
        let position = i64::try_from(position).expect("軸の数がi64に収まらない");
        let row = insert_axis(
            &mut *tx,
            id,
            NewAxis {
                name: &axis.name,
                source: axis.source,
                dir_level: axis.dir_level,
                optional_in_title: axis.optional_in_title,
                filterable: axis.filterable,
                position,
            },
        )
        .await?;
        insert_axis_values(&mut tx, row.id, &axis.rows).await?;
        created.push(row);
    }
    sqlx::query!(
        "UPDATE contents SET title_template = ? WHERE id = ?",
        template,
        id
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    record_or_warn(
        &state.pool,
        &axis_record(&state, &user, Op::ReplaceAxes, id, None).await,
    )
    .await;

    Ok(Json(created))
}

pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_axes, create_axis, replace_axes))
        .routes(routes!(preview_import_axes))
        .routes(routes!(update_axis, delete_axis))
        .routes(routes!(list_axis_values, replace_axis_values))
        .routes(routes!(preview_axis_values))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(json: &str) -> Result<(Vec<ImportAxis>, Option<String>), AppError> {
        validate_import(serde_json::from_str(json).expect("invalid ImportAxesRequest json"))
    }

    fn detail(json: &str) -> ValidationDetail {
        match validate(json) {
            Err(AppError::ValidationDetailed { detail, .. }) => detail,
            Err(other) => panic!("expected a detailed validation error, got {other:?}"),
            Ok(_) => panic!("expected the definition to be rejected"),
        }
    }

    fn is_validation<T>(result: &Result<T, AppError>) -> bool {
        matches!(
            result,
            Err(AppError::Validation(_) | AppError::ValidationDetailed { .. })
        )
    }

    /// 前後の空白を落とす。空・`{` `}` を含む名前・予約した名前 (`fileName`・`sort`・`filter`) は弾く。
    #[test]
    fn validate_axis_name_rejects_names_unusable_as_placeholders() {
        assert_eq!(validate_axis_name(" 科目 ").expect("通るはず"), "科目");
        for name in [
            "", "  ", "{科目}", "科{目", "科目}", "fileName", "sort", "filter", "preview",
        ] {
            assert!(is_validation(&validate_axis_name(name)), "{name:?}");
        }
        assert!(matches!(
            validate_axis_name("{科目}"),
            Err(AppError::ValidationDetailed {
                detail: ValidationDetail::AxisNameHasBraces,
                ..
            })
        ));
        assert!(matches!(
            validate_axis_name("sort"),
            Err(AppError::ValidationDetailed {
                detail: ValidationDetail::AxisNameReserved { .. },
                ..
            })
        ));
    }

    /// 階層の軸には 1 以上の階層番号が要り、ファイル名の語の軸には持たせない。
    #[test]
    fn validate_axis_source_matches_the_source_and_dir_level() {
        assert!(validate_axis_source(AxisSource::DirLevel, Some(1)).is_ok());
        assert!(validate_axis_source(AxisSource::FilenameWord, None).is_ok());
        for (source, dir_level) in [
            (AxisSource::DirLevel, None),
            (AxisSource::DirLevel, Some(0)),
            (AxisSource::FilenameWord, Some(1)),
        ] {
            assert!(
                is_validation(&validate_axis_source(source, dir_level)),
                "{source:?} {dir_level:?}"
            );
        }
    }

    #[test]
    fn directory_axis_values_are_normalized() {
        let rows = normalize_axis_values(AxisSource::DirLevel, values(&["カ\u{3099}イド"]))
            .expect("階層の値を受け付けるはず");
        assert_eq!(rows[0].raw_value, "ガイド");
    }

    fn values(raw_values: &[&str]) -> Vec<AxisValueInput> {
        raw_values
            .iter()
            .map(|raw| AxisValueInput {
                raw_value: raw.to_string(),
                display_name: None,
                match_position: AxisMatchPosition::Anywhere,
            })
            .collect()
    }

    fn dict_row(raw_value: &str, display_name: Option<&str>, position: i64) -> AxisDictRow {
        AxisDictRow {
            raw_value: raw_value.to_string(),
            display_name: display_name.map(str::to_string),
            position,
            match_position: AxisMatchPosition::Anywhere,
        }
    }

    /// 濁点の分かれた形で保存してある前の行は、送られてきた同じ値の行に置き換わる。
    #[test]
    fn keep_unsent_rows_replaces_a_decomposed_row_with_the_sent_one() {
        let before = vec![
            dict_row("\u{304B}\u{3099}", Some("古い名前"), 0),
            dict_row("外した値", None, 1),
        ];
        let sent = vec![dict_row("\u{304C}", Some("新しい名前"), 0)];

        let merged = keep_unsent_rows(&before, &sent);

        let got: Vec<_> = merged
            .iter()
            .map(|row| (row.raw_value.as_str(), row.display_name.as_deref()))
            .collect();
        assert_eq!(got, [("\u{304C}", Some("新しい名前")), ("外した値", None)]);
    }

    #[test]
    fn keep_unsent_rows_keeps_hidden_values_where_they_were() {
        let row = dict_row;
        let before = vec![
            row("2022", None, 0),
            row("2023", Some("令和5年度"), 1),
            row("2024", None, 2),
        ];
        // 2023 をパターンで外している間に、2024 を前へ動かして保存した。
        let sent = vec![row("2024", Some("令和6年度"), 0), row("2022", None, 1)];

        let merged = keep_unsent_rows(&before, &sent);

        let got: Vec<_> = merged
            .iter()
            .map(|row| {
                (
                    row.raw_value.as_str(),
                    row.display_name.as_deref(),
                    row.position,
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ("2024", Some("令和6年度"), 0),
                ("2022", None, 1),
                ("2023", Some("令和5年度"), 2),
            ]
        );
    }

    /// 残す行と同じ表示名の行が送られてきていれば、その後ろに置く。並べ直した値を、画面に出ない行が前の位置へ引き戻さない。
    #[test]
    fn keep_unsent_rows_puts_hidden_values_after_the_sent_row_with_the_same_name() {
        let before = vec![
            dict_row("spring", Some("春"), 0),
            dict_row("SPRING", Some("春"), 1),
            dict_row("外した値", None, 2),
            dict_row("autumn", Some("秋"), 3),
        ];
        // spring と 外した値 をパターンで外している間に、秋 を前へ動かして保存した。
        let sent = vec![
            dict_row("autumn", Some("秋"), 0),
            dict_row("SPRING", Some("春"), 1),
        ];

        let merged = keep_unsent_rows(&before, &sent);

        let got: Vec<_> = merged.iter().map(|row| row.raw_value.as_str()).collect();
        assert_eq!(got, ["autumn", "SPRING", "spring", "外した値"]);
    }

    /// 送られた順を `position` にし、生の値と表示名の前後の空白を落とす。空の表示名は付けていないものとみなす。
    #[test]
    fn normalize_axis_values_trims_and_keeps_the_order() {
        let input = vec![
            AxisValueInput {
                raw_value: " listening ".to_string(),
                display_name: Some(" リスニング ".to_string()),
                match_position: AxisMatchPosition::End,
            },
            AxisValueInput {
                raw_value: "reading".to_string(),
                display_name: Some("  ".to_string()),
                match_position: AxisMatchPosition::Anywhere,
            },
        ];

        let rows = normalize_axis_values(AxisSource::FilenameWord, input).expect("通るはず");

        let got: Vec<_> = rows
            .iter()
            .map(|row| {
                (
                    row.raw_value.as_str(),
                    row.display_name.as_deref(),
                    row.position,
                    row.match_position,
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ("listening", Some("リスニング"), 0, AxisMatchPosition::End),
                ("reading", None, 1, AxisMatchPosition::Anywhere),
            ]
        );
    }

    /// 空の値・前後の空白を落とすと重なる値は弾く。UNIQUE 制約の違反 (500) にさせないため、書く前に見る。
    #[test]
    fn normalize_axis_values_rejects_blank_and_duplicate_values() {
        for raw_values in [
            &["  "][..],
            &["listening", "listening"],
            &["listening", " listening "],
        ] {
            let result = normalize_axis_values(AxisSource::FilenameWord, values(raw_values));
            assert!(is_validation(&result), "{raw_values:?}");
        }
    }

    /// 階層の軸の生の値は前後の空白を落とさない。`2024` と ` 2024` の両方のフォルダーがあっても保存できる。
    #[test]
    fn normalize_axis_values_keeps_surrounding_spaces_of_dir_level_values() {
        let rows = normalize_axis_values(AxisSource::DirLevel, values(&["2024", " 2024", "2025 "]))
            .expect("通るはず");
        let got: Vec<_> = rows.iter().map(|row| row.raw_value.as_str()).collect();
        assert_eq!(got, vec!["2024", " 2024", "2025 "]);
        assert!(is_validation(&normalize_axis_values(
            AxisSource::DirLevel,
            values(&[""])
        )));
    }

    /// 照合語の行数の上限はファイル名の語の軸だけに掛ける。
    #[test]
    fn normalize_axis_values_limits_only_filename_word_axes() {
        let words = |count: usize| -> Vec<String> { (0..count).map(|i| format!("w{i}")).collect() };
        let input = |count: usize| {
            let words = words(count);
            values(&words.iter().map(String::as_str).collect::<Vec<_>>())
        };

        assert!(
            normalize_axis_values(AxisSource::FilenameWord, input(FILENAME_WORD_VALUES_LIMIT))
                .is_ok()
        );
        assert!(is_validation(&normalize_axis_values(
            AxisSource::FilenameWord,
            input(FILENAME_WORD_VALUES_LIMIT + 1)
        )));
        assert!(
            normalize_axis_values(AxisSource::DirLevel, input(FILENAME_WORD_VALUES_LIMIT + 1))
                .is_ok()
        );
    }

    /// 照合する位置は、ファイル名の語の軸の行だけが `anywhere` 以外を持てる。
    #[test]
    fn normalize_axis_values_keeps_dir_level_rows_matching_anywhere() {
        let input = |match_position| {
            vec![AxisValueInput {
                raw_value: "2024".to_string(),
                display_name: None,
                match_position,
            }]
        };

        assert!(
            normalize_axis_values(AxisSource::DirLevel, input(AxisMatchPosition::Anywhere)).is_ok()
        );
        assert!(is_validation(&normalize_axis_values(
            AxisSource::DirLevel,
            input(AxisMatchPosition::WordStart)
        )));
        assert!(
            normalize_axis_values(
                AxisSource::FilenameWord,
                input(AxisMatchPosition::WordStart)
            )
            .is_ok()
        );
    }

    #[test]
    fn validate_import_names_the_axis_whose_definition_is_invalid() {
        let detail = detail(r#"{"axes":[{"name":"年度","source":"dirLevel"}]}"#);
        assert!(
            matches!(&detail, ValidationDetail::ImportAxisInvalid { name } if name == "年度"),
            "{detail:?}"
        );
    }

    #[test]
    fn validate_import_rejects_duplicate_axis_names() {
        let detail = detail(
            r#"{"axes":[{"name":"科目","source":"filenameWord"},{"name":"科目","source":"filenameWord"}]}"#,
        );
        assert!(
            matches!(&detail, ValidationDetail::AxisNameTaken { name } if name == "科目"),
            "{detail:?}"
        );
    }

    #[test]
    fn validate_import_rejects_templates_that_use_unknown_axes() {
        let detail = detail(
            r#"{"axes":[{"name":"科目","source":"filenameWord"}],"titleTemplate":"{教科}"}"#,
        );
        assert!(
            matches!(&detail, ValidationDetail::TemplateUnknownAxis { name } if name == "教科"),
            "{detail:?}"
        );
    }

    #[test]
    fn validate_import_accepts_axes_referenced_by_the_template() {
        let (axes, template) = validate(
            r#"{"axes":[{"name":"年度","source":"dirLevel","dirLevel":1}],"titleTemplate":"{年度}"}"#,
        )
        .expect("a valid definition should pass");
        assert_eq!(axes.len(), 1);
        assert_eq!(template.as_deref(), Some("{年度}"));
    }
}
