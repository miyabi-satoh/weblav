//! セッションCookieの署名鍵の解決と `SessionManagerLayer` の組み立て。

use std::path::{Path, PathBuf};

use axum::extract::{Request, State};
use axum::http::{HeaderValue, header};
use axum::middleware::Next;
use axum::response::Response;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use tower_sessions::service::SignedCookie;
use tower_sessions::session::{Id, Record};
use tower_sessions::session_store;
use tower_sessions::{Expiry, Session, SessionManagerLayer, SessionStore, cookie::Key};
use tower_sessions_sqlx_store::SqliteStore;

use crate::api::server_settings::RunningSettings;
use crate::config::{SessionConfig, create_owner_only_dir, replace_owner_only_file};

const KEY_LEN: usize = 64;

/// セッションの Cookie の名前。
const SESSION_COOKIE_NAME: &str = "weblav_session";

pub type SessionLayer = SessionManagerLayer<Store, SignedCookie>;

/// `SqliteStore` を包み、消したセッションを書き戻させない。
///
/// ADR: `with_always_save` なので、ログインしている要求は応答を返すたびにセッションを保存し直す。
/// `SqliteStore::save` は行が無ければ作るので、ログアウトやリストアで消した後に、その前から続いていた要求が
/// 終わると、消したセッションが生き返る。tower-sessions は新しいセッションを `create` で作り、
/// `save` は既にある id にしか呼ばないので、`save` は行があるときだけ書き換える。
///
/// ADR: 保存してある世代 (`auth::SESSION_GENERATION_KEY`) より古い世代の記録は、中身を書き戻さず期限だけ延ばす。
/// セッションは要求ごとに丸ごと読んで丸ごと書き戻すので、長い要求 (大きなアップロード) の間に別のタブで
/// パスワードを変えると、長い要求の応答が古い世代を書き戻し、次の要求でログアウトされるため。世代は上がるだけで、
/// 上げた要求が確かめた印も一緒に書くので、新しい世代の中身を残せば足りる。読んでから書くまでの間の行き違いは残る。
#[derive(Debug, Clone)]
pub struct Store {
    inner: SqliteStore,
    pool: sqlx::SqlitePool,
}

impl Store {
    pub fn new(pool: sqlx::SqlitePool) -> Self {
        Self {
            inner: SqliteStore::new(pool.clone()),
            pool,
        }
    }

    pub async fn migrate(&self) -> sqlx::Result<()> {
        self.inner.migrate().await
    }
}

#[async_trait::async_trait]
impl SessionStore for Store {
    async fn create(&self, record: &mut Record) -> session_store::Result<()> {
        self.inner.create(record).await
    }

    /// 表と列の形と、`data` の符号化 (MessagePack) は `SqliteStore` に揃える。
    /// 表は `migrations/` でなく `SqliteStore::migrate` が起動のときに作るので、この SQL は検査マクロを使えない。
    async fn save(&self, record: &Record) -> session_store::Result<()> {
        let data = rmp_serde::to_vec(record)
            .map_err(|err| session_store::Error::Encode(err.to_string()))?;
        let stored: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT data FROM tower_sessions WHERE id = ?")
                .bind(record.id.to_string())
                .fetch_optional(&self.pool)
                .await
                .map_err(|err| session_store::Error::Backend(err.to_string()))?;
        let stored_generation = stored
            .and_then(|stored| rmp_serde::from_slice::<Record>(&stored).ok())
            .and_then(|stored| generation(&stored));
        // 両方に世代があるときだけ比べる。世代の無い記録 (ログインしていない) は、これまでどおり書く。
        if matches!((stored_generation, generation(record)), (Some(stored), Some(current)) if stored > current)
        {
            sqlx::query("UPDATE tower_sessions SET expiry_date = ? WHERE id = ?")
                .bind(record.expiry_date)
                .bind(record.id.to_string())
                .execute(&self.pool)
                .await
                .map_err(|err| session_store::Error::Backend(err.to_string()))?;
            return Ok(());
        }
        sqlx::query("UPDATE tower_sessions SET data = ?, expiry_date = ? WHERE id = ?")
            .bind(data)
            .bind(record.expiry_date)
            .bind(record.id.to_string())
            .execute(&self.pool)
            .await
            .map_err(|err| session_store::Error::Backend(err.to_string()))?;
        Ok(())
    }

