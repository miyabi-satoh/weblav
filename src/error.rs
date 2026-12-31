use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Request};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;
use utoipa::ToSchema;

/// エラーとその原因(source)チェーンを1つの文字列に組み立てる。
/// `thiserror` の `#[error(...)]` は最上位のメッセージしか出さないため、
/// DB接続の失敗理由等の詳細を落とさないように辿る。
/// 本体の起動失敗と `weblav-cli` の両方で使う。
pub fn error_chain(err: &(dyn std::error::Error + 'static)) -> String {
    let mut chain = err.to_string();
    let mut source = err.source();
    while let Some(err) = source {
        chain.push_str("\ncaused by: ");
        chain.push_str(&err.to_string());
        source = err.source();
    }
    chain
}

/// API全体で共通のエラー型。バリアントは実際にそれを生成する箇所ができた時点で追加する
/// (投機的に増やさない)。
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("not found")]
    NotFound,
    #[error("database error")]
    Database(#[from] sqlx::Error),
    #[error("unauthorized")]
    Unauthorized,
    /// ログイン済みだが権限(role)が不足している場合。未ログインの`Unauthorized`とは
    /// 区別する: frontendが「ログイン画面に誘導する」か「権限がない旨を伝える」かを
    /// 区別できるようにするため。
    #[error("forbidden")]
    Forbidden,
    /// WebLAV を実行しているユーザーで許されない操作（docs/access.md「WebLAV を実行しているユーザー」）。
    #[error("the user running WebLAV is protected")]
    OwnerAccountLocked,
    #[error("invalid credentials")]
    InvalidCredentials,
    /// パスワードの確かめ直しで、入力した今のパスワードが違う場合。ログイン失敗の
    /// `InvalidCredentials`とは別コードにする(あちらの文言は「ユーザー名またはパスワード」
    /// で、確かめ直しのダイアログにはユーザー名の欄が無いため)。
    #[error("incorrect current password")]
    IncorrectCurrentPassword,
    /// 確かめ直しが要る操作 (→ docs/access.md「操作の前のパスワードの確認」) で、
    /// 最後にパスワードを確かめてから時間がたっている場合。frontend はこのコードを見て
    /// パスワードを聞き、確かめてから同じ要求を送り直す。
    #[error("password confirmation required")]
    PasswordConfirmationRequired,
    /// リカバリコードでの再設定に失敗した場合 (→ docs/access.md「リカバリコード」)。ユーザーがいない・
    /// コードが無い・違う、を区別しない。
    #[error("invalid recovery code")]
    InvalidRecoveryCode,
    #[error("too many requests")]
    TooManyRequests,
    /// リクエストボディが不正(JSONとして解釈できない・必須フィールド欠落・
    /// `Content-Type` が `application/json` でない等)。`axum::Json` の rejection を
    /// そのまま返すと共通envelopeにならないため、`AppJson` 経由でここに変換する。
    #[error("{message}")]
    InvalidJson { status: StatusCode, message: String },
    /// リクエストボディはJSONとして正しいが、値が業務ルールを満たさない場合
    /// (タイトルが空・URLのスキームがhttp(s)でない等)。`InvalidJson`は
    /// デシリアライズ自体の失敗用なのでこちらは別バリアントにする。
    /// codeは`InvalidJson`と同じ`invalid_request_body`にまとめる
    /// (frontend/利用者から見ればどちらも「入力内容を確認してください」で変わらないため)。
    #[error("{0}")]
    Validation(String),
    /// `Validation` のうち、画面が具体的な文言を組み立てられるよう内訳を添えるもの
    /// (→ `api::error_detail`)。`message` は英語のデバッグ用で、表示には使わない。
    #[error("{message}")]
    ValidationDetailed {
        message: String,
        detail: crate::api::error_detail::ValidationDetail,
    },
    /// パスワードハッシュの検証自体が失敗した場合(DB内のハッシュが壊れている等)。
    /// 「パスワードが違う」とは区別する: こちらはクライアント起因ではないため5xx。
    #[error("internal error")]
    Internal(#[from] crate::auth::Error),
    /// アプリケーションが前提とする不変条件が崩れている場合(例: `type = 'link'` の行に
    /// `url` が無い)。書き込み経路が正しければ起こらないはずだが、クライアント起因の
    /// 4xxとして握り潰すより5xxで検知できるようにしておく。
    #[error("data integrity error: {0}")]
    DataIntegrity(&'static str),
    /// folder コンテンツのファイル配信・一覧取得中に発生したファイルシステムエラー。
    /// 「パスが存在しない/権限が無い」等はパストラバーサル対策と合わせて呼び出し側で
    /// `NotFound` に変換するため、ここに来るのはそれ以外の想定外のI/Oエラー(クライアント
    /// 起因ではないため5xx)。
    #[error("io error")]
    Io(#[from] std::io::Error),
    /// `axum::extract::Multipart` の読み取り中に発生したエラー(不正なmultipart構造・
    /// フィールド単体のサイズ超過等)。`AppJson`のJSON rejection変換
    /// (`json_rejection_to_app_error`)と同じ方針で、ここで共通envelopeに変換する。
    #[error("{message}")]
    InvalidMultipart { status: StatusCode, message: String },
    /// 同じ資源に対する操作が既に走っている場合 (アーカイブの走査が二重に要求された等)。
    /// クライアントは時間を置いて再試行すればよく、入力自体は正しいため
    /// `Validation` とは区別する。
    #[error("{0}")]
    Conflict(String),
    /// ライブラリをスキャンしている間に、場所を変えようとした。待てばできることを伝えるため `Conflict` と分ける
    /// (→ docs/archive.md「スキャン」)。
    #[error("the library is being scanned")]
    ScanRunning,
    /// `config.toml` が読めない形になっている場合 (起動した後に手で書き換えた等)。
    /// 管理画面から書き換えると手で書いた内容を消すので、直してもらうよう伝える
    /// (→ `api::server_settings`)。
    #[error("{0}")]
    ConfigUnreadable(String),
    /// アップロードされたファイルが`config.upload.max_size_mb`(`RunningSettings::upload_max_bytes`)を
    /// 超えた場合。ストリーミング中に自前でカウントして検知する(`InvalidMultipart`の
    /// サイズ超過はサーバー全体の受付上限`DefaultBodyLimit`側の話で、こちらは
    /// アプリケーションが定める実際の上限)。
    #[error("file too large")]
    FileTooLarge,
    /// 置き先のディスクの形式が、この大きさのファイルを持てない (FAT32 の 4GB など。→ `api::shares::fsops`)。
    /// こちらが決めた上限の `FileTooLarge` と分けるのは、置き先を変えれば置けると伝えるため。
    #[error("the file is too large for the destination disk")]
    FileTooLargeForDisk,
    /// 共有のある NAS や外付けのディスクにつながらない場合 (→ `folder_reach`)。
    /// 「見つからない」と分けるのは、画面が「しばらくしてから開き直す」と伝えられるようにするため。
    #[error("the shared folder is not reachable")]
    FolderUnreachable,
    /// 共有の置き先に空きが足りない (→ `api::shares::fsops`)。
    #[error("not enough free space")]
    InsufficientStorage,
    /// ごみ箱を使えない場所 (ネットワークのドライブなど) で、ごみ箱へ送ろうとした (→ `api::shares::fsops`)。
    /// 画面は「元に戻せません」と伝えて、完全に消すかを選び直させる。
    #[error("the trash is not available here")]
    TrashUnavailable,
    /// 上書きで、ごみ箱を使える場所なのに、今あるものをごみ箱へ送れなかった (Windows で、ごみ箱に入らない大きさのものなど)。
    /// `TrashUnavailable` と分けるのは、先に消せば置けると伝えるため (→ `api::shares::fsops`)。
    #[error("the existing item could not be moved to the trash")]
    OverwriteNotTrashed,
    /// ほかのアプリが開いていて、名前の変更・移動・削除ができない (Windows の共有違反など)。
    #[error("the file is in use")]
    EntryInUse,
    /// OS が書き込みを許さない (読み取り専用の共有・権限が無い)。
    #[error("the shared folder is read-only")]
    ShareReadOnly,
    /// 別のディスクへの移動で、置き先には全部置けたが、元を消し切れなかった (→ `api::shares::fsops::move_entry`)。
    /// 「途中で止まった」と分けるのは、置き先のほうが完全だと伝え、やり直しの上書きで完全な写しを壊させないため。
    #[error("moved, but some items were left at the source")]
    MoveSourceLeft,
    /// 別のディスクへ動かすものの中に、リンク (シンボリックリンク・ジャンクション) がある (→ `api::shares::fsops::move_entry`)。
    /// 別のディスクへは写してから元を消し、写すときはリンクを飛ばすので、動かすとリンクが黙って無くなるため。
    /// 動かす途中で初めて分かるので、422 の内訳でなく、裏で続く処理の結果にも載る `code` で伝える。
    #[error("cannot move links to another disk")]
    MoveContainsLinks,
}

/// API エラーの機械可読なコード。frontend はこの値で表示文言を選ぶ。
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotFound,
    DatabaseUnavailable,
    Unauthorized,
    Forbidden,
    /// WebLAV を実行しているユーザーで許されない操作。
    OwnerAccountLocked,
    InvalidCredentials,
    IncorrectCurrentPassword,
    PasswordConfirmationRequired,
    InvalidRecoveryCode,
    TooManyRequests,
    InvalidRequestBody,
    FileTooLarge,
    FileTooLargeForDisk,
    InternalError,
    Conflict,
    ScanRunning,
    ConfigUnreadable,
    FolderUnreachable,
    InsufficientStorage,
    TrashUnavailable,
    OverwriteNotTrashed,
    EntryInUse,
    ShareReadOnly,
    MoveSourceLeft,
    MoveContainsLinks,
}

/// JSON に出る値と同じ文字列 (`not_found` など)。一覧を二重に持たないよう serde から作る。
impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.serialize(f)
    }
}

