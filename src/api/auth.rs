use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::Redirect;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::auth::{self, AuthUser, Role, SESSION_USER_ID_KEY};
use crate::error::{AppError, AppJson, run_blocking};
use crate::state::AppState;

use super::local::LocalRequest;
use super::operations::{Op, OpRecord, record_or_warn};
use super::validate;

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserResponse {
    pub id: i64,
    pub username: String,
    pub role: Role,
    /// リカバリコードを作ってあるか (→ docs/access.md「リカバリコード」)。管理画面で作るよう促すのに使う。
    pub has_recovery_code: bool,
    /// このコンピューターのユーザーか（docs/access.md「このコンピューターのユーザー」）。
    pub is_owner: bool,
}

impl From<AuthUser> for UserResponse {
    fn from(user: AuthUser) -> Self {
        Self {
            id: user.id,
            username: user.username,
            role: user.role,
            has_recovery_code: user.has_recovery_code,
            is_owner: user.is_owner,
        }
    }
}

/// ログイン中の利用者。ほかの応答の `UserResponse` に、画面の出し分けに使う件数を添える。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MeResponse {
    #[serde(flatten)]
    pub user: UserResponse,
    /// 非表示のコンテンツの一覧 (`GET /contents/hidden`) に並ぶ件数。ユーザーメニューに出す。
    pub hidden_content_count: i64,
    /// リカバリコードを作った時刻。コードが無いときは `None`。
    /// アカウントのページで、控えの作成日時と見比べられるよう出す。
    pub recovery_code_created_at: Option<String>,
    /// アプリウィンドウからのセッションか。
    pub window_session: bool,
    /// ブラウザー用のパスワードを設定しているか。
    pub has_password: bool,
    /// 設定のポートを使えず、ずらして起動しているとき。このコンピューターのユーザーのウィンドウにだけ返す。
    pub moved_port: Option<MovedPort>,
}

/// 設定のポートと、代わりに待ち受けているポート。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MovedPort {
    pub configured: u16,
    pub actual: u16,
}

/// 利用者と、その人に作ったリカバリコード。リカバリコードでの
/// 再設定が返す。コードはこの応答でしか返さない。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserWithRecoveryCodeResponse {
    pub user: UserResponse,
    pub recovery_code: String,
}

/// 作ったリカバリコード。見せる形 (5文字ずつ `-` で区切る)。この応答でしか返さない。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryCodeResponse {
    pub recovery_code: String,
}

#[utoipa::path(
    post,
    path = "/auth/login",
    request_body = LoginRequest,
    responses(
        (status = OK, body = UserResponse, description = "ログインしたユーザー"),
        (status = 400, description = "リクエストボディが不正(JSONとして解釈できない等)", body = crate::error::ErrorResponse),
        (status = 401, body = crate::error::ErrorResponse, description = "ユーザー名またはパスワードが正しくない"),
        (status = 415, description = "Content-Typeがapplication/jsonでない", body = crate::error::ErrorResponse),
        (status = 422, description = "リクエストボディに必須フィールドが無い等", body = crate::error::ErrorResponse),
        (status = 429, body = crate::error::ErrorResponse, description = "ログインの試行回数が上限に達した"),
    )
)]
async fn login(
    session: Session,
    State(state): State<AppState>,
    AppJson(payload): AppJson<LoginRequest>,
) -> Result<Json<UserResponse>, AppError> {
    // Argon2の検証はCPUバウンドなので、レートリミットは実際の検証(`authenticate`)より前に
    // 掛ける: 制限を超えた試行にはCPUコストを一切払わせない。
    // 作成と名前の変更は前後の空白を落として保存するので、照合も落としてからにする
    // (スマートフォンのキーボードが、候補から選んだ名前の後ろに空白を足すため)。
    let username = payload.username.trim();
    let client = acquire_attempt(&state.login_rate_limiter, username)?;

    let authed = auth::authenticate(&state.pool, username, &payload.password).await?;
    let Some(auth::Authenticated {
        user,
        credential,
        session_generation,
    }) = authed
    else {
        let err = AppError::InvalidCredentials;
        record_failed_sign_in(&state, Op::Login, username, &err).await;
        return Err(err);
    };

    // 認証に成功した試行はレートリミットの対象から外す。これが無いと、正しい
    // パスワードで短時間に何度もログインし直しただけの正当な利用者もロックされる。
    state
        .login_rate_limiter
        .release(client.as_deref(), username);

    start_session(&session, user.id, &credential, session_generation).await?;
    record_or_warn(&state.pool, &OpRecord::new(Op::Login, &user)).await;

    Ok(Json(user.into()))
}