    async fn load(&self, session_id: &Id) -> session_store::Result<Option<Record>> {
        self.inner.load(session_id).await
    }

    async fn delete(&self, session_id: &Id) -> session_store::Result<()> {
        self.inner.delete(session_id).await
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to decode session.secret (must be base64)")]
    Decode(#[source] base64::DecodeError),
    #[error("invalid session key length ({0} bytes, expected 64)")]
    InvalidLength(usize),
    #[error("failed to read/write session key file: {path}")]
    KeyFile {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// セッションの署名鍵を解決する。
///
/// - `config.secret` が空でなければ、base64デコードしてそのまま使う(64バイト必須)。
/// - 空なら `key_path` を読み書きして自動生成・永続化する(初回起動時に無設定でも動くように)。
///   永続化されたランダム64バイトの鍵は運用者が手で用意するsecretより弱くないため、
///   bind先に関わらず自動生成でよい。`secret` は複数インスタンスで鍵を共有したい場合などの
///   オプションとする。
pub fn resolve_key(config: &SessionConfig, key_path: &Path) -> Result<Key, Error> {
    if !config.secret.is_empty() {
        let bytes = STANDARD.decode(&config.secret).map_err(Error::Decode)?;
        if bytes.len() != KEY_LEN {
            return Err(Error::InvalidLength(bytes.len()));
        }
        return Ok(Key::from(&bytes));
    }

    load_or_generate_key(key_path)
}

fn load_or_generate_key(path: &Path) -> Result<Key, Error> {
    match std::fs::read(path) {
        Ok(bytes) if bytes.len() == KEY_LEN => Ok(Key::from(&bytes)),
        Ok(bytes) => Err(Error::InvalidLength(bytes.len())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => generate_and_persist_key(path),
        Err(source) => Err(Error::KeyFile {
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn generate_and_persist_key(path: &Path) -> Result<Key, Error> {
    let key = Key::generate();

    if let Some(parent) = path.parent() {
        create_owner_only_dir(parent).map_err(|source| Error::KeyFile {
            path: path.to_path_buf(),
            source,
        })?;
    }

    // 中途半端な(短い)ファイルが残ると、次回起動時に `Key::from` が長さ不足でパニックする恐れがあるため、
    // 一時ファイルに書いてから置き換える。
    replace_owner_only_file(&path.with_extension("tmp"), path, key.master(), false).map_err(
        |source| Error::KeyFile {
            path: path.to_path_buf(),
            source,
        },
    )?;

    Ok(key)
}

/// `expiry_days = 0` (期限なし) のときの日数。100年。サーバーの記録が実質消えない長さにする。
/// Cookie はブラウザーが上限 (RFC 6265bis で 400 日) に縮めるが、`with_always_save` で使うたびに延びる。
const NO_EXPIRY_DAYS: i64 = 36500;

/// 設定の日数を、最後に使ってからの期間に直す。
fn lifetime(expiry_days: i64) -> time::Duration {
    time::Duration::days(match expiry_days {
        0 => NO_EXPIRY_DAYS,
        days => days,
    })
}

fn expiry(expiry_days: i64) -> Expiry {
    Expiry::OnInactivity(lifetime(expiry_days))
}

/// 応答のときに保存するセッションと Cookie の期限を、今の設定の日数にする。`layer` の内側に掛ける。
/// `SessionManagerLayer` の期限は組み立てたときに決まり、動いている間に変えられないため。
pub async fn apply_running_expiry(
    State(settings): State<RunningSettings>,
    session: Session,
    request: Request,
    next: Next,
) -> Response {
    let response = next.run(request).await;
    session.set_expiry(Some(expiry(settings.session_expiry_days())));
    response
}

/// 設定の日数を変えたときに、今あるセッションの期限を、最後に使ってから新しい日数に直す。
///
/// 短くしたときに直さないと、もう使っていない端末のログインが、前の日数 (期限なしなら100年) のまま残る。
/// 最後に使った日時は残していないので、期限から前の日数を引いて求める。長くしたときも直すのは、直さない行があると、
/// 次に短くしたときに引きすぎて、使っている端末まで切れるため。
/// もう切れているものは、長くしても生き返らせない。
pub async fn change_expiry(
    pool: &sqlx::SqlitePool,
    from_days: i64,
    to_days: i64,
) -> sqlx::Result<()> {
    if from_days == to_days {
        return Ok(());
    }
    let now = time::OffsetDateTime::now_utc();
    // 途中で失敗したときに、一部の行だけ新しい日数にしない。
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let sessions: Vec<(String, time::OffsetDateTime)> =
        sqlx::query_as("SELECT id, expiry_date FROM tower_sessions")
            .fetch_all(&mut *tx)
            .await?;
    for (id, expiry_date) in sessions {
        if expiry_date <= now {
            continue;
        }
        sqlx::query("UPDATE tower_sessions SET expiry_date = ? WHERE id = ?")
            .bind(expiry_date - lifetime(from_days) + lifetime(to_days))
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

/// axumに載せる`SessionManagerLayer`を組み立てる。
///
/// `with_always_save` が無いと `/me` のような読み取りだけのアクセスではセッションが
/// 「更新」されず、`OnInactivity` でも実質「ログインからN日」にしかならないため付与する。
pub fn layer(store: Store, key: Key, config: &SessionConfig) -> SessionLayer {
    SessionManagerLayer::new(store)
        // 既定の名前 `id` は、同じコンピューターの別のポートで動く別のアプリと取り合う。
        // ブラウザーは Cookie をポートで分けないため (RFC 6265 8.5)。
        .with_name(SESSION_COOKIE_NAME)
        .with_secure(config.secure_cookie)
        .with_expiry(expiry(config.expiry_days))
        .with_always_save(true)
        .with_signed(key)
}

/// `secure_cookie` を有効にしていても、この PC の中からの要求には、`Secure` の付かないログインの Cookie を返す。
///
/// アプリのウィンドウは HTTP の `localhost` を開く。Edge・Chrome は `localhost` を例外にして `Secure` の Cookie を
/// 受け取るが、macOS と Linux の WebKit は受け取らず、ウィンドウからログインできなくなるため。この PC の中で
/// 完結する通信なので、`Secure` が無くてもネットワークには流れない (→ docs/architecture.md「LAN からの到達性」)。
pub async fn allow_plain_http_on_this_computer(request: Request, next: Next) -> Response {
    let local = crate::api::local::is_local(request.uri(), request.headers(), request.extensions());
    let mut response = next.run(request).await;
    if local {
        let cookies: Vec<HeaderValue> = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(without_secure)
            .collect();
        response.headers_mut().remove(header::SET_COOKIE);
        for cookie in cookies {
            response.headers_mut().append(header::SET_COOKIE, cookie);
        }
    }
    response
}

/// ログインの Cookie なら、`Secure` を外す。
fn without_secure(cookie: &HeaderValue) -> HeaderValue {
    let Ok(text) = cookie.to_str() else {
        return cookie.clone();
    };
    if !text
        .strip_prefix(SESSION_COOKIE_NAME)
        .is_some_and(|rest| rest.starts_with('='))
    {
        return cookie.clone();
    }
    let plain = text
        .split(';')
        .filter(|part| !part.trim().eq_ignore_ascii_case("secure"))
        .collect::<Vec<_>>()
        .join(";");
    HeaderValue::from_str(&plain).unwrap_or_else(|_| cookie.clone())
}

/// 記録の中のセッションの世代。ログインしていない記録には無い。
fn generation(record: &Record) -> Option<i64> {
    record
        .data
        .get(crate::auth::SESSION_GENERATION_KEY)
        .and_then(serde_json::Value::as_i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn only_the_login_cookie_loses_secure() {
        for (cookie, expected) in [
            (
                "weblav_session=a%3Db; HttpOnly; SameSite=Strict; Secure; Path=/; Max-Age=5",
                "weblav_session=a%3Db; HttpOnly; SameSite=Strict; Path=/; Max-Age=5",
            ),
            ("weblav_session=secure; secure", "weblav_session=secure"),
            ("weblav_session_x=1; Secure", "weblav_session_x=1; Secure"),
            ("other=1; Secure", "other=1; Secure"),
        ] {
            assert_eq!(
                without_secure(&HeaderValue::from_static(cookie)),
                expected,
                "{cookie}"
            );
        }
    }

    async fn store(pool: sqlx::SqlitePool) -> Store {
        let store = Store::new(pool);
        store.migrate().await.expect("セッションの表を作れなかった");
        store
    }

    fn record() -> Record {
        Record {
            id: Id::default(),
            data: Default::default(),
            expiry_date: time::OffsetDateTime::now_utc() + time::Duration::hours(1),
        }
    }

    /// ログアウトやリストアで消した後に、その前から続いていた要求が応答のときに保存し直しても残らない。
    #[sqlx::test]
    async fn deleted_session_is_not_brought_back_by_save(pool: sqlx::SqlitePool) {
        let store = store(pool).await;
        let mut record = record();
        store.create(&mut record).await.expect("作れなかった");
        store.delete(&record.id).await.expect("消せなかった");

        store.save(&record).await.expect("保存できなかった");

        assert!(
            store
                .load(&record.id)
                .await
                .expect("読めなかった")
                .is_none()
        );
    }

    #[sqlx::test]
    async fn save_updates_an_existing_session(pool: sqlx::SqlitePool) {
        let store = store(pool).await;
        let mut record = record();
        store.create(&mut record).await.expect("作れなかった");
        record
            .data
            .insert("user_id".to_string(), serde_json::json!(7));

        store.save(&record).await.expect("保存できなかった");

        let loaded = store
            .load(&record.id)
            .await
            .expect("読めなかった")
            .expect("残っているはず");
        assert_eq!(loaded.data.get("user_id"), Some(&serde_json::json!(7)));
    }

    /// パスワードを変えて世代を上げた後に、その前から続いていた要求が古い世代を書き戻しても、新しい世代が残る。
    #[sqlx::test]
    async fn save_does_not_bring_back_an_older_generation(pool: sqlx::SqlitePool) {
        let store = store(pool).await;
        let mut record = record();
        let generation_key = crate::auth::SESSION_GENERATION_KEY.to_string();
        record
            .data
            .insert(generation_key.clone(), serde_json::json!(1));
        store.create(&mut record).await.expect("作れなかった");
        let stale = record.clone();
        record
            .data
            .insert(generation_key.clone(), serde_json::json!(2));
        store.save(&record).await.expect("保存できなかった");

        store.save(&stale).await.expect("保存できなかった");

        let loaded = store
            .load(&record.id)
            .await
            .expect("読めなかった")
            .expect("残っているはず");
        assert_eq!(
            loaded.data.get(&generation_key),
            Some(&serde_json::json!(2))
        );
    }

    /// 日数を何度変えても、期限は最後に使ってから今の日数になる。長くしてから使わないまま短くしても、引きすぎない。
    #[sqlx::test]
    async fn expiry_follows_the_last_use_through_changes(pool: sqlx::SqlitePool) {
        let store = store(pool.clone()).await;
        let now = time::OffsetDateTime::now_utc();
        let mut idle = record();
        idle.expiry_date = now - time::Duration::days(20) + lifetime(30);
        store.create(&mut idle).await.expect("作れなかった");
        let mut active = record();
        active.expiry_date = now - time::Duration::days(3) + lifetime(30);
        store.create(&mut active).await.expect("作れなかった");

        for (from, to) in [(30, 0), (0, 14), (14, 30), (30, 14)] {
            change_expiry(&pool, from, to)
                .await
                .expect("期限を直せなかった");
            let alive = store.load(&idle.id).await.expect("読めなかった").is_some();
            assert_eq!(
                alive,
                (from, to) == (30, 0),
                "{from} から {to}: 14日にしたときに切れ、長くしても戻らないはず"
            );
        }

        let saved: time::OffsetDateTime =
            sqlx::query_scalar("SELECT expiry_date FROM tower_sessions WHERE id = ?")
                .bind(active.id.to_string())
                .fetch_one(&pool)
                .await
                .expect("期限を読めなかった");
        assert_eq!(saved, now + time::Duration::days(11));
    }

    fn config_with_secret(secret: &str) -> SessionConfig {
        SessionConfig {
            secret: secret.to_string(),
            ..Default::default()
        }
    }

    fn key_path(tmp: &TempDir) -> PathBuf {
        tmp.path().join("session.key")
    }

    #[test]
    fn generates_and_persists_key_on_first_call() {
        let tmp = TempDir::new("generates_and_persists_key_on_first_call");
        let config = SessionConfig::default();

        let key1 = resolve_key(&config, &key_path(&tmp)).expect("鍵を用意できるはず");
        assert!(key_path(&tmp).exists());
        assert_eq!(
            std::fs::read(key_path(&tmp))
                .expect("鍵ファイルを読めるはず")
                .len(),
            KEY_LEN
        );

        let key2 = resolve_key(&config, &key_path(&tmp)).expect("鍵を用意できるはず");
        assert_eq!(key1.master(), key2.master(), "2回目は同じ鍵を返すべき");
    }

    #[test]
    #[cfg(unix)]
    fn generated_key_file_has_owner_only_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = TempDir::new("generated_key_file_has_owner_only_permissions");
        let config = SessionConfig::default();

        resolve_key(&config, &key_path(&tmp)).expect("鍵を用意できるはず");

        let mode = std::fs::metadata(key_path(&tmp))
            .expect("属性を読めるはず")
            .permissions()
            .mode();
        // owner権限は `mode(0o600)` 指定時点のumask次第で厳密に0o600と一致しない環境も
        // あり得るため、ここでは group/other への権限が一切無いことだけを検証する
        // (owner-onlyという要件そのものはこれで十分に確認できる)。
        assert_eq!(mode & 0o077, 0, "{:o}", mode);
    }

    #[test]
    fn explicit_secret_must_be_64_bytes() {
        let tmp = TempDir::new("explicit_secret_must_be_64_bytes");
        let short = STANDARD.encode([0u8; 32]);
        let config = config_with_secret(&short);

        let err = resolve_key(&config, &key_path(&tmp)).unwrap_err();
        assert!(matches!(err, Error::InvalidLength(32)));
    }

    #[test]
    fn explicit_secret_decodes_when_valid() {
        let tmp = TempDir::new("explicit_secret_decodes_when_valid");
        let encoded = STANDARD.encode([7u8; KEY_LEN]);
        let config = config_with_secret(&encoded);

        let key = resolve_key(&config, &key_path(&tmp)).expect("鍵を用意できるはず");
        assert_eq!(key.master(), [7u8; KEY_LEN]);
        assert!(!key_path(&tmp).exists(), "明示指定時は鍵ファイルを作らない");
    }

    #[test]
    fn invalid_base64_secret_is_error() {
        let tmp = TempDir::new("invalid_base64_secret_is_error");
        let config = config_with_secret("not base64!");

        let err = resolve_key(&config, &key_path(&tmp)).unwrap_err();
        assert!(matches!(err, Error::Decode(_)));
    }
}