/// 別のタスクの失敗 (panic 等)。クライアント起因ではないので `Io` にまとめる。
impl From<tokio::task::JoinError> for AppError {
    fn from(err: tokio::task::JoinError) -> Self {
        AppError::Io(std::io::Error::other(err))
    }
}

/// ユーザー作成の失敗。ユーザー管理で画面に返す。
impl From<crate::auth::CreateUserError> for AppError {
    fn from(err: crate::auth::CreateUserError) -> Self {
        use crate::auth::CreateUserError;
        match err {
            CreateUserError::UsernameTaken(name) => username_taken(name),
            CreateUserError::Db(err) => AppError::Database(err),
            CreateUserError::Hash(err) => AppError::Internal(err),
        }
    }
}

/// ユーザー名の変更の失敗。重なりは作成と同じ形で返す。
impl From<crate::auth::RenameUserError> for AppError {
    fn from(err: crate::auth::RenameUserError) -> Self {
        use crate::auth::RenameUserError;
        match err {
            RenameUserError::UsernameTaken(name) => username_taken(name),
            RenameUserError::NotFound => AppError::NotFound,
            RenameUserError::Db(err) => AppError::Database(err),
        }
    }
}

fn username_taken(name: String) -> AppError {
    AppError::ValidationDetailed {
        message: "username is already taken".to_string(),
        detail: crate::api::error_detail::ValidationDetail::UsernameTaken { name },
    }
}

