//! サーバー側ディレクトリの選択と、登録前の確認のためのAPI (→ docs/folders.md「サーバー側ディレクトリの選択 UI」)。
//!
//! いずれもログイン済みなら `role` を問わない (→ docs/access.md「ロールと操作」)。`folder`/`shortcut` の
//! 登録先を選ばせるためだけの読み取り専用エンドポイント。
//!
//! 登録先に選べるのは「共有」(→ `api::roots`) の配下のうち、そのユーザーが中を
//! 見られるもの (→ `api::shares`) だけ。共有の中かの判定は `api::roots`、表示しないものの判定は
//! `api::hidden` に置き、ここは辿り方 (`listing`) を持つ。

use std::path::{Path as FsPath, PathBuf};

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use walkdir::WalkDir;

use crate::auth::AuthUser;
use crate::error::AppError;
use crate::state::AppState;

use super::file_filter::FileFilter;
use super::hidden::{Hidden, with_hidden};
use super::roots::Root;

/// 登録前の確認で、数え上げを打ち切るファイル数。超えたら「10万個以上」と出す。
/// 確認の窓が出るまで、巨大なフォルダーを数え切るのを待たせないため。索引する件数の上限ではない
/// (→ docs/archive.md「件数の上限」)。
pub(super) const COUNT_LIMIT: usize = 100_000;

/// 走査するエントリ数の上限。登録前の確認と、人が見ていない走査 (自動の再スキャン・一覧を開いたときの読み直し)
/// に掛ける。除外したディレクトリばかりの巨大なツリーで、`spawn_blocking` の
/// ワーカーを長く塞いでも止める人がいないため。手で始めたスキャンは中止できるので掛けない。
/// `COUNT_LIMIT` より大きくしてあるのは、パターンで絞った場合でも数え上げの上限までは数え切れる余地を残すため。
pub(super) const SCAN_LIMIT: usize = 500_000;

/// Windowsの隠し属性が付いているか。
///
/// Windowsでは `AppData` のように名前がドットで始まらない隠しディレクトリがあり、
/// ドット始まりの除外だけでは一覧に出てしまう。
#[cfg(windows)]
pub(super) fn is_hidden_by_attribute(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    /// `FILE_ATTRIBUTE_HIDDEN` (winnt.h)。この定数のためだけに windows-sys を
    /// 足さない。
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;

    metadata.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
}

#[cfg(target_os = "macos")]
pub(super) fn is_hidden_by_attribute(metadata: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const UF_HIDDEN: u32 = 0x8000;
    metadata.st_flags() & UF_HIDDEN != 0
}

