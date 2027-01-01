//! 閲覧の場の検索 (→ docs/search.md)。
//!
//! 見える範囲の判定は一覧と同じヘルパー (`can_list`) を通す。

use std::collections::HashSet;
use std::path::PathBuf;

use axum::Json;
use axum::extract::{Query, State};
use serde::Serialize;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::auth::Viewer;
use crate::error::AppError;
use crate::folder_reach::{OTHERS_WAIT, Reach, TARGET_WAIT};
use crate::state::AppState;

use super::archive_items;
use super::contents::{self, ContentResponse, GroupAncestor};
use super::folder_search::{self, SearchFileHit, SearchLinkHit};
use super::shares::search::{self as share_search, SearchShareHit, ShareScope, ShareWalk};
use super::sort::title_cmp;

/// ADR: 区画ごとに返す件数の上限 (→ docs/search.md「結果の並びと上限」)。
/// 語を足さずに目で追える数として 100 件にしている。
pub(super) const RESULT_LIMIT: usize = 100;

/// 比べる前の揃え方。NFKC で全角と半角をまとめ、英字を小文字にする。
pub(super) fn normalize(text: &str) -> String {
    icu_normalizer::ComposingNormalizerBorrowed::new_nfkc()
        .normalize(text)
        .to_lowercase()
}

/// 入れているコンテンツと上のグループの名前を、場所として照らす形 (`normalize` 済み) にする。空の名前は除く。
pub(super) fn container_places(title: &str, ancestors: &[GroupAncestor]) -> Vec<String> {
    ancestors
        .iter()
        .map(|group| group.title.as_str())
        .chain(std::iter::once(title))
        .filter(|name| !name.is_empty())
        .map(normalize)
        .collect()
}

/// 照らす文字列の種類 (→ docs/search.md「一致のしかた」)。並びの順に重く、当たりの順を決める。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum FieldKind {
    /// 入っている場所の名前 (上のグループ・フォルダー・アーカイブ・途中のフォルダー)。そのまま含むときだけ当てる。
    Place,
    /// 説明・`note`・軸の値。そのまま含むときだけ当てる。
    Detail,
    /// その物自身の名前 (タイトル・ファイル名・題)。あいまいにも当てる。
    Own,
}

/// 1語の当たり方。並びの順によい。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    /// 文字が順に含まれる (飛ばし打ち。`frizbee`)。
    Fuzzy,
    /// どこかにそのまま含む。
    Substring,
    /// 語の頭からそのまま含む。
    WordStart,
    /// 文字列の全体と同じ。
    Whole,
}

/// ADR: あいまいに当てる語の長さの下限 (文字数)。1〜2文字で飛ばし打ちを効かせると、ほとんど何にでも当たるため。
const FUZZY_MIN_CHARS: usize = 3;

/// 検索語として読む長さの上限 (文字数)。ファイルやフォルダーの名前の上限 (どの OS でも 255 文字) と同じ。
/// あいまいに当てる照合は語の長さに比例した表を先に確保する (1文字あたり約 4KB) ので、上限が無いと、
/// ログインしていない人でも長い語 1 つで数百 MB を確保させられる。名前より長い語は、名前に当てても意味が無い。
const MAX_QUERY_CHARS: usize = 255;

/// ADR: 飛ばし打ちで、当たった文字の間に挟まってよい文字数の、語の長さに対する倍率。
/// `frizbee` は間の広さを点数で下げるだけで外さないので、長い名前に散った文字 (`mugenp` が `admin_archive_..._desktop` に当たる) を外す。
const FUZZY_MAX_GAPS_PER_CHAR: usize = 2;

/// 当たりの良さ。`Ord` は、よいものが先 (小さい) になる向き。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Score {
    /// 語ごとの当たり方 (照らした文字列の種類と当たり方) の合計。大きいほどよい。
    rank: u32,
    /// あいまいに当たった語の、`frizbee` の点数の合計。大きいほどよい (詰まって並ぶ・語の頭から当たるほど高い)。
    fuzzy: u32,
}

impl Ord for Score {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .rank
            .cmp(&self.rank)
            .then(other.fuzzy.cmp(&self.fuzzy))
    }
}

