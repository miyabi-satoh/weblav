//! WebLAV のどこにも出さないもの (→ docs/folders.md「表示しないもの」)。
//!
//! 3段で決める。
//! - 固定: シンボリックリンク・WebLAV のデータと作業用のファイル。共有の外へ出られる・DB や鍵が漏れるため、変えさせない。
//!   ただし共有の一覧だけは、リンクを名前だけの行として出す (`visible_link`。→ `api::shares` の `links`)。
//! - サイトの設定: 名前のパターン (既定は `DEFAULT_SITE_PATTERNS`) と、Windows と macOS の隠し属性の切り替え。どの共有にも効く。
//! - 共有の除外: その共有の一番上から見るパターン。その場所を含むいちばん内側の共有のものを当てる。
//!
//! どれも存在を伏せる (一覧に出さず、パスを指定されても 404)。一覧・数え上げ・索引・検索・配信・共有の中の操作の
//! すべてがここの判定を通る。フォルダーのコンテンツの対象と除外のパターン (`file_filter`) は、その画面での見せ方で、別のもの。

use std::fs::FileType;
use std::path::{Path as FsPath, PathBuf};

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use walkdir::WalkDir;

use super::error_detail::ValidationDetail;
use super::file_filter::{FileFilter, lines, normalize_patterns};
use super::local::LocalRequest;
use super::operations::{FieldChange, Op, OpRecord, record_or_warn};
use super::roots::OwnDirs;
use crate::auth::{AdminUser, ConfirmedAdmin};
use crate::error::{AppError, AppJson, run_blocking};
use crate::folder_reach::{OTHERS_WAIT, Reach};
use crate::state::AppState;

/// サイト全体で表示しないものの既定。OS と NAS が勝手に作るもので、見せても利用者の役に立たないもの。
/// ドット始まりは、macOS の `.DS_Store` や設定のフォルダーなど、隠すつもりで付けた名前のため。
const DEFAULT_SITE_PATTERNS: &str = ".*
@eaDir/
#recycle/
#snapshot/
@Recycle/
$RECYCLE.BIN/
System Volume Information/
lost+found/
Thumbs.db
desktop.ini";

/// WebLAV が作業中に置くファイルの名前の頭 (アップロード・コピー・上書きの途中)。サイトの設定によらず出さない。
/// ドット始まりを外す設定にしても、作りかけのものが見えないようにするため。
pub(super) const WORK_FILE_PREFIX: &str = ".weblav-";

/// サイトの設定のパターンを読む。名前に当てるので、`/` は末尾 (フォルダーにだけ当てる印) にしか書けない。
fn site_filter(raw: Option<&str>) -> Result<FileFilter, AppError> {
    let raw = raw.unwrap_or(DEFAULT_SITE_PATTERNS);
    ensure_names(raw, |c| c == '/')?;
    FileFilter::parse(None, Some(raw))
}

/// どのパターンも、`separator` を末尾にしか含まない (名前のパターンである) ことを確認する。
fn ensure_names(raw: &str, separator: impl Fn(char) -> bool) -> Result<(), AppError> {
    for pattern in lines(Some(raw)) {
        if pattern.trim_end_matches(&separator).contains(&separator) {
            return Err(AppError::ValidationDetailed {
                message: format!("a hidden pattern must be a name: {pattern}"),
                detail: ValidationDetail::HiddenPatternNotName {
                    pattern: pattern.to_string(),
                },
            });
        }
    }
    Ok(())
}

/// 共有の除外のパターンを読む。
pub(super) fn share_filter(raw: Option<&str>) -> Result<FileFilter, AppError> {
    FileFilter::parse(None, raw)
}

/// 判定の材料のうち、DB と共有の様子から読むもの。`run_blocking` の中で `resolve` して使う。
#[derive(Clone)]
pub(super) struct HiddenRules {
    own_dirs: Vec<PathBuf>,
    site: FileFilter,
    attribute_hidden: bool,
    /// 登録中の共有の実体のパスと除外 (除外の無いものも持つ。サイトのパターンを共有の一番上から当てるため)。
    shares: Vec<(PathBuf, FileFilter)>,
}

