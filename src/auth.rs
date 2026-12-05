//! パスワードハッシュ化・検証とユーザー認証。ログインID単位のレートリミットも扱う。
//! HTTPハンドラ(login/logout/me)は `api::auth` を参照。

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use argon2::password_hash::PasswordHasher;
use argon2::{Argon2, PasswordVerifier};
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tower_sessions::Session;
use utoipa::ToSchema;

use crate::error::AppError;
use crate::state::AppState;

/// ユーザーの権限。管理者向け機能(コンテンツ管理等)の土台。
/// `sqlx::Type` により `users.role` の TEXT カラム(`'admin'`/`'user'`)と相互変換する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(rename_all = "lowercase")]
pub enum Role {
    Admin,
    User,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to hash password")]
    Hash(#[source] argon2::password_hash::Error),
    #[error("failed to verify password hash")]
    Verify(#[source] argon2::password_hash::Error),
    /// セッションストア(DB)側のエラー。クライアント起因ではないので5xxとして扱う
    /// (`AppError::Internal`経由)。「未ログイン」の401とは明確に区別する。
    #[error("session operation failed")]
    Session(#[from] tower_sessions::session::Error),
    /// `SessionManagerLayer`が掛かっていないルートで`Session`を抽出しようとした場合。
    /// 実際には到達しないはず(常にレイヤーを掛けているため)だが、抽出失敗として
    /// 型で表現しておく。
    #[error("session layer is not configured: {0}")]
    MissingSessionLayer(&'static str),
    /// パスワード検証(`spawn_blocking`)タスクの実行に失敗した場合(panic等)。
    #[error("authentication task failed")]
    Join(#[from] tokio::task::JoinError),
    #[error("failed to generate random bytes")]
    Random(#[source] getrandom::Error),
}

/// 新しいパスワードの下限 (文字数) の既定。最初のセットアップはこの値で固定する
/// (→ docs/access.md「パスワードの下限」)。下限を持つ類似のアプリの多くと同じ値。
/// サイトの設定の既定 (`site_settings.password_min_length`) もこれに揃える。
pub const DEFAULT_PASSWORD_MIN_LENGTH: u32 = 8;

#[derive(Debug, thiserror::Error)]
pub enum CreateUserError {
    /// 大文字小文字だけが違う名前も、同じ名前として扱う (`users_username_nocase`)。
    #[error("username already exists")]
    UsernameTaken(String),
    #[error("database operation failed")]
    Db(#[from] sqlx::Error),
    #[error(transparent)]
    Hash(#[from] Error),
}

/// 新規作成されたユーザーの、呼び出し元が必要とする最小限の情報。
pub struct CreatedUser {
    pub id: i64,
    pub created_at: String,
    /// 作ったパスワードの指紋 (`credential_fingerprint`)。作ってそのままログインさせるとき (セットアップ) に使う。
    pub credential: String,
    /// ログインの世代 (`users.session_generation`)。作ってそのままログインさせるときに使う。
    pub session_generation: i64,
}

/// ユーザーを作成する。CLI (`--create-user`) とユーザー管理APIの両方から呼ぶ共通処理。
/// `recovery_code_hash` は、作ると同時にリカバリコードを持たせるとき (セットアップ) だけ渡す。
pub async fn create_user(
    pool: &SqlitePool,
    username: &str,
    password: &str,
    role: Role,
    recovery_code_hash: Option<&str>,
) -> Result<CreatedUser, CreateUserError> {
    let hash = hash_password_blocking(password).await?;

    let result = sqlx::query!(
        r#"INSERT INTO users (username, password_hash, role, recovery_code_hash, recovery_code_created_at)
           VALUES (?, ?, ?, ?4, CASE WHEN ?4 IS NULL THEN NULL ELSE strftime('%Y-%m-%dT%H:%M:%fZ', 'now') END)
           RETURNING id as "id!", created_at, session_generation"#,
        username,
        hash,
        role,
        recovery_code_hash
    )
    .fetch_one(pool)
    .await;

    match result {
        Ok(row) => Ok(CreatedUser {
            id: row.id,
            created_at: row.created_at,
            credential: credential_fingerprint(&hash),
            session_generation: row.session_generation,
        }),
        Err(sqlx::Error::Database(db_err)) if db_err.is_unique_violation() => {
            Err(CreateUserError::UsernameTaken(username.to_string()))
        }
        Err(err) => Err(CreateUserError::Db(err)),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RenameUserError {
    #[error("username already exists")]
    UsernameTaken(String),
    #[error("user not found")]
    NotFound,
    #[error("database operation failed")]
    Db(#[from] sqlx::Error),
}

/// ユーザー名を変える。本人の変更とユーザー管理の両方から呼ぶ共通処理。
/// セッションは user id で持つので、変えてもログインは切れない。
pub async fn rename_user(
    executor: impl sqlx::SqliteExecutor<'_>,
    id: i64,
    username: &str,
) -> Result<(), RenameUserError> {
    let result = sqlx::query!("UPDATE users SET username = ? WHERE id = ?", username, id)
        .execute(executor)
        .await;
    match result {
        Ok(done) if done.rows_affected() == 0 => Err(RenameUserError::NotFound),
        Ok(_) => Ok(()),
        Err(sqlx::Error::Database(db_err)) if db_err.is_unique_violation() => {
            Err(RenameUserError::UsernameTaken(username.to_string()))
        }
        Err(err) => Err(RenameUserError::Db(err)),
    }
}

pub fn hash_password(password: &str) -> Result<String, Error> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(Error::Hash)
}

/// `hash_password` を `spawn_blocking` に載せて実行する。
pub async fn hash_password_blocking(password: &str) -> Result<String, Error> {
    let password = password.to_string();
    tokio::task::spawn_blocking(move || hash_password(&password)).await?
}

/// パスワードを検証する。`Ok(false)` は「単に不一致」、`Err` はDB内のハッシュが壊れている
/// 等の想定外の失敗で、呼び出し側で区別できるようにしている
/// (両方を`false`にまとめると、壊れたハッシュが「パスワード不一致」として握り潰されてしまう)。
pub fn verify_password(password: &str, hash: &str) -> Result<bool, Error> {
    if !has_password(hash) {
        // パスワードが無い場合も照合に同じ程度の時間をかける。
        let _ = Argon2::default().verify_password(password.as_bytes(), DUMMY_HASH.as_str());
        return Ok(false);
    }
    match Argon2::default().verify_password(password.as_bytes(), hash) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::PasswordInvalid) => Ok(false),
        Err(err) => Err(Error::Verify(err)),
    }
}

/// 空のハッシュはパスワード未設定を表す（docs/access.md「このコンピューターのアカウント (macOS)」）。
pub fn has_password(hash: &str) -> bool {
    !hash.is_empty()
}

/// リカバリコードの字 (Crockford の base32)。紛らわしい `I`・`L`・`O`・`U` を含まない。
const RECOVERY_CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const RECOVERY_CODE_LEN: usize = 20;
const RECOVERY_CODE_GROUP: usize = 5;

/// 新しいリカバリコードを作る (→ docs/access.md「リカバリコード」)。見せる形 (5文字ずつ `-` で区切る) で返す。
pub fn generate_recovery_code() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; RECOVERY_CODE_LEN];
    getrandom::fill(&mut bytes)?;
    // 256 は 32 で割り切れるので、下位5ビットを取っても偏らない。
    let chars: Vec<char> = bytes
        .iter()
        .map(|b| RECOVERY_CODE_ALPHABET[usize::from(b & 0x1f)] as char)
        .collect();
    Ok(chars
        .chunks(RECOVERY_CODE_GROUP)
        .map(|group| group.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("-"))
}

/// 入力されたリカバリコードを、ハッシュを取る形に揃える。区切り・空白・大文字小文字・
/// 紛らわしい字 (`O`→`0`、`I`/`L`→`1`) の違いを許す。コードになりえない入力は `None`。
pub fn normalize_recovery_code(input: &str) -> Option<String> {
    let normalized: String = input
        .chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect();
    let valid = normalized.len() == RECOVERY_CODE_LEN
        && normalized
            .bytes()
            .all(|b| RECOVERY_CODE_ALPHABET.contains(&b));
    valid.then_some(normalized)
}

/// 新しいリカバリコードを作り、見せる形とハッシュを返す。ハッシュはパスワードと同じ Argon2。
pub async fn new_recovery_code() -> Result<(String, String), Error> {
    let code = generate_recovery_code().map_err(Error::Random)?;
    let normalized = normalize_recovery_code(&code).expect("generated code is valid");
    let hash = hash_password_blocking(&normalized).await?;
    Ok((code, hash))
}

/// `username` の利用者のリカバリコードを照合し、合えばその利用者の id と照合に使ったハッシュを返す。
/// ユーザーがいない・コードが無いときも、ダミーのハッシュで照合してから
/// `None` を返す (ログインと同じく、処理時間で有無を探らせないため)。
pub async fn verify_recovery_code(
    pool: &SqlitePool,
    username: &str,
    code: &str,
) -> Result<Option<(i64, String)>, AppError> {
    let row = sqlx::query!(
        r#"SELECT id as "id!", recovery_code_hash FROM users
           WHERE username = ? COLLATE NOCASE AND is_owner = 0"#,
        username
    )
    .fetch_optional(pool)
    .await?;
    // 形が合わない入力も、空文字として同じ照合を通す (必ず合わない)。
    let normalized = normalize_recovery_code(code).unwrap_or_default();
    let stored = row.and_then(|row| row.recovery_code_hash.map(|hash| (row.id, hash)));
    tokio::task::spawn_blocking(move || match stored {
        Some((id, hash)) => {
            let ok = verify_password(&normalized, &hash)?;
            Ok::<_, Error>(ok.then_some((id, hash)))
        }
        None => {
            verify_password(&normalized, &DUMMY_HASH)?;
            Ok(None)
        }
    })
    .await
    .map_err(Error::Join)?
    .map_err(AppError::from)
}

/// ユーザーが存在しない場合でも、存在する場合とほぼ同じ処理時間になるように
/// 検証だけは必ず行う(タイミングでユーザー名の有無を推測されないようにするため)。
/// 起動のたびに(実際に使われるArgon2のパラメータで)生成するため、パラメータの既定値が
/// 変わっても実ハッシュと同コストであることが保証される。このハッシュ自体でログインが
/// 成立することはない(対応する平文パスワードを知らないため)。
static DUMMY_HASH: LazyLock<String> = LazyLock::new(|| {
    hash_password("dummy-password-for-timing-safety").expect("failed to hash dummy password")
});

pub const SESSION_USER_ID_KEY: &str = "user_id";
/// ウィンドウ専用のログインを示すセッションのキー（docs/access.md「このコンピューターのアカウント (macOS)」）。
pub const SESSION_WINDOW_KEY: &str = "window";

/// 最後にパスワードを確かめた記録 (→ docs/access.md「操作の前のパスワードの確認」)。ログインでも入る。
const SESSION_PASSWORD_CONFIRMATION_KEY: &str = "password_confirmation";

/// ログインしたときの利用者の世代 (`users.session_generation`)。パスワードが変わると
/// 世代が進み、それより前に始めたセッションは通らなくなる (→ docs/access.md「ロールと操作」)。
const SESSION_GENERATION_KEY: &str = "session_generation";

/// セッションが残した世代 (`stored`) が、利用者の今の世代と合うか。世代を残す前に始まったセッションは
/// 0 と見なす。世代の列の既定が 0 なので、パスワードを変えていない人のログインを、版を上げただけで切らないため。
fn session_generation_is_current(stored: Option<i64>, current: i64) -> bool {
    stored.unwrap_or(0) == current
}

/// ログインしたときの世代をセッションに残す。
pub async fn mark_session_generation(session: &Session, generation: i64) -> Result<(), AppError> {
    session
        .insert(SESSION_GENERATION_KEY, generation)
        .await
        .map_err(Error::Session)?;
    Ok(())
}

/// パスワードを確かめてから、聞き直さずに通す長さ。続けて直す1回の作業 (数分) に足り、
/// 教室の共有 PC で席を立った隙に使われる時間は短くしたいため 10 分にした。
/// GitHub の sudo mode (2 時間) は自分専用の端末を前提にした長さなので採らない。
pub const PASSWORD_CONFIRMATION_WINDOW: Duration = Duration::from_secs(10 * 60);

/// セッションに残す、パスワードを確かめた記録。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct PasswordConfirmation {
    /// 確かめた時刻 (UNIX 秒)。
    at: i64,
    /// 確かめたときのパスワードの指紋 (`credential_fingerprint`)。ほかの端末での変更などでパスワードが
    /// 変わった後は、古いパスワードで確かめたセッションを通さないために比べる。
    credential: String,
}

/// パスワードのハッシュの指紋。ハッシュは塩ごと作り直すので、同じパスワードに戻しても変わる。
/// ハッシュそのものをセッションの表に置かないよう、SHA-256 にかけて持つ。
pub fn credential_fingerprint(password_hash: &str) -> String {
    use sha2::{Digest, Sha256};
    crate::api::hex_encode(&Sha256::digest(password_hash.as_bytes()))
}

/// `confirmation` が、今のパスワード (`credential`) で `now` から見て確かめた内に入るか。
/// 時計が戻って未来の時刻になったものは、どれだけ戻ったか分からないので通さない。
fn confirmation_is_fresh(
    confirmation: Option<&PasswordConfirmation>,
    credential: &str,
    now: i64,
) -> bool {
    let Some(c) = confirmation else {
        return false;
    };
    c.credential == credential && is_within(c.at, PASSWORD_CONFIRMATION_WINDOW, now)
}

/// `at` (UNIX 秒) から `now` までが `ttl` の内か。時計が戻って `at` が未来になったものは、
/// どれだけ戻ったか分からないので通さない。セッションに残す時刻の期限の判定で共有する。
pub(crate) fn is_within(at: i64, ttl: Duration, now: i64) -> bool {
    (0..ttl.as_secs() as i64).contains(&(now - at))
}

/// 今の時刻 (UNIX 秒)。セッションに残す時刻や、期限・予定の判定に使う。
pub(crate) fn unix_now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

/// パスワードを確かめたことをセッションに残す (ログイン・確かめ直し・自分のパスワードの変更・
/// 確かめ直しが要る操作の前の延長)。`credential` は今のパスワードの指紋。
pub async fn mark_password_confirmed(session: &Session, credential: &str) -> Result<(), AppError> {
    let confirmation = PasswordConfirmation {
        at: unix_now(),
        credential: credential.to_string(),
    };
    session
        .insert(SESSION_PASSWORD_CONFIRMATION_KEY, confirmation)
        .await
        .map_err(Error::Session)?;
    Ok(())
}

async fn password_confirmation(
    session: &Session,
) -> Result<Option<PasswordConfirmation>, AppError> {
    Ok(session
        .get(SESSION_PASSWORD_CONFIRMATION_KEY)
        .await
        .map_err(Error::Session)?)
}

/// 確かめ直しが要る操作の前に呼ぶ。今のパスワードで最後に確かめてから
/// `PASSWORD_CONFIRMATION_WINDOW` の内なら時刻を今に延ばして通し、そうでなければ
/// `PasswordConfirmationRequired` を返す。
pub async fn require_password_confirmation(
    session: &Session,
    credential: &str,
) -> Result<(), AppError> {
    let confirmation = password_confirmation(session).await?;
    if !confirmation_is_fresh(confirmation.as_ref(), credential, unix_now()) {
        return Err(AppError::PasswordConfirmationRequired);
    }
    mark_password_confirmed(session, credential).await
}

struct UserRow {
    id: i64,
    username: String,
    password_hash: String,
    role: Role,
    has_recovery_code: bool,
    session_generation: i64,
    is_owner: bool,
}

/// ユーザー名・パスワードを検証する。ユーザーが存在しない場合は `DUMMY_HASH` と照合してから
/// `None` を返す(タイミング攻撃対策)。
///
/// Argon2の検証はCPUバウンドな処理のため `spawn_blocking` で非同期ランタイムをブロック
/// しないようにする。
pub async fn authenticate(
    pool: &SqlitePool,
    username: &str,
    password: &str,
) -> Result<Option<Authenticated>, AppError> {
    // username は大文字小文字を無視して照合する(users_username_nocase インデックス側と
    // 意味を合わせるため、比較にも明示的に COLLATE NOCASE を指定する)。
    let row = sqlx::query_as!(
        UserRow,
        r#"SELECT id as "id!", username, password_hash, role as "role: Role",
                  recovery_code_hash IS NOT NULL as "has_recovery_code!: bool",
                  session_generation, is_owner as "is_owner!: bool"
           FROM users WHERE username = ? COLLATE NOCASE"#,
        username
    )
    .fetch_optional(pool)
    .await?;

    let password = password.to_string();
    tokio::task::spawn_blocking(move || verify_row(row, &password))
        .await
        .map_err(Error::Join)?
        .map_err(AppError::from)
}

/// 照合が通った利用者と、照合に使ったパスワードの指紋 (`credential_fingerprint`)。
pub struct Authenticated {
    pub user: AuthUser,
    /// ログインで確かめた記録に使う。照合の後に読み直さないのは、その間に再設定されると、
    /// 古いパスワードで入った人を新しいパスワードで確かめたことにしてしまうため。
    pub credential: String,
    /// 照合した行の世代 (`users.session_generation`)。読み直さない理由は `credential` と同じ。
    pub session_generation: i64,
}

fn verify_row(row: Option<UserRow>, password: &str) -> Result<Option<Authenticated>, Error> {
    match row {
        Some(row) => {
            let ok = verify_password(password, &row.password_hash)?;
            Ok(ok.then(|| Authenticated {
                credential: credential_fingerprint(&row.password_hash),
                session_generation: row.session_generation,
                user: AuthUser {
                    id: row.id,
                    username: row.username,
                    role: row.role,
                    has_recovery_code: row.has_recovery_code,
                    is_owner: row.is_owner,
                    has_password: has_password(&row.password_hash),
                    window_session: false,
                    session: None,
                },
            }))
        }
        None => {
            // ユーザーが存在しない場合もダミーハッシュに対して検証だけは走らせる(必ずfalseになる)。
            verify_password(password, &DUMMY_HASH)?;
            Ok(None)
        }
    }
}

/// レートリミッタが Map のキーとして追跡するユーザー名長の上限(バイト数)。
/// 制限が無いと、巨大なユーザー名を大量に送るだけでメモリを圧迫できてしまう。この長さで
/// 打ち切って集計するため、冒頭がこの長さと一致する別々のユーザー名は同じ試行回数として
/// 扱われるが、レートリミット用途では許容できるトレードオフとする。
const MAX_TRACKED_USERNAME_LEN: usize = 256;

/// UTF-8の文字境界を壊さずに `MAX_TRACKED_USERNAME_LEN` 以内に切り詰める。
pub(crate) fn truncate_username(username: &str) -> &str {
    if username.len() <= MAX_TRACKED_USERNAME_LEN {
        return username;
    }
    let mut end = MAX_TRACKED_USERNAME_LEN;
    while !username.is_char_boundary(end) {
        end -= 1;
    }
    &username[..end]
}

/// 接続元の端末ごとに、ユーザー名単位でログイン試行回数を制限する、プロセス内in-memoryなレートリミッタ。
/// Argon2の検証コストはリクエストごとに発生するため、制限が無いとパスワード総当たりだけ
/// でなくCPU枯渇DoSの余地もある。
///
/// 数えるのは端末 (接続元の IP アドレス。同じ PC のリバースプロキシ越しなら、プロキシが足した
/// `X-Forwarded-For` の値。→ `api::operations::current_client_ip`) ごと。ユーザー名だけで数えると、
/// LAN の誰かが管理者の名前で失敗し続けるだけで、本物の管理者がログインも操作の前の確認もできなくなるため。
///
/// ユーザー名単位の制限だけでは、攻撃者が毎回異なるユーザー名を送ることで際限なく
/// Argon2を実行させられる上、Mapのキーも無制限に増え続けてしまう。これを防ぐため、
/// 以下の3つを組み合わせている。
///
/// - 端末ごとに、ユーザー名によらない上限も別途課す
/// - 追跡するキーの数に上限を設け、超過時は新しいキーを拒否する
/// - 呼び出しのたびに期限切れの試行を掃除し、空になったキーはMapから削除する
///
/// 単一バイナリで自己ホストする小規模用途を想定した簡易実装であり、プロセス再起動や
/// マルチインスタンス運用をまたいだ制限は行わない。
pub struct LoginRateLimiter {
    max_attempts: u32,
    client_max_attempts: u32,
    max_tracked_ids: usize,
    window: Duration,
    attempts: Mutex<HashMap<Key, Vec<Instant>>>,
}

#[derive(Hash, Eq, PartialEq, Clone)]
enum Key {
    /// 端末ごとの、ユーザー名に依存しない試行回数を数えるためのキー。
    Client(Option<String>),
    User(Option<String>, String),
}

/// レートリミット用のユーザーキーを作る。ログイン照合(`COLLATE NOCASE`)と揃えて大文字小文字を
/// 無視するため、ASCII小文字化してから使う(`NOCASE`自体もASCII範囲のみを無視する仕様)。
/// これが無いと `alice`/`Alice`/`ALICE` がそれぞれ別バケットとして扱われ、ユーザー単位の
/// 試行回数制限が大文字小文字を変えるだけで回避できてしまう。
fn rate_limit_key(client: Option<&str>, username: &str) -> Key {
    Key::User(
        client.map(str::to_string),
        truncate_username(username).to_ascii_lowercase(),
    )
}

impl LoginRateLimiter {
    pub fn new(max_attempts: u32, client_max_attempts: u32, window: Duration) -> Self {
        Self {
            max_attempts,
            client_max_attempts,
            max_tracked_ids: 10_000,
            window,
            attempts: Mutex::new(HashMap::new()),
        }
    }

    /// `client` からの `username` について、直近 `window` 以内の試行回数がユーザー単位・端末単位どちらの
    /// 上限も未満なら、この呼び出し自体を1回の試行として記録し `true` を返す。上限に達して
    /// いる場合は記録せず `false` を返す。
    pub fn try_acquire(&self, client: Option<&str>, username: &str) -> bool {
        let now = Instant::now();
        let user_key = rate_limit_key(client, username);
        let client_key = Key::Client(client.map(str::to_string));

        // 別リクエストのロック中にpanicした場合でも制限機能自体は継続させたいので、
        // poisonした場合は中身を引き継いで使う。
        let mut attempts = self
            .attempts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        // 期限切れの試行を掃除し、空になったキーはMapから削除する。これによりdistinctな
        // ユーザー名を送り続けられてもMapが際限なく肥大化しないようにする。
        attempts.retain(|_, v| {
            v.retain(|&t| now.duration_since(t) < self.window);
            !v.is_empty()
        });

        // 端末の試行回数が上限に達していれば、ユーザー名に関わらず拒否する
        // (異なるユーザー名を使ったCPU枯渇DoS対策)。
        if attempts.get(&client_key).map_or(0, Vec::len) as u32 >= self.client_max_attempts {
            return false;
        }

        // 追跡中のキーの数が上限に達しており、かつこの端末かユーザー名が未追跡なら、
        // Mapをこれ以上増やさないため拒否する。
        let new_keys = usize::from(!attempts.contains_key(&client_key))
            + usize::from(!attempts.contains_key(&user_key));
        if new_keys > 0 && attempts.len() + new_keys > self.max_tracked_ids {
            return false;
        }

        if attempts.entry(user_key.clone()).or_default().len() as u32 >= self.max_attempts {
            return false;
        }

        attempts.entry(client_key).or_default().push(now);
        attempts.entry(user_key).or_default().push(now);
        true
    }

    /// ログイン成功時に呼ぶ。直前の `try_acquire` で記録した1回分の試行を、
    /// ユーザー単位・端末単位の両方から取り消す。これにより、正しい
    /// パスワードでの連続ログインがレートリミットを消費し続けることはない。
    ///
    /// 同一ユーザー名への並行リクエストがある場合、取り消す試行が入れ替わる可能性が
    /// あるが、影響は「別の正当なリクエストの分を1回免除する」程度に留まり、
    /// レートリミットが安全側(緩む方向)にしかズレないため許容する。
    pub fn release(&self, client: Option<&str>, username: &str) {
        let user_key = rate_limit_key(client, username);
        let client_key = Key::Client(client.map(str::to_string));
        let mut attempts = self
            .attempts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(v) = attempts.get_mut(&user_key) {
            v.pop();
        }
        if let Some(v) = attempts.get_mut(&client_key) {
            v.pop();
        }
    }
}

/// ログイン済みユーザーを表すextractor。ハンドラの引数に `AuthUser` を書くだけで
/// 未ログインなら401 `unauthorized` になる。
#[derive(Clone)]
pub struct AuthUser {
    pub id: i64,
    pub username: String,
    pub role: Role,
    /// リカバリコードを作ってあるか (→ docs/access.md「リカバリコード」)。
    pub has_recovery_code: bool,
    /// このコンピューターのアカウントか（docs/access.md「このコンピューターのアカウント (macOS)」）。
    pub is_owner: bool,
    /// ブラウザー用のパスワードがあるか。
    pub has_password: bool,
    /// アプリウィンドウで認証されたセッションか。
    pub window_session: bool,
    /// この要求のセッションと今のパスワードの指紋。確かめ直し (`require_confirmation`) に使う。
    /// 要求から取り出したときだけ入る (ログインの照合で作ったものとテストでは `None`)。
    pub session: Option<UserSession>,
}

/// `AuthUser` が持つ、要求のセッションと今のパスワードの指紋 (`credential_fingerprint`)。
#[derive(Clone)]
pub struct UserSession {
    pub session: Session,
    pub credential: String,
}

impl AuthUser {
    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin
    }

    /// 確かめ直しが要る操作の前に呼ぶ (→ `require_password_confirmation`)。
    pub async fn require_confirmation(&self) -> Result<(), AppError> {
        if self.is_owner && self.window_session {
            return Ok(());
        }
        let s = self.user_session()?;
        require_password_confirmation(&s.session, &s.credential).await
    }

    /// 今のパスワードを確かめたことを、この要求のセッションに残す (→ `mark_password_confirmed`)。
    /// 指紋は要求から取り出したときのもの。
    pub async fn mark_confirmed(&self) -> Result<(), AppError> {
        let s = self.user_session()?;
        mark_password_confirmed(&s.session, &s.credential).await
    }

    pub(crate) fn user_session(&self) -> Result<&UserSession, AppError> {
        self.session
            .as_ref()
            .ok_or(AppError::Internal(Error::MissingSessionLayer(
                "AuthUser without a session",
            )))
    }

    /// テスト用の、セッションを持たない `AuthUser`。
    #[cfg(test)]
    pub(crate) fn for_test(id: i64, role: Role) -> Self {
        AuthUser {
            id,
            username: format!("user{id}"),
            role,
            has_recovery_code: false,
            is_owner: false,
            has_password: true,
            window_session: false,
            session: None,
        }
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        // `SessionManagerLayer`が掛かっていない場合のみ発生する(常に掛けているので通常は
        // 到達しない)。DB障害ではなくサーバー側の設定ミスなので、こちらもInternal扱いにする。
        let session = Session::from_request_parts(parts, state)
            .await
            .map_err(|(_, msg)| AppError::Internal(Error::MissingSessionLayer(msg)))?;

        let user_id: i64 = session
            .get(SESSION_USER_ID_KEY)
            .await
            .map_err(Error::Session)?
            .ok_or(AppError::Unauthorized)?;

        // ここで見つからない = セッションは生きているがユーザーが削除された、というケース。
        // クライアントからは「未ログイン」と区別する意味が無いので同じ401にする。
        let user = sqlx::query_as!(
            UserRow,
            r#"SELECT id as "id!", username, password_hash, role as "role: Role",
                      recovery_code_hash IS NOT NULL as "has_recovery_code!: bool",
                      session_generation, is_owner as "is_owner!: bool"
               FROM users WHERE id = ?"#,
            user_id
        )
        .fetch_optional(&state.pool)
        .await?;

        let Some(user) = user else {
            // ユーザーが削除された後の残留セッション。ここで破棄しておく。
            session.flush().await.map_err(Error::Session)?;
            return Err(AppError::Unauthorized);
        };
        // パスワードが変わる前に始めたセッション。削除と同じく破棄して未ログインにする。
        let stored: Option<i64> = session
            .get(SESSION_GENERATION_KEY)
            .await
            .map_err(Error::Session)?;
        if !session_generation_is_current(stored, user.session_generation) {
            session.flush().await.map_err(Error::Session)?;
            return Err(AppError::Unauthorized);
        }

        let window_session = state.owner.is_some()
            && user.is_owner
            && session
                .get::<bool>(SESSION_WINDOW_KEY)
                .await
                .map_err(Error::Session)?
                .unwrap_or(false);
        Ok(AuthUser {
            id: user.id,
            username: user.username,
            role: user.role,
            has_recovery_code: user.has_recovery_code,
            is_owner: user.is_owner,
            has_password: has_password(&user.password_hash),
            window_session,
            session: Some(UserSession {
                session,
                credential: credential_fingerprint(&user.password_hash),
            }),
        })
    }
}

/// 閲覧者を表すextractor。未ログインでもエラーにせず `Anonymous` を返す
/// (→ docs/access.md「匿名閲覧の受け口」)。閲覧系ハンドラはこれを受け取り、対象コンテンツの
/// 閲覧レベルと突き合わせて401を返すかどうかを自分で決める。
///
/// `AuthUser` の抽出失敗のうち「未ログイン」(`AppError::Unauthorized`)だけを
/// `Anonymous` に落とす。セッションレイヤーの設定ミス(`Internal`)やDB障害
/// (`Database`)はそのまま伝播させる: これらを匿名扱いにまとめると、障害時に
/// ログイン済みユーザーが黙って匿名の見え方に落ちてしまう。
pub enum Viewer {
    Anonymous,
    User(AuthUser),
}

impl Viewer {
    /// ログイン済みかどうか。閲覧レベルの判定に使う。
    pub fn is_authenticated(&self) -> bool {
        matches!(self, Viewer::User(_))
    }
}

impl FromRequestParts<AppState> for Viewer {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        match AuthUser::from_request_parts(parts, state).await {
            Ok(user) => Ok(Viewer::User(user)),
            Err(AppError::Unauthorized) => Ok(Viewer::Anonymous),
            Err(err) => Err(err),
        }
    }
}

/// 管理者ロールを持つログイン済みユーザーを表すextractor。ハンドラの引数に
/// `AdminUser` を書くだけで、未ログインなら401、ログイン済みでもadminでなければ403になる。
/// `AuthUser` を内包し、`Deref` 経由でフィールドにそのままアクセスできる。
pub struct AdminUser(pub AuthUser);

impl std::ops::Deref for AdminUser {
    type Target = AuthUser;

    fn deref(&self) -> &AuthUser {
        &self.0
    }
}

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        if !user.is_admin() {
            return Err(AppError::Forbidden);
        }
        Ok(AdminUser(user))
    }
}

/// `AdminUser` に加えて、パスワードの確かめ直しを求める extractor。管理者だけができる操作に使う
/// (→ docs/access.md「操作の前のパスワードの確認」)。未ログインは 401、admin でなければ 403
/// `forbidden` を先に返し、確かめ直しの 403 `password_confirmation_required` はその後。
pub struct ConfirmedAdmin(pub AuthUser);

impl std::ops::Deref for ConfirmedAdmin {
    type Target = AuthUser;

    fn deref(&self) -> &AuthUser {
        &self.0
    }
}

impl FromRequestParts<AppState> for ConfirmedAdmin {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let AdminUser(user) = AdminUser::from_request_parts(parts, state).await?;
        user.require_confirmation().await?;
        Ok(ConfirmedAdmin(user))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmation_is_fresh_only_within_the_window_and_for_the_same_password() {
        let window = PASSWORD_CONFIRMATION_WINDOW.as_secs() as i64;
        let at = |at| PasswordConfirmation {
            at,
            credential: "c1".to_string(),
        };
        assert!(
            !confirmation_is_fresh(None, "c1", 1_000),
            "確かめていなければ通さない"
        );
        assert!(confirmation_is_fresh(Some(&at(1_000)), "c1", 1_000));
        assert!(confirmation_is_fresh(
            Some(&at(1_000)),
            "c1",
            1_000 + window - 1
        ));
        assert!(!confirmation_is_fresh(
            Some(&at(1_000)),
            "c1",
            1_000 + window
        ));
        assert!(
            !confirmation_is_fresh(Some(&at(1_000)), "c1", 999),
            "未来の時刻は通さない"
        );
        assert!(
            !confirmation_is_fresh(Some(&at(1_000)), "c2", 1_000),
            "確かめた後にパスワードが変わったら通さない"
        );
    }

    #[test]
    fn session_generation_is_current_only_for_the_same_generation() {
        assert!(session_generation_is_current(Some(2), 2));
        assert!(!session_generation_is_current(Some(1), 2));
        // 世代を残す前に始まったセッションは 0 と見なす。
        assert!(session_generation_is_current(None, 0));
        assert!(!session_generation_is_current(None, 1));
    }

    #[test]
    fn credential_fingerprint_changes_with_the_hash() {
        let a = hash_password("same password").expect("ハッシュを作れるはず");
        let b = hash_password("same password").expect("ハッシュを作れるはず");
        assert_eq!(credential_fingerprint(&a), credential_fingerprint(&a));
        assert_ne!(
            credential_fingerprint(&a),
            credential_fingerprint(&b),
            "同じパスワードに再設定しても、塩が変わるので別の指紋になる"
        );
    }

    async fn test_session(pool: SqlitePool) -> Session {
        let store = tower_sessions_sqlx_store::SqliteStore::new(pool);
        store.migrate().await.expect("セッションの表を作れるはず");
        Session::new(None, std::sync::Arc::new(store), None)
    }

    #[sqlx::test]
    async fn require_password_confirmation_rejects_a_session_that_never_confirmed(
        pool: SqlitePool,
    ) {
        let session = test_session(pool).await;
        let result = require_password_confirmation(&session, "c1").await;
        assert!(matches!(
            result,
            Err(AppError::PasswordConfirmationRequired)
        ));
    }

    #[sqlx::test]
    async fn require_password_confirmation_passes_after_confirming(pool: SqlitePool) {
        let session = test_session(pool).await;
        mark_password_confirmed(&session, "c1")
            .await
            .expect("書けるはず");
        require_password_confirmation(&session, "c1")
            .await
            .expect("確かめた直後は通るはず");
    }

    #[sqlx::test]
    async fn require_password_confirmation_rejects_after_the_password_changed(pool: SqlitePool) {
        let session = test_session(pool).await;
        mark_password_confirmed(&session, "c1")
            .await
            .expect("書けるはず");
        let result = require_password_confirmation(&session, "c2").await;
        assert!(matches!(
            result,
            Err(AppError::PasswordConfirmationRequired)
        ));
    }

    #[sqlx::test]
    async fn require_password_confirmation_rejects_and_keeps_a_stale_confirmation(
        pool: SqlitePool,
    ) {
        let session = test_session(pool).await;
        let stale = PasswordConfirmation {
            at: unix_now() - PASSWORD_CONFIRMATION_WINDOW.as_secs() as i64,
            credential: "c1".to_string(),
        };
        session
            .insert(SESSION_PASSWORD_CONFIRMATION_KEY, stale.clone())
            .await
            .expect("書けるはず");
        let result = require_password_confirmation(&session, "c1").await;
        assert!(matches!(
            result,
            Err(AppError::PasswordConfirmationRequired)
        ));
        let kept = password_confirmation(&session).await.expect("読めるはず");
        assert_eq!(kept, Some(stale), "断ったときは時刻を延ばさない");
    }

    #[test]
    fn hash_then_verify_roundtrip() {
        let hash = hash_password("correct horse battery staple").expect("ハッシュを作れるはず");
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password("correct horse battery staple", &hash).expect("照合できるはず"));
        assert!(!verify_password("wrong password", &hash).expect("照合できるはず"));
    }

    #[test]
    fn generated_recovery_code_is_grouped_and_normalizes_to_itself() {
        let code = generate_recovery_code().expect("OS の乱数源から読めるはず");
        let groups: Vec<&str> = code.split('-').collect();
        assert_eq!(groups.len(), 4, "{code}");
        assert!(groups.iter().all(|g| g.len() == 5), "{code}");
        assert_eq!(
            normalize_recovery_code(&code).expect("作ったコードは正規化できる形のはず"),
            code.replace('-', "")
        );
    }

    #[test]
    fn recovery_code_is_normalized_and_rejects_invalid_input() {
        assert_eq!(
            normalize_recovery_code(" abcde-fghjk mnpqr-stvwo ").as_deref(),
            Some("ABCDEFGHJKMNPQRSTVW0")
        );
        assert_eq!(
            normalize_recovery_code("i1l00000000000000000").as_deref(),
            Some("11100000000000000000")
        );
        // `U` は Crockford の base32 に無い。長さが違うものも通さない。
        assert_eq!(normalize_recovery_code("U0000000000000000000"), None);
        assert_eq!(normalize_recovery_code("0000"), None);
        assert_eq!(normalize_recovery_code(""), None);
    }

    #[test]
    fn verify_against_garbage_hash_is_error() {
        let result = verify_password("anything", "not a valid phc string");
        assert!(result.is_err());
    }

    #[test]
    fn dummy_hash_never_verifies() {
        // DUMMY_HASH に対応する平文は存在しないはず、というテスト
        // (誤って本物のハッシュに書き換えてしまった場合の回帰防止)。
        assert!(!verify_password("password", &DUMMY_HASH).expect("照合できるはず"));
        assert!(!verify_password("", &DUMMY_HASH).expect("照合できるはず"));
    }

    #[sqlx::test]
    async fn authenticate_succeeds_with_correct_password(pool: SqlitePool) {
        insert_user(&pool, "alice", "correct-password").await;

        let user = authenticate(&pool, "alice", "correct-password")
            .await
            .expect("authenticate should not error");

        let user = user.expect("correct credentials should authenticate").user;
        assert_eq!(user.username, "alice");
    }

    #[sqlx::test]
    async fn authenticate_fails_with_wrong_password(pool: SqlitePool) {
        insert_user(&pool, "alice", "correct-password").await;

        let user = authenticate(&pool, "alice", "wrong-password")
            .await
            .expect("authenticate should not error");

        assert!(user.is_none());
    }

    #[sqlx::test]
    async fn authenticate_rejects_user_without_password(pool: SqlitePool) {
        sqlx::query("INSERT INTO users (username, password_hash) VALUES ('owner', '')")
            .execute(&pool)
            .await
            .expect("パスワードの無いユーザーを作れるはず");
        for password in ["", "password", "dummy-password-for-timing-safety"] {
            assert!(
                authenticate(&pool, "owner", password)
                    .await
                    .expect("照合できるはず")
                    .is_none()
            );
        }
    }

    #[sqlx::test]
    async fn authenticate_succeeds_with_different_case_username(pool: SqlitePool) {
        insert_user(&pool, "alice", "correct-password").await;

        let user = authenticate(&pool, "ALICE", "correct-password")
            .await
            .expect("authenticate should not error");

        let user = user
            .expect("case-insensitive match should authenticate")
            .user;
        // DB上の表記(登録時のcase)がそのまま返る。
        assert_eq!(user.username, "alice");
    }

    #[sqlx::test]
    async fn authenticate_fails_for_unknown_user(pool: SqlitePool) {
        let user = authenticate(&pool, "no-such-user", "password")
            .await
            .expect("authenticate should not error");

        assert!(user.is_none());
    }

    /// ユーザー名は大文字小文字を区別せずに重なりを調べる (`users_username_nocase` の一意インデックス)。
    #[sqlx::test]
    async fn create_user_rejects_a_username_differing_only_in_case(pool: SqlitePool) {
        create_user(&pool, "alice", "password", Role::User, None)
            .await
            .expect("最初のユーザーは作れるはず");

        let result = create_user(&pool, "ALICE", "password", Role::User, None).await;

        assert!(
            matches!(result, Err(CreateUserError::UsernameTaken(_))),
            "{:?}",
            result.err()
        );
    }

    #[sqlx::test]
    async fn rename_user_changes_the_name_used_to_authenticate(pool: SqlitePool) {
        let alice = create_user(&pool, "alice", "password", Role::User, None)
            .await
            .expect("作れるはず");

        rename_user(&pool, alice.id, "alicia")
            .await
            .expect("変えられるはず");

        let user = authenticate(&pool, "alicia", "password")
            .await
            .expect("照合で失敗しないはず");
        assert_eq!(user.map(|a| a.user.username).as_deref(), Some("alicia"));
    }

    /// 大文字小文字だけの違いもほかの人の名前とは重ねられないが、自分の名前の大文字小文字は変えられる。
    #[sqlx::test]
    async fn rename_user_rejects_another_users_name_ignoring_case(pool: SqlitePool) {
        create_user(&pool, "alice", "password", Role::User, None)
            .await
            .expect("作れるはず");
        let bob = create_user(&pool, "bob", "password", Role::User, None)
            .await
            .expect("作れるはず");

        let result = rename_user(&pool, bob.id, "ALICE").await;
        assert!(
            matches!(&result, Err(RenameUserError::UsernameTaken(name)) if name == "ALICE"),
            "{:?}",
            result.err()
        );

        rename_user(&pool, bob.id, "Bob")
            .await
            .expect("自分の名前の大文字小文字は変えられるはず");
    }

    #[sqlx::test]
    async fn rename_user_of_missing_user_is_not_found(pool: SqlitePool) {
        let result = rename_user(&pool, 9999, "nobody").await;

        assert!(
            matches!(result, Err(RenameUserError::NotFound)),
            "{:?}",
            result.err()
        );
    }

    /// 入力の区切り・空白・大文字小文字・紛らわしい字の違いを許し、ユーザー名も大文字小文字を区別しない。
    /// 形の揃え方の場合分けは `recovery_code_normalization` で見る。
    #[sqlx::test]
    async fn verify_recovery_code_accepts_formatting_differences(pool: SqlitePool) {
        insert_user(&pool, "admin", "password").await;
        let (code, hash) = new_recovery_code().await.expect("コードを作れるはず");
        sqlx::query("UPDATE users SET recovery_code_hash = ? WHERE username = 'admin'")
            .bind(&hash)
            .execute(&pool)
            .await
            .expect("コードを保存できなかった");
        let typed: String = code
            .chars()
            .filter(|c| *c != '-')
            .map(|c| match c {
                '0' => 'o',
                '1' => 'l',
                c => c.to_ascii_lowercase(),
            })
            .collect();

        let verified = verify_recovery_code(&pool, "ADMIN", &format!(" {typed} "))
            .await
            .expect("照合で失敗しないはず");

        assert!(verified.is_some(), "{code} / {typed}");
    }

    async fn insert_user(pool: &SqlitePool, username: &str, password: &str) {
        let hash = hash_password(password).expect("ハッシュを作れるはず");
        sqlx::query!(
            "INSERT INTO users (username, password_hash) VALUES (?, ?)",
            username,
            hash
        )
        .execute(pool)
        .await
        .expect("failed to insert test user");
    }

    mod rate_limiter {
        use super::*;

        const CLIENT: Option<&str> = Some("192.0.2.1");

        /// 別の端末の失敗では、同じユーザー名でも締め出されない。
        #[test]
        fn another_client_is_not_locked_out_by_failures_elsewhere() {
            let limiter = LoginRateLimiter::new(1, 1, Duration::from_secs(60));

            assert!(limiter.try_acquire(Some("192.0.2.66"), "admin"));
            assert!(!limiter.try_acquire(Some("192.0.2.66"), "admin"));
            assert!(!limiter.try_acquire(Some("192.0.2.66"), "other"));
            assert!(limiter.try_acquire(CLIENT, "admin"));
        }

        #[test]
        fn allows_up_to_max_attempts_then_blocks() {
            let limiter = LoginRateLimiter::new(3, 100, Duration::from_secs(60));

            assert!(limiter.try_acquire(CLIENT, "admin"));
            assert!(limiter.try_acquire(CLIENT, "admin"));
            assert!(limiter.try_acquire(CLIENT, "admin"));
            assert!(!limiter.try_acquire(CLIENT, "admin"));
        }

        #[test]
        fn tracks_each_username_independently() {
            let limiter = LoginRateLimiter::new(1, 100, Duration::from_secs(60));

            assert!(limiter.try_acquire(CLIENT, "admin"));
            assert!(!limiter.try_acquire(CLIENT, "admin"));
            assert!(limiter.try_acquire(CLIENT, "other"));
        }

        #[test]
        fn treats_username_case_variants_as_the_same_key() {
            // ログイン照合(COLLATE NOCASE)と揃え、大文字小文字を変えただけの試行が
            // 別バケットとして扱われ制限を回避できてしまわないことを確認する。
            let limiter = LoginRateLimiter::new(1, 100, Duration::from_secs(60));

            assert!(limiter.try_acquire(CLIENT, "Admin"));
            assert!(!limiter.try_acquire(CLIENT, "admin"));
            assert!(!limiter.try_acquire(CLIENT, "ADMIN"));
        }

        #[test]
        fn client_limit_blocks_even_with_distinct_usernames() {
            let limiter = LoginRateLimiter::new(100, 3, Duration::from_secs(60));

            assert!(limiter.try_acquire(CLIENT, "user-1"));
            assert!(limiter.try_acquire(CLIENT, "user-2"));
            assert!(limiter.try_acquire(CLIENT, "user-3"));
            // 別のユーザー名でも、端末の上限を超えていれば拒否される。
            assert!(!limiter.try_acquire(CLIENT, "user-4"));
        }

        #[test]
        fn does_not_track_more_than_max_ids() {
            let limiter = LoginRateLimiter {
                // 端末の分と、ユーザー名 2 つの分。
                max_tracked_ids: 3,
                ..LoginRateLimiter::new(100, 100, Duration::from_secs(60))
            };

            assert!(limiter.try_acquire(CLIENT, "user-1"));
            assert!(limiter.try_acquire(CLIENT, "user-2"));
            // 追跡上限に達しているため、3件目の新規ユーザー名は拒否される。
            assert!(!limiter.try_acquire(CLIENT, "user-3"));
            // 既に追跡中のユーザー名は引き続き許可される。
            assert!(limiter.try_acquire(CLIENT, "user-1"));
        }

        #[test]
        fn release_frees_up_a_slot_for_both_user_and_client() {
            let limiter = LoginRateLimiter::new(1, 1, Duration::from_secs(60));

            assert!(limiter.try_acquire(CLIENT, "admin"));
            assert!(!limiter.try_acquire(CLIENT, "admin")); // 上限到達(ユーザー単位・端末単位とも1)

            limiter.release(CLIENT, "admin");

            // 解放されているので、成功ログインを繰り返しても再びブロックされない。
            assert!(limiter.try_acquire(CLIENT, "admin"));
        }

        #[test]
        fn release_on_untracked_username_is_a_no_op() {
            let limiter = LoginRateLimiter::new(1, 100, Duration::from_secs(60));

            // 試行を記録していないユーザー名に対して呼んでもpanicしない。
            limiter.release(CLIENT, "never-tried");

            assert!(limiter.try_acquire(CLIENT, "never-tried"));
        }
    }
}