#[derive(Debug, Deserialize, IntoParams)]
pub(super) struct DirsQuery {
    /// 一覧を取得するディレクトリの絶対パス。省略時(空文字列)は登録済みの「共有」の一覧。
    #[serde(default)]
    pub path: String,
    /// 真なら、フォルダーに加えて直下のファイルも返す (`files`)。ショートカットの先を選ぶときに使う。
    #[serde(default)]
    pub files: bool,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct DirEntryItem {
    name: String,
    /// このエントリの絶対パス。次の階層を開くときにそのまま `path` に渡す。
    /// ADR: 名前だけを返してクライアント側で連結させない。パス区切り文字と
    /// ドライブルートの扱いがOSごとに違い、フロントに分岐を持ち込むことになるため。
    path: String,
    selectable: bool,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct DirsResponse {
    /// 正規化済みの現在位置。ルートの一覧では空文字列。
    pub path: String,
    /// 1つ上の階層。上位の一覧では `None`。登録済みの「共有」そのものからは
    /// 空文字列 (= 上位の一覧) へ戻る。
    parent: Option<String>,
    /// パンくずの起点。現在位置を含む「共有」。上位の一覧では `None`。
    /// パンくずを辿れるところから始めるために使う (→ docs/folders.md「一覧 API」)。
    root: Option<String>,
    /// `root` の名前。パンくずの先頭に、フルパスの代わりに出す (→ docs/folders.md「共有」)。
    root_name: Option<String>,
    /// 現在位置そのものを登録先に選べるか。ルートの一覧では `false`。
    selectable: bool,
    entries: Vec<DirEntryItem>,
    /// 直下のファイル。`files` を頼んだときだけ。フォルダーの `entries` とは分けて返す。
    files: Vec<DirEntryItem>,
}

/// `path` が空のときの一覧。登録済みの「共有」を、登録した名前で並べる (→ docs/folders.md「共有」)。
/// `roots` は実体を辿れたものだけ (→ `roots::load_roots`)。
fn top_entries(roots: &[Root], hidden: &Hidden) -> Vec<DirEntryItem> {
    roots
        .iter()
        .filter_map(|root| {
            let path = path_to_string(root.path.clone()).ok()?;
            Some(DirEntryItem {
                name: root.name.clone(),
                path,
                selectable: super::roots::is_within_roots(roots, &root.path, hidden),
            })
        })
        .collect()
}

/// `dir` 直下のディレクトリを列挙する。ファイルは返さない
/// (それ以外の除外規則は `Hidden::visible_entry` に集約。→ docs/folders.md「表示しないもの」)。
/// weblav 自身の保存先 (設定とデータ) は、選んでも中身が出ないので並べない (→ docs/folders.md「共有」)。
fn read_dirs(dir: &FsPath, roots: &[Root], hidden: &Hidden) -> std::io::Result<Vec<DirEntryItem>> {
    let mut entries = Vec::new();
    for (name, path) in visible_children(dir, hidden, std::fs::FileType::is_dir)? {
        // 一覧に出す名前・パスは辿ってきた `dir` からの見た目のままにし、
        // `selectable` の判定だけ実体パスに対して行う。canonicalize できない
        // (権限が無い等) エントリは、開こうとした時点でエラーになれば足りるので
        // 一覧からは消さず選べないものとして出す (→ docs/folders.md「一覧 API」)。
        let canonical = std::fs::canonicalize(&path).ok();
        if canonical
            .as_deref()
            .is_some_and(|canonical| hidden.own_dirs().contains(canonical))
        {
            continue;
        }
        let entry_selectable = canonical
            .map(|canonical| super::roots::is_within_roots(roots, &canonical, hidden))
            .unwrap_or(false);
        // 表示・次の階層の要求に使う値なので、`path_to_string` と同じ形に揃える。
        let Ok(path) = path_to_string(path) else {
            continue;
        };
        entries.push(DirEntryItem {
            name,
            path,
            selectable: entry_selectable,
        });
    }
    Ok(entries)
}

/// `dir` 直下の一覧に出すもの (→ `Hidden::visible_entry`) のうち、種類が `wanted` のものの名前とパス。名前の順。
///
/// ブロッキングI/Oを行うため、呼び出し側は `run_blocking` の中で呼ぶこと。
pub(super) fn visible_children(
    dir: &FsPath,
    hidden: &Hidden,
    wanted: fn(&std::fs::FileType) -> bool,
) -> std::io::Result<Vec<(String, PathBuf)>> {
    let mut children = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if let Some((name, file_type)) = hidden.visible_entry(&entry)
            && wanted(&file_type)
        {
            children.push((name, entry.path()));
        }
    }
    children.sort_by(|(a, _), (b, _)| super::sort::title_cmp(a, b));
    Ok(children)
}

/// `dir` 直下のファイルを列挙する。除外の規則は `read_dirs` と同じ。
fn read_files(dir: &FsPath, hidden: &Hidden) -> std::io::Result<Vec<DirEntryItem>> {
    let children = visible_children(dir, hidden, std::fs::FileType::is_file)?;
    Ok(children
        .into_iter()
        .filter_map(|(name, path)| {
            Some(DirEntryItem {
                name,
                path: path_to_string(path).ok()?,
                selectable: true,
            })
        })
        .collect())
}

/// 入力された絶対パスを canonicalize する。存在しない・アクセスできない・
/// ディレクトリでない・UTF-8として扱えない場合は422にする (存在を隠すための404にはしない)。
///
/// **理由を区別して返すので、admin かつサーバーと同じ端末からの経路でだけ使う**
/// (「共有」の登録)。ログイン済みなら誰でも叩ける経路は
/// `canonical_dir_within_roots` を使う。
pub(super) fn canonical_dir(path: &str) -> Result<PathBuf, AppError> {
    let input = require_absolute(path)?;
    let canonical = std::fs::canonicalize(&input).map_err(|_| {
        AppError::Validation("path does not exist or is not accessible".to_string())
    })?;
    require_dir(&canonical)?;
    Ok(canonical)
}

/// canonicalize し、「共有」の外なら422にする。
///
/// 選択UIを用意しても、APIを直接叩けば外のパスを登録できてしまう。歯止めは登録操作の
/// 側に置く (→ docs/folders.md「共有」)。
///
/// **ルートの外は理由を1つに寄せる**。ログイン済みなら誰でも叩ける口なので
/// (→ docs/access.md「ロールと操作」)、「存在しない」「ディレクトリでない」の区別がルートの外にも
/// 及ぶと、任意の絶対パスの存在を確かめる道具になる。ルートの中は区別したままにする。
/// 選んだのがフォルダーでなかった、という直せる誤りを伝えるため。
///
/// **判定の順は「canonicalize → ルートの内外 → ディレクトリか」で、canonicalize は1回だけ**。
/// 存在するパスと存在しないパスで触るI/Oの量が変わると、文言を寄せても処理時間の差から
/// 存在を読み取れる。絶対パスかどうかは入力の文字列だけで決まるので、先に区別して返してよい。
///
/// ブロッキングI/Oを行うため、呼び出し側は `run_blocking` の中で呼ぶこと。
pub(super) fn canonical_dir_within_roots(
    path: &str,
    roots: &[Root],
    hidden: &Hidden,
) -> Result<PathBuf, AppError> {
    let canonical = canonicalize_input(path, roots)?;
    if !super::roots::is_shown_within_roots(roots, &canonical, hidden) {
        return Err(outside_roots());
    }
    require_dir(&canonical)?;
    Ok(canonical)
}

/// 利用者が渡したパスの実体。共有の外なら触る前に断り、実体が無いときも同じ理由にする
/// (→ `canonical_dir_within_roots`)。
fn canonicalize_input(path: &str, roots: &[Root]) -> Result<PathBuf, AppError> {
    let input = require_absolute(path)?;
    reject_lexically_outside(&input, roots)?;
    std::fs::canonicalize(&input).map_err(|_| outside_roots())
}

/// 文字の上でどの共有の中にもないパスを、ファイルシステムに触る前に断る (→ `roots::ensure_input_reachable`)。
fn reject_lexically_outside(input: &FsPath, roots: &[Root]) -> Result<(), AppError> {
    if roots
        .iter()
        .any(|root| super::roots::lexically_contains(&root.path, input))
    {
        Ok(())
    } else {
        Err(outside_roots())
    }
}

/// ショートカットの先のファイルを検証し、実体のパスを返す。判定の順と理由を寄せる決まりは
/// `canonical_dir_within_roots` と同じ。表示しないもの (→ `api::hidden`) は、選べないので断る。
///
/// ブロッキングI/Oを行うため、呼び出し側は `run_blocking` の中で呼ぶこと。
pub(super) fn canonical_file_within_roots(
    path: &str,
    roots: &[Root],
    hidden: &Hidden,
) -> Result<PathBuf, AppError> {
    let canonical = canonicalize_input(path, roots)?;
    // フォルダー (`is_shown_within_roots`) と同じく、いちばん内側の共有から見る。外側の共有で隠した場所の中に
    // 設置者が作った共有のファイルも、選べるようにするため。
    let Some(root) = super::roots::innermost_root(roots, &canonical) else {
        return Err(outside_roots());
    };
    let rel = canonical
        .strip_prefix(&root.path)
        .map_err(|_| outside_roots())?;
    if hidden.hides_below(&root.path, rel, &canonical) {
        return Err(outside_roots());
    }
    if !canonical.is_file() {
        return Err(AppError::Validation("path is not a file".to_string()));
    }
    Ok(canonical)
}

/// 絶対パスでなければ422。入力の文字列だけで決まり、ファイルシステムには触らない。
fn require_absolute(path: &str) -> Result<PathBuf, AppError> {
    let input = PathBuf::from(path);
    if !input.is_absolute() {
        return Err(AppError::Validation("path must be absolute".to_string()));
    }
    Ok(input)
}

/// ディレクトリでなければ422。
fn require_dir(canonical: &FsPath) -> Result<(), AppError> {
    if !canonical.is_dir() {
        return Err(AppError::Validation("path is not a directory".to_string()));
    }
    Ok(())
}

/// 「共有」の外を指されたときの 422。理由を1つに寄せて、
/// ルートの外のことは何も教えない (→ docs/folders.md「共有」)。
fn outside_roots() -> AppError {
    AppError::Validation("path is not inside a shared folder".to_string())
}

/// weblav 自身の保存先 (設定とデータ) の中を指されたときの 422 (→ docs/folders.md「共有」)。
pub(super) fn inside_own_dirs() -> AppError {
    AppError::ValidationDetailed {
        message: "path is inside a weblav directory".to_string(),
        detail: super::error_detail::ValidationDetail::RootInsideOwnDirs,
    }
}

/// 利用者が指したフォルダーか、その中を読めないときの 422。返すのは、利用者が指した `dir` の名前。
pub(super) fn unreadable_dir(dir: &FsPath) -> AppError {
    AppError::ValidationDetailed {
        message: "cannot read this directory".to_string(),
        detail: super::error_detail::ValidationDetail::FolderUnreadable {
            name: file_name_lossy(dir).unwrap_or_default(),
        },
    }
}

/// 一覧を出すために `dir` を開けなかった失敗。権限で読めないときは、アプリの不具合に見えないよう `unreadable_dir` にする。
pub(super) fn read_dir_error(dir: &FsPath, err: std::io::Error) -> AppError {
    match err.kind() {
        std::io::ErrorKind::PermissionDenied => unreadable_dir(dir),
        _ => AppError::Io(err),
    }
}

/// Windowsの `canonicalize` が返す verbatim パス (`\\?\C:\...`) を、人が読める形に戻す。
///
/// この形のまま画面に出すと、パンくず・登録確認・管理一覧のどこでも接頭辞が邪魔になり、
/// 折り返しも効かない。DBにもこの形で溜まる。
/// 保存した値は読み出すたびに `canonicalize` し直してから比較するので、接頭辞を
/// 落としても突き合わせは崩れない。
///
/// **接頭辞を落とせない場合はそのまま返す**。verbatim 形式でしか表現できないパス
/// (260文字を超えるもの・UNCのホスト名部分) を短くすると、開けないパスになる。
/// - `\\?\UNC\server\share` → `\\server\share` (長さの条件は同じ)
/// - それ以外は `\\?\` の直後がドライブ文字のときだけ落とす
///
/// Unixでは該当する接頭辞が付かないため、常に素通りする。
fn simplify_verbatim(path: String) -> String {
    /// レガシーAPIが扱えるパス長の上限。これを超えるパスは verbatim 形式でしか
    /// 開けないため、接頭辞を落とさない。
    const MAX_PATH: usize = 260;

    let simplified = if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        let is_drive_path =
            matches!(rest.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic());
        if !is_drive_path {
            return path;
        }
        rest.to_string()
    } else {
        return path;
    };