impl PartialOrd for Score {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// 当たったときの、当たりの良さと、どこで当たったか。
#[derive(Debug, Clone, Copy)]
pub(super) struct Match {
    pub(super) score: Score,
    /// 自身の名前でなく、説明 (`Detail`) で当たった語があるか。画面が説明を添えるかに使う。
    pub(super) in_detail: bool,
}

/// 1つの検索語。
#[derive(Clone)]
struct Term {
    chars: Vec<char>,
    /// あいまいに当てる照合。語が短ければ持たない。
    fuzzy: Option<frizbee::Matcher>,
}

impl Term {
    fn new(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let fuzzy = (chars.len() >= FUZZY_MIN_CHARS).then(|| {
            // fzf と同じく、語の文字が全部、順に含まれるものだけを当てる (打ち間違いは許さない)。
            // 大文字と小文字は `normalize` で揃え済み。`Smart` だと語の英字しだいで変わるので、決めて渡す。
            let config = frizbee::Config::default()
                .max_typos(Some(0))
                .casing(frizbee::CaseMatching::Ignore);
            frizbee::Matcher::new(text, &config)
        });
        Self { chars, fuzzy }
    }

    /// 1つの文字列に照らす。当たれば当たり方と、あいまいに当たったときの `frizbee` の点数。
    fn match_text(&mut self, text: &str, chars: &[char], fuzzy: bool) -> Option<(Tier, u32)> {
        if self.chars == chars {
            return Some((Tier::Whole, 0));
        }
        if let Some(word_start) = substring_at(&self.chars, chars) {
            return Some((
                if word_start {
                    Tier::WordStart
                } else {
                    Tier::Substring
                },
                0,
            ));
        }
        if !fuzzy {
            return None;
        }
        let found = self.fuzzy.as_mut()?.match_one_indices(text, 0)?;
        // 当たった文字の位置 (バイト) から、間に挟まった文字数を数える。
        // `indices` は当たった文字のバイトを指す (日本語では1文字に3つ) ので、どちらも文字の頭のバイトで数える。
        let first = *found.indices.iter().min()? as usize;
        let last = *found.indices.iter().max()? as usize;
        let span = text
            .char_indices()
            .filter(|(index, _)| (first..=last).contains(index))
            .count();
        let matched = found
            .indices
            .iter()
            .filter(|&&index| text.is_char_boundary(index as usize))
            .count();
        let gaps = span.saturating_sub(matched);
        (gaps <= self.chars.len() * FUZZY_MAX_GAPS_PER_CHAR)
            .then_some((Tier::Fuzzy, u32::from(found.score)))
    }
}

/// 空白で区切った検索語。どの語もどこかに当たり、少なくとも1語は場所でない文字列に当たれば当たりにする。
/// あいまいな照合は `frizbee` に任せ、照らす文字列の種類と並べ方はここで決める (→ docs/search.md「一致のしかた」)。
#[derive(Clone)]
pub(super) struct Terms(Vec<Term>);

impl Terms {
    /// 語が1つも無ければ `None`。全角の空白も区切りになるよう、揃えてから分ける。
    pub(super) fn parse(query: &str) -> Option<Self> {
        let terms: Vec<Term> = normalize(query).split_whitespace().map(Term::new).collect();
        (!terms.is_empty()).then_some(Self(terms))
    }

