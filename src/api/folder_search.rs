//! 検索の、フォルダーの中とリンクの一覧のファイルの中 (→ docs/search.md「フォルダーの中」「リンクの一覧のファイルの中」)。
//!
//! どちらも索引を持たず、検索のたびにディスクを読む。見える範囲は、呼び出し側が渡すフォルダー・アーカイブ・
//! ショートカット (閲覧者が一覧で見られるもの) で決まる。

use std::path::PathBuf;

use serde::Serialize;
use utoipa::ToSchema;

use super::archive_items;
use super::contents::{self, FolderEntry, GroupAncestor};
use super::file_filter::FileFilter;
use super::link_preview::{self, LinkPreview};
use super::links_file;
use super::search::{FieldKind, RESULT_LIMIT, Score, Terms, container_places, normalize};
use super::sort::title_cmp;
use crate::auth::Viewer;
use crate::error::{AppError, run_blocking};
use crate::folder_reach::OTHERS_WAIT;
use crate::state::AppState;

/// ADR: 1つのフォルダーで、検索のたびに辿るエントリ数の上限。
/// 索引を持たずに打つたび辿るので、巨大なツリーを指したフォルダーで検索ごと遅くならないよう抑える。
pub(super) const FOLDER_WALK_LIMIT: usize = 20_000;

/// 検索の対象にするフォルダー。閲覧者が一覧で見られることは、呼び出し側が確かめる。
pub(super) struct SearchableFolder {
    pub(super) id: i64,
    pub(super) title: String,
    pub(super) path: String,
    /// 辿り始める階層 (登録パスからの相対パス)。フォルダー全体なら空。`contents::search_scope` で確かめ済み。
    pub(super) sub_path: String,
    /// 中の HTML を、ページとして開くか (→ `html_pages`)。
    pub(super) html_pages: bool,
    /// フォルダーより上のグループ。ルートに近い順。
    pub(super) ancestors: Vec<GroupAncestor>,
}

/// 中を探すフォルダー・アーカイブの、当たりの場所に出す分 (id・題・上のグループ)。
pub(super) struct Container {
    pub(super) id: i64,
    pub(super) title: String,
    /// このコンテンツより上のグループ。ルートに近い順。
    pub(super) ancestors: Vec<GroupAncestor>,
    pub(super) html_pages: bool,
}