impl HiddenRules {
    /// 今の設定を読む。共有は、今か前に読めたことがあるもの。読めない共有の中は配らないので、除外を当てても
    /// 見えるものは減らない。
    ///
    /// 今読めない共有も、前に読めたときの実体のパス (→ `FolderReach::last_ready`) で持つ。配る側 (`resolve_existing`・
    /// `load_roots`) とは別に確かめるので、NAS の返事が待ち時間 (`OTHERS_WAIT`) を越えたとき、配る側は読めたのに
    /// ここでは外れて、その共有の除外とサイトのパターンが当たらなくなるため。
    pub(super) async fn load(state: &AppState) -> Result<Self, AppError> {
        let settings = load_site_row(&state.pool).await?;
        let stored = load_share_filters(&state.pool).await?;
        let (paths, filters): (Vec<String>, Vec<FileFilter>) = stored.into_iter().unzip();
        let reaches = super::roots::check_all(state, paths.clone(), OTHERS_WAIT).await;
        let shares = reaches
            .into_iter()
            .zip(paths)
            .zip(filters)
            .filter_map(|((reach, path), filter)| match reach {
                Reach::Ready(canonical) => Some((canonical, filter)),
                Reach::Gone | Reach::Unreachable => state
                    .folder_reach
                    .last_ready(&path)
                    .map(|canonical| (canonical, filter)),
            })
            .collect();
        Ok(Self {
            own_dirs: state.own_dirs.clone(),
            site: site_filter(settings.hidden_patterns.as_deref())?,
            attribute_hidden: settings.hide_windows_hidden,
            shares,
        })
    }

    /// 判定に使える形にする。ブロッキングI/Oを行うため、`run_blocking` の中で呼ぶこと。
    pub(super) fn resolve(&self) -> Hidden {
        Hidden {
            own_dirs: OwnDirs::resolve(&self.own_dirs),
            site: self.site.clone(),
            attribute_hidden: self.attribute_hidden,
            shares: self.shares.clone(),
        }
    }
}

/// 表示しないものの判定。要求ごとに `HiddenRules::resolve` で1回だけ作って持ち回る。
///
/// パスはどれも実体のパス (canonicalize 済みか、canonicalize 済みの根からリンクを辿らずに得たもの) で渡す。
/// 共有のパスと前方一致で比べるため。
pub(super) struct Hidden {
    own_dirs: OwnDirs,
    site: FileFilter,
    // 属性を見るのは Windows と macOS (→ `hides_by_attribute`)。
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    attribute_hidden: bool,
    shares: Vec<(PathBuf, FileFilter)>,
}

impl Hidden {
    /// 保存してある綴りのまま判定する (ファイルシステムに触らない)。索引の行を、設定を変えた直後に外すのに使う。
    /// 索引には WebLAV 自身の保存先が入らないので、保存先は持たない。
    fn from_stored(site: FileFilter, shares: Vec<(PathBuf, FileFilter)>) -> Self {
        Self {
            own_dirs: OwnDirs::default(),
            site,
            attribute_hidden: false,
            shares,
        }
    }

    /// テスト用。サイトの設定は既定のまま、`shares` は除外の無い共有。
    #[cfg(test)]
    pub(super) fn for_test(own_dirs: &[PathBuf], shares: &[PathBuf]) -> Self {
        Self {
            own_dirs: OwnDirs::resolve(own_dirs),
            site: site_filter(None).expect("既定は正しいはず"),
            attribute_hidden: true,
            shares: shares
                .iter()
                .map(|share| (share.clone(), FileFilter::default()))
                .collect(),
        }
    }

    pub(super) fn own_dirs(&self) -> &OwnDirs {
        &self.own_dirs
    }

    /// `path` (名前は `name`) を、名前と置き場所だけで隠すか。リンクかどうかと属性は見ない (呼び出し側が見る)。
    ///
    /// 共有そのものは、サイトのパターンにも外側の共有の除外にも当てない。選んだのは設置者のため。
    pub(super) fn hides_name(&self, path: &FsPath, name: &str, is_dir: bool) -> bool {
        if name.starts_with(WORK_FILE_PREFIX) || self.own_dirs.contains(path) {
            return true;
        }
        if self.shares.iter().any(|(share, _)| share == path) {
            return false;
        }
        !self.site.allows(name, is_dir) || self.hides_by_share(path, is_dir)
    }

    /// `path` を含むいちばん内側の共有。`include_self` が偽なら、`path` そのものの共有は数えない。
    fn innermost_share(&self, path: &FsPath, include_self: bool) -> Option<&(PathBuf, FileFilter)> {
        self.shares
            .iter()
            .filter(|(share, _)| path.starts_with(share) && (include_self || path != share))
            .max_by_key(|(share, _)| share.components().count())
    }

    /// `path` を、それを含むいちばん内側の共有の除外で隠すか。共有そのものは隠さない。
    fn hides_by_share(&self, path: &FsPath, is_dir: bool) -> bool {
        // 走査ではエントリごとに呼ぶので、除外がどこにも無いときは共有を探さない。
        if self.shares.iter().all(|(_, filter)| filter.is_empty()) {
            return false;
        }
        let Some((share, filter)) = self.innermost_share(path, false) else {
            return false;
        };
        if filter.is_empty() {
            return false;
        }
        let Some(rel) = super::fs::lossy_rel_of(share, path) else {
            return false;
        };
        !filter.allows(&rel, is_dir)
    }