/// ログインとリカバリコードでの再設定の失敗を残す。他人のアカウントで試されていないかを、後から確かめるため。
/// 打ち込まれた名前のユーザーがいれば、その人の操作として絞り込めるよう id も残す。
/// ログインと同じく大文字と小文字を区別せずに探す (`auth::authenticate`)。区別すると、
/// 大文字と小文字だけ違う名前で試されたものが、その人で絞り込んでも出ない。
///
/// 名前は長さを切り詰めて残す。ログインしていない人が長い名前を送り続けると、1 年残る記録とバックアップを太らせられるため。
async fn record_failed_sign_in(state: &AppState, op: Op, username: &str, err: &AppError) {
    let username = auth::truncate_username(username);
    let user_id = match sqlx::query_scalar!(
        r#"SELECT id as "id!" FROM users WHERE username = ? COLLATE NOCASE"#,
        username
    )
    .fetch_optional(&state.pool)
    .await
    {
        Ok(id) => id,
        Err(err) => {
            tracing::warn!(error = %crate::error::error_chain(&err), "looking up a user for the operation log failed");
            None
        }
    };
    record_or_warn(
        &state.pool,
        &OpRecord::by(op, user_id, username).failed(err),
    )
    .await;
}

/// `user_id` でログインした状態にする。ログイン・リカバリコードでの戻しで共有する。
/// `credential` は、入れたパスワードの指紋 (`auth::credential_fingerprint`)。
/// `session_generation` は、照合した行の世代 (`users.session_generation`)。
///
/// セッション固定化攻撃対策: ログインのたびにセッションIDを振り直す。
pub(super) async fn start_session(
    session: &Session,
    user_id: i64,
    credential: &str,
    session_generation: i64,
) -> Result<(), AppError> {
    session.cycle_id().await.map_err(auth::Error::Session)?;
    session
        .insert(auth::SESSION_WINDOW_KEY, false)
        .await
        .map_err(auth::Error::Session)?;
    session
        .insert(SESSION_USER_ID_KEY, user_id)
        .await
        .map_err(auth::Error::Session)?;
    auth::mark_session_generation(session, session_generation).await?;
    // パスワード (かリカバリコード) を入れたばかりなので、確かめ直したことにする
    // (→ docs/access.md「操作の前のパスワードの確認」)。
    auth::mark_password_confirmed(session, credential).await
}

