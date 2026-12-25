//! アプリのウィンドウの操作と、このコンピューターだけの設定の口。どれも、トレイのイベントループに頼む
//! (→ `crate::computer`、docs/distribution.md「システムトレイ (`weblav`)」、docs/architecture.md「アプリのウィンドウ」)。

use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::auth::OwnerWindow;
use super::local::LocalRequest;
use crate::computer::{AppRequest, CloseAnswer, ComputerSettings, ComputerSettingsChange};
use crate::error::{AppError, AppJson};
use crate::state::AppState;

/// 受け付ける印の長さ。デスクトップが作る印は、長くてもこの数分の1。
const MAX_ACTIVATION_TOKEN_BYTES: usize = 1024;

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct ShowWindowRequest {
    /// 起動したときにデスクトップから受け取った、ウィンドウを前に出してよい印 (Linux)。
    activation_token: Option<String>,
}

/// イベントループの答えを待つ上限。終了の途中や、OS の窓を出している間は答えられないので、待ち続けない。
const SETTINGS_TIMEOUT: Duration = Duration::from_secs(5);

/// アプリのウィンドウを前に出す。開いていなければ開く。
///
/// ADR: 本文を JSON に限る。ほかのサイトのページがこの PC のブラウザーから送ろうとしても、
/// JSON は CORS の事前の確認が要り、そこで止まるため。
#[utoipa::path(
    post,
    path = "/app/show-window",
    request_body = ShowWindowRequest,
    responses(
        (status = 204, description = "ウィンドウを出すよう伝えた"),
        (status = 404, description = "ウィンドウを持たないか、この PC の中からの要求でない", body = crate::error::ErrorResponse),
    )
)]
async fn show_window(
    _: LocalRequest,
    State(state): State<AppState>,
    AppJson(payload): AppJson<ShowWindowRequest>,
) -> Result<StatusCode, AppError> {
    let token = payload
        .activation_token
        .filter(|token| is_activation_token(token));
    ask(&state, AppRequest::ShowWindow(token))
}

/// イベントループに頼む。ウィンドウを持たないサーバー (`weblav-service`) や、終わりかけのときは 404。
fn ask(state: &AppState, request: AppRequest) -> Result<StatusCode, AppError> {
    let owner = state.owner.as_ref().ok_or(AppError::NotFound)?;
    if (owner.app)(request) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(AppError::NotFound)
    }
}

/// WebLAV を終了する。保存していない変更などがあれば、アプリが確かめてから終わる。
#[utoipa::path(
    post,
    path = "/app/quit",
    responses(
        (status = 204, description = "終了するよう伝えた"),
        (status = 401, description = "ログインが切れている", body = crate::error::ErrorResponse),
        (status = 403, description = "ウィンドウの本人ではない", body = crate::error::ErrorResponse),
        (status = 404, description = "アプリが終わりかけている", body = crate::error::ErrorResponse),
    )
)]
async fn quit(_: OwnerWindow, State(state): State<AppState>) -> Result<StatusCode, AppError> {
    ask(&state, AppRequest::Quit)
}

/// ウィンドウを閉じるときの問いに答える。聞いていないときの答えは、アプリが捨てる。
#[utoipa::path(
    post,
    path = "/app/close",
    request_body = CloseAnswer,
    responses(
        (status = 204, description = "答えを伝えた"),
        (status = 401, description = "ログインが切れている", body = crate::error::ErrorResponse),
        (status = 403, description = "ウィンドウの本人ではない", body = crate::error::ErrorResponse),
        (status = 404, description = "アプリが終わりかけている", body = crate::error::ErrorResponse),
    )
)]
async fn answer_close(
    _: OwnerWindow,
    State(state): State<AppState>,
    AppJson(answer): AppJson<CloseAnswer>,
) -> Result<StatusCode, AppError> {
    ask(&state, AppRequest::CloseAnswered(answer))
}

/// このコンピューターの設定を読む。
#[utoipa::path(
    get,
    path = "/app/settings",
    responses(
        (status = OK, body = ComputerSettings, description = "今の状態"),
        (status = 401, description = "ログインが切れている", body = crate::error::ErrorResponse),
        (status = 403, description = "ウィンドウの本人ではない", body = crate::error::ErrorResponse),
        (status = 404, description = "アプリが終わりかけている", body = crate::error::ErrorResponse),
    )
)]
async fn get_computer_settings(
    _: OwnerWindow,
    State(state): State<AppState>,
) -> Result<Json<ComputerSettings>, AppError> {
    computer_settings(&state, ComputerSettingsChange::default()).await
}

/// このコンピューターの設定を変える。渡した項目だけを変え、変えた後の実際の状態を返す。
#[utoipa::path(
    patch,
    path = "/app/settings",
    request_body = ComputerSettingsChange,
    responses(
        (status = OK, body = ComputerSettings, description = "変えた後の状態。OS が受け付けなければ、変わらないまま返る"),
        (status = 401, description = "ログインが切れている", body = crate::error::ErrorResponse),
        (status = 403, description = "ウィンドウの本人ではない", body = crate::error::ErrorResponse),
        (status = 404, description = "アプリが終わりかけている", body = crate::error::ErrorResponse),
        (status = 422, description = "知らない値や項目", body = crate::error::ErrorResponse),
    )
)]
async fn update_computer_settings(
    _: OwnerWindow,
    State(state): State<AppState>,
    AppJson(change): AppJson<ComputerSettingsChange>,
) -> Result<Json<ComputerSettings>, AppError> {
    computer_settings(&state, change).await
}

async fn computer_settings(
    state: &AppState,
    change: ComputerSettingsChange,
) -> Result<Json<ComputerSettings>, AppError> {
    let (reply, answer) = tokio::sync::oneshot::channel();
    ask(state, AppRequest::Settings(change, reply))?;
    match tokio::time::timeout(SETTINGS_TIMEOUT, answer).await {
        Ok(Ok(settings)) => Ok(Json(settings)),
        // 答えずに終わった。
        Ok(Err(_)) => Err(AppError::NotFound),
        Err(_) => Err(AppError::Io(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "the app did not answer about its settings",
        ))),
    }
}

/// デスクトップに渡してよい形か。合わないものは、印が無いのと同じに扱う。
fn is_activation_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_ACTIVATION_TOKEN_BYTES
        && !token.chars().any(char::is_control)
}

pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(show_window))
        .routes(routes!(quit))
        .routes(routes!(answer_close))
        .routes(routes!(get_computer_settings, update_computer_settings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_printable_tokens_are_passed_to_the_desktop() {
        assert!(is_activation_token("gnome-shell-1234_TIME5678"));
        for token in ["", "a\0b", "a\nb", &"x".repeat(1025)] {
            assert!(!is_activation_token(token), "{token:?}");
        }
    }
}