impl AppError {
    /// 応答に載せる機械可読な code。裏で続く処理の失敗を、後から同じ code で伝えるのに使う。
    pub fn code(&self) -> ErrorCode {
        self.status_and_code().1
    }

    fn status_and_code(&self) -> (StatusCode, ErrorCode) {
        match self {
            Self::NotFound => (StatusCode::NOT_FOUND, ErrorCode::NotFound),
            Self::Database(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                ErrorCode::DatabaseUnavailable,
            ),
            // ログイン前 / セッション切れ。「間違ったパスワード」とは別コードにして、
            // frontendが「ログイン画面に誘導する」か「パスワードが違うと伝える」かを
            // 区別できるようにする。
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, ErrorCode::Unauthorized),
            Self::Forbidden => (StatusCode::FORBIDDEN, ErrorCode::Forbidden),
            Self::OwnerAccountLocked => (StatusCode::CONFLICT, ErrorCode::OwnerAccountLocked),
            Self::InvalidCredentials => (StatusCode::UNAUTHORIZED, ErrorCode::InvalidCredentials),
            Self::IncorrectCurrentPassword => (
                StatusCode::UNAUTHORIZED,
                ErrorCode::IncorrectCurrentPassword,
            ),
            // ログインは生きているので 401 にしない (401 は frontend がログインへ送る)。
            Self::PasswordConfirmationRequired => (
                StatusCode::FORBIDDEN,
                ErrorCode::PasswordConfirmationRequired,
            ),
            Self::InvalidRecoveryCode => (StatusCode::UNAUTHORIZED, ErrorCode::InvalidRecoveryCode),
            Self::TooManyRequests => (StatusCode::TOO_MANY_REQUESTS, ErrorCode::TooManyRequests),
            Self::InvalidJson { status, .. } => (*status, ErrorCode::InvalidRequestBody),
            Self::Validation(_) | Self::ValidationDetailed { .. } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                ErrorCode::InvalidRequestBody,
            ),
            Self::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, ErrorCode::InternalError),
            Self::DataIntegrity(_) => (StatusCode::INTERNAL_SERVER_ERROR, ErrorCode::InternalError),
            Self::Io(_) => (StatusCode::INTERNAL_SERVER_ERROR, ErrorCode::InternalError),
            // ペイロード過大(413)は`file_too_large`にまとめる。それ以外のmultipart不正は
            // `invalid_request_body`(JSON不正と同じコード。frontendから見た意味は同じ)。
            Self::InvalidMultipart { status, .. } => {
                let code = if *status == StatusCode::PAYLOAD_TOO_LARGE {
                    ErrorCode::FileTooLarge
                } else {
                    ErrorCode::InvalidRequestBody
                };
                (*status, code)
            }
            Self::Conflict(_) => (StatusCode::CONFLICT, ErrorCode::Conflict),
            Self::ScanRunning => (StatusCode::CONFLICT, ErrorCode::ScanRunning),
            Self::ConfigUnreadable(_) => (StatusCode::CONFLICT, ErrorCode::ConfigUnreadable),
            Self::FileTooLarge => (StatusCode::PAYLOAD_TOO_LARGE, ErrorCode::FileTooLarge),
            Self::FileTooLargeForDisk => (
                StatusCode::PAYLOAD_TOO_LARGE,
                ErrorCode::FileTooLargeForDisk,
            ),
            Self::FolderUnreachable => (
                StatusCode::SERVICE_UNAVAILABLE,
                ErrorCode::FolderUnreachable,
            ),
            Self::InsufficientStorage => (
                StatusCode::INSUFFICIENT_STORAGE,
                ErrorCode::InsufficientStorage,
            ),
            Self::TrashUnavailable => (StatusCode::CONFLICT, ErrorCode::TrashUnavailable),
            Self::OverwriteNotTrashed => (StatusCode::CONFLICT, ErrorCode::OverwriteNotTrashed),
            Self::EntryInUse => (StatusCode::CONFLICT, ErrorCode::EntryInUse),
            Self::ShareReadOnly => (StatusCode::CONFLICT, ErrorCode::ShareReadOnly),
            Self::MoveSourceLeft => (StatusCode::CONFLICT, ErrorCode::MoveSourceLeft),
            Self::MoveContainsLinks => (StatusCode::CONFLICT, ErrorCode::MoveContainsLinks),
        }
    }
}

