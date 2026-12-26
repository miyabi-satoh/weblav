use std::path::Path;

use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

use crate::config::{AppDirs, create_owner_only_dir};
use crate::error::AppError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to connect to database")]
    Connect(#[source] sqlx::Error),
    #[error("failed to save a copy of the data before updating it")]
    KeepCopy(#[source] Box<AppError>),
    #[error("failed to run migrations")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("database operation failed")]
    Sqlx(#[from] sqlx::Error),
}

/// `path` のSQLiteファイルに接続する。ファイルが無ければ作成する。
/// WAL(Write-Ahead Logging)にしているのは、システムトレイの常駐プロセスと複数の
/// ブラウザータブなど、複数の接続が同時に読み書きし得るため
/// (デフォルトのDELETEモードだと書き込み中に読み取りがブロックされやすい)。
pub async fn connect(path: &Path) -> Result<SqlitePool, Error> {
    if let Some(parent) = path.parent() {
        create_owner_only_dir(parent).map_err(|err| Error::Connect(sqlx::Error::Io(err)))?;
    }

    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        .foreign_keys(true);

    let pool = SqlitePoolOptions::new()
        .connect_with(options)
        .await
        .map_err(Error::Connect)?;

    // 親ディレクトリを0700にしているため、他ユーザーからはそもそも辿れないが、
    // DBファイル自体(Argon2ハッシュ・セッションデータを含む)も多層防御として0600にする。
    // WAL/SHMファイルは親ディレクトリの権限で保護される想定でここでは対象外とする。
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
            tracing::warn!(%err, path = %path.display(), "failed to set database file permissions to 0600");
        }
    }

    Ok(pool)
}

/// 書き込むトランザクションを始める。
///
/// ADR: `BEGIN IMMEDIATE` で始め、最初に書き込みロックを取る。既定の `BEGIN` だと
/// 読み取りから書き込みへ移る時点でロックを取りに行き、別の書き込みと重なると
/// `busy_timeout` を待たずに `database is locked` になる (WAL でも同じ)。
/// 最初に取れば、重なっても `busy_timeout` の間は待ってから進む。
pub async fn begin_write(
    pool: &SqlitePool,
) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>, sqlx::Error> {
    pool.begin_with("BEGIN IMMEDIATE").await
}

/// この版が持つマイグレーション (`migrations/`)。
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// 未適用のマイグレーションを実行する。
pub async fn migrate(pool: &SqlitePool) -> Result<(), Error> {
    MIGRATOR.run(pool).await?;
    Ok(())
}

/// 未適用のマイグレーションがあれば、今のデータを写してから実行する (→ docs/access.md「バックアップとリストア」の「更新の前のコピー」)。
/// 利用者の DB を開く入口は、`migrate` ではなくこれを使う。
pub async fn update(pool: &SqlitePool, dirs: &AppDirs) -> Result<(), Error> {
    crate::api::backup::keep_before_migration(
        pool,
        &dirs.backup_work_dir(),
        &dirs.pre_update_backup_path(),
    )
    .await
    .map_err(|err| Error::KeepCopy(Box::new(err)))?;
    migrate(pool).await
}

/// `pool` の DB に適用済みのマイグレーションの番号。まだ一度も適用していない (できたばかりの) DB では空。
pub(crate) async fn applied_versions(pool: &SqlitePool) -> Result<Vec<i64>, sqlx::Error> {
    let has_table: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await?;
    if !has_table {
        return Ok(Vec::new());
    }
    sqlx::query_scalar("SELECT version FROM _sqlx_migrations")
        .fetch_all(pool)
        .await
}

