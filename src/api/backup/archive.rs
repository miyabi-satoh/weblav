//! バックアップの zip を作る・読む・その中身で今のデータを置き換える (→ docs/access.md「バックアップとリストア」)。
//!
//! zip の中身:
//! - `manifest.json`: 作った版と日時、画面で変えられる設定 (`Manifest`)
//! - `weblav.db`: DB の一貫したコピー (`VACUUM INTO`)

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection, SqlitePoolOptions};
use sqlx::{AssertSqlSafe, Connection, SqlitePool};
use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::api::error_detail::ValidationDetail;
use crate::config::{create_owner_only_dir, create_owner_only_file};
use crate::error::{AppError, run_blocking};

/// zip の形の版。前の版が読むと戻し損なう変え方をしたら上げる。読み飛ばしてよい項目を足すだけなら上げない。
const FORMAT: u32 = 1;
const MANIFEST_ENTRY: &str = "manifest.json";
const DB_ENTRY: &str = "weblav.db";
/// マイグレーションの前の写しを書き終えるまでの、作業用ディレクトリの中での名前。
const KEEP_TMP_FILE_NAME: &str = "before-update.zip";
/// 目録として読む上限。目録は数百バイトなので、これを超えるものは目録ではない。
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
/// tower-sessions が作るセッションの表。戻さずに中身を消す。
const SESSION_TABLE: &str = "tower_sessions";
/// この Mac で選んだフォルダーへの読む許可 (→ docs/distribution.md「ビルド・配布の方法」)。データではなくこの PC の状態なので、
/// 戻さずに今の行を残す。
const FOLDER_BOOKMARKS_TABLE: &str = "folder_bookmarks";
/// リンクのカードの情報 (→ `api::link_preview`)。画像の実体はこの PC の置き場にあり、バックアップに入らないので、
/// 戻さずに今の行を残す。
const LINK_PREVIEWS_TABLE: &str = "link_previews";

/// zip に入れる目録。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Manifest {
    pub format: u32,
    /// 作った weblav の版。確認の画面に出す。
    pub app_version: String,
    /// 作った日時 (UNIX 秒)。確認の画面に出す。
    pub created_at: i64,
    /// 作った時点の DB の形の版 (→ `db::schema_version`)。今の版より新しいものは戻せない。
    pub schema_version: i64,
    /// マイグレーションの前に写したもの (→ `keep_before_migration`) だけが持つ、当てようとした DB の形の版。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migrating_to: Option<i64>,
    /// 画面で変えられる設定 (→ `super::settings`)。無ければ、戻すときに設定を変えない。
    /// 形が違ってもデータは戻せるよう、目録を読むときには中を見ない。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<serde_json::Value>,
}

impl Manifest {
    pub(super) fn now() -> Self {
        Self {
            format: FORMAT,
            app_version: crate::APP_VERSION.to_string(),
            created_at: crate::auth::unix_now(),
            schema_version: crate::db::schema_version(),
            migrating_to: None,
            settings: None,
        }
    }

    /// マイグレーションを当てる前の、形の版が `schema_version` の DB の目録。
    /// 更新は設定を変えないので、設定は入れない。
    fn before_migration(schema_version: i64) -> Self {
        Self {
            schema_version,
            migrating_to: Some(crate::db::schema_version()),
            ..Self::now()
        }
    }

    /// これを写した後のマイグレーションが、途中の `current` で止まったままか。
    /// 最初の1つも当たっていないとき (`current` が写したときと同じ) は、DB がその後も使われていることがあるので含めない。
    fn migration_stopped_at(&self, current: i64) -> bool {
        self.migrating_to
            .is_some_and(|target| self.schema_version < current && current < target)
    }
}