/// リンクの一覧のファイルを指すショートカット。閲覧者が一覧で見られることは、呼び出し側が確かめる。
pub(super) struct LinksFileContent {
    pub(super) id: i64,
    pub(super) title: String,
    /// このコンテンツより上のグループ。ルートに近い順。
    pub(super) ancestors: Vec<GroupAncestor>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct SearchFileHit {
    pub(super) content_id: i64,
    /// 行の2段目に、どこにあるかとして出す。
    pub(super) folder_title: String,
    /// フォルダーより上のグループ。ルートに近い順で、ルート直下なら空。場所の頭に出す。
    pub(super) ancestors: Vec<GroupAncestor>,
    /// フォルダーの登録パスからの相対パス (`/` 区切り)。エントリ自身の名前まで含む。
    pub(super) path: String,
    pub(super) entry: FolderEntry,
    /// 一覧の表示の索引で当たった行なら、その表示タイトルと軸の値。行のタイトルと2段目に出す。
    /// 索引で照らすのは表示タイトルと軸の値で、ファイル名と階層ではないため (→ docs/search.md「何を照らすか」)。
    pub(super) listed: Option<ListedTitle>,
    /// 中の HTML を、ページとして開くフォルダーか (→ `html_pages`)。画面は真のとき、HTML の行を新しいタブで開く。
    pub(super) html_pages: bool,
    /// 実体のパス。共有の中の区画から、同じファイルを外すのに使う。画面には送らない。
    #[serde(skip)]
    pub(super) absolute: Option<PathBuf>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct ListedTitle {
    pub(super) title: String,
    /// 行の2段目に出す軸の値 (→ docs/ui.md「アーカイブの一覧画面」)。出す値が無ければ `None`。
    pub(super) subtitle: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct SearchLinkHit {
    /// 一覧のファイルを持つコンテンツ (フォルダー・アーカイブ・ショートカット)。
    pub(super) content_id: i64,
    /// フォルダーの中の一覧なら、その相対パス。
    pub(super) path: Option<String>,
    /// アーカイブの中の一覧なら、そのアイテムの id。
    pub(super) item: Option<i64>,
    /// 一覧のファイルの題。`title` が無ければ、ショートカットは登録したタイトル、ほかはファイル名。
    pub(super) file_title: String,
    /// フォルダー・アーカイブの中の一覧なら、そのコンテンツのタイトル。
    pub(super) container_title: Option<String>,
    /// 一覧のファイルを持つコンテンツより上のグループ。ルートに近い順で、ルート直下なら空。場所の頭に出す。
    pub(super) ancestors: Vec<GroupAncestor>,
    pub(super) url: String,
    pub(super) note: Option<String>,
    pub(super) preview: Option<LinkPreview>,
    /// `note` で当たった語があるか。何で当たったか分かるよう、画面が `note` を添える。
    pub(super) matched_in_note: bool,
}

pub(super) struct FolderSearch {
    /// 当たりのよい順。一覧の表示の索引の当たりとつなぐため、当たりの良さを添える。
    pub(super) files: Vec<(Score, SearchFileHit)>,
    pub(super) files_truncated: bool,
    /// 辿るエントリ数の上限で、辿りきれなかったフォルダーがあるか。その先のファイルと一覧のファイルは探していない。
    pub(super) incomplete: bool,
    pub(super) links: Vec<SearchLinkHit>,
    pub(super) links_truncated: bool,
}

/// 読む一覧のファイルと、それがどこにあるか。
struct LinksSource {
    content_id: i64,
    path: Option<String>,
    item: Option<i64>,
    container_title: Option<String>,
    ancestors: Vec<GroupAncestor>,
    /// ショートカットの登録したタイトル。
    content_title: Option<String>,
    file: PathBuf,
    file_name: String,
}

/// 辿って当たったエントリ。行の形にするのは打ち切った後の分だけ。
/// 共有の中の区画 (`shares::search`) も同じ形にし、`sort_and_cut` で同じ並べ方にする。
pub(super) struct WalkedCandidate {
    pub(super) score: Score,
    /// 入れ物 (フォルダー・共有) の並びの添え字。
    pub(super) container: usize,
    /// 入れ物からの相対パス (`/` 区切り)。
    pub(super) rel_path: String,
    pub(super) name: String,
    pub(super) absolute: PathBuf,
}

/// 当たりのよい順に並べ、`RESULT_LIMIT` で打ち切る。打ち切ったかを返す。
/// 当たりが同じなら、名前・入れ物の題 (`container_title`)・相対パスの順。
pub(super) fn sort_and_cut<'a>(
    candidates: &mut Vec<WalkedCandidate>,
    container_title: impl Fn(usize) -> &'a str,
) -> bool {
    candidates.sort_by(|a, b| {
        a.score
            .cmp(&b.score)
            .then_with(|| title_cmp(&a.name, &b.name))
            .then_with(|| title_cmp(container_title(a.container), container_title(b.container)))
            .then_with(|| a.rel_path.cmp(&b.rel_path))
    });
    let truncated = candidates.len() > RESULT_LIMIT;
    candidates.truncate(RESULT_LIMIT);
    truncated
}

/// フォルダーの中のファイル・ディレクトリを名前で、リンクの一覧のファイルの中のリンクを題と `note` で探す。
pub(super) async fn search(
    state: &AppState,
    viewer: &Viewer,
    folders: Vec<SearchableFolder>,
    archives: Vec<Container>,
    links_files: Vec<LinksFileContent>,
    terms: &Terms,
) -> Result<FolderSearch, AppError> {
    // つながらない NAS やディスクのフォルダーは、検索全体を待たせずに飛ばす。
    let paths: Vec<&str> = folders.iter().map(|folder| folder.path.as_str()).collect();
    let reachable = super::roots::reachable_all(state, &paths, OTHERS_WAIT).await?;
    let folders: Vec<SearchableFolder> = folders
        .into_iter()
        .zip(reachable)
        .filter_map(|(folder, reachable)| reachable.then_some(folder))
        .collect();
    let roots = super::roots::load_roots(state).await?;
    let rules = super::hidden::HiddenRules::load(state).await?;
    let mut walk_terms = terms.clone();

    // 絞り込みで外れるものは、一覧と同じく検索にも出さない (→ `file_filter`)。
    // 探す間に消されたフォルダーは、飛ばす。断ると検索ごと 404 になる。
    let mut filtered = Vec::with_capacity(folders.len());
    for folder in folders {
        match FileFilter::load(&state.pool, folder.id).await {
            Ok(filter) => filtered.push((folder, filter)),
            Err(AppError::NotFound) => {}
            Err(err) => return Err(err),
        }
    }
    // 候補は `filtered` の添え字でフォルダーを指すので、飛ばした後の並びで作る。
    let containers: Vec<Container> = filtered
        .iter()
        .map(|(folder, _)| Container {
            id: folder.id,
            title: folder.title.clone(),
            ancestors: folder.ancestors.clone(),
            html_pages: folder.html_pages,
        })
        .collect();

    // 辿るのはディスクの I/O で、フォルダーの大きさに比例して重くなる。
    let (mut candidates, incomplete, mut sources) = run_blocking(move || {
        let hidden = rules.resolve();
        let mut candidates = Vec::new();
        let mut truncated = false;
        let mut sources = Vec::new();
        for (index, (folder, filter)) in filtered.into_iter().enumerate() {
            // 配信と同じく、共有の外は辿らない (→ contents::resolve_path)。
            let Ok(root) = std::fs::canonicalize(&folder.path) else {
                continue;
            };
            if !super::roots::is_shown_within_roots(&roots, &root, &hidden) {
                continue;
            }
            let folder_places = container_places(&folder.title, &folder.ancestors);
            // 範囲の階層は、実物の名前の綴りにしてから使う。渡された綴り (短い別名 `REPORT~1`・大文字小文字の違い) の
            // まま照らすと、絞り込みのパターンが当たらず、外したフォルダーの中まで出るため。
            let Ok(scope) = std::fs::canonicalize(root.join(&folder.sub_path)) else {
                continue;
            };
            let Ok(sub_path) = super::fs::rel_of(&root, &scope) else {
                continue;
            };
            let (entries, cut) =
                super::fs::walk_entries(&scope, &sub_path, &filter, FOLDER_WALK_LIMIT, &hidden);
            truncated |= cut;
            for mut entry in entries {
                // 結果のパスは、階層の中からでなく、フォルダーの登録パスからの相対にする。
                entry.rel_path = super::fs::join_rel(&sub_path, &entry.rel_path);
                let name = super::fs::rel_file_name(&entry.rel_path).to_string();
                let absolute = root.join(&entry.rel_path);
                if !entry.is_dir && links_file::is_links_file_name(&name) {
                    sources.push(LinksSource {
                        content_id: folder.id,
                        path: Some(entry.rel_path.clone()),
                        item: None,
                        container_title: Some(folder.title.clone()),
                        ancestors: folder.ancestors.clone(),
                        content_title: None,
                        file: absolute.clone(),
                        file_name: name.clone(),
                    });
                }
                if let Some(score) =
                    score_walked(&mut walk_terms, &folder_places, &entry.rel_path, &name)
                {
                    candidates.push(WalkedCandidate {
                        score,
                        container: index,
                        rel_path: entry.rel_path,
                        name,
                        absolute,
                    });
                }
            }
        }
        (candidates, truncated, sources)
    })
    .await?;

    let files_truncated = sort_and_cut(&mut candidates, |index| containers[index].title.as_str());
    let files = run_blocking(move || {
        candidates
            .into_iter()
            .filter_map(|candidate| {
                let entry = contents::folder_entry(candidate.name, &candidate.absolute)?;
                let folder = &containers[candidate.container];
                Some((
                    candidate.score,
                    SearchFileHit {
                        content_id: folder.id,
                        folder_title: folder.title.clone(),
                        ancestors: folder.ancestors.clone(),
                        path: candidate.rel_path,
                        entry,
                        listed: None,
                        html_pages: folder.html_pages,
                        absolute: Some(candidate.absolute),
                    },
                ))
            })
            .collect::<Vec<_>>()
    })
    .await?;

    sources.extend(archive_sources(state, viewer, archives).await?);
    sources.extend(file_sources(state, viewer, links_files).await?);
    let (links, links_truncated) = search_links(state, sources, terms).await?;

    Ok(FolderSearch {
        files,
        files_truncated,
        incomplete,
        links,
        links_truncated,
    })
}

/// 辿ったエントリを、名前と、入れ物 (`places`) と途中のフォルダーの名前で照らす。
/// 共有の中の区画 (`shares::search`) も同じ照らし方にし、2つの区画で並びがずれないようにする。
/// `rel_path` は入れ物からの相対パス (`/` 区切り)、`name` はその最後の段。
pub(super) fn score_walked(
    terms: &mut Terms,
    places: &[String],
    rel_path: &str,
    name: &str,
) -> Option<Score> {
    let own = normalize(name);
    // 途中のフォルダー名。名前の手前までの段。
    let dirs: Vec<String> = rel_path
        .rsplit_once('/')
        .map(|(dirs, _)| dirs.split('/').map(normalize).collect())
        .unwrap_or_default();
    let mut fields = vec![(FieldKind::Own, own.as_str())];
    fields.extend(
        places
            .iter()
            .chain(&dirs)
            .map(|text| (FieldKind::Place, text.as_str())),
    );
    terms.score(&fields).map(|found| found.score)
}

/// アーカイブの見せるアイテムのうち、リンクの一覧のファイル。配信と同じ確かめ (`item_file`) を通ったものだけ。
async fn archive_sources(
    state: &AppState,
    viewer: &Viewer,
    archives: Vec<Container>,
) -> Result<Vec<LinksSource>, AppError> {
    let mut sources = Vec::new();
    for Container {
        id: archive_id,
        title: archive_title,
        ancestors,
        ..
    } in archives
    {
        // 探す間に消されたフォルダーは、飛ばす。断ると検索ごと 404 になる。
        let filter = match FileFilter::load(&state.pool, archive_id).await {
            Ok(filter) => filter,
            Err(AppError::NotFound) => continue,
            Err(err) => return Err(err),
        };
        let items = sqlx::query!(
            r#"SELECT id as "id!", rel_path FROM archive_items WHERE archive_id = ?"#,
            archive_id
        )
        .fetch_all(&state.pool)
        .await?;
        for item in items {
            if !links_file::is_links_file_name(&item.rel_path)
                || !filter.allows_file(&item.rel_path)
            {
                continue;
            }
            // 消えた・隠しになったものは、一覧と同じく出さない。
            let Ok(file) = archive_items::item_file(state, viewer, archive_id, item.id).await
            else {
                continue;
            };
            sources.push(LinksSource {
                content_id: archive_id,
                path: None,
                item: Some(item.id),
                container_title: Some(archive_title.clone()),
                ancestors: ancestors.clone(),
                content_title: None,
                file: file.path,
                file_name: file.file_name,
            });
        }
    }
    Ok(sources)
}

/// リンクの一覧のファイルを指すショートカット。
async fn file_sources(
    state: &AppState,
    viewer: &Viewer,
    links_files: Vec<LinksFileContent>,
) -> Result<Vec<LinksSource>, AppError> {
    let mut sources = Vec::new();
    for content in links_files {
        let Ok(file) = contents::content_file(state, viewer, content.id, "").await else {
            continue;
        };
        sources.push(LinksSource {
            content_id: content.id,
            path: None,
            item: None,
            container_title: None,
            ancestors: content.ancestors,
            content_title: Some(content.title),
            file: file.path,
            file_name: file.file_name,
        });
    }
    Ok(sources)
}

/// 一覧のファイルを読み、中のリンクを題 (覚えているページのタイトル、無ければホスト名) と `note` で照らす。
/// リンクのコンテンツをタイトルと説明で照らすのと同じ扱い (→ docs/search.md「リンクの一覧のファイルの中」)。
async fn search_links(
    state: &AppState,
    sources: Vec<LinksSource>,
    terms: &Terms,
) -> Result<(Vec<SearchLinkHit>, bool), AppError> {
    let paths: Vec<PathBuf> = sources.iter().map(|source| source.file.clone()).collect();
    let parsed = run_blocking(move || {
        paths
            .iter()
            .map(|path| links_file::read_path(path))
            .collect::<Vec<_>>()
    })
    .await?;

    let urls: Vec<String> = parsed
        .iter()
        .flatten()
        .flat_map(|file| file.links.iter().map(|(url, _)| url.clone()))
        .collect();
    let previews = link_preview::cached(&state.pool, &urls).await?;

    // 照合は語ごとに作業の場所を持つので、呼び出し側と分けて持つ。
    let mut terms = terms.clone();
    let mut hits: Vec<(Score, String, SearchLinkHit)> = Vec::new();
    for (source, file) in sources.into_iter().zip(parsed) {
        let Some(file) = file else {
            continue;
        };
        let file_title = file
            .title
            .clone()
            .or_else(|| source.content_title.clone())
            .unwrap_or_else(|| source.file_name.clone());
        // 一覧のファイルの題と、それを入れているコンテンツ・上のグループ。
        let mut places = container_places(
            source.container_title.as_deref().unwrap_or_default(),
            &source.ancestors,
        );
        places.push(normalize(&file_title));
        for (url, note) in file.links {
            let preview = previews.get(&url).cloned();
            let title = link_title(&url, preview.as_ref());
            let normalized_title = normalize(&title);
            let normalized_note = note.as_deref().map(normalize);
            let mut fields = vec![(FieldKind::Own, normalized_title.as_str())];
            fields.extend(
                normalized_note
                    .as_deref()
                    .map(|text| (FieldKind::Detail, text)),
            );
            fields.extend(places.iter().map(|text| (FieldKind::Place, text.as_str())));
            let Some(found) = terms.score(&fields) else {
                continue;
            };
            let matched_in_note = found.in_detail;
            hits.push((
                found.score,
                title,
                SearchLinkHit {
                    content_id: source.content_id,
                    path: source.path.clone(),
                    item: source.item,
                    file_title: file_title.clone(),
                    container_title: source.container_title.clone(),
                    ancestors: source.ancestors.clone(),
                    url,
                    note,
                    preview,
                    matched_in_note,
                },
            ));
        }
    }

    hits.sort_by(|(a_score, a_title, a), (b_score, b_title, b)| {
        a_score
            .cmp(b_score)
            .then_with(|| title_cmp(a_title, b_title))
            .then_with(|| title_cmp(&a.file_title, &b.file_title))
            .then_with(|| a.url.cmp(&b.url))
    });
    let truncated = hits.len() > RESULT_LIMIT;
    hits.truncate(RESULT_LIMIT);
    Ok((hits.into_iter().map(|(_, _, hit)| hit).collect(), truncated))
}

/// 画面のカードと同じ題。覚えているページのタイトル、無ければ、開き方の決まるファイルならファイル名、ほかはホスト名。
fn link_title(url: &str, preview: Option<&LinkPreview>) -> String {
    if let Some(title) = preview.and_then(|preview| preview.title.as_deref())
        && !title.trim().is_empty()
    {
        return title.to_string();
    }
    if let Some(file_name) = super::remote_file::relayed_file_name(url)
        .or_else(|| preview.and_then(|preview| preview.file_name.clone()))
    {
        return file_name;
    }
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_else(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(title: Option<&str>) -> LinkPreview {
        LinkPreview {
            title: title.map(str::to_string),
            description: None,
            site_name: None,
            updated_at: None,
            image_url: None,
            icon_url: None,
            gone: false,
            file_name: None,
        }
    }

    #[test]
    fn link_title_falls_back_to_the_host_like_the_card() {
        assert_eq!(
            link_title("https://example.com/a", Some(&preview(Some("記事")))),
            "記事"
        );
        assert_eq!(
            link_title("https://example.com/a", Some(&preview(Some(" ")))),
            "example.com"
        );
        assert_eq!(link_title("https://example.com/a", None), "example.com");
        assert_eq!(
            link_title("https://example.com/%E7%AC%AC1%E5%9B%9E.mp3", None),
            "第1回.mp3"
        );
    }
}