    // 上限は UTF-16 の単位で数える (Windows の API の文字数)。UTF-8 のバイト数で比べると、日本語は 1 文字が 3 バイトなので、
    // 90 文字ほどの日本語のパスでも接頭辞を落とさなくなる。
    if simplified.encode_utf16().count() > MAX_PATH {
        return path;
    }
    simplified
}

/// `PathBuf` を UTF-8 文字列にする。DBにもレスポンスにも文字列として載せるため、
/// 扱えない場合はここで422にする。Windowsの verbatim 接頭辞はここで落とす
/// (→ `simplify_verbatim`)。
pub(super) fn path_to_string(path: PathBuf) -> Result<String, AppError> {
    path.into_os_string()
        .into_string()
        .map(simplify_verbatim)
        .map_err(|_| AppError::Validation("path is not valid UTF-8".to_string()))
}

/// サーバー上のディレクトリ一覧。
#[utoipa::path(
    get,
    path = "/fs/dirs",
    params(DirsQuery),
    responses(
        (status = OK, body = DirsResponse, description = "ディレクトリの一覧"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 422, body = crate::error::ErrorResponse, description = "パスが存在しない・ディレクトリでない・共有の外"),
        (status = 503, body = crate::error::ErrorResponse, description = "フォルダーのある NAS やディスクにつながらない"),
    )
)]
async fn list_dirs(
    user: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<DirsQuery>,
) -> Result<Json<DirsResponse>, AppError> {
    let requested = query.path;
    if !requested.is_empty() {
        super::roots::ensure_input_reachable(&state, &requested).await?;
    }
    // 判定のたびに読む (→ `roots::load_roots`)。`run_blocking` の中ではDBに触れない。
    // 中を見られない共有は、無いものとして扱う。
    let roots = super::roots::load_roots_for(&state, &user).await?;
    with_hidden(&state, move |hidden| {
        Ok(Json(listing(&requested, query.files, &roots, hidden)?))
    })
    .await
}

/// ディレクトリ1階層ぶんの一覧を組み立てる。登録済みの「共有」の配下だけを辿る
/// (外は一覧そのものを見せない)。`roots` は canonicalize 済み (→ `roots::load_roots`)。
///
/// ブロッキングI/Oを行うため、呼び出し側は `run_blocking` の中で呼ぶこと。
fn listing(
    requested: &str,
    with_files: bool,
    roots: &[Root],
    hidden: &Hidden,
) -> Result<DirsResponse, AppError> {
    if requested.is_empty() {
        return Ok(DirsResponse {
            path: String::new(),
            parent: None,
            root: None,
            root_name: None,
            selectable: false,
            entries: top_entries(roots, hidden),
            files: Vec::new(),
        });
    }

    let canonical = canonical_dir_within_roots(requested, roots, hidden)?;
    let unreadable = |_| unreadable_dir(&canonical);
    let entries = read_dirs(&canonical, roots, hidden).map_err(unreadable)?;
    let files = if with_files {
        read_files(&canonical, hidden).map_err(unreadable)?
    } else {
        Vec::new()
    };
    let anchor = super::roots::containing_root(roots, &canonical);
    // 上位の一覧に並ぶ位置 (共有そのもの) からは、上位の一覧 (`path: ""`) へ戻す。
    let parent = if anchor.map(|anchor| anchor.path.as_path()) == Some(canonical.as_path()) {
        Some(String::new())
    } else {
        match canonical.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => {
                Some(path_to_string(parent.to_path_buf())?)
            }
            _ => Some(String::new()),
        }
    };

    Ok(DirsResponse {
        selectable: super::roots::is_within_roots(roots, &canonical, hidden),
        path: path_to_string(canonical)?,
        parent,
        root_name: anchor.map(|anchor| anchor.name.clone()),
        root: anchor
            .map(|anchor| path_to_string(anchor.path.clone()))
            .transpose()?,
        entries,
        files,
    })
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
struct CountQuery {
    /// 数える対象のディレクトリの絶対パス。
    path: String,
    /// 見せるファイルのパターン。1行に1つ (→ `file_filter`)。省略時は全ファイル。
    include_patterns: Option<String>,
    /// 隠すファイル・フォルダーのパターン。1行に1つ。対象より優先する。
    exclude_patterns: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct CountResponse {
    /// 数え上げたファイル数。`truncated` が `true` なら下限値。
    count: usize,
    /// 上限を超えて走査を打ち切ったか。`true` なら実際のファイル数は `count` 以上ある。
    ///
    /// 打ち切りの理由は区別しない。件数の上限を超えた場合と、走査したエントリ数の
    /// 上限を超えた場合 (対象に一致しないファイルやディレクトリばかりのツリー)
    /// があり、後者では `count` が上限より小さいまま `true` になる。
    /// UI側の扱いはどちらも「これ以上ある」で同じなので、理由は分けない。
    truncated: bool,
    /// 最初に読めなかった場所の相対パス (登録先そのものなら空文字)。`count` はそこを除いた数。
    /// アーカイブは読めない場所があると再スキャンできないので (→ docs/archive.md「スキャン」)、登録の前に知らせる。
    unreadable: Option<String>,
    /// `index.html` か `index.htm` があるか。HTML ページとして開けることを、登録の前に知らせる。
    has_html_pages: bool,
}

/// アーカイブの相対パス。区切りを `/` に正規化して保存する
/// (→ docs/archive.md「スキャン」)。Windows と他プラットフォームで同じ値になるようにするため。
fn normalize_rel_path(rel: &str) -> String {
    slash_separated(rel, cfg!(windows))
}

/// `backslash_separates` のときだけ `\` を区切りとして `/` に替える。macOS・Linux では `\` は名前に使える
/// 普通の文字で、替えると別のパスを指し、そのファイルを開けなくなる。
/// OS を引数にしてあるのは、両方の場合をどの OS のテストでも確かめるため。
fn slash_separated(rel: &str, backslash_separates: bool) -> String {
    if backslash_separates {
        rel.replace('\\', "/")
    } else {
        rel.to_string()
    }
}

/// `walk_entries` が読むエントリの数を、集める数の上限の何倍まで許すか。
const WALK_SCAN_FACTOR: usize = 10;

/// 検索で辿ったエントリ。`rel_path` は `/` 区切りの、登録先からの相対パス。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct WalkedEntry {
    pub(super) rel_path: String,
    pub(super) is_dir: bool,
}