/// この版の DB の形の版 (最後のマイグレーションの番号)。
pub fn schema_version() -> i64 {
    MIGRATOR
        .iter()
        .map(|migration| migration.version)
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    // `#[sqlx::test]` は `migrations/` を自動適用した新規DBを渡してくる。
    #[sqlx::test]
    async fn migration_creates_users_table(pool: SqlitePool) {
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'users'",
        )
        .fetch_one(&pool)
        .await
        .expect("件数を数えられるはず");
        assert_eq!(count, 1);
    }

    #[sqlx::test]
    async fn migrate_is_idempotent(pool: SqlitePool) {
        migrate(&pool)
            .await
            .expect("re-running migrate should be a no-op, not an error");
    }

    /// 今のデータを写せないときは、マイグレーションを当てずに失敗する。
    #[sqlx::test(migrations = false)]
    async fn update_does_not_migrate_when_the_copy_cannot_be_saved(pool: SqlitePool) {
        let tmp = TempDir::new("update_does_not_migrate_without_a_copy");
        let dirs = AppDirs {
            config_dir: tmp.path().to_path_buf(),
            data_dir: tmp.path().to_path_buf(),
        };
        let first = MIGRATOR
            .iter()
            .next()
            .expect("マイグレーションがあるはず")
            .version;
        MIGRATOR
            .run_to(first, &pool)
            .await
            .expect("最初の1つを当てられるはず");
        // 作業用の置き場と同じ名前のファイルがあると、写しを作れない。
        std::fs::write(dirs.backup_work_dir(), b"").expect("ファイルを書けるはず");

        let err = update(&pool, &dirs).await.expect_err("失敗するはず");
        assert!(matches!(err, Error::KeepCopy(_)), "{err}");
        assert_eq!(
            applied_versions(&pool).await.expect("番号を読めるはず"),
            [first]
        );
    }

    /// visibility に 'public' を持つ行がDBに入れられること(CHECK制約を置いていない確認)。
    #[sqlx::test]
    async fn contents_accepts_public_visibility_at_schema_level(pool: SqlitePool) {
        sqlx::query(
            "INSERT INTO contents (type, title, url, visibility)
             VALUES ('link', '公開リンク', 'https://example.com', 'public')",
        )
        .execute(&pool)
        .await
        .expect("public visibility should be storable");

        let visibility: String =
            sqlx::query_scalar("SELECT visibility FROM contents WHERE title = '公開リンク'")
                .fetch_one(&pool)
                .await
                .expect("inserted row should be readable");

        assert_eq!(visibility, "public");
    }

    /// 一覧の表示を使うフォルダーを消すと、配下のアイテム・軸・軸の値・印がすべて連鎖削除されること。
    #[sqlx::test]
    async fn deleting_archive_cascades_to_items_axes_and_values(pool: SqlitePool) {
        sqlx::query(
            "INSERT INTO contents (id, type, title, path, visibility)
             VALUES (1, 'folder', '英検 過去問', '/tmp/eiken', 'public')",
        )
        .execute(&pool)
        .await
        .expect("archive row should be storable");

        sqlx::query(
            "INSERT INTO archive_items (archive_id, rel_path)
             VALUES (1, '2024/1/grade_2/listening.mp3')",
        )
        .execute(&pool)
        .await
        .expect("item should be storable");

        sqlx::query(
            "INSERT INTO archive_axes (id, archive_id, name, source, dir_level, position)
             VALUES (10, 1, '級', 'dir_level', 3, 0)",
        )
        .execute(&pool)
        .await
        .expect("axis should be storable");

        sqlx::query(
            "INSERT INTO archive_axis_values (axis_id, raw_value, display_name, position)
             VALUES (10, 'grade_2', '2級', 0)",
        )
        .execute(&pool)
        .await
        .expect("axis value should be storable");

        sqlx::query("DELETE FROM contents WHERE id = 1")
            .execute(&pool)
            .await
            .expect("archive should be deletable");

        let items: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM archive_items")
            .fetch_one(&pool)
            .await
            .expect("count should succeed");
        let axes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM archive_axes")
            .fetch_one(&pool)
            .await
            .expect("count should succeed");
        let values: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM archive_axis_values")
            .fetch_one(&pool)
            .await
            .expect("count should succeed");

        assert_eq!((items, axes, values), (0, 0, 0));
    }

    /// 自己参照FKのCASCADE。親グループを消すと子孫まで連鎖削除される。
    /// (アプリケーション層は削除前に子をルート直下へ昇格させるため、この連鎖は最終防御)
    /// スキーマの制約だけを確かめるため、ヘルパーを通さず id を固定した生の SQL で入れる。
    #[sqlx::test]
    async fn contents_self_referencing_cascade_removes_descendants(pool: SqlitePool) {
        sqlx::query("INSERT INTO contents (id, type, title) VALUES (10, 'group', '親')")
            .execute(&pool)
            .await
            .expect("parent group should be storable");

        sqlx::query(
            "INSERT INTO contents (id, type, parent_id, title)
             VALUES (7, 'group', 10, '子')",
        )
        .execute(&pool)
        .await
        .expect("child group should be storable");

        sqlx::query(
            "INSERT INTO contents (id, type, parent_id, title, url)
             VALUES (3, 'link', 7, '孫', 'https://example.com')",
        )
        .execute(&pool)
        .await
        .expect("grandchild link should be storable");

        sqlx::query("DELETE FROM contents WHERE id = 10")
            .execute(&pool)
            .await
            .expect("parent should be deletable");

        let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM contents")
            .fetch_one(&pool)
            .await
            .expect("count should succeed");

        assert_eq!(remaining, 0);
    }

    #[tokio::test]
    async fn connect_creates_parent_dir_and_file() {
        let tmp = TempDir::new("connect_creates_parent_dir_and_file");
        let path = tmp.path().join("nested").join("test.db");

        let pool = connect(&path).await.expect("connect should succeed");
        migrate(&pool).await.expect("migrate should succeed");
        pool.close().await;

        assert!(path.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn connect_restricts_dir_and_file_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = TempDir::new("connect_restricts_dir_and_file_permissions");
        let path = tmp.path().join("nested").join("test.db");

        let pool = connect(&path).await.expect("connect should succeed");
        pool.close().await;

        let dir_mode = std::fs::metadata(path.parent().expect("親フォルダーがあるはず"))
            .expect("属性を読めるはず")
            .permissions()
            .mode();
        assert_eq!(dir_mode & 0o777, 0o700, "{:o}", dir_mode);

        let file_mode = std::fs::metadata(&path)
            .expect("属性を読めるはず")
            .permissions()
            .mode();
        assert_eq!(file_mode & 0o777, 0o600, "{:o}", file_mode);
    }
}