#[utoipa::path(
    post,
    path = "/auth/logout",
    responses(
        (status = 204, description = "ログアウトした"),
    )
)]
async fn logout(
    session: Session,
    viewer: auth::Viewer,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    session.flush().await.map_err(auth::Error::Session)?;
    // ログインしていない人のログアウトは、何も変わらないので残さない。
    if let auth::Viewer::User(user) = viewer {
        record_or_warn(&state.pool, &OpRecord::new(Op::Logout, &user)).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = "/auth/me",
    responses(
        (status = OK, body = MeResponse, description = "ログイン中のユーザーの情報"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
    )
)]
async fn me(user: AuthUser, State(state): State<AppState>) -> Result<Json<MeResponse>, AppError> {
    let hidden_content_count = super::contents::hidden_content_count(&state.pool, &user).await?;
    let recovery_code_created_at = sqlx::query_scalar!(
        "SELECT recovery_code_created_at FROM users WHERE id = ?",
        user.id
    )
    .fetch_optional(&state.pool)
    .await?
    .flatten();
    let window_session = user.window_session;
    let has_password = user.has_password;
    let moved_port = state
        .owner
        .as_ref()
        .filter(|_| user.is_owner && user.window_session)
        .and_then(|owner| owner.moved_from_port)
        .map(|configured| MovedPort {
            configured,
            actual: state.running_server_settings.port,
        });
    Ok(Json(MeResponse {
        user: user.into(),
        hidden_content_count,
        recovery_code_created_at,
        window_session,
        has_password,
        moved_port,
    }))
}

#[utoipa::path(
    delete,
    path = "/auth/account",
    responses(
        (status = 204, description = "アカウントを削除した"),
        (status = 401, description = "未ログイン", body = crate::error::ErrorResponse),
        (status = 403, description = "パスワードの確かめ直しが要る", body = crate::error::ErrorResponse),
        (status = 409, description = "このコンピューターのユーザーは削除できない", body = crate::error::ErrorResponse),
        (status = 422, description = "最後の管理者は削除できない", body = crate::error::ErrorResponse),
    )
)]
async fn delete_account(
    user: AuthUser,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    if user.is_owner {
        return Err(AppError::OwnerAccountLocked);
    }
    user.require_confirmation().await?;
    let _users_guard = state.users_write_lock.lock().await;
    super::users::reject_owner(&state.pool, user.id).await?;
    let _contents_guard = state.contents_write_lock.lock().await;
    let mut tx = crate::db::begin_write(&state.pool).await?;
    let role = super::users::current_role(&mut tx, user.id).await?;
    super::users::reject_if_last_admin(&mut tx, role, Role::User).await?;
    super::users::delete_user_data(&mut tx, user.id).await?;
    tx.commit().await?;
    record_or_warn(
        &state.pool,
        &OpRecord::new(Op::DeleteUser, &user).target(user.id, &user.username),
    )
    .await;
    // アカウントはもう消えている。セッションを消せなくても、次の要求で利用者が見つからず 401 になるので、
    // 失敗を返して「消えていない」と思わせない。
    match user.user_session() {
        Ok(session) => {
            if let Err(error) = session.session.flush().await {
                tracing::warn!(%error, "failed to end the session of a deleted account");
            }
        }
        Err(error) => tracing::warn!(?error, "no session for a deleted account"),
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct ConfirmPasswordRequest {
    password: String,
}

/// 今のパスワードを確かめ直す (→ docs/access.md「操作の前のパスワードの確認」)。通ると、
/// 確かめ直しが要る操作を、しばらく聞き直さずに通す。
#[utoipa::path(
    post,
    path = "/auth/confirm-password",
    request_body = ConfirmPasswordRequest,
    responses(
        (status = 204, description = "確かめた"),
        (status = 401, description = "未ログイン、またはパスワードが違う", body = crate::error::ErrorResponse),
        (status = 429, description = "パスワードの試行が多すぎる", body = crate::error::ErrorResponse),
    )
)]
async fn confirm_password(
    user: AuthUser,
    State(state): State<AppState>,
    AppJson(payload): AppJson<ConfirmPasswordRequest>,
) -> Result<StatusCode, AppError> {
    verify_current_password(&state, &user, payload.password).await?;
    user.mark_confirmed().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct ChangePasswordRequest {
    new_password: String,
}

/// 自分自身のパスワードを変更する。管理者による他人のパスワード再設定
/// (`PUT /admin/users/{id}/password`)と同じく、パスワードの確かめ直しを求める。
#[utoipa::path(
    put,
    path = "/auth/password",
    request_body = ChangePasswordRequest,
    responses(
        (status = 204, description = "変更した"),
        (status = 401, description = "未ログイン", body = crate::error::ErrorResponse),
        (status = 403, description = "パスワードの確かめ直しが要る", body = crate::error::ErrorResponse),
        (status = 422, description = "新しいパスワードが下限より短い", body = crate::error::ErrorResponse),
    )
)]
async fn change_password(
    user: AuthUser,
    State(state): State<AppState>,
    AppJson(payload): AppJson<ChangePasswordRequest>,
) -> Result<StatusCode, AppError> {
    super::password_policy::check_new_password(&state.pool, &payload.new_password).await?;
    user.require_confirmation().await?;

    let new_hash = auth::hash_password_blocking(&payload.new_password).await?;
    // 世代を進めて、ほかの端末のログインを切る (→ docs/access.md「ロールと操作」)。
    let generation = sqlx::query_scalar!(
        "UPDATE users SET password_hash = ?, session_generation = session_generation + 1
         WHERE id = ? RETURNING session_generation",
        new_hash,
        user.id
    )
    .fetch_optional(&state.pool)
    .await?
    .ok_or(AppError::Unauthorized)?;
    record_or_warn(&state.pool, &OpRecord::new(Op::ChangePassword, &user)).await;
    // 変えたこの端末はログインしたままにし、新しいパスワードを決めたばかりなので確かめた内にもする。
    let session = &user.user_session()?.session;
    auth::mark_session_generation(session, generation).await?;
    auth::mark_password_confirmed(session, &auth::credential_fingerprint(&new_hash)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct ChangeUsernameRequest {
    username: String,
}

/// 自分自身のユーザー名を変更する。パスワードの確かめ直しを求める (→ docs/access.md「ユーザー名の変更」)。
#[utoipa::path(
    put,
    path = "/auth/username",
    request_body = ChangeUsernameRequest,
    responses(
        (status = 204, description = "変更した"),
        (status = 401, description = "未ログイン", body = crate::error::ErrorResponse),
        (status = 403, description = "パスワードの確かめ直しが要る", body = crate::error::ErrorResponse),
        (status = 422, description = "新しいユーザー名が空、またはほかのユーザーが使っている", body = crate::error::ErrorResponse),
    )
)]
async fn change_username(
    user: AuthUser,
    State(state): State<AppState>,
    AppJson(payload): AppJson<ChangeUsernameRequest>,
) -> Result<StatusCode, AppError> {
    let username = validate::trimmed_non_empty(&payload.username, "username is required")?;
    user.require_confirmation().await?;

    let _users_guard = state.users_write_lock.lock().await;
    auth::rename_user(&state.pool, user.id, &username).await?;
    if username != user.username {
        record_or_warn(
            &state.pool,
            &OpRecord::new(Op::ChangeUsername, &user)
                .target(user.id, &user.username)
                .renamed_to(&username),
        )
        .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// 要求を送った端末とユーザー名の枠で、試行を1回数える。上限を超えていれば 429。
/// 返す端末は、照合に通ったときに `release` へ渡す。
fn acquire_attempt(
    limiter: &crate::auth::LoginRateLimiter,
    username: &str,
) -> Result<Option<String>, AppError> {
    let client = super::operations::current_client_ip();
    if !limiter.try_acquire(client.as_deref(), username) {
        return Err(AppError::TooManyRequests);
    }
    Ok(client)
}

/// ログイン中の利用者の今のパスワードを確かめる。
async fn verify_current_password(
    state: &AppState,
    user: &AuthUser,
    current_password: String,
) -> Result<(), AppError> {
    // ログイン中でも、乗っ取ったセッションからの現在パスワードの総当たりを防ぐため
    // ログインと同じレートリミッターを流用する(端末とユーザー名のキーが同じなので、
    // 同じ端末からのログイン試行とこのAPIの試行は同じ枠を共有する)。
    let client = acquire_attempt(&state.login_rate_limiter, &user.username)?;

    // `AuthUser` はDBから引き直した最新の情報だが、パスワードハッシュは持たない
    // (→ crate::auth::AuthUser)。検証のためだけに再取得する。
    let row = sqlx::query!("SELECT password_hash FROM users WHERE id = ?", user.id)
        .fetch_optional(&state.pool)
        .await?;
    let Some(row) = row else {
        // 検証の直前にアカウントが削除された場合。
        return Err(AppError::Unauthorized);
    };

    let ok = run_blocking(move || auth::verify_password(&current_password, &row.password_hash))
        .await??;
    if !ok {
        return Err(AppError::IncorrectCurrentPassword);
    }
    state
        .login_rate_limiter
        .release(client.as_deref(), &user.username);
    Ok(())
}

/// 自分のリカバリコードを作り直す (→ docs/access.md「リカバリコード」)。前のものは無効になる。
/// パスワードの確かめ直しを求める。
#[utoipa::path(
    post,
    path = "/auth/recovery-code",
    responses(
        (status = OK, description = "作り直したリカバリコード", body = RecoveryCodeResponse),
        (status = 401, description = "未ログイン", body = crate::error::ErrorResponse),
        (status = 403, description = "パスワードの確かめ直しが要る", body = crate::error::ErrorResponse),
        (status = 409, description = "このコンピューターのユーザーにはリカバリコードを発行できない", body = crate::error::ErrorResponse),
    )
)]
async fn create_recovery_code(
    user: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<RecoveryCodeResponse>, AppError> {
    if user.is_owner {
        return Err(AppError::OwnerAccountLocked);
    }
    user.require_confirmation().await?;

    let _users_guard = state.users_write_lock.lock().await;
    super::users::reject_owner(&state.pool, user.id).await?;

    let (recovery_code, hash) = auth::new_recovery_code().await?;
    sqlx::query!(
        "UPDATE users SET recovery_code_hash = ?, recovery_code_created_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?",
        hash,
        user.id
    )
    .execute(&state.pool)
    .await?;
    record_or_warn(&state.pool, &OpRecord::new(Op::CreateRecoveryCode, &user)).await;
    Ok(Json(RecoveryCodeResponse { recovery_code }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct RecoverRequest {
    username: String,
    recovery_code: String,
    new_password: String,
}

/// リカバリコードで利用者のパスワードを再設定し、ログインさせる (→ docs/access.md「リカバリコード」)。
/// コードは使い切り、新しいものを作って返す。
#[utoipa::path(
    post,
    path = "/auth/recover",
    request_body = RecoverRequest,
    responses(
        (status = OK, description = "再設定した利用者 (このセッションでログイン済み) と新しいリカバリコード", body = UserWithRecoveryCodeResponse),
        (status = 401, description = "ユーザー名かリカバリコードが違う (理由は区別しない)", body = crate::error::ErrorResponse),
        (status = 409, description = "照合の後に、ほかの操作でコードが変わった", body = crate::error::ErrorResponse),
        (status = 422, description = "新しいパスワードが下限より短い", body = crate::error::ErrorResponse),
        (status = 429, description = "リカバリコードの試行が多すぎる", body = crate::error::ErrorResponse),
    )
)]
async fn recover(
    session: Session,
    State(state): State<AppState>,
    AppJson(payload): AppJson<RecoverRequest>,
) -> Result<Json<UserWithRecoveryCodeResponse>, AppError> {
    super::password_policy::check_new_password(&state.pool, &payload.new_password).await?;

    // ログインと同じく、Argon2 の照合より前に絞る。ログインとは別の枠にして、
    // こちらを叩かれても管理者がログインできなくならないようにする。
    // ログインと同じく、前後の空白を落としてから照合する。
    let username = payload.username.trim();
    let client = acquire_attempt(&state.recovery_rate_limiter, username)?;
    let verified =
        auth::verify_recovery_code(&state.pool, username, &payload.recovery_code).await?;
    let Some((user_id, used_hash)) = verified else {
        let err = AppError::InvalidRecoveryCode;
        record_failed_sign_in(&state, Op::Recover, username, &err).await;
        return Err(err);
    };
    state
        .recovery_rate_limiter
        .release(client.as_deref(), username);

    let password_hash = auth::hash_password_blocking(&payload.new_password).await?;
    let (recovery_code, recovery_hash) = auth::new_recovery_code().await?;
    // 照合に使ったコードのままの行だけ書く。同じコードで同時に2回戻されても、通るのは1回だけ。
    // 世代を進めて、ほかの端末のログインを切る (→ docs/access.md「ロールと操作」)。
    let user = sqlx::query!(
        r#"UPDATE users SET password_hash = ?, recovery_code_hash = ?,
                  recovery_code_created_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
                  session_generation = session_generation + 1
           WHERE id = ? AND recovery_code_hash = ?
           RETURNING username, role as "role: Role", is_owner as "is_owner: bool", session_generation"#,
        password_hash,
        recovery_hash,
        user_id,
        used_hash
    )
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| AppError::Conflict("recovery code was changed concurrently".to_string()))?;
    record_or_warn(
        &state.pool,
        &OpRecord::by(Op::Recover, Some(user_id), &user.username),
    )
    .await;

    start_session(
        &session,
        user_id,
        &auth::credential_fingerprint(&password_hash),
        user.session_generation,
    )
    .await?;
    Ok(Json(UserWithRecoveryCodeResponse {
        user: UserResponse {
            id: user_id,
            username: user.username,
            role: user.role,
            has_recovery_code: true,
            is_owner: user.is_owner,
        },
        recovery_code,
    }))
}

#[derive(Deserialize)]
struct WindowQuery {
    key: Option<String>,
    next: Option<String>,
}

/// アプリ内で発行された鍵を使い、本人としてログインする（docs/access.md「このコンピューターのユーザー」）。
#[utoipa::path(
    get,
    path = "/auth/window",
    params(
        ("key" = Option<String>, Query, description = "アプリが発行した使い切りの鍵"),
        ("next" = Option<String>, Query, description = "ログイン後に開くサイト内のパス"),
    ),
    responses(
        (status = 303, description = "ウィンドウにログインした"),
        (status = 404, description = "鍵が無効", body = crate::error::ErrorResponse),
    )
)]
async fn window_login(
    _: LocalRequest,
    State(state): State<AppState>,
    session: Session,
    query: Result<Query<WindowQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Redirect, AppError> {
    let Query(query) = query.map_err(|_| AppError::NotFound)?;
    let owner = state.owner.as_ref().ok_or(AppError::NotFound)?;
    if !query
        .key
        .as_deref()
        .is_some_and(|key| owner.keys.consume(key))
    {
        return Err(AppError::NotFound);
    }
    {
        // 戻した後に作れなかったときなど、無ければここで作る。次に起動するまでウィンドウに入れなくならないため。
        let _users_guard = state.users_write_lock.lock().await;
        crate::owner::ensure_owner_account(&state.pool, &owner.os_name).await?;
    }
    let row = sqlx::query!(
        r#"SELECT id as "id!", password_hash, session_generation FROM users WHERE is_owner = 1"#
    )
    .fetch_optional(&state.pool)
    .await?
    .ok_or(AppError::NotFound)?;
    start_session(
        &session,
        row.id,
        &auth::credential_fingerprint(&row.password_hash),
        row.session_generation,
    )
    .await?;
    session
        .insert(auth::SESSION_WINDOW_KEY, true)
        .await
        .map_err(auth::Error::Session)?;
    let target = query
        .next
        .as_deref()
        .and_then(safe_next_path)
        .unwrap_or("/");
    Ok(Redirect::to(target))
}

fn safe_next_path(next: &str) -> Option<&str> {
    (next.starts_with('/')
        && !next.starts_with("//")
        && !next.contains('\\')
        && !next.chars().any(char::is_control))
    .then_some(next)
}

async fn set_owner_hash(
    OwnerWindow(user): &OwnerWindow,
    state: &AppState,
    hash: &str,
) -> Result<StatusCode, AppError> {
    // 前の版で作ったリカバリコードがあれば、一緒に消す。この利用者はコードを作り直せないので、
    // 人に知られたコードを無効にする手段が、ほかに無いため。
    let generation = sqlx::query_scalar!(
        "UPDATE users SET password_hash = ?, recovery_code_hash = NULL, recovery_code_created_at = NULL, session_generation = session_generation + 1 WHERE id = ? AND is_owner = 1 RETURNING session_generation",
        hash,
        user.id
    )
    .fetch_optional(&state.pool)
    .await?
    .ok_or(AppError::Forbidden)?;
    record_or_warn(&state.pool, &OpRecord::new(Op::ChangePassword, user)).await;
    let session = &user.user_session()?.session;
    auth::mark_session_generation(session, generation).await?;
    auth::mark_password_confirmed(session, &auth::credential_fingerprint(hash)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// このコンピューターのユーザーが、アプリのウィンドウから送った要求だけを通す
/// (→ docs/access.md「このコンピューターのユーザー」)。
pub(super) struct OwnerWindow(AuthUser);

impl axum::extract::FromRequestParts<AppState> for OwnerWindow {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &AppState,
    ) -> Result<Self, AppError> {
        match auth::Viewer::from_request_parts(parts, state).await? {
            auth::Viewer::User(user) if user.is_owner && user.window_session => Ok(Self(user)),
            auth::Viewer::User(_) => Err(AppError::Forbidden),
            // 長く使わずにログインが切れたウィンドウ。画面が 401 を受けて、新しい鍵でログインし直す。
            auth::Viewer::Anonymous => Err(AppError::Unauthorized),
        }
    }
}

/// ブラウザーから使うパスワードを設定する（docs/access.md「このコンピューターのユーザー」）。
#[utoipa::path(
    put,
    path = "/auth/owner-password",
    request_body = ChangePasswordRequest,
    responses(
        (status = 204, description = "パスワードを設定した"),
        (status = 401, description = "ログインが切れている", body = crate::error::ErrorResponse),
        (status = 403, description = "ウィンドウの本人ではない", body = crate::error::ErrorResponse),
        (status = 422, description = "パスワードが短い", body = crate::error::ErrorResponse),
    )
)]
async fn set_owner_password(
    window: OwnerWindow,
    State(state): State<AppState>,
    AppJson(payload): AppJson<ChangePasswordRequest>,
) -> Result<StatusCode, AppError> {
    super::password_policy::check_new_password(&state.pool, &payload.new_password).await?;
    let hash = auth::hash_password_blocking(&payload.new_password).await?;
    set_owner_hash(&window, &state, &hash).await
}