/// 受け取ったファイルをバックアップとして読めない理由。
#[derive(Debug, thiserror::Error)]
pub(super) enum ReadError {
    #[error("not a WebLAV backup")]
    Invalid,
    #[error("the backup was made by a newer version ({app_version})")]
    TooNew { app_version: String },
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl From<ReadError> for AppError {
    fn from(err: ReadError) -> Self {
        let message = err.to_string();
        match err {
            ReadError::Invalid => AppError::ValidationDetailed {
                message,
                detail: ValidationDetail::BackupInvalid,
            },
            ReadError::TooNew { app_version } => AppError::ValidationDetailed {
                message,
                detail: ValidationDetail::BackupTooNew { app_version },
            },
            ReadError::Io(err) => AppError::Io(err),
        }
    }
}

/// zip として読めないものは、バックアップではないとみなす。手元のディスクの読み書きの失敗は 5xx のままにする。
fn zip_read_error(err: ZipError) -> ReadError {
    match err {
        ZipError::Io(err) => io_read_error(err),
        _ => ReadError::Invalid,
    }
}

/// zip を読むときの I/O エラーのうち、壊れた圧縮データ・途中で切れたファイル・範囲の外を指す目次によるもの。
fn io_read_error(err: io::Error) -> ReadError {
    match err.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidInput => {
            ReadError::Invalid
        }
        _ => ReadError::Io(err),
    }
}

/// 作業用の一時ディレクトリ。drop で中身ごと消す。
///
/// 置き場は設定とデータの置き場の中 (`AppDirs::backup_work_dir`)。DB の写しを含むので、
/// OS の一時ディレクトリには置かない。
pub(super) struct WorkDir(PathBuf);

impl WorkDir {
    pub(super) fn create(root: &Path) -> io::Result<Self> {
        create_owner_only_dir(root)?;
        let path = root.join(super::super::random_hex::<16>()?);
        create_owner_only_dir(&path)?;
        Ok(Self(path))
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

/// async の文脈で drop されることが多いので、tokio の中なら消す処理を blocking のスレッドへ回す。
impl Drop for WorkDir {
    fn drop(&mut self) {
        let path = std::mem::take(&mut self.0);
        let remove = move || {
            if let Err(err) = std::fs::remove_dir_all(&path)
                && err.kind() != io::ErrorKind::NotFound
            {
                tracing::warn!(%err, path = %path.display(), "failed to remove a backup work directory");
            }
        };
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => drop(handle.spawn_blocking(remove)),
            Err(_) => remove(),
        }
    }
}

/// 前に動いていたときの作業用のディレクトリを消す。途中で止まると残るため、起動したときに呼ぶ。
pub(crate) fn remove_work_root(root: &Path) {
    if let Err(err) = std::fs::remove_dir_all(root)
        && err.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%err, path = %root.display(), "failed to remove leftover backup work files");
    }
}

/// zip に入れる DB の写し。
pub(super) struct Snapshot {
    dir: WorkDir,
}

/// 今の DB を写し取る。`VACUUM INTO` は1つの読み取りの中で写すので、書き込みと並んでも一貫した写しになる。
pub(super) async fn snapshot(pool: &SqlitePool, work_root: &Path) -> Result<Snapshot, AppError> {
    let root = work_root.to_path_buf();
    let dir = run_blocking(move || WorkDir::create(&root)).await??;

    let db_path = dir.path().join(DB_ENTRY);
    let db_path = db_path
        .to_str()
        .ok_or_else(|| io::Error::other("the data directory path is not valid UTF-8"))?;
    sqlx::query!("VACUUM INTO ?", db_path).execute(pool).await?;
    Ok(Snapshot { dir })
}

/// 未適用のマイグレーションがあれば、今の DB を通常のバックアップと同じ形の zip にして `keep_path` に残す
/// (→ docs/access.md「バックアップとリストア」の「更新の前のコピー」)。残すのは最後の1つだけ。できたばかりの DB では何もしない。
pub(crate) async fn keep_before_migration(
    pool: &SqlitePool,
    work_root: &Path,
    keep_path: &Path,
) -> Result<(), AppError> {
    let applied = crate::db::applied_versions(pool).await?;
    let Some(current) = applied.iter().copied().max() else {
        return Ok(());
    };
    if crate::db::MIGRATOR
        .iter()
        .all(|migration| applied.contains(&migration.version))
    {
        return Ok(());
    }

    let kept = keep_path.to_path_buf();
    if run_blocking(move || is_from_stopped_migration(&kept, current)).await?? {
        tracing::info!(path = %keep_path.display(), "keeping the copy saved before the update that did not finish");
        return Ok(());
    }

    let snapshot = snapshot(pool, work_root).await?;
    let manifest = Manifest::before_migration(current);
    let target = keep_path.to_path_buf();
    run_blocking(move || {
        // 書き終えてから名前を付ける。途中で落ちても、前の写しを書きかけのもので潰さないため。
        let tmp = snapshot.dir.path().join(KEEP_TMP_FILE_NAME);
        write_zip(&snapshot, &manifest, create_owner_only_file(&tmp)?)?.sync_all()?;
        // Windows では、ほかのアプリが前の写しを開いていると置き換えられない。どのファイルかを添える。
        std::fs::rename(&tmp, &target)
            .map_err(|err| io::Error::new(err.kind(), format!("{}: {err}", target.display())))
    })
    .await??;
    tracing::info!(path = %keep_path.display(), "saved a copy of the data before updating it");
    Ok(())
}

