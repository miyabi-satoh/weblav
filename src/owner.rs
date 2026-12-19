//! このコンピューターのユーザーと、アプリウィンドウ専用の使い切り鍵。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sqlx::SqlitePool;

/// アプリのウィンドウでの認証に必要な情報（docs/access.md「このコンピューターのユーザー」）。
#[derive(Clone)]
pub struct OwnerMode {
    /// 初回作成時に使う OS のログイン名。
    pub os_name: String,
    /// ウィンドウとサーバーが共有する使い切り鍵。
    pub keys: Arc<WindowKeys>,
    /// ウィンドウを前に出すよう、トレイに伝える。伝えられなければ `false`。
    /// 引数は、デスクトップから受け取った印 (→ `api::app_window`)。
    pub show_window: ShowWindow,
}

/// `OwnerMode::show_window` の形。
pub type ShowWindow = Arc<dyn Fn(Option<String>) -> bool + Send + Sync>;

/// ウィンドウからのログインを認める短命の鍵（docs/access.md「このコンピューターのユーザー」）。
#[derive(Default)]
pub struct WindowKeys(Mutex<HashMap<String, Instant>>);

impl WindowKeys {
    /// 一度だけ使える鍵を発行する。
    pub fn issue(&self) -> Result<String, getrandom::Error> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes)?;
        let key = crate::api::hex_encode(&bytes);
        let now = Instant::now();
        let mut keys = self.0.lock().expect("window keys poisoned");
        keys.retain(|_, expires| *expires > now);
        if keys.len() >= 32
            && let Some(oldest) = keys
                .iter()
                .min_by_key(|(_, expires)| *expires)
                .map(|(key, _)| key.clone())
        {
            keys.remove(&oldest);
        }
        keys.insert(key.clone(), now + Duration::from_secs(60));
        Ok(key)
    }

    /// 期限内の鍵を使い切る。
    pub fn consume(&self, key: &str) -> bool {
        self.0
            .lock()
            .expect("window keys poisoned")
            .remove(key)
            .is_some_and(|expires| expires > Instant::now())
    }
}

async fn owner_exists(pool: &SqlitePool) -> Result<bool, sqlx::Error> {
    Ok(
        sqlx::query_scalar!("SELECT id FROM users WHERE is_owner = 1")
            .fetch_optional(pool)
            .await?
            .is_some(),
    )
}

/// 管理者がちょうど1人なら、その人をこのコンピューターのユーザーにする。したときは true を返す。
///
/// セットアップで管理者を作っていた版から更新したときと、その版のバックアップから戻したときのため。名前・パスワード・
/// 作成したコンテンツをそのまま使い続けられる。2人以上いるときは、どの人かを決められないので選ばない。
async fn adopt_only_admin(pool: &SqlitePool) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!(
        "UPDATE users SET is_owner = 1 WHERE role = 'admin' AND (SELECT COUNT(*) FROM users WHERE role = 'admin') = 1"
    )
    .execute(pool)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// このコンピューターのユーザーがいなければ決め、決めたときは true を返す
