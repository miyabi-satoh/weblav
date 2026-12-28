//! テストの実行ファイルが開く SQLite の接続を、ディスクに書き終わるのを待たない設定にする。
//!
//! `#[sqlx::test]` はテストごとに DB のファイルを作ってマイグレーションを当てるので、統合テストの全体で5万回近く、
//! 書いた内容がディスクに届くのを待つ。遅い機械では、統合テストの時間のほとんどがこの待ちになる。
//! 待たないと困るのは、電源が落ちたときに DB が壊れることだけで、テストの DB は使い捨てなので困らない。
//!
//! lib クレートと統合テスト (`tests/api/main.rs`) が、`test_support.rs` と同じく `#[path]` で読み込む。

use std::ffi::{CStr, c_char, c_int};
use std::ptr;

use libsqlite3_sys::{
    SQLITE_OK, sqlite3, sqlite3_api_routines, sqlite3_auto_extension, sqlite3_busy_timeout,
    sqlite3_exec,
};

/// ADR: `main` より前に登録する。`#[sqlx::test]` はテストの関数を呼ぶ前に DB を作るので、テストの中からでは間に合わず、
/// 接続の設定を渡す口もない。ビルドの設定 (`SQLITE_DEFAULT_SYNCHRONOUS`) で変えると、配る版の SQLite まで変わる。
#[ctor::ctor(unsafe)]
fn skip_disk_syncs() {
    // SAFETY: 登録する関数は、SQLite が決めた形 (`sqlite3_auto_extension` の引数) のもの。
    let result = unsafe { sqlite3_auto_extension(Some(on_open)) };
    assert_eq!(result, SQLITE_OK, "接続を開くときの処理を登録できなかった");
}

/// SQLite が、接続を開くたびに呼ぶ。
///
/// 設定できないことがある (DB でないファイルを開くテストなど)。設定できなくても、待つだけで結果は変わらないので、
/// 開くこと自体は成功させる。
unsafe extern "C" fn on_open(
    db: *mut sqlite3,
    _error: *mut *mut c_char,
    _api: *const sqlite3_api_routines,
) -> c_int {
    // SAFETY: `db` は SQLite が今開いた接続で、この関数が戻るまで有効。
    let exec = |sql: &CStr| unsafe {
        sqlite3_exec(db, sql.as_ptr(), None, ptr::null_mut(), ptr::null_mut())
    };
    // この設定は DB のファイルを読むので、ほかの接続が書いている間はロックが空くのを待つ。
    // 待ち時間は、開いた後に sqlx が自分の値で上書きする。
    // SAFETY: 同上。
    unsafe { sqlite3_busy_timeout(db, 5000) };
    if exec(c"PRAGMA synchronous = OFF") != SQLITE_OK {
        // 接続に残った失敗は、開いた結果として返されてしまう。空の SQL を流すと消える。
        exec(c"");
    }
    SQLITE_OK
}

#[cfg(test)]
mod tests {
    use sqlx::sqlite::SqliteConnectOptions;
    use sqlx::{Connection, SqliteConnection, SqlitePool};

    #[sqlx::test]
    async fn connections_in_tests_do_not_wait_for_the_disk(pool: SqlitePool) {
        let synchronous: i64 = sqlx::query_scalar("PRAGMA synchronous")
            .fetch_one(&pool)
            .await
            .expect("synchronous を読めなかった");
        assert_eq!(synchronous, 0);
    }

    #[tokio::test]
    async fn files_that_are_not_databases_still_open() {
        let dir = crate::test_support::project_temp_dir("test-sqlite", "not-a-database");
        let path = dir.path().join("broken.db");
        std::fs::write(&path, [b'x'; 4096]).expect("ファイルを書けなかった");
        let options = SqliteConnectOptions::new().filename(&path);
        let mut connection = SqliteConnection::connect_with(&options)
            .await
            .expect("開くだけなら失敗しないはず");
        sqlx::query("SELECT * FROM sqlite_master")
            .execute(&mut connection)
            .await
            .expect_err("DB でないので、読むと失敗するはず");
        // 開いたままだと、Windows で一時フォルダーを消せない。
        connection.close().await.expect("閉じられなかった");
    }
}