/// 残してある写しが、途中で止まったマイグレーションの前のものか。
/// そのときの DB は途中の形なので、写し直すと、更新の前のデータが失われる。
/// ほかのアプリが開いているなどで読めないだけのときは、どちらか分からないので、上書きさせずに失敗を返す。
fn is_from_stopped_migration(keep_path: &Path, current: i64) -> io::Result<bool> {
    match read_manifest(keep_path) {
        Ok(manifest) => Ok(manifest.migration_stopped_at(current)),
        Err(ReadError::Io(err)) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(ReadError::Io(err)) => Err(io::Error::new(
            err.kind(),
            format!("{}: {err}", keep_path.display()),
        )),
        // 中身が壊れた写しからは戻せないので、上書きしてよい。
        Err(err) => {
            tracing::warn!(%err, path = %keep_path.display(), "the copy saved before the last update is unusable");
            Ok(false)
        }
    }
}

/// `snapshot` を zip にして `out` へ書く。書き終えた `out` を返す。
pub(super) fn write_zip<W: Write>(
    snapshot: &Snapshot,
    manifest: &Manifest,
    out: W,
) -> io::Result<W> {
    let mut zip = ZipWriter::new_stream(out);
    let deflated = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true);

    zip.start_file(MANIFEST_ENTRY, deflated)?;
    zip.write_all(&serde_json::to_vec_pretty(manifest)?)?;

    zip.start_file(DB_ENTRY, deflated)?;
    io::copy(
        &mut File::open(snapshot.dir.path().join(DB_ENTRY))?,
        &mut zip,
    )?;

    let mut out = zip.finish()?.into_inner();
    out.flush()?;
    Ok(out)
}

/// 目録と DB の名前の前に付くフォルダー (`<名前>/`)。zip の直下にあれば空文字列。
///
/// 1つのフォルダーに包まれた形も読む。Safari はダウンロードした zip を自動で展開し、
/// 利用者がそのフォルダーを圧縮し直すとこの形になるため。
fn entry_prefix(archive: &ZipArchive<File>) -> Result<String, ReadError> {
    if archive.index_for_name(MANIFEST_ENTRY).is_some() {
        return Ok(String::new());
    }
    let mut folder: Option<String> = None;
    for name in archive.file_names() {
        let name = name.map_err(zip_read_error)?;
        if is_added_by_macos(&name) {
            continue;
        }
        // 直下にほかのファイルがある・フォルダーが2つ以上あるものは、包み直しただけの形ではない。
        let (top, _) = name.split_once('/').ok_or(ReadError::Invalid)?;
        match &folder {
            Some(folder) if folder != top => return Err(ReadError::Invalid),
            Some(_) => {}
            None => folder = Some(top.to_string()),
        }
    }
    folder
        .map(|folder| format!("{folder}/"))
        .ok_or(ReadError::Invalid)
}

/// Finder の圧縮が足す、ファイルの付帯情報。
fn is_added_by_macos(name: &str) -> bool {
    let file_name = name.rsplit('/').next().unwrap_or(name);
    name.starts_with("__MACOSX/") || file_name == ".DS_Store" || file_name.starts_with("._")
}

/// 目録を読み、この版で戻せるバックアップかを確かめる。
pub(super) fn read_manifest(path: &Path) -> Result<Manifest, ReadError> {
    let mut archive = ZipArchive::new(File::open(path)?).map_err(zip_read_error)?;

    let prefix = entry_prefix(&archive)?;

    let mut bytes = Vec::new();
    archive
        .by_name(&format!("{prefix}{MANIFEST_ENTRY}"))
        .map_err(zip_read_error)?
        .take(MAX_MANIFEST_BYTES)
        .read_to_end(&mut bytes)
        .map_err(io_read_error)?;
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|_| ReadError::Invalid)?;

    if manifest.format > FORMAT || manifest.schema_version > crate::db::schema_version() {
        return Err(ReadError::TooNew {
            app_version: manifest.app_version,
        });
    }
    if manifest.format != FORMAT {
        return Err(ReadError::Invalid);
    }
    archive
        .by_name(&format!("{prefix}{DB_ENTRY}"))
        .map_err(zip_read_error)?;
    Ok(manifest)
}

