//! 重ねて起動した WebLAV が、動いているほうにウィンドウを前に出してもらう口
//! (→ docs/distribution.md「システムトレイ (`weblav`)」、docs/architecture.md「アプリのウィンドウ」)。

use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::local::LocalRequest;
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
    let owner = state.owner.as_ref().ok_or(AppError::NotFound)?;
    let token = payload
        .activation_token
        .filter(|token| is_activation_token(token));
    if (owner.show_window)(token) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(AppError::NotFound)
    }
}

/// デスクトップに渡してよい形か。合わないものは、印が無いのと同じに扱う。
fn is_activation_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_ACTIVATION_TOKEN_BYTES
        && !token.chars().any(char::is_control)
}

pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(show_window))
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
