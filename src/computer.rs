//! このコンピューターだけの操作と設定 (終了・ログイン時に起動・メニューの表示言語・ウィンドウを閉じたときの動き)。
//! 持っているのはトレイのイベントループで、API (`api::app_window`) はここの頼みを送って答えを待つ
//! (→ docs/architecture.md「アプリのウィンドウ」)。

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::config::{OnClose, TrayLanguage};

/// サーバーから、トレイのイベントループへの頼み。
pub enum AppRequest {
    /// ウィンドウを前に出す。引数は、デスクトップから受け取った印 (→ `api::app_window`)。
    ShowWindow(Option<String>),
    /// 離れてよいかを確かめてから終了する。トレイの「終了」と同じ。
    Quit,
    /// ウィンドウを閉じたときの問いへの答え。
    CloseAnswered(CloseAnswer),
    /// 設定を変え (何も渡さなければ読むだけ)、変えた後の実際の状態を返す。
    Settings(ComputerSettingsChange, SettingsReply),
}

/// `AppRequest::Settings` の答えの送り先。
pub type SettingsReply = tokio::sync::oneshot::Sender<ComputerSettings>;

/// 頼みを送る。イベントループが終わっていて送れなければ `false`。
pub type AppRequests = Arc<dyn Fn(AppRequest) -> bool + Send + Sync>;

/// ウィンドウを閉じたときの問いへの答え。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CloseAnswer {
    /// WebLAV を終了するか。`false` なら、ウィンドウだけを閉じて実行を続ける。
    pub quit: bool,
    /// 選んだ動きを、次に閉じたときから聞かずに使うか。
    pub remember: bool,
}

/// サイト設定の区画「このコンピューター」に出す、今の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ComputerSettings {
    /// 動いている OS (`std::env::consts::OS`。`windows`・`macos`・`linux`)。画面の文言を OS の呼び方に合わせるため。
    pub os: &'static str,
    /// 「ログイン時に起動」の、OS の実際の状態。対応していない環境では無い。
    pub login_item: Option<LoginItemState>,
    /// メニューの表示言語。
    pub menu_language: TrayLanguage,
    /// ウィンドウを閉じたときの動き。
    pub on_close: OnClose,
}

/// `ComputerSettings` のうち、変える項目。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComputerSettingsChange {
    /// 「ログイン時に起動」をオンにするか。許可を待っている (`needs_approval`) ときは、OS の設定の画面を開く。
    pub login_item: Option<bool>,
    pub menu_language: Option<TrayLanguage>,
    pub on_close: Option<OnClose>,
}

/// 「ログイン時に起動」の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoginItemState {
    On,
    Off,
    /// ポリシーでオンにされていて、アプリからは止められない (Windows)。
    OnLocked,
    /// 利用者が「設定」やタスクマネージャーで止めたか、ポリシーで止められていて、
    /// アプリからは戻せない (Windows)。
    OffLocked,
    /// 登録はしたが、システム設定で利用者の許可が要る (macOS)。押すとシステム設定を開く。
    NeedsApproval,
}

impl LoginItemState {
    pub fn checked(self) -> bool {
        matches!(self, Self::On | Self::OnLocked)
    }

    pub fn changeable(self) -> bool {
        !matches!(self, Self::OnLocked | Self::OffLocked)
    }
}