/// `zip_path` のバックアップで、今の DB を置き換える。
///
/// 呼び出し側は `users_write_lock` と `contents_write_lock` を持っていること。
/// 置き換える途中で、利用者の操作が割り込まないようにするため。
pub(super) async fn restore(
    pool: &SqlitePool,
    work_root: &Path,
    zip_path: &Path,
    manifest: &Manifest,
) -> Result<(), AppError> {
    let root = work_root.to_path_buf();
    let dir = run_blocking(move || WorkDir::create(&root)).await??;
    let db_path = dir.path().join(DB_ENTRY);

    let (zip, db) = (zip_path.to_path_buf(), db_path.clone());
    run_blocking(move || extract_db(&zip, &db)).await??;
    prepare_db(&db_path, manifest).await?;
    replace_tables(pool, &db_path).await
}

/// DB を `db_out` へ取り出す。
fn extract_db(zip_path: &Path, db_out: &Path) -> Result<(), ReadError> {
    let mut archive = ZipArchive::new(File::open(zip_path)?).map_err(zip_read_error)?;

    let db_name = format!("{}{DB_ENTRY}", entry_prefix(&archive)?);
    let mut has_db = false;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(zip_read_error)?;
        let name = entry.name().map_err(zip_read_error)?.into_owned();
        if name == db_name {
            // 2つ目があるのは、このアプリが作ったものではない。
            if has_db {
                return Err(ReadError::Invalid);
            }
            let mut out = File::create_new(db_out)?;
            io::copy(&mut entry, &mut out).map_err(io_read_error)?;
            has_db = true;
        }
    }
    if has_db {
        Ok(())
    } else {
        Err(ReadError::Invalid)
    }
}

/// 取り出した DB を検査できなかったときの理由をログに残し、バックアップとして読めないものとして扱う。
/// 手元のディスクの失敗と見分けられないので、調べるときに理由が要る。
fn invalid_db(err: impl std::fmt::Display) -> ReadError {
    tracing::warn!(%err, "failed to check the database in the backup");
    ReadError::Invalid
}

/// 取り出した DB を検査し、今の版の形まで上げる。
async fn prepare_db(db_path: &Path, manifest: &Manifest) -> Result<(), AppError> {
    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .foreign_keys(true);
    // FIX: マイグレーションを1本の接続 (`&mut SqliteConnection`) で走らせると、その future が
    // `Send` と判定されず axum のハンドラに使えない。接続が1つのプールで走らせる。
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .map_err(invalid_db)?;
    let result = check_and_migrate(&pool, manifest).await;
    pool.close().await;
    result
}

async fn check_and_migrate(pool: &SqlitePool, manifest: &Manifest) -> Result<(), AppError> {
    // ここで弾くのは、取り出した DB が壊れている・weblav の DB ではない場合。
    // SQLite のエラーの種類で見分けられないため、どれもバックアップとして読めないものとして扱う。
    let check: String = sqlx::query_scalar("PRAGMA quick_check")
        .fetch_one(pool)
        .await
        .map_err(invalid_db)?;
    if check != "ok" {
        return Err(ReadError::Invalid.into());
    }

    let version: Option<i64> = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
        .fetch_one(pool)
        .await
        .map_err(invalid_db)?;
    // 目録は書き換えられるので、DB の側でも確かめる。
    if version.is_some_and(|version| version > crate::db::schema_version()) {
        return Err(ReadError::TooNew {
            app_version: manifest.app_version.clone(),
        }
        .into());
    }

    crate::db::MIGRATOR.run(pool).await.map_err(invalid_db)?;

    let violations: Vec<(String,)> = sqlx::query_as("PRAGMA foreign_key_check")
        .fetch_all(pool)
        .await
        .map_err(invalid_db)?;
    if !violations.is_empty() {
        return Err(ReadError::Invalid.into());
    }
    Ok(())
}

