//! このコンピューターのアカウントと、アプリウィンドウ専用の使い切り鍵。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sqlx::SqlitePool;

/// macOS のアプリ内認証に必要な情報（docs/access.md「このコンピューターのアカウント (macOS)」）。
#[derive(Clone)]
pub struct OwnerMode {
    /// 初回作成時に使う OS のログイン名。
    pub os_name: String,
    /// ウィンドウとサーバーが共有する使い切り鍵。
    pub keys: Arc<WindowKeys>,
    /// この起動でアカウントを作成したか。
    pub created_on_startup: Arc<std::sync::atomic::AtomicBool>,
}

/// ウィンドウからのログインを認める短命の鍵（docs/access.md「このコンピューターのアカウント (macOS)」）。
#[derive(Default)]
pub struct WindowKeys(Mutex<HashMap<String, Instant>>);

impl WindowKeys {
    /// 一度だけ使える鍵を発行する。
    pub fn issue(&self) -> Result<String, getrandom::Error> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes)?;
        let key: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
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

/// このコンピューターのアカウントが無ければ作り、作ったときは true を返す
/// (→ docs/access.md「このコンピューターのアカウント (macOS)」)。呼び出し側は `users_write_lock` を持つこと。
pub async fn ensure_owner_account(pool: &SqlitePool, os_name: &str) -> Result<bool, sqlx::Error> {
    if sqlx::query_scalar!("SELECT id FROM users WHERE is_owner = 1")
        .fetch_optional(pool)
        .await?
        .is_some()
    {
        return Ok(false);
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
            // 一意の制約は、名前の重なりのほかに「このコンピューターのアカウントは1つ」にも当たる。
            // 後者なら、ほかが先に作ったので作らずに終える (名前を変えて試し続けない)。
            Err(sqlx::Error::Database(err)) if err.is_unique_violation() => {
                if sqlx::query_scalar!("SELECT id FROM users WHERE is_owner = 1")
                    .fetch_optional(pool)
                    .await?
                    .is_some()
                {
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