/// `root` 配下のファイルとディレクトリを、一覧と同じ除外で再帰的に集める (→ docs/search.md「フォルダーの中」)。
/// `limit` 件を超えたら打ち切り、打ち切ったかを添えて返す。
///
/// `filter` で外れるものは集めず、`limit` にも数えない。外したものが多いフォルダーで、見せるものが探されないまま
/// 打ち切られないようにするため。外したフォルダーの中は読まない。読むエントリの数は `limit` の `WALK_SCAN_FACTOR` 倍で止める。
/// `base_rel` は `root` の登録先からの相対パス。パターンは登録先から見るため。
///
/// 読めない場所は読み飛ばす。検索は見つかった分だけを出せばよく、索引の同期のように欠けが害にならないため。
///
/// ブロッキングI/Oを行うため、呼び出し側は `run_blocking` の中で呼ぶこと。
pub(super) fn walk_entries(
    root: &FsPath,
    base_rel: &str,
    filter: &FileFilter,
    limit: usize,
    hidden: &Hidden,
) -> (Vec<WalkedEntry>, bool) {
    // UTF-8 として扱えないパスは `None`。URL のクエリに載せて開き直せないので、出さない。
    let rel_path = |entry: &walkdir::DirEntry| {
        let rel = entry.path().strip_prefix(root).ok()?.to_str()?;
        Some(normalize_rel_path(rel))
    };
    let mut entries = Vec::new();
    let walker = WalkDir::new(root)
        .follow_links(false)
        .min_depth(1)
        .into_iter()
        .filter_entry(|entry| {
            hidden.walkable(entry)
                && (!entry.file_type().is_dir()
                    || rel_path(entry)
                        .is_none_or(|rel| filter.allows_dir(&join_rel(base_rel, &rel))))
        });
    for (scanned, entry) in walker.flatten().enumerate() {
        if scanned >= limit.saturating_mul(WALK_SCAN_FACTOR) {
            return (entries, true);
        }
        let Some(rel_path) = rel_path(&entry) else {
            continue;
        };
        let is_dir = entry.file_type().is_dir();
        if !is_dir && !filter.allows_file(&join_rel(base_rel, &rel_path)) {
            continue;
        }
        if entries.len() >= limit {
            return (entries, true);
        }
        entries.push(WalkedEntry { rel_path, is_dir });
    }
    (entries, false)
}

/// 走査の結果。索引対象のファイルの相対パス (`/` 区切り) を集めたもの。
pub(super) struct ScanResult {
    pub(super) rel_paths: Vec<String>,
    /// 上限を超えて打ち切ったか。打ち切った場合、DBの同期は行わない
    /// (途中までの結果で同期すると、走査できなかった分が「消えた」と見なされて
    /// 次に見つけたときに新しいファイル扱いになる)。
    pub(super) truncated: bool,
    /// 読めなかった場所の相対パス (`/` 区切り。登録先そのものなら空文字)。見つけた順。
    /// 読めなかった分は `rel_paths` から欠けるので、再スキャンは、見せる場所が読めなければ同期しない
    /// (欠けた分が「消えた」と見なされ、軸の材料や見つけた日時ごと消えるため)。
    pub(super) unreadable: Vec<String>,
    /// 辿ったフォルダーの相対パス (登録先そのものは空文字) と更新日時 (Unix ナノ秒)。
    /// 一覧の表示を開いたときに、変わったフォルダーだけを読み直す手掛かりにする (→ docs/archive.md「スキャン」)。
    pub(super) dirs: Vec<DirStamp>,
}

/// フォルダーの相対パスと更新日時 (Unix ナノ秒)。
pub(super) type DirStamp = (String, Option<i64>);

/// 更新日時 (Unix ナノ秒)。フォルダーなら、中のものを足したり消したりすると変わる。
pub(super) fn modified_ns(metadata: &std::fs::Metadata) -> Option<i64> {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|duration| i64::try_from(duration.as_nanos()).ok())
}

/// `root` 配下を再帰的に走査し、索引対象のファイルを集める。
///
/// 再スキャン (`archive::rescan`) と登録前の確認 (`count_target_files`) の両方がこれを使う。
/// 数え方を分けて持つと、確認では打ち切られなかった件数で再スキャンだけが 422 になる。
/// 索引はパターンによらないので (→ docs/archive.md「スキャン」)、再スキャンは空の `filter` を渡す。
///
/// 表示しないものの除外は一覧と揃える (`Hidden::walkable`。→ docs/folders.md「表示しないもの」)。
/// `follow_links(false)` は「リンク先のディレクトリへ再帰しない」だけで、リンクをエントリとして
/// 拾わない意味ではないため、リンク自体の除外は明示的に行う。
///
/// 読み取れないディレクトリは読み飛ばし、`unreadable` に残す。
/// 登録前の確認は欠けたまま数え、再スキャンは同期をやめる (→ docs/archive.md「スキャン」)。
///
pub(super) fn scan_files(
    root: &FsPath,
    base_rel: &str,
    filter: &FileFilter,
    scan_limit: usize,
    item_limit: usize,
    hidden: &Hidden,
) -> ScanResult {
    scan_files_until(
        root,
        base_rel,
        filter,
        scan_limit,
        item_limit,
        hidden,
        &|| false,
    )
}

/// `scan_files` の、`stop` が真を返したら途中で切り上げるもの。再スキャンの中止に使う。
/// 切り上げた結果は欠けているので、呼び出し側は同期に使わない。
/// `base_rel` は `root` の登録先からの相対パス。パターンは登録先から見るため。
pub(super) fn scan_files_until(
    root: &FsPath,
    base_rel: &str,
    filter: &FileFilter,
    scan_limit: usize,
    item_limit: usize,
    hidden: &Hidden,
    stop: &dyn Fn() -> bool,
) -> ScanResult {
    let mut rel_paths = Vec::new();
    let mut dirs = Vec::new();
    let mut scanned = 0;
    let mut unreadable = Vec::new();
    let full_rel = |path: &FsPath| -> Option<String> {
        let rel = normalize_rel_path(path.strip_prefix(root).ok()?.to_str()?);
        Some(if base_rel.is_empty() {
            rel
        } else if rel.is_empty() {
            base_rel.to_string()
        } else {
            format!("{base_rel}/{rel}")
        })
    };

    // 除外したフォルダーの中は読まない。NAS で除外した分だけ速くなるため。
    let walker = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            hidden.walkable(entry)
                && (entry.depth() == 0
                    || !entry.file_type().is_dir()
                    || full_rel(entry.path()).is_none_or(|rel| filter.allows_dir(&rel)))
        });

    for entry in walker {
        if stop() {
            break;
        }
        let entry = match entry {
            Ok(entry) => entry,
            // 走査の途中で消えたものは、見つからなかったものと同じに扱う (同期で行が外れる)。
            // 登録先そのもの (深さ0) が消えたときは読み飛ばさない。空の結果で同期すると全件が消えるため。
            Err(err)
                if err.depth() > 0
                    && err
                        .io_error()
                        .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
            {
                continue;
            }
            Err(err) => {
                let rel = err
                    .path()
                    .and_then(|path| path.strip_prefix(root).ok())
                    .map(|rel| normalize_rel_path(&rel.to_string_lossy()))
                    .unwrap_or_default();
                unreadable.push(rel);
                continue;
            }
        };
        if entry.file_type().is_dir()
            && let Ok(rel) = entry.path().strip_prefix(root)
            && let Some(rel) = rel.to_str()
        {
            let modified_ns = entry.metadata().ok().as_ref().and_then(modified_ns);
            dirs.push((normalize_rel_path(rel), modified_ns));
        }
        // 登録先そのもの (depth 0) は、配下のエントリではないので数えない。
        if entry.depth() == 0 {
            continue;
        }
        scanned += 1;
        if scanned > scan_limit {
            return ScanResult {
                rel_paths,
                truncated: true,
                unreadable,
                dirs,
            };
        }
        if !entry.file_type().is_file() {
            continue;
        }
        if !full_rel(entry.path()).is_some_and(|rel| filter.allows_file(&rel)) {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(root) else {
            continue;
        };
        // UTF-8 として扱えないパスは索引しない。DBにもレスポンスにも文字列として
        // 載せるため、ここで落とす方が後段で扱いを分けるより単純になる。
        let Some(rel) = rel.to_str() else {
            continue;
        };
        rel_paths.push(normalize_rel_path(rel));
        if rel_paths.len() > item_limit {
            return ScanResult {
                rel_paths,
                truncated: true,
                unreadable,
                dirs,
            };
        }
    }

    ScanResult {
        rel_paths,
        truncated: false,
        unreadable,
        dirs,
    }
}