    /// `path` の、それを含むいちばん内側の共有から下に、隠すものがあるか (名前と置き場所だけで見る)。
    /// `path` が共有の外なら、WebLAV 自身の保存先でなければ `false` (共有の内外は呼び出し側が見る)。
    ///
    /// いちばん内側の共有から見るのは、外側の共有で隠した場所の中に設置者が共有を作ったなら、その共有は見せるため。
    pub(super) fn hides_path(&self, path: &FsPath, is_dir: bool) -> bool {
        if self.own_dirs.contains(path) {
            return true;
        }
        let Some((base, _)) = self.innermost_share(path, true) else {
            return false;
        };
        let Ok(rest) = path.strip_prefix(base) else {
            return false;
        };
        let count = rest.components().count();
        let mut current = base.clone();
        for (index, component) in rest.components().enumerate() {
            current.push(component);
            let name = component.as_os_str().to_string_lossy();
            if self.hides_name(&current, &name, index + 1 < count || is_dir) {
                return true;
            }
        }
        false
    }

    /// Windows と macOS の隠し属性で隠すか (→ `fs::is_hidden_by_attribute`)。サイトの設定で切れる。
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) fn hides_by_attribute(&self, metadata: &std::fs::Metadata) -> bool {
        self.attribute_hidden && super::fs::is_hidden_by_attribute(metadata)
    }

    /// 一覧や走査のエントリを、隠し属性で隠すか。属性が無い OS では、属性を読まない。
    /// 属性が読めないエントリは隠しでないものとして扱う。名前と種別で通った以上、
    /// 一覧から消すより出して開けない方が分かりやすい。
    #[cfg_attr(
        not(any(windows, target_os = "macos")),
        allow(unused_variables, clippy::unused_self)
    )]
    fn hides_entry_by_attribute(
        &self,
        metadata: impl FnOnce() -> Option<std::fs::Metadata>,
    ) -> bool {
        #[cfg(any(windows, target_os = "macos"))]
        {
            metadata().is_some_and(|metadata| self.hides_by_attribute(&metadata))
        }
        #[cfg(target_os = "linux")]
        {
            false
        }
    }

    /// `canonical` (実体のパス) の、それを含む共有 `root` (呼び出し側はいちばん内側の共有を渡す) から下のどこかの階層を、Windows と macOS の隠し属性で隠すか。
    /// 一覧は共有から1段ずつ辿って隠すので、パスを指定された口と、登録済みのコンテンツを開く口で使う。
    /// 調べられない階層は隠すものとして扱う (`hides_below` と同じ)。
    ///
    /// ブロッキングI/Oを行うため、呼び出し側は `run_blocking` の中で呼ぶこと。
    pub(super) fn hides_by_attribute_below(&self, root: &FsPath, canonical: &FsPath) -> bool {
        #[cfg(any(windows, target_os = "macos"))]
        {
            if !self.attribute_hidden {
                return false;
            }
            let Ok(rel) = canonical.strip_prefix(root) else {
                return false;
            };
            let mut current = root.to_path_buf();
            for component in rel.components() {
                current.push(component);
                match std::fs::symlink_metadata(&current) {
                    Ok(metadata) if !self.hides_by_attribute(&metadata) => {}
                    _ => return true,
                }
            }
        }
        #[cfg(target_os = "linux")]
        let _ = (root, canonical);
        false
    }

    /// 一覧で `std::fs::DirEntry` を並べるか。並べるなら `(名前, 種別)`。
    /// 種別を取れないもの・シンボリックリンクは並べない (呼び出し側はリンクを辿らずに種別を得ること)。
    /// 名前が UTF-8 でないもの (Linux で別の文字コードのまま置いたファイルなど) も並べない。パスは UTF-8 の
    /// 文字列でやり取りするので、置き換えた名前で並べても開けないため (走査・検索も同じく落とす)。
    pub(super) fn visible_entry(&self, entry: &std::fs::DirEntry) -> Option<(String, FileType)> {
        let name = entry.file_name().into_string().ok()?;
        let file_type = entry.file_type().ok()?;
        if file_type.is_symlink() || self.hides_name(&entry.path(), &name, file_type.is_dir()) {
            return None;
        }
        if self.hides_entry_by_attribute(|| entry.metadata().ok()) {
            return None;
        }
        Some((name, file_type))
    }

    /// 共有の一覧で、シンボリックリンク (Windows のジャンクションも) を並べるか。並べるなら名前。リンクでなければ `None`。
    /// 先の種別は見ないので、フォルダーにだけ当てるパターンに当たる名前も隠す。先を調べて初めて分かることを、出し方に混ぜないため。
    pub(super) fn visible_link(&self, entry: &std::fs::DirEntry) -> Option<String> {
        if !entry.file_type().ok()?.is_symlink() {
            return None;
        }
        let name = entry.file_name().into_string().ok()?;
        let path = entry.path();
        if self.hides_name(&path, &name, true) || self.hides_name(&path, &name, false) {
            return None;
        }
        if self.hides_entry_by_attribute(|| entry.metadata().ok()) {
            return None;
        }
        Some(name)
    }

    /// 再帰の走査で辿るエントリか。根 (深さ 0) は見ない。選んだ場所そのものは、呼び出し側が確かめてある。
    pub(super) fn walkable(&self, entry: &walkdir::DirEntry) -> bool {
        if entry.depth() == 0 {
            return true;
        }
        let name = entry.file_name().to_string_lossy();
        let file_type = entry.file_type();
        !(file_type.is_symlink()
            || self.hides_name(entry.path(), &name, file_type.is_dir())
            || self.hides_entry_by_attribute(|| entry.metadata().ok()))
    }

    /// 起点 `root` (canonicalize 済み) から、要求の相対パス `rel` を辿った先 (実体は `canonical`) を隠すか。
    ///
    /// リンクと属性は要求のパスで見る (リンクを見分けるには辿る前のパスが要る)。起点そのものは見ない。
    /// 名前と置き場所は実体のパスで見る (`hides_path`)。Windows の 8.3 短縮名 (`ENV~1`) は、
    /// ドットで始まらないまま `.env` に解決されるため。調べられない階層は隠すものとして扱う。
    ///
    /// ブロッキングI/Oを行うため、呼び出し側は `run_blocking` の中で呼ぶこと。
    pub(super) fn hides_below(&self, root: &FsPath, rel: &FsPath, canonical: &FsPath) -> bool {
        let mut current = root.to_path_buf();
        for component in rel.components() {
            current.push(component);
            let Ok(metadata) = std::fs::symlink_metadata(&current) else {
                return true;
            };
            if metadata.file_type().is_symlink() {
                return true;
            }
            #[cfg(any(windows, target_os = "macos"))]
            if self.hides_by_attribute(&metadata) {
                return true;
            }
        }
        self.hides_path(canonical, canonical.is_dir())
    }

    /// `place` かその中に、共有の除外が当たりうるか。
    fn exclusions_may_apply(&self, place: &FsPath) -> bool {
        self.shares.iter().any(|(share, filter)| {
            !filter.is_empty() && (place.starts_with(share) || share.starts_with(place))
        })
    }

    /// `path` の中に、共有の除外で隠したものがあるか。消す・動かす・名前を変える・写すのを断るのに使う
    /// (→ docs/shares.md「表示しないもの」)。サイトのパターンと属性で隠したもの (`.DS_Store` など) は見ない。
    /// 名前で決まるので、どこへ動かしても隠れたままのため。
    ///
    /// ブロッキングI/Oを行うため、呼び出し側は `run_blocking` の中で呼ぶこと。
    pub(super) fn has_share_hidden_inside(&self, path: &FsPath) -> bool {
        // 中を辿るのは、除外が当たりうるときだけ。消すたびに大きなフォルダーを辿らないため。
        if !self.exclusions_may_apply(path) {
            return false;
        }
        self.any_share_hidden_below(path, |entry| Some(entry.to_path_buf()))
    }

    /// `src` を `dest` (まだ無くてよい) へ動かす・写すと、中のものが共有の除外で隠れるか。
    /// 置き先の共有の除外が違うときや、`/` で始まる除外の当たり方が変わるときに起きる。
    /// 隠れたものは見えず、消すことも動かすこともできなくなるので、操作を断るのに使う。`src` そのものの名前は見ない
    /// (呼び出し側が `hides_path` で見る)。
    ///
    /// ブロッキングI/Oを行うため、呼び出し側は `run_blocking` の中で呼ぶこと。
    pub(super) fn hides_inside_at(&self, src: &FsPath, dest: &FsPath) -> bool {
        if !self.exclusions_may_apply(dest) || !src.is_dir() {
            return false;
        }
        self.any_share_hidden_below(src, |entry| {
            entry.strip_prefix(src).ok().map(|rel| dest.join(rel))
        })
    }

    /// `src` の中 (`src` そのものは除く) を辿り、各エントリを `place` で置いた先に、共有の除外で隠れるものがあるか。
    /// `place` が `None` を返すものと読めない場所は、隠れるものとみなす。分からないまま消したり動かしたりしないため。
    fn any_share_hidden_below(
        &self,
        src: &FsPath,
        place: impl Fn(&FsPath) -> Option<PathBuf>,
    ) -> bool {
        WalkDir::new(src)
            .follow_links(false)
            .min_depth(1)
            .into_iter()
            .any(|entry| match entry {
                Ok(entry) => {
                    let Some(placed) = place(entry.path()) else {
                        return true;
                    };
                    let file_type = entry.file_type();
                    !file_type.is_symlink() && self.hides_by_share(&placed, file_type.is_dir())
                }
                Err(_) => true,
            })
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HiddenSettingsResponse {
    /// サイト全体で、名前で表示しないもののパターン (1行に1つ)。既定のままなら既定の値。
    patterns: String,
    /// `patterns` が既定のままか。
    is_default: bool,
    /// 既定のパターン。「既定に戻す」で入れる。
    default_patterns: String,
    /// Windows と macOS の隠し属性の付いたものを表示しないか。それらの OS で動いていなければ `None` (効かないので画面に出さない)。
    windows_hidden: Option<bool>,
    /// 隠し属性を持つサーバーの OS。
    hidden_attribute_os: Option<String>,
}

/// サイトの設定の行。
struct SiteRow {
    hidden_patterns: Option<String>,
    hide_windows_hidden: bool,
}

async fn load_site_row(executor: impl sqlx::SqliteExecutor<'_>) -> Result<SiteRow, AppError> {
    Ok(sqlx::query_as!(
        SiteRow,
        r#"SELECT hidden_patterns, hide_windows_hidden as "hide_windows_hidden: bool"
           FROM site_settings WHERE id = 1"#
    )
    .fetch_one(executor)
    .await?)
}

/// 登録中の共有の、保存してある綴りのパスと除外。
async fn load_share_filters(
    pool: &sqlx::SqlitePool,
) -> Result<Vec<(String, FileFilter)>, AppError> {
    sqlx::query!("SELECT path, exclude_patterns FROM roots WHERE deleted_at IS NULL")
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|row| Ok((row.path, share_filter(row.exclude_patterns.as_deref())?)))
        .collect()
}

