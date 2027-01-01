//! 検索の、共有の中 (→ docs/search.md「共有の中」)。
//!
//! フォルダーの中 (`api::folder_search`) と同じく索引を持たず、検索のたびに辿る。
//! 見える範囲は、ログインした人が見られる (`read` 以上の) 共有で決まる。

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;
use utoipa::ToSchema;

use crate::api::contents::{self, FolderEntry};
use crate::api::folder_search::{FOLDER_WALK_LIMIT, WalkedCandidate, score_walked, sort_and_cut};
use crate::api::hidden::HiddenRules;
use crate::api::search::{Terms, normalize};
use crate::auth::AuthUser;
use crate::error::{AppError, run_blocking};
use crate::folder_reach::TARGET_WAIT;
use crate::state::AppState;

use super::paths::{ensure_dir_exists, resolve_existing_within};

/// 共有の中を範囲にした検索の、確かめ済みの場所。
pub(in crate::api) struct ShareScope {
    title: String,
    /// つながらない NAS やディスクの共有なら `None`。
    root: Option<WalkRoot>,
}

impl ShareScope {
    /// 切り替えに出す範囲の名前。階層は画面が URL から足す。
    pub(in crate::api) fn title(&self) -> &str {
        &self.title
    }

    pub(in crate::api) fn reachable(&self) -> bool {
        self.root.is_some()
    }
}

/// 範囲にする共有の中の場所 (呼び出し側の添え字・共有の id・パス) を確かめ、渡された順に返す。
/// つながらない共有は `wait` で切り上げる。`wake` なら、どれもつながらないときに限り、眠っている NAS が起きるまで待ち直す。
pub(in crate::api) async fn scopes(
    state: &AppState,
    user: &AuthUser,
    targets: Vec<(usize, i64, String)>,
    wait: Duration,
    wake: bool,
) -> Result<Vec<(usize, ShareScope)>, AppError> {
    let checked = scopes_within(state, user, targets.clone(), wait).await?;
    if wake && wait < TARGET_WAIT && !checked.iter().any(|(_, scope)| scope.reachable()) {
        return scopes_within(state, user, targets, TARGET_WAIT).await;
    }
    Ok(checked)
}

/// 並べて確かめるのは、つながらない NAS の共有がいくつもあるとき、その数だけ待たせないため。
async fn scopes_within(
    state: &AppState,
    user: &AuthUser,
    targets: Vec<(usize, i64, String)>,
    wait: Duration,
) -> Result<Vec<(usize, ShareScope)>, AppError> {
    let mut checks = tokio::task::JoinSet::new();
    for (index, root_id, rel) in targets {
        let state = state.clone();
        let user = user.clone();
        checks.spawn(async move { (index, scope(&state, &user, root_id, &rel, wait).await) });
    }
    let mut checked = checks.join_all().await;
    checked.sort_by_key(|(index, _)| *index);
    checked
        .into_iter()
        .map(|(index, scope)| Ok((index, scope?)))
        .collect()
}