/// (→ docs/access.md「このコンピューターのユーザー」)。呼び出し側は `users_write_lock` を持つこと。
pub async fn ensure_owner_account(pool: &SqlitePool, os_name: &str) -> Result<bool, sqlx::Error> {
    if owner_exists(pool).await? {
        return Ok(false);
    }
    if adopt_only_admin(pool).await? {
        tracing::info!("the only administrator became the user of this computer");
        return Ok(true);
    }
    let valid = crate::api::validate::trimmed_non_empty(os_name, "username is required");
    let base = if valid.is_ok_and(|name| name == os_name) {
        os_name
    } else {
        "owner"
    };
    let mut suffix = 1_u64;
    loop {
        let name = if suffix == 1 {
            base.to_owned()
        } else {
            format!("{base}-{suffix}")
        };
        match sqlx::query!(
            "INSERT INTO users (username, password_hash, role, is_owner) VALUES (?, '', 'admin', 1)",
            name
        )
        .execute(pool)
        .await
        {
            Ok(_) => return Ok(true),
            // 一意の制約は、名前の重なりのほかに「このコンピューターのユーザーは1つ」にも当たる。
            // 後者なら、ほかが先に作ったので作らずに終える (名前を変えて試し続けない)。
            Err(sqlx::Error::Database(err)) if err.is_unique_violation() => {
                if owner_exists(pool).await? {
                    return Ok(false);
                }
                suffix += 1;
            }
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[sqlx::test]
    async fn owner_is_created_once_and_keeps_its_name(pool: SqlitePool) {
        assert!(
            ensure_owner_account(&pool, "alice")
                .await
                .expect("本人のアカウントを作れるはず")
        );
        assert!(
            !ensure_owner_account(&pool, "bob")
                .await
                .expect("本人のアカウントを保てるはず")
        );
        let row =
            sqlx::query!("SELECT username, password_hash, role FROM users WHERE is_owner = 1")
                .fetch_one(&pool)
                .await
                .expect("本人のアカウントがあるはず");
        assert_eq!(
            (
                row.username.as_str(),
                row.password_hash.as_str(),
                row.role.as_str()
            ),
            ("alice", "", "admin")
        );
    }

    #[sqlx::test]
    async fn owner_uses_suffix_for_case_insensitive_name_clash(pool: SqlitePool) {
        sqlx::query!("INSERT INTO users (username, password_hash) VALUES ('Alice', 'hash')")
            .execute(&pool)
            .await
            .expect("既存ユーザーを作れるはず");
        ensure_owner_account(&pool, "alice")
            .await
            .expect("本人のアカウントを作れるはず");
        let name = sqlx::query_scalar!("SELECT username FROM users WHERE is_owner = 1")
            .fetch_one(&pool)
            .await
            .expect("本人のアカウントがあるはず");
        assert_eq!(name, "alice-2");
    }

    async fn insert_admin(pool: &SqlitePool, name: &str) {
        sqlx::query(
            "INSERT INTO users (username, password_hash, role) VALUES (?, 'hash', 'admin')",
        )
        .bind(name)
        .execute(pool)
        .await
        .expect("管理者を作れるはず");
    }

    /// セットアップで管理者を作っていた版から更新したとき、同じ人のまま使い続けられる。
    #[sqlx::test]
    async fn the_only_admin_becomes_the_owner_and_keeps_the_password(pool: SqlitePool) {
        insert_admin(&pool, "admin").await;
        sqlx::query!("INSERT INTO users (username, password_hash) VALUES ('child', 'hash')")
            .execute(&pool)
            .await
            .expect("ユーザーを作れるはず");
        assert!(
            ensure_owner_account(&pool, "alice")
                .await
                .expect("管理者を本人にできるはず")
        );
        let row = sqlx::query!("SELECT username, password_hash FROM users WHERE is_owner = 1")
            .fetch_one(&pool)
            .await
            .expect("本人のアカウントがあるはず");
        assert_eq!(
            (row.username.as_str(), row.password_hash.as_str()),
            ("admin", "hash")
        );
        let count = sqlx::query_scalar!("SELECT COUNT(*) FROM users")
            .fetch_one(&pool)
            .await
            .expect("数えられるはず");
        assert_eq!(count, 2);
    }

    #[sqlx::test]
    async fn the_owner_is_created_next_to_several_admins(pool: SqlitePool) {
        insert_admin(&pool, "admin").await;
        insert_admin(&pool, "second").await;
        ensure_owner_account(&pool, "alice")
            .await
            .expect("本人のアカウントを作れるはず");
        let names = sqlx::query_scalar!("SELECT username FROM users WHERE is_owner = 1")
            .fetch_all(&pool)
            .await
            .expect("読めるはず");
        assert_eq!(names, ["alice"]);
    }

    #[sqlx::test]
    async fn invalid_os_name_uses_owner_as_the_base(pool: SqlitePool) {
        sqlx::query!("INSERT INTO users (username, password_hash) VALUES ('owner', 'hash')")
            .execute(&pool)
            .await
            .expect("既存ユーザーを作れるはず");
        ensure_owner_account(&pool, "   ")
            .await
            .expect("owner を作れるはず");
        let name = sqlx::query_scalar!("SELECT username FROM users WHERE is_owner = 1")
            .fetch_one(&pool)
            .await
            .expect("owner があるはず");
        assert_eq!(name, "owner-2");
    }

    #[test]
    fn keys_are_single_use_and_expire() {
        let keys = WindowKeys::default();
        let key = keys.issue().expect("鍵を発行できるはず");
        assert!(keys.consume(&key));
        assert!(!keys.consume(&key));
        keys.0
            .lock()
            .expect("鍵を取得できるはず")
            .insert("expired".into(), Instant::now());
        assert!(!keys.consume("expired"));
    }
}