/// 今の DB の表の中身を、`db_path` の DB のもので置き換える。セッションは戻さずに全部消す (消したセッションは書き戻されない。→ `session::Store`)。
///
/// ADR: DB のファイルを差し替えずに、表の中身を入れ替える。接続のプールは `AppState` を通して
/// 各所に配られていて閉じ直せないため。1つのトランザクションで入れ替えるので、途中で失敗しても今の DB は変わらない。
async fn replace_tables(pool: &SqlitePool, db_path: &Path) -> Result<(), AppError> {
    let db_path = db_path
        .to_str()
        .ok_or_else(|| io::Error::other("the data directory path is not valid UTF-8"))?;
    // ATTACH は接続ごとに効く。付けたままプールへ戻さないよう、切り離した接続を使って閉じる。
    let mut conn = pool.acquire().await?.detach();
    let result = async {
        sqlx::query("ATTACH DATABASE ? AS backup")
            .bind(db_path)
            .execute(&mut conn)
            .await?;
        copy_tables(&mut conn).await
    }
    .await;
    let _ = conn.close().await;
    Ok(result?)
}

/// 表の名前は実行時に決まるので、この関数の SQL は検査マクロを使えない。
async fn copy_tables(conn: &mut SqliteConnection) -> Result<(), sqlx::Error> {
    let mut tx = conn.begin_with("BEGIN IMMEDIATE").await?;
    // 外部キーの検査を確定の時まで待たせる。表を1つずつ入れる途中では、参照先がまだ無いため。
    sqlx::query("PRAGMA defer_foreign_keys = ON")
        .execute(&mut *tx)
        .await?;

    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM main.sqlite_master
         WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
           AND name NOT IN ('_sqlx_migrations', ?, ?, ?)",
    )
    .bind(SESSION_TABLE)
    .bind(FOLDER_BOOKMARKS_TABLE)
    .bind(LINK_PREVIEWS_TABLE)
    .fetch_all(&mut *tx)
    .await?;

    // 先に全部消してから入れる。入れた後で別の表を消すと、`ON DELETE` の動作が入れた行に及ぶため。
    for table in &tables {
        sqlx::query(AssertSqlSafe(format!("DELETE FROM main.{}", quote(table))))
            .execute(&mut *tx)
            .await?;
    }
    for table in &tables {
        let columns: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_info(?, 'main')")
                .bind(table)
                .fetch_all(&mut *tx)
                .await?;
        let columns = columns
            .iter()
            .map(|c| quote(c))
            .collect::<Vec<_>>()
            .join(", ");
        let table = quote(table);
        // 入れる直前にもう一度空にする。先に入れた表のトリガーが、この表に行を作っていることがあるため
        // (ライブラリの項目や分類を入れると `archive_versions` に版の行ができる)。
        // そうした行はトリガーが導く写しなので、バックアップの行で置き換えてよい。
        sqlx::query(AssertSqlSafe(format!("DELETE FROM main.{table}")))
            .execute(&mut *tx)
            .await?;
        sqlx::query(AssertSqlSafe(format!(
            "INSERT INTO main.{table} ({columns}) SELECT {columns} FROM backup.{table}"
        )))
        .execute(&mut *tx)
        .await?;
    }

    // AUTOINCREMENT の続きの番号も戻す。消したユーザーの id を新しいユーザーに使い回さないため。
    sqlx::query("DELETE FROM main.sqlite_sequence")
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO main.sqlite_sequence (name, seq) SELECT name, seq FROM backup.sqlite_sequence",
    )
    .execute(&mut *tx)
    .await?;

    let session_table = quote(SESSION_TABLE);
    sqlx::query(AssertSqlSafe(format!("DELETE FROM main.{session_table}")))
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