/// `root` の下のフォルダー `dir_rel` の直下にある、索引対象のファイル (`root` からの相対パス) と
/// サブフォルダー (相対パスと更新日時)。除外の規則は `scan_files` と同じで、パターンは見ない
/// (索引はパターンによらない。→ docs/archive.md「スキャン」)。
/// 一覧の表示を開いたときに、変わったフォルダーだけを読み直すのに使う (→ `archive::refresh_changed_dirs`)。
pub(super) fn list_dir_shallow(
    root: &FsPath,
    dir_rel: &str,
    hidden: &Hidden,
) -> std::io::Result<(Vec<String>, Vec<DirStamp>)> {
    let dir = if dir_rel.is_empty() {
        root.to_path_buf()
    } else {
        root.join(dir_rel)
    };
    let mut files = Vec::new();
    let mut subdirs = Vec::new();
    let walker = WalkDir::new(&dir)
        .follow_links(false)
        .min_depth(1)
        .max_depth(1)
        .into_iter()
        .filter_entry(|entry| hidden.walkable(entry));
    for entry in walker {
        let entry = entry.map_err(std::io::Error::other)?;
        let Some(rel) = entry
            .path()
            .strip_prefix(root)
            .ok()
            .and_then(|rel| rel.to_str())
        else {
            continue;
        };
        let rel = normalize_rel_path(rel);
        if entry.file_type().is_dir() {
            let modified_ns = entry.metadata().ok().as_ref().and_then(modified_ns);
            subdirs.push((rel, modified_ns));
        } else if entry.file_type().is_file() {
            files.push(rel);
        }
    }
    Ok((files, subdirs))
}

/// 登録前の確認用に、対象になるファイル数を数える。
#[utoipa::path(
    get,
    path = "/fs/count",
    params(CountQuery),
    responses(
        (status = OK, body = CountResponse, description = "対象ファイル数"),
        (status = 401, body = crate::error::ErrorResponse, description = "未ログイン"),
        (status = 422, body = crate::error::ErrorResponse, description = "パスが存在しない・ディレクトリでない・共有の外"),
        (status = 503, body = crate::error::ErrorResponse, description = "フォルダーのある NAS やディスクにつながらない"),
    )
)]
async fn count_target_files(
    user: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<CountQuery>,
) -> Result<Json<CountResponse>, AppError> {
    let requested = query.path;
    let filter = FileFilter::parse(
        query.include_patterns.as_deref(),
        query.exclude_patterns.as_deref(),
    )?;
    super::roots::ensure_input_reachable(&state, &requested).await?;
    let roots = super::roots::load_roots_for(&state, &user).await?;
    with_hidden(&state, move |hidden| {
        let canonical = canonical_dir_within_roots(&requested, &roots, hidden)?;
        let result = scan_files(&canonical, "", &filter, SCAN_LIMIT, COUNT_LIMIT, hidden);
        Ok(Json(CountResponse {
            count: result.rel_paths.len(),
            truncated: result.truncated,
            has_html_pages: result
                .rel_paths
                .iter()
                .any(|rel| super::html_pages::INDEX_FILES.contains(&rel_file_name(rel))),
            unreadable: result.unreadable.into_iter().next(),
        }))
    })
    .await
}

pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_dirs))
        .routes(routes!(count_target_files))
}

/// 起点 `canonical_root` (canonicalize 済み) の中の `rel` を実体のパスにする。外へ出るもの・表示しないものは 404。
///
/// 表示しないもの (→ `api::hidden`) は配信も操作もしない。一覧に出ないだけでパスを知っていれば落とせる、
/// という食い違いを残さないため。存在を伏せるため 404 (→ docs/folders.md「表示しないもの」)。
/// `..` は呼び出し側が先に弾く。中のシンボリックリンクで外へ出るものはここで弾く。
///
/// ブロッキングI/Oを行うため、呼び出し側は `run_blocking` の中で呼ぶこと。
pub(super) fn resolve_within(
    canonical_root: &FsPath,
    rel: &str,
    hidden: &Hidden,
) -> Result<PathBuf, AppError> {
    let canonical =
        std::fs::canonicalize(canonical_root.join(rel)).map_err(|_| AppError::NotFound)?;
    if !canonical.starts_with(canonical_root)
        || hidden.hides_below(canonical_root, FsPath::new(rel), &canonical)
    {
        return Err(AppError::NotFound);
    }
    Ok(canonical)
}

/// `contents.path` と同じ書き方にそろえる。Windows の canonicalize が付ける `\\?\` を落とす
/// (落とさないと、保存してあるパスと頭が合わない)。
pub(super) fn stored_path(path: &FsPath) -> Result<PathBuf, AppError> {
    path_to_string(path.to_path_buf()).map(PathBuf::from)
}

/// パスの最後の名前。UTF-8 でない文字は置き換える。ドライブのルートのように名前が無ければ `None`。
pub(super) fn file_name_lossy(path: &FsPath) -> Option<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

/// ファイルの先頭を `limit` バイトまで読む。`limit` より短いファイルは全部を返す。
///
/// ブロッキングI/Oを行うため、呼び出し側は `run_blocking` の中で呼ぶこと。
pub(super) fn read_head(path: &FsPath, limit: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;

    let mut head = Vec::new();
    std::fs::File::open(path)?
        .take(limit)
        .read_to_end(&mut head)?;
    Ok(head)
}