/// ブラウザー用パスワードを消す（docs/access.md「このコンピューターのユーザー」）。
#[utoipa::path(
    delete,
    path = "/auth/owner-password",
    responses(
        (status = 204, description = "パスワードを消した"),
        (status = 401, description = "ログインが切れている", body = crate::error::ErrorResponse),
        (status = 403, description = "ウィンドウの本人ではない", body = crate::error::ErrorResponse),
    )
)]
async fn delete_owner_password(
    window: OwnerWindow,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    set_owner_hash(&window, &state, "").await
}

pub(crate) fn router() -> OpenApiRouter<AppState> {
    // `routes!(a, b, c)` は「同一パスに複数メソッド」をまとめる書き方で、
    // パスの異なるハンドラを1回の呼び出しに詰めると内部でメソッドが衝突するため、
    // パスごとに`.routes()`を分けて呼ぶ。
    OpenApiRouter::new()
        .routes(routes!(login))
        .routes(routes!(logout))
        .routes(routes!(me))
        .routes(routes!(confirm_password))
        .routes(routes!(change_password))
        .routes(routes!(change_username))
        .routes(routes!(delete_account))
        .routes(routes!(create_recovery_code))
        .routes(routes!(recover))
        .routes(routes!(window_login))
        .routes(routes!(set_owner_password, delete_owner_password))
}

#[cfg(test)]
mod tests {
    use super::safe_next_path;

    #[test]
    fn safe_next_path_rejects_a_double_slash_prefix() {
        assert_eq!(safe_next_path("//evil"), None);
    }

    #[test]
    fn safe_next_path_rejects_backslashes() {
        assert_eq!(safe_next_path(r"/account\settings"), None);
    }

    #[test]
    fn safe_next_path_rejects_control_characters() {
        for path in ["/a\nb", "/a\rb", "/a\tb", "/a\u{7f}b"] {
            assert_eq!(safe_next_path(path), None);
        }
    }

    #[test]
    fn safe_next_path_requires_a_leading_slash() {
        assert_eq!(safe_next_path("account"), None);
        assert_eq!(safe_next_path(""), None);
    }

    #[test]
    fn safe_next_path_preserves_the_path_query_and_fragment() {
        let path = "/account?tab=settings#password";
        assert_eq!(safe_next_path(path), Some(path));
        assert_eq!(safe_next_path("/"), Some("/"));
    }
}