impl From<SiteRow> for HiddenSettingsResponse {
    fn from(row: SiteRow) -> Self {
        Self {
            is_default: row.hidden_patterns.is_none(),
            patterns: row
                .hidden_patterns
                .unwrap_or_else(|| DEFAULT_SITE_PATTERNS.to_string()),
            default_patterns: DEFAULT_SITE_PATTERNS.to_string(),
            windows_hidden: cfg!(any(windows, target_os = "macos"))
                .then_some(row.hide_windows_hidden),
            hidden_attribute_os: cfg!(any(windows, target_os = "macos"))
                .then(|| super::help::current_os().to_owned()),
        }
    }
}

/// 表示しないものの今の設定。LAN の端末の管理者も見られる (変えられるのはサーバーの PC の前だけ)。
#[utoipa::path(
    get,
    path = "/admin/hidden-settings",
    responses(
        (status = OK, body = HiddenSettingsResponse, description = "表示しないものの設定"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "admin以外"),
    )
)]
async fn get_hidden_settings(
    _admin: AdminUser,
    State(state): State<AppState>,
) -> Result<Json<HiddenSettingsResponse>, AppError> {
    Ok(Json(load_site_row(&state.pool).await?.into()))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct UpdateHiddenSettingsRequest {
    /// 1行に1つ。既定と同じ内容なら既定のままにする。省略したら今のまま。
    patterns: Option<String>,
    /// Windows と macOS の隠し属性の付いたものを表示しないか。省略したら今のまま。
    windows_hidden: Option<bool>,
}

/// 表示しないものを変える。外すと見える範囲が広がるので、共有の追加と同じくサーバーの PC の前の管理者だけ
/// (→ docs/folders.md「登録と削除」)。
#[utoipa::path(
    put,
    path = "/admin/hidden-settings",
    request_body = UpdateHiddenSettingsRequest,
    responses(
        (status = OK, body = HiddenSettingsResponse, description = "更新後の設定"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 403, body = crate::error::ErrorResponse, description = "admin以外・パスワードの確かめ直しが要る"),
        (status = 404, body = crate::error::ErrorResponse, description = "サーバーの PC の外から"),
        (status = 422, body = crate::error::ErrorResponse, description = "パターンが正しくない"),
    )
)]
async fn update_hidden_settings(
    _: LocalRequest,
    admin: ConfirmedAdmin,
    State(state): State<AppState>,
    AppJson(payload): AppJson<UpdateHiddenSettingsRequest>,
) -> Result<Json<HiddenSettingsResponse>, AppError> {
    if let Some(patterns) = &payload.patterns {
        site_filter(Some(patterns))?;
        // Windows では `\` も区切りなので、`/` と同じに断る。保存するときだけ見るのは、前の版で保存したものを
        // 読むたびに断ると、一覧が何も開けなくなるため。
        #[cfg(windows)]
        ensure_names(patterns, |c| c == '/' || c == '\\')?;
    }
    let mut tx = crate::db::begin_write(&state.pool).await?;
    let current = load_site_row(&mut *tx).await?;
    // パターンと切り替えは画面で別々に保存するので、送られなかった方は今のまま残す。
    let patterns = match payload.patterns.as_deref() {
        Some(raw) => stored_patterns(raw),
        None => current.hidden_patterns.clone(),
    };
    let before = HiddenSettingsResponse::from(current);
    sqlx::query!(
        "UPDATE site_settings SET hidden_patterns = ?,
                hide_windows_hidden = COALESCE(?, hide_windows_hidden) WHERE id = 1",
        patterns,
        payload.windows_hidden
    )
    .execute(&mut *tx)
    .await?;
    let after = HiddenSettingsResponse::from(load_site_row(&mut *tx).await?);
    tx.commit().await?;

    let mut fields = Vec::new();
    if before.patterns != after.patterns || before.is_default != after.is_default {
        fields.push(FieldChange::named("hiddenPatterns"));
    }
    if before.windows_hidden != after.windows_hidden {
        fields.push(FieldChange::changed(
            "windowsHidden",
            before.windows_hidden,
            after.windows_hidden,
        ));
    }
    if !fields.is_empty() {
        record_or_warn(
            &state.pool,
            &OpRecord::new(Op::UpdateSiteSettings, &admin).fields(fields),
        )
        .await;
        apply_to_indexes(&state, None).await;
    }
    Ok(Json(after))
}