/// レスポンスボディの共通envelope。`code` が機械可読な契約(frontendはこちらでi18nする)、
/// `message` は英語のデバッグ用の説明文で、画面には出さない。
///
/// 汎用の文言では直しようがない422には `detail` を添える。こちらも機械可読な契約で、
/// 画面が値を差し込んで文言を組み立てる (→ `api::error_detail`)。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ErrorResponse {
    error: ErrorBody,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct ErrorBody {
    code: ErrorCode,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<crate::api::error_detail::ValidationDetail>,
}

/// 応答の後に、同じ形で失敗を伝え直すときにも使う (→ `api::archive` の `FinishedRescanResponse`)。
impl From<&AppError> for ErrorResponse {
    fn from(err: &AppError) -> Self {
        let detail = match err {
            AppError::ValidationDetailed { detail, .. } => Some(detail.clone()),
            _ => None,
        };
        Self {
            error: ErrorBody {
                code: err.code(),
                message: err.to_string(),
                detail,
            },
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, _) = self.status_and_code();
        if status.is_server_error() {
            // Debugでログに出す: `Database`バリアントの元の sqlx::Error まで残すため。
            // レスポンスボディ側(Display)はDB内部の詳細を漏らさない定型文のまま。
            tracing::error!(error = ?self, "API error");
        }
        (status, Json(ErrorResponse::from(&self))).into_response()
    }
}

/// `axum::Json` の代わりに使うJSON body エクストラクタ。
/// 抽出失敗(不正なJSON・必須フィールド欠落・`Content-Type` 不一致)を、素の
/// axumレスポンスではなく `AppError`(共通envelope)に変換する。
pub struct AppJson<T>(pub T);

impl<S, T> FromRequest<S> for AppJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(AppJson(value)),
            Err(rejection) => Err(json_rejection_to_app_error(rejection)),
        }
    }
}

fn json_rejection_to_app_error(rejection: JsonRejection) -> AppError {
    AppError::InvalidJson {
        status: rejection.status(),
        message: rejection.body_text(),
    }
}

/// ブロッキング処理を `spawn_blocking` に載せて完了を待つ。
pub(crate) async fn run_blocking<F, T>(f: F) -> Result<T, AppError>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    Ok(tokio::task::spawn_blocking(f).await?)
}

/// `axum::extract::multipart::MultipartError` を共通envelopeに変換する。
/// `json_rejection_to_app_error` と同じ方針(ライブラリ側のstatus/body_textをそのまま使う)。
pub fn multipart_error_to_app_error(err: axum::extract::multipart::MultipartError) -> AppError {
    AppError::InvalidMultipart {
        status: err.status(),
        message: err.body_text(),
    }
}