/// 範囲にする共有の中の場所を確かめる。見られない・フォルダーでなければ 404。
async fn scope(
    state: &AppState,
    user: &AuthUser,
    root_id: i64,
    rel: &str,
    wait: Duration,
) -> Result<ShareScope, AppError> {
    // 見られなければ、ここで 404 になる。
    let resolved = match resolve_existing_within(state, user, root_id, rel, wait).await {
        Err(AppError::FolderUnreachable) => {
            let title = sqlx::query_scalar!("SELECT name FROM roots WHERE id = ?", root_id)
                .fetch_optional(&state.pool)
                .await?
                .ok_or(AppError::NotFound)?;
            return Ok(ShareScope { title, root: None });
        }
        resolved => resolved?,
    };
    ensure_dir_exists(&resolved).await?;
    Ok(ShareScope {
        title: resolved.root_name.clone(),
        root: Some(WalkRoot {
            id: resolved.root_id,
            name: resolved.root_name,
            path: resolved.root_path,
            sub_path: resolved.rel,
        }),
    })
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(in crate::api) struct SearchShareHit {
    pub(in crate::api) share_id: i64,
    /// 行の2段目に、どこにあるかとして出す。
    pub(in crate::api) share_name: String,
    /// 共有からの相対パス (`/` 区切り)。エントリ自身の名前まで含む。
    pub(in crate::api) path: String,
    pub(in crate::api) entry: FolderEntry,
}

#[derive(Default)]
pub(in crate::api) struct ShareSearch {
    pub(in crate::api) hits: Vec<SearchShareHit>,
    pub(in crate::api) truncated: bool,
    /// 辿るエントリ数の上限で、辿りきれなかった共有があるか。
    pub(in crate::api) incomplete: bool,
}

/// 辿る1か所。
struct WalkRoot {
    id: i64,
    name: String,
    /// 共有の実体のパス (canonicalize 済み)。
    path: PathBuf,
    /// 辿り始める階層 (共有からの相対パス)。共有全体なら空。
    sub_path: String,
}

/// 辿って当たったもの。ほかの区画に出たものを外してから、`finish` で行にする。
#[derive(Default)]
pub(in crate::api) struct ShareWalk {
    /// 辿った共有の id と名前。`WalkedCandidate::container` の添え字で指す。
    shares: Vec<(i64, String)>,
    candidates: Vec<WalkedCandidate>,
    incomplete: bool,
}

impl ShareWalk {
    /// 当たりが1つも無いか。
    pub(in crate::api) fn is_empty(&self) -> bool {
        self.candidates.is_empty()
    }
}

/// `user` が見られる共有の中のファイル・ディレクトリを名前で照らす。辿るのは `scopes` の中だけで、つながらないものは飛ばす。
pub(in crate::api) async fn walk(
    state: &AppState,
    scopes: Vec<ShareScope>,
    terms: &Terms,
) -> Result<ShareWalk, AppError> {
    let walk_roots = outermost(scopes.into_iter().filter_map(|scope| scope.root).collect());
    let rules = HiddenRules::load(state).await?;
    let mut terms = terms.clone();
    let shares = walk_roots
        .iter()
        .map(|root| (root.id, root.name.clone()))
        .collect();

    // 辿るのはディスクの I/O で、共有の大きさに比例して重くなる。
    let (candidates, incomplete) = run_blocking(move || {
        let hidden = rules.resolve();
        let mut candidates = Vec::new();
        let mut incomplete = false;
        for (index, root) in walk_roots.iter().enumerate() {
            let places = [normalize(&root.name)];
            let (entries, cut) = crate::api::fs::walk_entries(
                &root.path.join(&root.sub_path),
                "",
                &crate::api::file_filter::FileFilter::default(),
                FOLDER_WALK_LIMIT,
                &hidden,
            );
            incomplete |= cut;
            for entry in entries {
                // 結果のパスは、範囲の階層からでなく、共有からの相対にする。
                let rel_path = crate::api::fs::join_rel(&root.sub_path, &entry.rel_path);
                let name = crate::api::fs::rel_file_name(&rel_path).to_string();
                if let Some(score) = score_walked(&mut terms, &places, &rel_path, &name) {
                    candidates.push(WalkedCandidate {
                        score,
                        container: index,
                        absolute: root.path.join(&rel_path),
                        rel_path,
                        name,
                    });
                }
            }
        }
        (candidates, incomplete)
    })
    .await?;
    Ok(ShareWalk {
        shares,
        candidates,
        incomplete,
    })
}

/// 当たりを並べて打ち切り、行にする。`covered` (実体のパス) は、ほかの区画にもう出ているもの。
/// 同じものを2度並べないため、ここでは外す。
pub(in crate::api) async fn finish(
    walk: ShareWalk,
    covered: HashSet<PathBuf>,
) -> Result<ShareSearch, AppError> {
    let ShareWalk {
        shares,
        mut candidates,
        incomplete,
    } = walk;
    candidates.retain(|candidate| !covered.contains(&candidate.absolute));
    let truncated = sort_and_cut(&mut candidates, |index| shares[index].1.as_str());
    let hits = run_blocking(move || {
        candidates
            .into_iter()
            .filter_map(|candidate| {
                let entry = contents::folder_entry(candidate.name, &candidate.absolute)?;
                let (share_id, share_name) = &shares[candidate.container];
                Some(SearchShareHit {
                    share_id: *share_id,
                    share_name: share_name.clone(),
                    path: candidate.rel_path,
                    entry,
                })
            })
            .collect::<Vec<_>>()
    })
    .await?;
    Ok(ShareSearch {
        hits,
        truncated,
        incomplete,
    })
}

/// 見られる共有のうち、ほかの見られる共有に含まれないもの。入れ子の内側は外側を辿れば含まれ、
/// 両方を辿ると同じファイルが2度当たるため。同じ場所の共有が2つあれば、名前の順で先のものを採る。
fn outermost(readable: Vec<WalkRoot>) -> Vec<WalkRoot> {
    let paths: Vec<_> = readable
        .iter()
        .map(|root| root.path.join(&root.sub_path))
        .collect();
    readable
        .into_iter()
        .enumerate()
        .filter_map(|(index, root)| {
            let inside = paths.iter().enumerate().any(|(other, path)| {
                other != index
                    && paths[index].starts_with(path)
                    && (paths[index] != *path || other < index)
            });
            (!inside).then_some(root)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::auth::Role;
    use crate::folder_reach::{FolderReach, OTHERS_WAIT, Reach};
    use crate::test_support::TempDir;

    /// すぐ読める共有 `names` と、起きるのに `OTHERS_WAIT` より長くかかる NAS の共有を範囲にして確かめ、
    /// NAS の共有がつながったかを返す。
    async fn reaches_a_sleeping_share(pool: sqlx::SqlitePool, names: &[&str], wake: bool) -> bool {
        let dir = TempDir::new("search-sleeping-share");
        let mut targets = Vec::new();
        for (index, name) in names.iter().chain(&["nas"]).enumerate() {
            let place = dir.path().join(name);
            std::fs::create_dir(&place).expect("共有のフォルダーを作れるはず");
            let id: i64 =
                sqlx::query_scalar("INSERT INTO roots (name, path) VALUES (?, ?) RETURNING id")
                    .bind(name)
                    .bind(place.to_str().expect("UTF-8 のパスのはず"))
                    .fetch_one(&pool)
                    .await
                    .expect("共有を登録できるはず");
            targets.push((index, id, String::new()));
        }
        let mut state = crate::state::test_state(pool, dir.path());
        state.folder_reach = Arc::new(FolderReach::with_probe(Arc::new(|path, _, _| {
            if path.ends_with("nas") {
                std::thread::sleep(OTHERS_WAIT * 2);
            }
            (Reach::Ready(PathBuf::from(path)), false)
        })));
        let user = AuthUser::for_test(1, Role::Admin);
        let checked = scopes(&state, &user, targets, OTHERS_WAIT, wake)
            .await
            .expect("共有を確かめられるはず");
        let (nas, others) = checked.split_last().expect("NAS の共有があるはず");
        assert!(others.iter().all(|(_, scope)| scope.reachable()));
        nas.1.reachable()
    }

    /// ほかに探せる場所がなければ、眠っている NAS が起きるまで待つ。
    #[sqlx::test]
    async fn scopes_wait_for_a_sleeping_share_when_nothing_else_is_reachable(
        pool: sqlx::SqlitePool,
    ) {
        assert!(reaches_a_sleeping_share(pool, &[], true).await);
    }

    /// 範囲のほかの共有がつながれば、眠っている NAS を待たずに切り上げる。
    #[sqlx::test]
    async fn scopes_give_up_on_a_sleeping_share_when_another_share_is_reachable(
        pool: sqlx::SqlitePool,
    ) {
        assert!(!reaches_a_sleeping_share(pool, &["awake"], true).await);
    }

    /// 待ち直さないよう頼まれたら、どれもつながらなくても切り上げる。
    #[sqlx::test]
    async fn scopes_give_up_on_a_sleeping_share_without_wake(pool: sqlx::SqlitePool) {
        assert!(!reaches_a_sleeping_share(pool, &[], false).await);
    }

    fn root(id: i64, path: &str) -> WalkRoot {
        WalkRoot {
            id,
            name: format!("share{id}"),
            path: PathBuf::from(path),
            sub_path: String::new(),
        }
    }

    fn ids(roots: &[WalkRoot]) -> Vec<i64> {
        roots.iter().map(|root| root.id).collect()
    }

    /// 入れ子の内側は外側を辿れば含まれるので、外側だけを辿る。隣の共有と、名前が前方一致するだけの共有は別に辿る。
    #[test]
    fn outermost_keeps_only_shares_not_inside_another() {
        let roots = vec![
            root(1, "/srv"),
            root(2, "/srv/inner"),
            root(3, "/other"),
            root(4, "/srv2"),
        ];
        assert_eq!(ids(&outermost(roots)), vec![1, 3, 4]);
    }

    /// 同じ場所の共有が2つあれば、並びの先の1つだけを辿る。
    #[test]
    fn outermost_walks_the_same_place_once() {
        let roots = vec![root(1, "/srv"), root(2, "/srv")];
        assert_eq!(ids(&outermost(roots)), vec![1]);
    }
    #[test]
    fn outermost_compares_share_subdirectories() {
        let mut inner = root(1, "/srv");
        inner.sub_path = "2024/2".to_owned();
        let mut outer = root(2, "/srv");
        outer.sub_path = "2024".to_owned();
        let mut sibling = root(3, "/srv");
        sibling.sub_path = "20245".to_owned();
        assert_eq!(ids(&outermost(vec![inner, outer, sibling])), vec![2, 3]);
    }
}