    /// `fields` の文字列は `normalize` 済み。当たらなければ `None`。
    /// 場所の名前だけで当たるものを外すのは、場所の語1つで、その下の物が全部当たって場所そのものが埋もれないようにするため。
    pub(super) fn score(&mut self, fields: &[(FieldKind, &str)]) -> Option<Match> {
        let chars: Vec<Vec<char>> = fields
            .iter()
            .map(|(_, text)| text.chars().collect())
            .collect();
        let mut score = Score { rank: 0, fuzzy: 0 };
        let mut in_detail = false;
        let mut beyond_place = false;
        for term in &mut self.0 {
            let mut best: Option<(FieldKind, Tier, u32)> = None;
            for ((kind, text), chars) in fields.iter().zip(&chars) {
                let Some((tier, fuzzy)) = term.match_text(text, chars, *kind == FieldKind::Own)
                else {
                    continue;
                };
                if best.is_none_or(|(best_kind, best_tier, best_fuzzy)| {
                    (*kind, tier, fuzzy) > (best_kind, best_tier, best_fuzzy)
                }) {
                    best = Some((*kind, tier, fuzzy));
                }
            }
            let (kind, tier, fuzzy) = best?;
            // 種類を当たり方より重くする。自身の名前で当たったものを、場所の名前でそのまま当たったものより先に出すため。
            score.rank += kind as u32 * 10 + tier as u32;
            score.fuzzy += fuzzy;
            in_detail |= kind == FieldKind::Detail;
            beyond_place |= kind != FieldKind::Place;
        }
        beyond_place.then_some(Match { score, in_detail })
    }
}

/// そのまま含むか。含むなら、どこかで語の頭 (先頭か、英数字でない文字の直後) から始まるか。
fn substring_at(term: &[char], text: &[char]) -> Option<bool> {
    if term.is_empty() || term.len() > text.len() {
        return None;
    }
    let mut found = None;
    for start in 0..=text.len() - term.len() {
        if text[start..start + term.len()] == *term {
            if start == 0 || !text[start - 1].is_alphanumeric() {
                return Some(true);
            }
            found = Some(false);
        }
    }
    found
}

/// 検索語の、上限 (`MAX_QUERY_CHARS`) までの部分。それより後ろは読まない。
fn limit_query(q: &str) -> &str {
    match q.char_indices().nth(MAX_QUERY_CHARS) {
        Some((end, _)) => &q[..end],
        None => q,
    }
}

/// OpenAPI に出す引数の形。受けるのは `search` が組の列で読む (同じキーを繰り返す `scope` を、
/// axum の `Query` は列に読めないため。→ docs/search.md「範囲」)。
#[derive(IntoParams)]
#[into_params(parameter_in = Query)]
#[allow(dead_code)] // 形を書くだけで、値は作らない。
struct SearchQuery {
    /// 検索語。空白で区切ると、どの語も含むものに絞る。
    #[param(required = false)]
    q: String,
    /// 探す場所。繰り返して複数を渡す。コンテンツは `c12`、フォルダーの中の階層は `c5:2024/2`、
    /// 共有の中は `s3:資料/2024`。無ければ、共有を除くすべてのコンテンツを探す。
    #[param(required = false)]
    scope: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct SearchContentHit {
    pub(super) content: ContentResponse,
    /// 上のグループ。ルートに近い順で、最後が親。ルート直下なら空。行の2段目に、どこにあるかとして出す。
    pub(super) ancestors: Vec<GroupAncestor>,
    /// 説明で当たった語があるか。何で当たったか分かるよう、画面が説明を添える。
    pub(super) matched_in_description: bool,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SearchResponse {
    /// 範囲ごとのタイトル。指定された順に返す。
    scope_titles: Vec<String>,
    /// 当たりのよい順 (同じ程度ならタイトル順)。区画ごとの上限 (100 件) で打ち切る。
    contents: Vec<SearchContentHit>,
    /// `contents` を打ち切ったか。
    contents_truncated: bool,
    /// フォルダーの中のファイルとディレクトリ。一覧の表示の索引で当たったものも同じ並びに入れる。
    /// 当たりのよい順 (同じ程度ならタイトル順)。区画ごとの上限 (100 件) で打ち切る。
    files: Vec<SearchFileHit>,
    /// `files` を打ち切ったか。
    files_truncated: bool,
    /// 大きなフォルダーを途中までしか辿っていないか (1つのフォルダーで 20,000 件まで)。
    /// その先のファイルとリンクの一覧は探していない。語を足しても広がらないので、打ち切りとは分けて伝える。
    folders_incomplete: bool,
    /// つながらない NAS やディスクのフォルダー・ショートカットがあり、飛ばしたか。範囲がどれもつながらなければ 503 にする。
    folders_unreachable: bool,
    /// リンクの一覧のファイルの中のリンク。当たりのよい順 (同じ程度なら題の順)。区画ごとの上限 (100 件) で打ち切る。
    links: Vec<SearchLinkHit>,
    /// `links` を打ち切ったか。
    links_truncated: bool,
    /// ログインした人が見られる共有の中のファイルとディレクトリ。`files` に出したものは除く。
    /// 当たりのよい順 (同じ程度なら名前の順)。区画ごとの上限 (100 件) で打ち切る。
    shares: Vec<SearchShareHit>,
    /// `shares` を打ち切ったか。
    shares_truncated: bool,
    /// 大きな共有を途中までしか辿っていないか (1つの共有で 20,000 件まで)。
    /// フォルダーと分けるのは、NAS 全体のような共有では、どの語でも打ち切りになり、何が途中までかを伝え分けるため。
    shares_incomplete: bool,
    /// 範囲の共有に、つながらない NAS やディスクのものがあり、飛ばしたか。範囲がどれもつながらなければ 503 にする。
    shares_unreachable: bool,
}

impl SearchResponse {
    fn empty(scope_titles: Vec<String>) -> Self {
        Self {
            scope_titles,
            contents: Vec::new(),
            contents_truncated: false,
            files: Vec::new(),
            files_truncated: false,
            folders_incomplete: false,
            folders_unreachable: false,
            links: Vec::new(),
            links_truncated: false,
            shares: Vec::new(),
            shares_truncated: false,
            shares_incomplete: false,
            shares_unreachable: false,
        }
    }
}

/// 閲覧者がホームからたどって一覧で見られるコンテンツ・アーカイブの公開アイテム・フォルダーの中・
/// リンクの一覧のファイルの中のリンクと、ログインした人が見られる共有の中を、タイトルの文字列で探す (→ docs/search.md)。
/// 語が空なら空の結果を返す。`scope` を渡すと、その場所の中だけを探す (→ docs/search.md「範囲」)。
#[utoipa::path(
    get,
    path = "/search",
    params(SearchQuery),
    responses(
        (status = OK, body = SearchResponse, description = "区画ごとの検索結果"),
        (status = 401, body = crate::error::ErrorResponse, description = "範囲の場所を開くにはログインが要る"),
        (status = 404, body = crate::error::ErrorResponse, description = "範囲の場所が無いか、開けないか、グループ・フォルダー・アーカイブ・共有の中のフォルダーでない"),
        (status = 503, body = crate::error::ErrorResponse, description = "範囲がどれも、つながらない NAS やディスクの場所 (語が空なら 200)"),
    )
)]
async fn search(
    viewer: Viewer,
    State(state): State<AppState>,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Json<SearchResponse>, AppError> {
    let mut q = String::new();
    let mut seen = HashSet::new();
    let mut scopes = Vec::new();
    let mut share_targets = Vec::new();
    let mut scope_titles = Vec::new();
    // 範囲が1つだけなら、ほかに探す場所が無いので、眠っている NAS が起きるまで待つ。いくつもあれば、ほかの場所を待たせない。
    let wait = if query.iter().filter(|(key, _)| key == "scope").count() == 1 {
        TARGET_WAIT
    } else {
        OTHERS_WAIT
    };
    for (key, value) in query {
        if key == "q" {
            q = value;
        } else if key == "scope" && seen.insert(value.clone()) {
            let (target, path) = match value.split_once(':') {
                Some((_, "")) => return Err(AppError::NotFound),
                Some(parts) => parts,
                None => (value.as_str(), ""),
            };
            let (kind, id) = target.split_at_checked(1).ok_or(AppError::NotFound)?;
            if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(AppError::NotFound);
            }
            let id: i64 = id.parse().map_err(|_| AppError::NotFound)?;
            match kind {
                "c" => {
                    let scope = contents::search_scope(&state, &viewer, id, path, wait).await?;
                    scope_titles.push(scope.title.clone());
                    scopes.push(scope);
                }
                "s" => {
                    if !matches!(viewer, Viewer::User(_)) {
                        return Err(AppError::Unauthorized);
                    }
                    share_targets.push((scope_titles.len(), id, path.to_owned()));
                    scope_titles.push(String::new());
                }
                _ => return Err(AppError::NotFound),
            }
        }
    }
    let terms = Terms::parse(limit_query(&q));
    let mut share_scopes = Vec::new();
    if let Viewer::User(user) = &viewer {
        let mut checked = share_search::scopes(&state, user, share_targets.clone(), wait).await?;
        // どこもつながらなければ、待たせて困る場所は無いので、共有のある NAS が起きるまで待ち直す。
        let nowhere = !scopes.iter().any(|scope| scope.reachable)
            && !checked.iter().any(|(_, scope)| scope.reachable());
        if nowhere && terms.is_some() && wait < TARGET_WAIT {
            checked = share_search::scopes(&state, user, share_targets, TARGET_WAIT).await?;
        }
        for (index, scope) in checked {
            scope_titles[index] = scope.title().to_owned();
            share_scopes.push(scope);
        }
    }
    // 1つでも探せる場所があれば、つながらない場所を飛ばして探す。NAS が1つ眠っているだけで、ほかの場所の検索まで
    // 失敗させないため。
    let shares_unreachable = share_scopes.iter().any(|scope| !scope.reachable());
    let folders_unreachable = scopes.iter().any(|scope| !scope.reachable);
    let everywhere = scopes.is_empty() && share_scopes.is_empty();
    scopes.retain(|scope| scope.reachable);
    let Some(terms) = terms else {
        return Ok(Json(SearchResponse {
            folders_unreachable,
            shares_unreachable,
            ..SearchResponse::empty(scope_titles)
        }));
    };
    // 語が空のときは断らない。画面はチップに出す名前だけを尋ねているため。
    if !everywhere && scopes.is_empty() && !share_scopes.iter().any(ShareScope::reachable) {
        return Err(AppError::FolderUnreachable);
    }
    let search_contents = everywhere || !scopes.is_empty();
    let walk_shares = async {
        if !share_scopes.is_empty() {
            share_search::walk(&state, share_scopes, &terms).await
        } else {
            Ok(ShareWalk::default())
        }
    };
    let (in_contents, walked) = tokio::join!(
        async {
            if search_contents {
                search_in_contents(&state, &viewer, &terms, &scopes).await
            } else {
                Ok(ContentSide::default())
            }
        },
        walk_shares
    );
    let in_contents = in_contents?;
    let walked = walked?;
    // 共有の中に当たりが無ければ、外すものを調べない (未ログインと、コンテンツの中を範囲にしたとき)。
    let covered = if walked.is_empty() {
        HashSet::new()
    } else {
        covered_paths(&state, &in_contents).await
    };
    let in_shares = share_search::finish(walked, covered).await?;
    Ok(Json(SearchResponse {
        scope_titles,
        contents: in_contents.contents,
        contents_truncated: in_contents.contents_truncated,
        files: in_contents.files,
        files_truncated: in_contents.files_truncated,
        folders_incomplete: in_contents.folders_incomplete,
        folders_unreachable: folders_unreachable || in_contents.folders_unreachable,
        links: in_contents.links,
        links_truncated: in_contents.links_truncated,
        shares: in_shares.hits,
        shares_truncated: in_shares.truncated,
        shares_incomplete: in_shares.incomplete,
        shares_unreachable,
    }))
}

/// コンテンツ・フォルダーの中・リンクの一覧の中の区画。
#[derive(Default)]
struct ContentSide {
    contents: Vec<SearchContentHit>,
    contents_truncated: bool,
    /// 当たったフォルダーとショートカットの登録パス。
    hit_paths: Vec<String>,
    files: Vec<SearchFileHit>,
    files_truncated: bool,
    folders_incomplete: bool,
    folders_unreachable: bool,
    links: Vec<SearchLinkHit>,
    links_truncated: bool,
}

async fn search_in_contents(
    state: &AppState,
    viewer: &Viewer,
    terms: &Terms,
    scope: &[contents::SearchScope],
) -> Result<ContentSide, AppError> {
    let mut found = contents::search_contents(state, viewer, terms, scope).await?;
    let folders_unreachable = drop_unreachable(state, &mut found).await?;
    let archives = found
        .archives
        .iter()
        .map(|archive| folder_search::Container {
            id: archive.id,
            title: archive.title.clone(),
            ancestors: archive.ancestors.clone(),
            html_pages: false,
        })
        .collect();
    let in_folders = folder_search::search(
        state,
        viewer,
        found.folders,
        archives,
        found.links_files,
        terms,
    )
    .await?;
    let (items, items_truncated) =
        archive_items::search_items(state, found.archives, terms.clone()).await?;
    let (files, files_truncated) = merge_file_hits(
        items,
        in_folders.files,
        items_truncated || in_folders.files_truncated,
    );
    Ok(ContentSide {
        contents: found.hits,
        contents_truncated: found.truncated,
        hit_paths: found.hit_paths,
        files,
        files_truncated,
        folders_incomplete: in_folders.incomplete,
        folders_unreachable,
        links: in_folders.links,
        links_truncated: in_folders.links_truncated,
    })
}

/// 中を探すもののうち、つながらない NAS やディスクのものを、検索全体を待たせずに外す。外したものがあったかを返す。
async fn drop_unreachable(
    state: &AppState,
    found: &mut contents::ContentSearch,
) -> Result<bool, AppError> {
    let paths: Vec<&str> = (found.folders.iter().map(|folder| &folder.path))
        .chain(found.archives.iter().map(|archive| &archive.path))
        .chain(found.links_files.iter().map(|file| &file.path))
        .map(String::as_str)
        .collect();
    let reachable = super::roots::reachable_all(state, &paths, OTHERS_WAIT).await?;
    let any_unreachable = reachable.contains(&false);
    let mut keep = reachable.into_iter();
    let mut keep = || keep.next().expect("パスと同じ数の結果がある");
    found.folders.retain(|_| keep());
    found.archives.retain(|_| keep());
    found.links_files.retain(|_| keep());
    Ok(any_unreachable)
}

/// コンテンツの側の区画に出したものの実体のパス。共有の中の区画で、同じものを2度並べないため。
/// 当たったフォルダー・ショートカットそのもの (コンテンツの区画) と、フォルダーの中の区画の行。
/// 登録パスは `folder_reach` で確かめる。つながらない NAS のパスを直に canonicalize すると、長く戻らないため。
async fn covered_paths(state: &AppState, side: &ContentSide) -> HashSet<PathBuf> {
    let mut covered: HashSet<PathBuf> = side
        .files
        .iter()
        .filter_map(|hit| hit.absolute.clone())
        .collect();
    // 確かめるのは親のフォルダー。`folder_reach` はフォルダーを読んで確かめるので、ショートカットの指すファイルでは通らないため。
    let (parents, names): (Vec<String>, Vec<_>) = side
        .hit_paths
        .iter()
        .filter_map(|path| {
            let path = std::path::Path::new(path);
            let parent = path.parent()?.to_str()?;
            Some((parent.to_owned(), path.file_name()?.to_owned()))
        })
        .unzip();
    let reaches = super::roots::check_all(state, parents, OTHERS_WAIT).await;
    // 確かめられなかったものは外さない。重なっても、出さないよりよいため。
    covered.extend(
        reaches
            .into_iter()
            .zip(names)
            .filter_map(|(reach, name)| match reach {
                Reach::Ready(parent) => Some(parent.join(name)),
                Reach::Gone | Reach::Unreachable => None,
            }),
    );
    covered
}

/// 一覧の表示の索引の当たりと、フォルダーを辿った当たりを、1つの並びにつなぐ (→ docs/search.md「結果の並びと上限」)。
/// 閲覧する人には、どのフォルダーが一覧の表示を使うかが見えず、区画を分けても違いを読み取れないため。
/// どちらも当たりのよい順に並んでいるので、順を崩さずに差し込む。同じ程度ならタイトル順で、同じタイトルは索引の側を先にする。
fn merge_file_hits(
    listed: Vec<(Score, SearchFileHit)>,
    walked: Vec<(Score, SearchFileHit)>,
    truncated: bool,
) -> (Vec<SearchFileHit>, bool) {
    fn title(hit: &SearchFileHit) -> &str {
        hit.listed
            .as_ref()
            .map_or(hit.entry.name.as_str(), |listed| listed.title.as_str())
    }
    let total = listed.len() + walked.len();
    let mut listed = listed.into_iter().peekable();
    let mut walked = walked.into_iter().peekable();
    let mut merged = Vec::with_capacity(total.min(RESULT_LIMIT));
    while merged.len() < RESULT_LIMIT {
        let take_listed = match (listed.peek(), walked.peek()) {
            (Some(a), Some(b)) => {
                a.0.cmp(&b.0)
                    .then_with(|| title_cmp(title(&a.1), title(&b.1)))
                    .is_le()
            }
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => break,
        };
        let next = if take_listed {
            listed.next()
        } else {
            walked.next()
        };
        merged.extend(next.map(|(_, hit)| hit));
    }
    (merged, truncated || total > RESULT_LIMIT)
}

pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(search))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_query_keeps_only_the_first_255_characters() {
        let long = "あ".repeat(MAX_QUERY_CHARS + 10);
        assert_eq!(limit_query(&long).chars().count(), MAX_QUERY_CHARS);
        assert_eq!(limit_query("英検 2024"), "英検 2024");
    }

    fn score(query: &str, fields: &[(FieldKind, &str)]) -> Option<Match> {
        let fields: Vec<(FieldKind, String)> = fields
            .iter()
            .map(|(kind, text)| (*kind, normalize(text)))
            .collect();
        let fields: Vec<(FieldKind, &str)> = fields
            .iter()
            .map(|(kind, text)| (*kind, text.as_str()))
            .collect();
        Terms::parse(query).expect("検索語がある").score(&fields)
    }

    fn own(query: &str, title: &str) -> Option<Score> {
        score(query, &[(FieldKind::Own, title)]).map(|found| found.score)
    }

    #[test]
    fn parse_returns_none_for_blank_queries() {
        assert!(Terms::parse("").is_none());
        assert!(Terms::parse(" \t").is_none());
        // 全角の空白も区切りとして扱う。
        assert!(Terms::parse("\u{3000}").is_none());
    }

    #[test]
    fn score_requires_every_term_somewhere() {
        let fields = [
            (FieldKind::Own, "リスニング 第1回"),
            (FieldKind::Detail, "2024"),
        ];
        assert!(score("2024 リスニング", &fields).is_some());
        assert!(score("2023 リスニング", &fields).is_none());
        assert!(own("2024\u{3000}リスニング", "2024 リスニング").is_some());
    }

    #[test]
    fn score_ignores_width_and_case() {
        assert!(own("２０２４", "2024年度").is_some());
        assert!(own("ﾊﾞｲｵ", "バイオ").is_some());
        assert!(own("abc", "ABC 教材").is_some());
        assert!(own("ＡＢＣ", "abc").is_some());
    }

    #[test]
    fn score_distinguishes_hiragana_from_katakana() {
        assert!(own("かき", "カキ").is_none());
    }

    #[test]
    fn score_uses_place_names_but_not_alone() {
        let fields = [
            (FieldKind::Own, "review-units.mp4"),
            (FieldKind::Place, "knowledge"),
            (FieldKind::Place, "mugenp"),
        ];
        assert!(score("mugenp review mp4", &fields).is_some());
        // 場所の語だけでは当てない。場所そのもの (mugenp のフォルダー) が、その下の物に埋もれないように。
        assert!(score("mugenp", &fields).is_none());
        // 場所の名前は、あいまいには当てない。
        assert!(score("mgnp review", &fields).is_none());
    }

    #[test]
    fn score_tells_whether_a_term_hit_the_detail() {
        let fields = [
            (FieldKind::Own, "英語"),
            (FieldKind::Detail, "リスニングの教材"),
        ];
        assert!(!score("英語", &fields).expect("当たる").in_detail);
        assert!(score("英語 教材", &fields).expect("当たる").in_detail);
    }

    #[test]
    fn score_accepts_skipped_letters_in_own_names() {
        assert!(own("rvwunit", "review-units.mp4").is_some());
        // 短い語は飛ばし打ちで当てない。
        assert!(own("ru", "review-units.mp4").is_none());
        // 順が違えば当てない。
        assert!(own("tinu", "review-units.mp4").is_none());
        // 長い名前に散らばった文字には当てない。
        assert!(own("mugenp", "admin_archive_axes_word_suggestions_desktop").is_none());
        // 日本語でも、間に挟まる文字は語の長さの2倍まで。
        assert!(own("英単語", "英語の単元の語彙").is_some());
        assert!(own("英単語", "英語のリスニングの単元の語彙").is_none());
    }

    #[test]
    fn score_does_not_accept_typos() {
        // 文字が足りない・入れ替わっているものは当てない (fzf と同じ)。
        assert!(own("reveiw", "review-units.mp4").is_none());
        assert!(own("revuew", "review-units.mp4").is_none());
        assert!(own("revew", "review-units.mp4").is_some());
    }

    #[test]
    fn score_ranks_closer_matches_first() {
        let whole = own("mugenp", "mugenp").expect("当たる");
        let word_start = own("unit", "review-units").expect("当たる");
        assert!(whole < own("mugenp", "mugenp のトップ").expect("当たる"));
        let inside = own("nit", "review-units").expect("当たる");
        let skipped = own("revew", "review-units").expect("当たる");
        assert!(word_start < inside);
        assert!(inside < skipped);
        // あいまいに当たったものどうしの順は `frizbee` の点数に任せる。
    }

    #[test]
    fn score_ranks_own_names_above_places() {
        let in_name = score(
            "spec md",
            &[(FieldKind::Own, "spec.md"), (FieldKind::Place, "docs")],
        );
        let in_place = score(
            "spec md",
            &[(FieldKind::Own, "01-login.md"), (FieldKind::Place, "spec")],
        );
        assert!(in_name.expect("当たる").score < in_place.expect("当たる").score);
    }

    fn file_hit(name: &str, listed: Option<&str>) -> SearchFileHit {
        SearchFileHit {
            content_id: 1,
            folder_title: "folder".to_owned(),
            ancestors: Vec::new(),
            path: name.to_owned(),
            entry: crate::api::contents::FolderEntry::indexed_file(
                name.to_owned(),
                None,
                false,
                false,
            ),
            html_pages: false,
            listed: listed.map(|title| folder_search::ListedTitle {
                title: title.to_owned(),
                subtitle: None,
            }),
            absolute: None,
        }
    }

    fn rank(rank: u32) -> Score {
        Score { rank, fuzzy: 0 }
    }

    fn names(hits: &[SearchFileHit]) -> Vec<&str> {
        hits.iter().map(|hit| hit.path.as_str()).collect()
    }

    #[test]
    fn merge_file_hits_interleaves_by_score() {
        let listed = vec![
            (rank(3), file_hit("a.jpg", Some("A"))),
            (rank(1), file_hit("c.jpg", Some("C"))),
        ];
        let walked = vec![(rank(2), file_hit("b.jpg", None))];
        let (merged, truncated) = merge_file_hits(listed, walked, false);
        assert_eq!(names(&merged), ["a.jpg", "b.jpg", "c.jpg"]);
        assert!(!truncated);
    }

    #[test]
    fn merge_file_hits_orders_ties_by_shown_title() {
        // 索引の行はファイル名でなく表示タイトルで比べる。
        let listed = vec![(rank(1), file_hit("z.jpg", Some("B")))];
        let walked = vec![
            (rank(1), file_hit("a.jpg", None)),
            (rank(1), file_hit("c.jpg", None)),
        ];
        let (merged, _) = merge_file_hits(listed, walked, false);
        assert_eq!(names(&merged), ["a.jpg", "z.jpg", "c.jpg"]);
    }

    #[test]
    fn merge_file_hits_cuts_at_the_limit_and_reports_it() {
        let listed = (0..RESULT_LIMIT)
            .map(|i| {
                (
                    rank(1),
                    file_hit(&format!("l{i:03}"), Some(&format!("l{i:03}"))),
                )
            })
            .collect();
        let walked = vec![(rank(1), file_hit("w", None))];
        let (merged, truncated) = merge_file_hits(listed, walked, false);
        assert_eq!(merged.len(), RESULT_LIMIT);
        assert!(truncated);
    }

    #[test]
    fn merge_file_hits_keeps_truncation_from_either_side() {
        let (_, truncated) =
            merge_file_hits(Vec::new(), vec![(rank(1), file_hit("w", None))], true);
        assert!(truncated);
    }
}