/// 相対パス (`/` 区切り) に、名前を1つ足す。`dir` が空なら名前だけ。
pub(super) fn join_rel(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// 相対パスの親。起点の直下なら空文字。
pub(super) fn parent_rel(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// 相対パスの最後の名前。
pub(super) fn rel_file_name(rel: &str) -> &str {
    rel.rsplit_once('/').map_or(rel, |(_, name)| name)
}

/// `root` (登録先の実体のパス) の下にある実体のパス `path` の、登録先からの相対パス ('/' 区切り)。
pub(super) fn rel_of(root: &FsPath, path: &FsPath) -> Result<String, AppError> {
    let rel = path.strip_prefix(root).map_err(|_| AppError::NotFound)?;
    Ok(rel
        .components()
        .map(|component| component.as_os_str().to_str().map(str::to_string))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| AppError::Validation("path is not valid UTF-8".to_string()))?
        .join("/"))
}

/// `base` から `path` までの相対パス ('/' 区切り)。中になければ `None`。
/// UTF-8 でない文字は置き換える。名前で隠すものを、照らせないからといって素通りさせないため。
pub(super) fn lossy_rel_of(base: &FsPath, path: &FsPath) -> Option<String> {
    let rel = path.strip_prefix(base).ok()?;
    Some(
        rel.components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

/// 全体から間を空けて、`limit` 件の位置を選ぶ。`len` が `limit` 以下なら全部
/// (画面の `axes-ai-prompt` の `spread` と同じ選び方)。
pub(super) fn spread_positions(len: usize, limit: usize) -> impl Iterator<Item = usize> {
    let count = limit.min(len);
    (0..count).map(move |i| i * len / count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_root(path: &FsPath) -> Root {
        Root {
            id: 0,
            name: "materials".to_string(),
            path: path.to_path_buf(),
        }
    }

    fn temp_dir(name: &str) -> crate::test_support::TempDir {
        crate::test_support::project_temp_dir("fs-tests", name)
    }

    /// 判定に関わらないデータ置き場。テスト対象のディレクトリの配下にならない場所に作る
    /// (置き場の中は「共有」から外れるため)。
    /// `name` はテストごとに変える (同じパスを複数のテストが共有すると、片方の
    /// 後始末でもう片方が消える)。
    fn unrelated_data_dir(name: &str) -> crate::test_support::TempDir {
        crate::test_support::project_temp_dir("fs-tests-data", name)
    }

    /// 260 の上限は文字の数で比べる。日本語の長いパスでも、上限より短ければ接頭辞を落とす。
    #[test]
    fn simplify_verbatim_counts_characters_not_bytes() {
        let japanese = format!(r"\\?\C:\{}", "教材".repeat(60));
        assert_eq!(simplify_verbatim(japanese.clone()), &japanese[4..]);
        let too_long = format!(r"\\?\C:\{}", "a".repeat(300));
        assert_eq!(simplify_verbatim(too_long.clone()), too_long);
    }

    /// 登録済みのフォルダーの配下だけが通る。外は422。
    #[test]
    fn canonical_dir_within_roots_accepts_only_paths_under_a_root() {
        let data = unrelated_data_dir("within-roots");
        let hidden = Hidden::for_test(&[data.path().to_path_buf()], &[]);
        let base = temp_dir("within-roots");
        let root = base.path().join("materials");
        let inside = root.join("2026");
        std::fs::create_dir_all(&inside).expect("ディレクトリを作れなかった");
        let outside = base.path().join("private");
        std::fs::create_dir_all(&outside).expect("ディレクトリを作れなかった");

        let roots = vec![test_root(&root)];
        let path = |dir: &std::path::Path| dir.to_string_lossy().into_owned();

        assert!(canonical_dir_within_roots(&path(&root), &roots, &hidden).is_ok());
        assert!(canonical_dir_within_roots(&path(&inside), &roots, &hidden).is_ok());
        assert!(matches!(
            canonical_dir_within_roots(&path(&outside), &roots, &hidden),
            Err(AppError::Validation(_))
        ));
        // 登録が0件なら、どこも選べない。
        assert!(matches!(
            canonical_dir_within_roots(&path(&root), &[], &hidden),
            Err(AppError::Validation(_))
        ));
    }

    /// ルートの外は、存在するファイル・存在しないパスのどちらも同じ文言になる。
    /// 中だけ「ディレクトリでない」を残す。
    #[test]
    fn canonical_dir_within_roots_hides_why_outside_a_root() {
        let data = unrelated_data_dir("within-roots-reason");
        let hidden = Hidden::for_test(&[data.path().to_path_buf()], &[]);
        let base = temp_dir("within-roots-reason");
        let root = base.path().join("materials");
        std::fs::create_dir_all(&root).expect("ディレクトリを作れなかった");
        let file_inside = root.join("note.txt");
        std::fs::write(&file_inside, b"x").expect("ファイルを作れなかった");
        let file_outside = base.path().join("secret.txt");
        std::fs::write(&file_outside, b"x").expect("ファイルを作れなかった");
        let missing_outside = base.path().join("no-such-entry");
        let missing_inside = root.join("no-such-entry");

        let roots = vec![test_root(&root)];
        let path = |dir: &std::path::Path| dir.to_string_lossy().into_owned();
        let message = |target: &std::path::Path| match canonical_dir_within_roots(
            &path(target),
            &roots,
            &hidden,
        ) {
            Err(AppError::Validation(message)) => message,
            other => panic!("422を期待したが {other:?} だった"),
        };

        // 外は、実在するかどうかを問わず同じ文言。
        let outside_message = match outside_roots() {
            AppError::Validation(message) => message,
            other => panic!("422を期待したが {other:?} だった"),
        };
        assert_eq!(message(&file_outside), outside_message);
        assert_eq!(message(&missing_outside), outside_message);
        // 中でも、無いパスは外と同じ文言 (無いものは外か中かを決められない)。
        assert_eq!(message(&missing_inside), outside_message);

        // 中は、直せる誤りとして理由を残す。
        assert_eq!(message(&file_inside), "path is not a directory");

        // 相対パスは入力の文字列だけで決まるので、外の文言に寄せない。
        assert_ne!(
            match canonical_dir_within_roots("materials", &roots, &hidden) {
                Err(AppError::Validation(message)) => message,
                other => panic!("422を期待したが {other:?} だった"),
            },
            outside_message
        );
    }

    /// ファイルは頼んだときだけ返し、一覧に出さないものは並べない。
    #[test]
    fn listing_returns_files_only_on_request_and_without_hidden_ones() {
        let data = unrelated_data_dir("listing-files");
        let hidden = Hidden::for_test(&[data.path().to_path_buf()], &[]);
        let base = temp_dir("listing-files");
        let root = base.path().join("materials");
        std::fs::create_dir_all(&root).expect("ディレクトリを作れなかった");
        std::fs::write(root.join("a.pdf"), b"x").expect("ファイルを作れなかった");
        std::fs::write(root.join(".secret"), b"x").expect("ファイルを作れなかった");
        let roots = vec![test_root(&root)];

        let without =
            listing(&root.to_string_lossy(), false, &roots, &hidden).expect("一覧を取れなかった");
        assert!(without.files.is_empty());
        let with =
            listing(&root.to_string_lossy(), true, &roots, &hidden).expect("一覧を取れなかった");
        let names: Vec<&str> = with.files.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["a.pdf"]);
    }

    /// ショートカットの先に選べるのは、共有の中の、一覧に出すファイルだけ。
    #[test]
    fn canonical_file_within_roots_accepts_only_listed_files_inside_a_root() {
        let data = unrelated_data_dir("shortcut-file");
        let base = temp_dir("shortcut-file");
        let root = base.path().join("materials");
        std::fs::create_dir_all(root.join(".private")).expect("ディレクトリを作れなかった");
        std::fs::write(root.join("a.pdf"), b"x").expect("ファイルを作れなかった");
        std::fs::write(root.join(".private").join("b.pdf"), b"x").expect("ファイルを作れなかった");
        std::fs::write(base.path().join("outside.pdf"), b"x").expect("ファイルを作れなかった");
        let roots = vec![test_root(&root)];
        let hidden = Hidden::for_test(&[data.path().to_path_buf()], std::slice::from_ref(&root));
        let check = |path: &std::path::Path| {
            canonical_file_within_roots(&path.to_string_lossy(), &roots, &hidden)
        };

        assert!(check(&root.join("a.pdf")).is_ok());
        for rejected in [
            root.clone(),
            root.join(".private").join("b.pdf"),
            root.join("missing.pdf"),
            base.path().join("outside.pdf"),
        ] {
            assert!(
                matches!(check(&rejected), Err(AppError::Validation(_))),
                "{rejected:?} は断るはず"
            );
        }
    }

    /// 外側の共有で隠した場所の中に作った共有のファイルは、フォルダーと同じく選べる。
    /// 起点の違いが出るのは隠し属性だけ (名前は、いつもいちばん内側の共有から見る) なので、属性のある OS で確かめる。
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn canonical_file_within_roots_follows_the_innermost_root() {
        let base = temp_dir("shortcut-inner");
        let outer = std::fs::canonicalize(base.path()).expect("canonicalize できなかった");
        let concealed = outer.join("concealed");
        let inner = concealed.join("shared");
        std::fs::create_dir_all(&inner).expect("ディレクトリを作れなかった");
        std::fs::write(inner.join("a.pdf"), b"x").expect("ファイルを作れなかった");
        // attrib は `\\?\` の付いたパスを見つけられないので、付けずに渡す。
        let shown = stored_path(&concealed).expect("UTF-8 のパスのはず");
        let (program, flag) = if cfg!(windows) {
            ("attrib", "+h")
        } else {
            ("chflags", "hidden")
        };
        let status = std::process::Command::new(program)
            .arg(flag)
            .arg(&shown)
            .status()
            .expect("隠し属性を付けるコマンドを動かせなかった");
        assert!(status.success());
        let metadata = std::fs::metadata(&concealed).expect("属性を読めなかった");
        assert!(is_hidden_by_attribute(&metadata), "隠し属性が付いていない");
        std::fs::write(concealed.join("b.pdf"), b"x").expect("ファイルを作れなかった");
        let outside = concealed.join("b.pdf");
        let roots = vec![test_root(&outer), test_root(&inner)];
        let hidden = Hidden::for_test(&[], &[outer, inner.clone()]);
        let path = inner.join("a.pdf");

        assert!(canonical_file_within_roots(&path.to_string_lossy(), &roots, &hidden).is_ok());
        assert!(
            canonical_file_within_roots(&outside.to_string_lossy(), &roots, &hidden).is_err(),
            "中の共有の外は隠したまま"
        );
    }

    /// 登録済みのフォルダーそのものからは、上位の一覧へ戻す (`parent` が空文字列)。
    #[test]
    fn listing_within_roots_returns_the_roots_at_the_top() {
        let data = unrelated_data_dir("listing-roots");
        let hidden = Hidden::for_test(&[data.path().to_path_buf()], &[]);
        let base = temp_dir("listing-roots");
        let root = base.path().join("materials");
        std::fs::create_dir_all(root.join("2026")).expect("ディレクトリを作れなかった");
        let roots = vec![test_root(&root)];

        let top = listing("", false, &roots, &hidden).expect("上位の一覧を取れなかった");
        assert_eq!(top.parent, None);
        assert_eq!(top.entries.len(), 1);
        assert!(top.entries[0].selectable);
        // 名前はフルパスではなく、登録した名前。
        assert_eq!(top.entries[0].name, "materials");

        let at_root =
            listing(&root.to_string_lossy(), false, &roots, &hidden).expect("一覧を取れなかった");
        assert_eq!(at_root.parent.as_deref(), Some(""));
        assert!(at_root.selectable);
        assert_eq!(at_root.root, path_to_string(root.clone()).ok());

        // 配下では、パンくずを始める位置として登録済みのフォルダーを返す。
        let inside = listing(&root.join("2026").to_string_lossy(), false, &roots, &hidden)
            .expect("一覧を取れなかった");
        assert_eq!(inside.root, path_to_string(root.clone()).ok());
        assert_eq!(inside.root_name.as_deref(), Some("materials"));
    }

    /// 登録済みのフォルダーの外は、一覧そのものを見せない。
    #[test]
    fn listing_within_roots_rejects_a_path_outside() {
        let data = unrelated_data_dir("listing-outside");
        let hidden = Hidden::for_test(&[data.path().to_path_buf()], &[]);
        let base = temp_dir("listing-outside");
        let root = base.path().join("materials");
        std::fs::create_dir_all(&root).expect("ディレクトリを作れなかった");
        let roots = vec![test_root(&root)];

        assert!(matches!(
            listing(&base.path().to_string_lossy(), false, &roots, &hidden),
            Err(AppError::Validation(_))
        ));
    }

    #[test]
    fn simplify_verbatim_strips_the_prefix_only_when_it_is_safe() {
        assert_eq!(
            simplify_verbatim(r"\\?\C:\Users\me\materials".to_string()),
            r"C:\Users\me\materials"
        );
        assert_eq!(
            simplify_verbatim(r"\\?\UNC\server\share\materials".to_string()),
            r"\\server\share\materials"
        );
        // ドライブ文字で始まらない verbatim パスは落とさない。
        assert_eq!(
            simplify_verbatim(r"\\?\Volume{...}\materials".to_string()),
            r"\\?\Volume{...}\materials"
        );
        // 落とすと260文字を超えるパスも、verbatim 形式でしか開けないのでそのまま。
        let long = format!(r"\\?\C:\{}", "a".repeat(300));
        assert_eq!(simplify_verbatim(long.clone()), long);
        // Unixのパスは素通り。
        assert_eq!(
            simplify_verbatim("/Users/me/materials".to_string()),
            "/Users/me/materials"
        );
    }

    #[test]
    fn slash_separated_converts_backslashes_only_where_they_separate() {
        assert_eq!(
            slash_separated(r"2024\第1回\listening.mp3", true),
            "2024/第1回/listening.mp3"
        );
        assert_eq!(
            slash_separated("2024/第1回/listening.mp3", true),
            "2024/第1回/listening.mp3"
        );
        assert_eq!(slash_separated("listening.mp3", true), "listening.mp3");
        // macOS・Linux では名前の一部なので残す。
        assert_eq!(slash_separated(r"2024/a\b.mp3", false), r"2024/a\b.mp3");
    }

    /// 検索の走査は、ファイルとディレクトリの両方を出し、一覧と同じものを外す。
    #[test]
    fn walk_entries_lists_files_and_directories_like_the_folder_list() {
        let tmp = temp_dir("walk-entries");
        let dir = std::fs::canonicalize(tmp.path()).expect("canonicalize できなかった");
        let data_dir = dir.join("weblav");
        std::fs::create_dir_all(dir.join("2024")).expect("ディレクトリを作れなかった");
        std::fs::create_dir_all(dir.join(".git")).expect("ディレクトリを作れなかった");
        std::fs::create_dir_all(&data_dir).expect("データ置き場を作れなかった");
        std::fs::write(dir.join("2024/a.mp3"), b"").expect("ファイルを作れなかった");
        std::fs::write(dir.join(".git/config"), b"").expect("ファイルを作れなかった");
        std::fs::write(dir.join(".DS_Store"), b"").expect("ファイルを作れなかった");
        std::fs::write(data_dir.join("weblav.db"), b"").expect("ファイルを作れなかった");
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("2024"), dir.join("link"))
            .expect("リンクを作れなかった");

        let (mut entries, truncated) =
            walk_all(&dir, COUNT_LIMIT, &Hidden::for_test(&[data_dir], &[]));
        entries.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

        assert!(!truncated);
        assert_eq!(
            entries,
            vec![
                WalkedEntry {
                    rel_path: "2024".to_string(),
                    is_dir: true
                },
                WalkedEntry {
                    rel_path: "2024/a.mp3".to_string(),
                    is_dir: false
                },
            ]
        );
    }

    #[test]
    fn walk_entries_stops_at_the_limit() {
        let tmp = temp_dir("walk-entries-limit");
        let dir = std::fs::canonicalize(tmp.path()).expect("canonicalize できなかった");
        for name in ["a", "b", "c"] {
            std::fs::write(dir.join(name), b"").expect("ファイルを作れなかった");
        }

        let (entries, truncated) = walk_all(&dir, 2, &Hidden::for_test(&[], &[]));
        assert_eq!(entries.len(), 2);
        assert!(truncated);
        let (entries, truncated) = walk_all(&dir, 3, &Hidden::for_test(&[], &[]));
        assert_eq!(entries.len(), 3);
        assert!(!truncated, "ちょうど上限なら打ち切らない");
    }

    /// 絞り込みで外したものは、上限に数えず、外したフォルダーの中は読まない。
    #[test]
    fn walk_entries_does_not_count_filtered_entries_toward_the_limit() {
        let tmp = temp_dir("walk-entries-filter");
        let dir = std::fs::canonicalize(tmp.path()).expect("canonicalize できなかった");
        let scope = dir.join("2024");
        std::fs::create_dir_all(scope.join("old")).expect("ディレクトリを作れなかった");
        for name in ["a.bak", "b.bak", "old/c.pdf", "z.pdf"] {
            std::fs::write(scope.join(name), b"").expect("ファイルを作れなかった");
        }
        let filter =
            FileFilter::parse(Some("*.pdf"), Some("2024/old/")).expect("正しいパターンのはず");

        let (entries, truncated) =
            walk_entries(&scope, "2024", &filter, 1, &Hidden::for_test(&[], &[]));

        let paths: Vec<&str> = entries
            .iter()
            .map(|entry| entry.rel_path.as_str())
            .collect();
        assert_eq!(paths, ["z.pdf"]);
        assert!(!truncated);
    }

    fn walk_all(dir: &FsPath, limit: usize, hidden: &Hidden) -> (Vec<WalkedEntry>, bool) {
        walk_entries(dir, "", &FileFilter::default(), limit, hidden)
    }

    /// 登録先がデータ置き場の祖先でも、データ置き場の中は索引しない。
    #[test]
    fn scan_files_skips_the_data_dir() {
        let tmp = temp_dir("scan-data-dir");
        let dir = std::fs::canonicalize(tmp.path()).expect("canonicalize できなかった");
        let data_dir = dir.join("weblav");
        std::fs::create_dir_all(&data_dir).expect("データ置き場を作れなかった");
        std::fs::write(data_dir.join("weblav.db"), b"").expect("ファイルを作れなかった");
        std::fs::write(dir.join("a.mp3"), b"").expect("ファイルを作れなかった");

        let result = scan_files(
            &dir,
            "",
            &FileFilter::default(),
            SCAN_LIMIT,
            COUNT_LIMIT,
            &Hidden::for_test(&[data_dir], &[]),
        );
        assert_eq!(result.rel_paths, vec!["a.mp3".to_string()]);
    }

    /// 権限で読めなくするので Unix だけ。Windows の ACL は手元で組めない。
    #[cfg(unix)]
    #[test]
    fn scan_files_reports_the_first_unreadable_directory() {
        let tmp = temp_dir("scan-unreadable");
        let dir = std::fs::canonicalize(tmp.path()).expect("canonicalize できなかった");
        std::fs::create_dir_all(dir.join("ok")).expect("ディレクトリを作れなかった");
        std::fs::create_dir_all(dir.join("locked")).expect("ディレクトリを作れなかった");
        std::fs::write(dir.join("ok/a.mp3"), b"").expect("ファイルを作れなかった");
        std::fs::write(dir.join("locked/b.mp3"), b"").expect("ファイルを作れなかった");
        let locked = crate::test_support::Unreadable::new(dir.join("locked"));
        let result = scan_files(
            &dir,
            "",
            &FileFilter::default(),
            SCAN_LIMIT,
            COUNT_LIMIT,
            &Hidden::for_test(&[], &[]),
        );
        drop(locked);

        assert_eq!(result.rel_paths, vec!["ok/a.mp3".to_string()]);
        assert_eq!(result.unreadable, vec!["locked".to_string()]);
    }

    #[test]
    fn scan_files_skips_dotfiles_and_applies_the_filter() {
        fn count(
            dir: &FsPath,
            include: Option<&str>,
            scan_limit: usize,
            item_limit: usize,
        ) -> (usize, bool) {
            let filter = FileFilter::parse(include, None).expect("正しいパターンのはず");
            let result = scan_files(
                dir,
                "",
                &filter,
                scan_limit,
                item_limit,
                &Hidden::for_test(&[], &[]),
            );
            (result.rel_paths.len(), result.truncated)
        }

        let tmp = temp_dir("scan");
        let dir = tmp.path();
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).expect("サブディレクトリを作れなかった");
        std::fs::write(dir.join("a.mp3"), b"").expect("ファイルを作れなかった");
        std::fs::write(dir.join(".hidden.mp3"), b"").expect("ファイルを作れなかった");
        std::fs::write(sub.join("b.MP3"), b"").expect("ファイルを作れなかった");
        std::fs::write(sub.join("c.pdf"), b"").expect("ファイルを作れなかった");

        assert_eq!(count(dir, None, SCAN_LIMIT, COUNT_LIMIT), (3, false));
        // 対象拡張子が1つも無くても、走査したエントリ数で打ち切られる。
        assert_eq!(count(dir, Some("*.zip"), 2, COUNT_LIMIT), (0, true));
        // 走査したエントリ数には、登録先そのものと除外したもの (ドット始まり) を含めない。
        assert_eq!(count(dir, None, 4, COUNT_LIMIT), (3, false));
        // 一致するファイルが上限を超えたら打ち切る。ちょうど上限なら打ち切らない。
        assert_eq!(count(dir, None, SCAN_LIMIT, 2), (3, true));
        assert_eq!(count(dir, None, SCAN_LIMIT, 3), (3, false));
        assert_eq!(
            count(dir, Some("*.mp3"), SCAN_LIMIT, COUNT_LIMIT),
            (2, false)
        );
    }

    #[test]
    fn scan_files_does_not_enter_excluded_folders_and_reads_patterns_from_the_folder_root() {
        let tmp = temp_dir("scan-exclude");
        let dir = tmp.path();
        std::fs::create_dir_all(dir.join("keep/drafts")).expect("ディレクトリを作れなかった");
        std::fs::write(dir.join("keep/a.mp3"), b"").expect("ファイルを作れなかった");
        std::fs::write(dir.join("keep/drafts/b.mp3"), b"").expect("ファイルを作れなかった");

        let filter = FileFilter::parse(None, Some("drafts/")).expect("正しいパターンのはず");
        let result = scan_files(
            dir,
            "",
            &filter,
            SCAN_LIMIT,
            COUNT_LIMIT,
            &Hidden::for_test(&[], &[]),
        );
        assert_eq!(result.rel_paths, vec!["keep/a.mp3".to_string()]);
        assert_eq!(result.dirs.len(), 2, "除外したフォルダーは覚えないはず");

        // 下のフォルダーだけを読むときも、登録先から見たパスで照らす。
        let filter = FileFilter::parse(Some("keep/*.mp3"), None).expect("正しいパターンのはず");
        let result = scan_files(
            &dir.join("keep"),
            "keep",
            &filter,
            SCAN_LIMIT,
            COUNT_LIMIT,
            &Hidden::for_test(&[], &[]),
        );
        assert_eq!(result.rel_paths, vec!["a.mp3".to_string()]);
    }

    /// 数が上限以下ならすべて選ぶ。
    #[test]
    fn spread_positions_picks_evenly_spaced_items() {
        let picked = |len, limit| spread_positions(len, limit).collect::<Vec<_>>();
        assert_eq!(picked(10, 4), [0, 2, 5, 7]);
        assert_eq!(picked(3, 4), [0, 1, 2]);
        assert!(picked(0, 4).is_empty());
    }
}