/// 保存する形。前後の空白と空の行を落とし、既定と同じなら `None` (既定のまま)。
/// 既定のままにしておくと、版を上げて既定を足したときに届くため。空は空のまま残す (何も隠さない)。
fn stored_patterns(raw: &str) -> Option<String> {
    let normalized = normalize_patterns(Some(raw)).unwrap_or_default();
    (normalize_patterns(Some(DEFAULT_SITE_PATTERNS)).as_deref() != Some(normalized.as_str()))
        .then_some(normalized)
}

/// 表示しないものを変えた後に、一覧の表示の索引を合わせる (→ docs/archive.md「スキャン」)。
/// `share` があれば、その共有に関わるもの (中にあるか、中に含むもの) だけ。
///
/// 設定は保存し終えているので、失敗はログに出すだけにして、残りの索引も合わせる。
/// 合わせ損ねた索引も、次に一覧を開いたときの読み直しかスキャンで直る。
pub(super) async fn apply_to_indexes(state: &AppState, share: Option<&str>) {
    let archives = match sqlx::query!(
        r#"SELECT id as "id!", path as "path!" FROM contents
           WHERE type = 'folder' AND list_view = 1 AND path IS NOT NULL"#
    )
    .fetch_all(&state.pool)
    .await
    {
        Ok(archives) => archives,
        Err(err) => {
            tracing::warn!(error = %err, "listing indexes to apply hidden patterns failed");
            return;
        }
    };
    for archive in archives {
        let related = share.is_none_or(|share| {
            super::roots::contains(share, &archive.path)
                || super::roots::contains(&archive.path, share)
        });
        if !related {
            continue;
        }
        let Ok(guard) = state.archive_scans.acquire(archive.id) else {
            // スキャンの途中なら、終わってから合わせる。スキャンは始めたときの設定で読むため。
            let state = state.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(SCAN_RETRY_INTERVAL).await;
                    if let Ok(guard) = state.archive_scans.acquire(archive.id) {
                        apply_or_warn(&state, archive.id, &archive.path, guard).await;
                        return;
                    }
                }
            });
            continue;
        };
        apply_or_warn(state, archive.id, &archive.path, guard).await;
    }
}