/// SQLite の識別子として引用する。表と列の名前はこれで引用してから SQL に組むので、
/// 組んだ文字列は `AssertSqlSafe` で渡してよい (値の注入にならない)。
fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::MIGRATOR;
    use crate::test_support::TempDir;

    /// 最後から `back` 個手前のマイグレーションの番号。
    fn version_before_latest(back: usize) -> i64 {
        let versions: Vec<i64> = MIGRATOR.iter().map(|m| m.version).collect();
        versions[versions.len() - 1 - back]
    }

    async fn add_link(pool: &SqlitePool, title: &str) {
        sqlx::query(
            "INSERT INTO contents (type, title, url) VALUES ('link', ?, 'https://example.com')",
        )
        .bind(title)
        .execute(pool)
        .await
        .expect("リンクを入れられるはず");
    }

    /// 写しの DB にあるコンテンツの題。
    async fn kept_titles(keep_path: &Path, dir: &Path) -> Vec<String> {
        let db_path = dir.join("kept.db");
        let _ = std::fs::remove_file(&db_path);
        extract_db(keep_path, &db_path).expect("写しから DB を取り出せるはず");
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(SqliteConnectOptions::new().filename(&db_path))
            .await
            .expect("写しの DB を開けるはず");
        let titles = sqlx::query_scalar("SELECT title FROM contents ORDER BY id")
            .fetch_all(&pool)
            .await
            .expect("写しの DB を読めるはず");
        pool.close().await;
        titles
    }

    /// `entries` を並べた zip から、目録と DB を読む。DB の中身を返す。
    fn read_entries(tmp: &TempDir, entries: &[(&str, &[u8])]) -> Result<Vec<u8>, ReadError> {
        let zip_path = tmp.path().join("upload.zip");
        let db_path = tmp.path().join("extracted.db");
        let _ = std::fs::remove_file(&db_path);
        let mut zip = ZipWriter::new(File::create(&zip_path).expect("zip を作れるはず"));
        for (name, bytes) in entries {
            zip.start_file(*name, SimpleFileOptions::default())
                .expect("項目を足せるはず");
            zip.write_all(bytes).expect("項目を書けるはず");
        }
        zip.finish().expect("zip を閉じられるはず");
        read_manifest(&zip_path)?;
        extract_db(&zip_path, &db_path)?;
        Ok(std::fs::read(&db_path).expect("取り出した DB を読めるはず"))
    }

    /// 展開したフォルダーを圧縮し直したバックアップも読む。
    #[test]
    fn backup_zipped_again_with_its_folder_is_readable() {
        let tmp = TempDir::new("backup_zipped_again_with_its_folder");
        let manifest = serde_json::to_vec(&Manifest::now()).expect("目録を書けるはず");
        let read = |entries: &[(&str, &[u8])]| read_entries(&tmp, entries);

        for entries in [
            &[("manifest.json", manifest.as_slice()), ("weblav.db", b"db")][..],
            &[
                ("backup/", b""),
                ("backup/.DS_Store", b"x"),
                ("__MACOSX/backup/._weblav.db", b"x"),
                ("backup/manifest.json", &manifest),
                ("backup/weblav.db", b"db"),
            ],
        ] {
            assert_eq!(read(entries).expect("読めるはず"), b"db", "{entries:?}");
        }
        for entries in [
            // どちらを戻すか決められない。
            &[
                ("a/manifest.json", manifest.as_slice()),
                ("a/weblav.db", b"db"),
                ("b/manifest.json", &manifest),
                ("b/weblav.db", b"db"),
            ][..],
            &[("a/manifest.json", &manifest), ("b/weblav.db", b"db")],
            &[("a/manifest.json", &manifest), ("weblav.db", b"db")],
            &[("a/b/manifest.json", &manifest), ("a/b/weblav.db", b"db")],
        ] {
            assert!(
                matches!(read(entries), Err(ReadError::Invalid)),
                "{entries:?}"
            );
        }
    }

    #[test]
    fn migration_is_stopped_only_between_the_kept_version_and_its_target() {
        let kept = Manifest {
            schema_version: 10,
            migrating_to: Some(30),
            ..Manifest::now()
        };
        assert!(!kept.migration_stopped_at(10), "まだ何も当たっていない");
        assert!(kept.migration_stopped_at(20), "途中で止まった");
        assert!(!kept.migration_stopped_at(30), "最後まで当たった");
        assert!(!Manifest::now().migration_stopped_at(20));
    }

    #[sqlx::test(migrations = false)]
    async fn new_database_is_not_copied(pool: SqlitePool) {
        let tmp = TempDir::new("new_database_is_not_copied");
        let keep_path = tmp.path().join("kept.zip");
        keep_before_migration(&pool, &tmp.path().join("work"), &keep_path)
            .await
            .expect("何もせずに終わるはず");
        assert!(!keep_path.exists());
    }

    #[sqlx::test]
    async fn up_to_date_database_is_not_copied(pool: SqlitePool) {
        let tmp = TempDir::new("up_to_date_database_is_not_copied");
        let keep_path = tmp.path().join("kept.zip");
        keep_before_migration(&pool, &tmp.path().join("work"), &keep_path)
            .await
            .expect("何もせずに終わるはず");
        assert!(!keep_path.exists());
    }

    #[sqlx::test(migrations = false)]
    async fn copy_is_replaced_until_a_migration_is_applied_and_then_kept(pool: SqlitePool) {
        let tmp = TempDir::new("copy_is_replaced_until_a_migration_is_applied");
        let work = tmp.path().join("work");
        let keep_path = tmp.path().join("kept.zip");
        let before = version_before_latest(2);
        MIGRATOR
            .run_to(before, &pool)
            .await
            .expect("前の版の形まで上げられるはず");

        add_link(&pool, "最初").await;
        keep_before_migration(&pool, &work, &keep_path)
            .await
            .expect("写せるはず");
        assert_eq!(kept_titles(&keep_path, tmp.path()).await, ["最初"]);

        // 1つも当たらないまま前の版で使い続けた後は、新しいデータを写し直す。
        add_link(&pool, "次").await;
        keep_before_migration(&pool, &work, &keep_path)
            .await
            .expect("写し直せるはず");
        assert_eq!(kept_titles(&keep_path, tmp.path()).await, ["最初", "次"]);

        // 途中で止まった後に起動し直しても、更新の前の写しを途中の形で潰さない。
        MIGRATOR
            .run_to(version_before_latest(1), &pool)
            .await
            .expect("1つだけ当てられるはず");
        add_link(&pool, "途中").await;
        keep_before_migration(&pool, &work, &keep_path)
            .await
            .expect("前の写しを残して終わるはず");
        assert_eq!(kept_titles(&keep_path, tmp.path()).await, ["最初", "次"]);
        let manifest = read_manifest(&keep_path).expect("写しの目録を読めるはず");
        assert_eq!(manifest.schema_version, before);
        assert_eq!(manifest.migrating_to, Some(crate::db::schema_version()));
    }

    /// 前の写しを確かめられないときは、上書きせずに失敗する。壊れた写しなら、写し直す。
    #[sqlx::test(migrations = false)]
    async fn unreadable_copy_stops_the_update_but_a_broken_one_is_replaced(pool: SqlitePool) {
        let tmp = TempDir::new("unreadable_copy_stops_the_update");
        let work = tmp.path().join("work");
        let keep_path = tmp.path().join("kept.zip");
        MIGRATOR
            .run_to(version_before_latest(1), &pool)
            .await
            .expect("前の版の形まで上げられるはず");

        keep_before_migration(&pool, &work, &keep_path)
            .await
            .expect("写せるはず");
        let kept = std::fs::read(&keep_path).expect("写しを読めるはず");

        // 読めないが置き換えはできる状態にする。写しを確かめずに進むと、ここで上書きされる。
        {
            #[cfg(unix)]
            let _locked = crate::test_support::Unreadable::new(keep_path.clone());
            #[cfg(windows)]
            let _locked = {
                use std::os::windows::fs::OpenOptionsExt;
                const FILE_SHARE_DELETE: u32 = 0x4;
                File::options()
                    .read(true)
                    .share_mode(FILE_SHARE_DELETE)
                    .open(&keep_path)
                    .expect("写しを開けるはず")
            };
            keep_before_migration(&pool, &work, &keep_path)
                .await
                .expect_err("確かめられない写しは上書きしないはず");
        }
        assert_eq!(std::fs::read(&keep_path).expect("写しを読めるはず"), kept);

        std::fs::write(&keep_path, b"broken").expect("壊れた写しを置けるはず");
        keep_before_migration(&pool, &work, &keep_path)
            .await
            .expect("写し直せるはず");
        read_manifest(&keep_path).expect("写し直したものを読めるはず");
    }

    #[cfg(unix)]
    #[sqlx::test(migrations = false)]
    async fn copy_is_readable_only_by_its_owner(pool: SqlitePool) {
        use std::os::unix::fs::PermissionsExt;

        let tmp = TempDir::new("copy_is_readable_only_by_its_owner");
        let keep_path = tmp.path().join("kept.zip");
        MIGRATOR
            .run_to(version_before_latest(1), &pool)
            .await
            .expect("前の版の形まで上げられるはず");
        keep_before_migration(&pool, &tmp.path().join("work"), &keep_path)
            .await
            .expect("写せるはず");
        let mode = std::fs::metadata(&keep_path)
            .expect("属性を読めるはず")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "{mode:o}");
    }
}