/// `apply_to_index` を流し、失敗はログに出すだけにする (→ `apply_to_indexes`)。
async fn apply_or_warn(
    state: &AppState,
    id: i64,
    path: &str,
    guard: crate::state::ArchiveScanGuard,
) {
    if let Err(err) = apply_to_index(state, id, path, guard).await {
        tracing::warn!(archive_id = id, error = %crate::error::error_chain(&err), "applying hidden patterns to an index failed");
    }
}

/// スキャンの終わりを待つ間に、排他を取り直す間隔。待つのは設定を変えた後の1回だけなので、短くても負荷にならない。
const SCAN_RETRY_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

/// 1つの一覧の表示の索引を、今の設定に合わせる。`_guard` は、その索引の排他。
///
/// 隠すことになった行はすぐに外す。次に一覧を開くまで、題が検索などに出続けないように。
/// 見えるようになったものは索引に無いので、フォルダーの更新日時を忘れさせ、次に一覧を開いたときの読み直しで足す。
/// 判定は保存してある綴りのまま行う (ファイルシステムに触らない。つながらない NAS でも外せるように)。
async fn apply_to_index(
    state: &AppState,
    id: i64,
    path: &str,
    _guard: crate::state::ArchiveScanGuard,
) -> Result<(), AppError> {
    let settings = load_site_row(&state.pool).await?;
    let shares = load_share_filters(&state.pool)
        .await?
        .into_iter()
        .map(|(path, filter)| (PathBuf::from(path), filter))
        .collect();
    let hidden = Hidden::from_stored(site_filter(settings.hidden_patterns.as_deref())?, shares);
    let items = sqlx::query!(
        "SELECT id, rel_path FROM archive_items WHERE archive_id = ?",
        id
    )
    .fetch_all(&state.pool)
    .await?;
    let dirs = sqlx::query_scalar!("SELECT rel_path FROM archive_dirs WHERE archive_id = ?", id)
        .fetch_all(&state.pool)
        .await?;
    let base = PathBuf::from(path);
    let (hidden_items, hidden_dirs) = run_blocking(move || {
        let under = |rel: &str| {
            let mut path = base.clone();
            path.extend(rel.split('/').filter(|part| !part.is_empty()));
            path
        };
        let items: Vec<i64> = items
            .iter()
            .filter(|item| hidden.hides_path(&under(&item.rel_path), false))
            .map(|item| item.id)
            .collect();
        let dirs: Vec<String> = dirs
            .into_iter()
            .filter(|rel| !rel.is_empty() && hidden.hides_path(&under(rel), true))
            .collect();
        (items, dirs)
    })
    .await?;

    let mut tx = crate::db::begin_write(&state.pool).await?;
    for item in hidden_items {
        sqlx::query!("DELETE FROM archive_items WHERE id = ?", item)
            .execute(&mut *tx)
            .await?;
    }
    for rel in hidden_dirs {
        sqlx::query!(
            "DELETE FROM archive_dirs WHERE archive_id = ? AND rel_path = ?",
            id,
            rel
        )
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query!(
        "UPDATE archive_dirs SET modified_ns = NULL WHERE archive_id = ?",
        id
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// 判定の材料を読んで、`run_blocking` の中で判定に使える形にして `f` に渡す。
pub(super) async fn with_hidden<T: Send + 'static>(
    state: &AppState,
    f: impl FnOnce(&Hidden) -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    let rules = HiddenRules::load(state).await?;
    run_blocking(move || f(&rules.resolve())).await?
}

pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(get_hidden_settings))
        .routes(routes!(update_hidden_settings))
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    #[test]
    fn finder_hidden_attribute_follows_setting() {
        let dir = crate::test_support::TempDir::new("finder-hidden");
        let path = dir.join("hidden");
        std::fs::write(&path, b"test").expect("ファイルを作れるはず");
        let status = std::process::Command::new("chflags")
            .arg("hidden")
            .arg(&path)
            .status()
            .expect("chflags を起動できるはず");
        assert!(status.success());
        let metadata = std::fs::metadata(&path).expect("属性を読めるはず");
        let mut hidden = super::Hidden::for_test(&[], &[]);
        hidden.attribute_hidden = true;
        assert!(hidden.hides_by_attribute(&metadata));
        hidden.attribute_hidden = false;
        assert!(!hidden.hides_by_attribute(&metadata));
    }

    use super::*;

    fn hidden(site: Option<&str>, shares: &[(&str, &str)]) -> Hidden {
        Hidden::from_stored(
            site_filter(site).expect("正しいパターンのはず"),
            shares
                .iter()
                .map(|(path, patterns)| {
                    (
                        PathBuf::from(path),
                        share_filter(Some(patterns)).expect("正しいパターンのはず"),
                    )
                })
                .collect(),
        )
    }

    /// macOS (APFS) と Windows は UTF-8 (UTF-16) でない名前を作れないので、Linux だけで確かめる。
    #[cfg(target_os = "linux")]
    #[test]
    fn visible_entry_leaves_out_names_that_are_not_utf8() {
        use std::os::unix::ffi::OsStrExt;
        let dir = crate::test_support::TempDir::new("hidden-not-utf8");
        // Shift_JIS の「あ」。
        let name = std::ffi::OsStr::from_bytes(b"\x82\xa0.txt");
        std::fs::write(dir.path().join(name), b"").expect("ファイルを作れなかった");
        std::fs::write(dir.path().join("a.txt"), b"").expect("ファイルを作れなかった");
        let hidden = hidden(None, &[]);
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .expect("読めなかった")
            .filter_map(|entry| hidden.visible_entry(&entry.expect("読めなかった")))
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, vec!["a.txt".to_string()]);
    }

    #[test]
    fn the_default_hides_dot_names_and_files_that_nas_and_os_make() {
        let hidden = hidden(None, &[]);
        let path = FsPath::new("/share/x");
        assert!(hidden.hides_name(path, ".DS_Store", false));
        assert!(hidden.hides_name(path, ".git", true));
        assert!(hidden.hides_name(path, "@eaDir", true));
        assert!(
            hidden.hides_name(path, "thumbs.db", false),
            "大文字小文字を区別しないはず"
        );
        assert!(
            !hidden.hides_name(path, "@eaDir", false),
            "フォルダーの印はファイルに当てないはず"
        );
        assert!(!hidden.hides_name(path, "教材.pdf", false));
    }

    #[test]
    fn work_files_are_hidden_even_when_dot_names_are_shown() {
        let hidden = hidden(Some(""), &[]);
        let path = FsPath::new("/share/x");
        assert!(!hidden.hides_name(path, ".env", false));
        assert!(hidden.hides_name(path, ".weblav-upload-1.part", false));
    }

    /// 保存するときは、Windows の区切りの `\` も `/` と同じに見る。
    #[test]
    fn a_backslash_can_be_counted_as_a_separator() {
        let separator = |c| c == '/' || c == '\\';
        assert!(ensure_names("tmp\\\ntmp/", separator).is_ok());
        for pattern in [r"docs\private", r"\tmp", "/tmp"] {
            assert!(ensure_names(pattern, separator).is_err(), "{pattern}");
        }
    }

    #[test]
    fn a_site_pattern_must_be_a_name() {
        assert!(site_filter(Some("tmp/\n*.bak")).is_ok());
        let Err(AppError::ValidationDetailed { detail, .. }) = site_filter(Some("docs/private"))
        else {
            panic!("名前でないパターンは断るはず");
        };
        assert!(matches!(
            detail,
            ValidationDetail::HiddenPatternNotName { pattern } if pattern == "docs/private"
        ));
    }

    #[test]
    fn a_share_exclude_applies_below_its_share_only() {
        let hidden = hidden(Some(""), &[("/nas", "private/\n/top.txt")]);
        assert!(hidden.hides_path(FsPath::new("/nas/a/private"), true));
        assert!(hidden.hides_path(FsPath::new("/nas/a/private/b.jpg"), false));
        assert!(hidden.hides_path(FsPath::new("/nas/top.txt"), false));
        assert!(!hidden.hides_path(FsPath::new("/nas/a/top.txt"), false));
        assert!(!hidden.hides_path(FsPath::new("/other/private/b.jpg"), false));
    }

    /// 外側の共有で隠した場所の中に作った共有は、設置者が選んだものなので見せる。
    #[test]
    fn the_innermost_share_decides() {
        let hidden = hidden(
            Some(""),
            &[("/nas", "private/"), ("/nas/private/photos", "*.raw")],
        );
        assert!(!hidden.hides_path(FsPath::new("/nas/private/photos/a.jpg"), false));
        assert!(hidden.hides_path(FsPath::new("/nas/private/photos/a.raw"), false));
        assert!(hidden.hides_path(FsPath::new("/nas/private/memo.txt"), false));
    }

    #[test]
    fn a_share_itself_is_never_hidden_by_names() {
        let hidden = hidden(None, &[("/home/.media", "")]);
        assert!(!hidden.hides_path(FsPath::new("/home/.media"), true));
        assert!(!hidden.hides_path(FsPath::new("/home/.media/a.mp3"), false));
        assert!(hidden.hides_path(FsPath::new("/home/.media/.cache/a"), false));
    }

    #[test]
    fn saving_the_default_patterns_keeps_the_default() {
        assert_eq!(
            stored_patterns(&format!(" {DEFAULT_SITE_PATTERNS}\n\n")),
            None
        );
        assert_eq!(stored_patterns(""), Some(String::new()));
        assert_eq!(stored_patterns(" *.bak \n"), Some("*.bak".to_string()));
    }

    #[test]
    fn moving_into_a_share_with_other_excludes_is_seen() {
        let base = crate::test_support::project_temp_dir("hidden-tests", "moving");
        std::fs::create_dir_all(base.path().join("a/trip")).expect("フォルダーを作れなかった");
        std::fs::create_dir_all(base.path().join("b")).expect("フォルダーを作れなかった");
        std::fs::write(base.path().join("a/trip/x.raw"), b"").expect("ファイルを作れなかった");
        let root = std::fs::canonicalize(base.path()).expect("実体のパスを得られなかった");
        let site = site_filter(None).expect("既定は正しいはず");
        let hidden = Hidden::from_stored(
            site,
            vec![
                (root.join("a"), FileFilter::default()),
                (
                    root.join("b"),
                    share_filter(Some("*.raw")).expect("正しいはず"),
                ),
            ],
        );
        let src = root.join("a/trip");
        assert!(hidden.hides_inside_at(&src, &root.join("b/trip")));
        assert!(!hidden.hides_inside_at(&src, &root.join("a/trip2")));
    }

    #[test]
    fn only_share_excludes_count_as_hidden_inside() {
        let base = crate::test_support::project_temp_dir("hidden-tests", "inside");
        let share = base.path().join("share");
        std::fs::create_dir_all(share.join("album/private")).expect("フォルダーを作れなかった");
        std::fs::write(share.join("album/.DS_Store"), b"").expect("ファイルを作れなかった");
        let share = std::fs::canonicalize(&share).expect("実体のパスを得られなかった");
        let site = site_filter(None).expect("既定は正しいはず");

        let without = Hidden::from_stored(site.clone(), vec![]);
        assert!(!without.has_share_hidden_inside(&share.join("album")));

        let with = Hidden::from_stored(
            site,
            vec![(
                share.clone(),
                share_filter(Some("private/")).expect("正しいはず"),
            )],
        );
        assert!(with.has_share_hidden_inside(&share.join("album")));
        assert!(!with.has_share_hidden_inside(&share.join("album/private")));
    }
}
