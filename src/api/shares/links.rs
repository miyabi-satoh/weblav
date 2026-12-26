//! 共有の中のシンボリックリンク (Windows のジャンクションも) の、行と開く先 (→ docs/shares.md「シンボリックリンク」)。
//!
//! リンクは名前だけの行として一覧に出し、押したら、先を含む共有の画面へ移らせる。リンクのパスのまま中を配ったり
//! 書き換えたりはしない (`paths::resolve_existing` が 404 にする)。見られるかを、いつも実際の場所の共有で決めるため。

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Component, Path as FsPath, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use utoipa::ToSchema;

use crate::api::hidden::Hidden;
use crate::api::roots::{Root, lexically_contains};

use super::paths::{effective_access, resolve_under};
use super::{AccessMap, ShareAccess};

/// シンボリックリンクの行に添えるもの。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ShareLink {
    /// 開く先。開けなければ `None`。理由 (見られない・無い・表示しないもの・つながらない) は分けない。
    /// 分けると、見られない場所に何があるかを推し量れるため。先のパスも同じ理由で返さない。
    target: Option<ShareLinkTarget>,
}

/// リンクの先を、見ている人が見られる共有の中の場所として見たもの。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ShareLinkTarget {
    share_id: i64,
    /// 共有からの相対パス。実体の綴りを `/` でつなぐ。共有そのものなら空。
    path: String,
    #[serde(skip)]
    pub(super) metadata: std::fs::Metadata,
}

impl ShareLink {
    pub(super) fn new(target: Option<ShareLinkTarget>) -> Self {
        Self { target }
    }
}

/// 調べに行ったまま戻ってこない場所。戻るまで、どのリンクもここを通らせない。
/// 一覧を開くたびに同じ場所で待ち、戻らないスレッドを増やすのを防ぐため。
static STUCK: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 1つのフォルダーのリンクを順に辿る間の状態。待つ側は、辿り終わらなくても、終わった分を受け取れる。
#[derive(Default)]
pub(super) struct LinkWalk(Mutex<WalkState>);

#[derive(Default)]
struct WalkState {
    /// 今調べに行っている場所。
    touching: Option<PathBuf>,
    /// 待つ側が、待つのをやめたか。
    given_up: bool,
    targets: Vec<Option<ShareLinkTarget>>,
}

impl LinkWalk {
    /// `path` を調べに行くことを記録する。戻ってこない場所の中か、もう待たれていなければ `false`。
    fn touch(&self, path: &FsPath) -> bool {
        let mut state = locked(&self.0);
        if state.given_up || locked(&STUCK).iter().any(|stuck| path.starts_with(stuck)) {
            return false;
        }
        state.touching = Some(path.to_path_buf());
        true
    }

    /// 1つのリンクを辿り終えたことを記録する。もう待たれていなければ `false`。
    pub(super) fn finish(&self, target: Option<ShareLinkTarget>) -> bool {
        let mut state = locked(&self.0);
        let touched = state.touching.take();
        if state.given_up {
            let mut stuck = locked(&STUCK);
            if let Some(index) = stuck.iter().position(|path| Some(path) == touched.as_ref()) {
                stuck.swap_remove(index);
            }
            return false;
        }
        state.targets.push(target);
        true
    }

    /// 待つのをやめ、辿り終わった分を受け取る。まだ調べに行っている場所は、戻ってこない場所として覚える。
    pub(super) fn give_up(&self) -> Vec<Option<ShareLinkTarget>> {
        let mut state = locked(&self.0);
        state.given_up = true;
        locked(&STUCK).extend(state.touching.clone());
        std::mem::take(&mut state.targets)
    }
}

/// リンクの先を探すための、見ている人が見られる共有。
pub(super) struct LinkResolver<'a> {
    /// 今見ている共有。先がこの中にもあれば、ここを優先する (パンくずの起点を変えないため)。
    share_id: i64,
    readable: Vec<&'a Root>,
    /// 今つながらない共有の場所。
    unreachable: &'a [PathBuf],
    hidden: &'a Hidden,
}

impl<'a> LinkResolver<'a> {
    /// `roots` は canonicalize 済みで、今つながるもの (→ `roots::load_roots`)。`unreachable` は、つながらない共有の場所。
    pub(super) fn new(
        share_id: i64,
        roots: &'a [Root],
        unreachable: &'a [PathBuf],
        access: &AccessMap,
        hidden: &'a Hidden,
    ) -> Self {
        Self {
            share_id,
            readable: roots
                .iter()
                .filter(|root| effective_access(access, roots, &root.path) >= ShareAccess::Read)
                .collect(),
            unreachable,
            hidden,
        }
    }

    /// `link` (実体のフォルダーの中のリンク) の先。開けなければ `None`。
    ///
    /// ブロッキングI/Oを行うため、呼び出し側は `spawn_blocking` の中で呼ぶこと。
    pub(super) fn target(&self, link: &FsPath, walk: &LinkWalk) -> Option<ShareLinkTarget> {
        let real = follow(link, |path| self.may_touch(path) && walk.touch(path))?;
        if !self
            .readable
            .iter()
            .any(|root| lexically_contains(&root.path, &real))
        {
            return None;
        }
        let real = std::fs::canonicalize(real).ok()?;
        let mut containing: Vec<&Root> = self
            .readable
            .iter()
            .copied()
            .filter(|root| real.starts_with(&root.path))
            .collect();
        containing.sort_by_key(|root| (root.id != self.share_id, root.path.components().count()));
        // 外側の共有では隠し属性のフォルダーの中でも、内側の共有からは開けることがある。
        let (root, real, path) = containing.into_iter().find_map(|root| {
            let rel = crate::api::fs::rel_of(&root.path, &real).ok()?;
            let (real, path) = resolve_under(&root.path, &rel, self.hidden).ok()?;
            Some((root, real, path))
        })?;
        let metadata = std::fs::metadata(&real).ok()?;
        (metadata.is_dir() || metadata.is_file()).then_some(ShareLinkTarget {
            share_id: root.id,
            path,
            metadata,
        })
    }

    /// 先を辿る途中で、`path` を調べてよいか。見られる共有の中とその祖先のほかは、外れうる場所 (NAS など) を調べない。
    /// 調べると、一覧を開くたびに切れた NAS を待ち、Windows では先に書かれた PC へつなぎに行って認証の応答を渡すため。
    fn may_touch(&self, path: &FsPath) -> bool {
        let on_the_way =
            |root: &FsPath| lexically_contains(root, path) || lexically_contains(path, root);
        // つながらない共有の中で調べるのは、その中にある別の共有がつながっているときの、その共有の中と祖先だけ。
        let blocked = self.unreachable.iter().any(|gone| {
            lexically_contains(gone, path)
                && !self
                    .readable
                    .iter()
                    .any(|root| lexically_contains(gone, &root.path) && on_the_way(&root.path))
        });
        if blocked {
            return false;
        }
        self.readable.iter().any(|root| on_the_way(&root.path))
            || !crate::folder_reach::may_be_detached(path)
    }
}

/// 1つのリンクから先へ辿るリンクの数の上限。輪になったリンクで終わらせる。Linux が許す数に合わせる。
const MAX_HOPS: usize = 40;

/// `link` の先を、OS と同じ手順で1階層ずつ辿る。無い・輪・`may_touch` が拒む場所を通るなら `None`。
///
/// ADR: `canonicalize` に任せないのは、途中で通る場所を、触る前に確かめるため。
fn follow(link: &FsPath, may_touch: impl Fn(&FsPath) -> bool) -> Option<PathBuf> {
    let mut current = link.parent()?.to_path_buf();
    let mut pending = VecDeque::from([link.file_name()?.to_os_string()]);
    let mut hops = 0;
    while let Some(name) = pending.pop_front() {
        if name == ".." {
            current.pop();
            continue;
        }
        current.push(&name);
        if !may_touch(&current) {
            return None;
        }
        let metadata = std::fs::symlink_metadata(&current).ok()?;
        if !metadata.file_type().is_symlink() {
            // ファイルの先へは進めない。`..` は綴りの上で戻るので、ここで見ないと OS が開けないものを開いてしまう。
            if !pending.is_empty() && !metadata.is_dir() {
                return None;
            }
            continue;
        }
        hops += 1;
        if hops > MAX_HOPS {
            return None;
        }
        let target = std::fs::read_link(&current).ok()?;
        current.pop();
        let mut base = PathBuf::new();
        let mut names: Vec<OsString> = Vec::new();
        for component in target.components() {
            match component {
                Component::Prefix(_) | Component::RootDir => base.push(component),
                Component::CurDir => {}
                Component::ParentDir | Component::Normal(_) => {
                    names.push(component.as_os_str().to_os_string());
                }
            }
        }
        if !base.as_os_str().is_empty() {
            // 絶対パスなら置き換わる。Windows の `\x` は、今のドライブの根からになる。
            current.push(base);
        }
        for name in names.into_iter().rev() {
            pending.push_front(name);
        }
    }
    Some(current)
}

// Windows でシンボリックリンクを作るには権限が要るので、リンクを作るテストは unix だけで実行する。
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// 共有 `a` (id 1)・その中の `a/inner` (id 2)・`b` (id 3) と、共有の外の `out` を持つ土台。
    struct Fixture {
        _dir: crate::test_support::TempDir,
        base: PathBuf,
        roots: Vec<Root>,
        hidden: Hidden,
        /// つながらない共有。
        unreachable: Vec<PathBuf>,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let dir = crate::test_support::project_temp_dir("shares-links", name);
            for path in ["a/inner", "a/docs", "b/photos", "b/.secret", "out"] {
                std::fs::create_dir_all(dir.join(path)).expect("フォルダーを作れなかった");
            }
            for path in ["a/docs/x.txt", "b/photos/p.jpg", "out/o.txt"] {
                std::fs::write(dir.join(path), b"x").expect("書けなかった");
            }
            let base = std::fs::canonicalize(&*dir).expect("canonicalize できなかった");
            let roots: Vec<Root> = [(1, "a"), (2, "a/inner"), (3, "b")]
                .into_iter()
                .map(|(id, rel)| Root {
                    id,
                    name: format!("share-{id}"),
                    path: base.join(rel),
                })
                .collect();
            let paths: Vec<PathBuf> = roots.iter().map(|root| root.path.clone()).collect();
            Self {
                hidden: Hidden::for_test(&[], &paths),
                unreachable: Vec::new(),
                _dir: dir,
                base,
                roots,
            }
        }

        /// 共有 `share_id` の画面で、`a/link` を `to` へのリンクにしたときの開く先 (共有の id・パス・フォルダーか)。
        fn open(
            &self,
            share_id: i64,
            access: &[(i64, ShareAccess)],
            to: impl AsRef<FsPath>,
        ) -> Option<(i64, String, bool)> {
            let link = self.base.join("a/link");
            let _ = std::fs::remove_file(&link);
            symlink(to, &link).expect("リンクを作れなかった");
            let access = AccessMap::for_test(access);
            LinkResolver::new(
                share_id,
                &self.roots,
                &self.unreachable,
                &access,
                &self.hidden,
            )
            .target(&link, &LinkWalk::default())
            .map(|target| (target.share_id, target.path, target.metadata.is_dir()))
        }
    }

    const READ_ALL: &[(i64, ShareAccess)] = &[
        (1, ShareAccess::Read),
        (2, ShareAccess::Read),
        (3, ShareAccess::Read),
    ];

    #[test]
    fn a_link_opens_in_the_share_holding_its_target() {
        let f = Fixture::new("opens");
        for (to, expected) in [
            ("docs", (1, "docs", true)),
            ("docs/x.txt", (1, "docs/x.txt", false)),
            ("../b/photos/p.jpg", (3, "photos/p.jpg", false)),
            ("../b", (3, "", true)),
            ("./docs/../../b/./photos", (3, "photos", true)),
        ] {
            assert_eq!(
                f.open(1, READ_ALL, to),
                Some((expected.0, expected.1.to_string(), expected.2)),
                "{to}"
            );
        }
        assert_eq!(
            f.open(1, READ_ALL, f.base.join("b/photos")),
            Some((3, "photos".to_string(), true))
        );
    }

    /// 入れ子の共有では今の共有を優先し、今の共有の外なら最も外側で開く。
    #[test]
    fn a_nested_target_prefers_the_current_share_then_the_outermost() {
        let f = Fixture::new("nested");
        for (share_id, expected) in [(1, (1, "inner")), (2, (2, "")), (3, (1, "inner"))] {
            assert_eq!(
                f.open(share_id, READ_ALL, "inner"),
                Some((expected.0, expected.1.to_string(), true)),
                "共有 {share_id}"
            );
        }
    }

    /// 開けるかは、リンクの置き場所でなく先の権限で決まる。
    #[test]
    fn a_target_the_user_cannot_see_does_not_open() {
        let f = Fixture::new("access");
        let only_a = &[(1, ShareAccess::All), (3, ShareAccess::None)];
        assert_eq!(f.open(1, only_a, "../b/photos"), None);
        // 外側が見られなくても、内側の共有が見られれば、その中は開ける。
        let only_inner = &[(1, ShareAccess::None), (2, ShareAccess::Read)];
        assert_eq!(
            f.open(2, only_inner, "inner"),
            Some((2, String::new(), true))
        );
        assert_eq!(f.open(2, only_inner, "docs"), None);
    }

    #[test]
    fn outside_missing_and_hidden_targets_do_not_open() {
        let f = Fixture::new("closed");
        for to in [
            "../out",
            "../out/o.txt",
            "missing",
            "../b/.secret",
            "link",
            "docs/x.txt/..",
            "/",
        ] {
            assert_eq!(f.open(1, READ_ALL, to), None, "{to}");
        }
    }

    #[test]
    fn a_target_holding_weblav_data_does_not_open() {
        let mut f = Fixture::new("own");
        let paths: Vec<PathBuf> = f.roots.iter().map(|root| root.path.clone()).collect();
        f.hidden = Hidden::for_test(&[f.base.join("b/photos")], &paths);
        assert_eq!(f.open(1, READ_ALL, "../b/photos"), None);
        assert_eq!(f.open(1, READ_ALL, "../b/photos/p.jpg"), None);
    }

    /// つながらない共有の中は、調べもしない。
    #[test]
    fn a_target_through_an_unreachable_share_does_not_open() {
        let mut f = Fixture::new("gone");
        symlink("../b", f.base.join("out/to-b")).expect("リンクを作れなかった");
        assert!(f.open(1, READ_ALL, "../out/to-b/photos").is_some());
        f.unreachable = vec![f.base.join("out")];
        assert_eq!(f.open(1, READ_ALL, "../out/to-b/photos"), None);
        // つながらない共有の中にあっても、別の共有としてつながっていれば開ける。
        f.unreachable = vec![f.base.clone()];
        assert!(f.open(1, READ_ALL, "../b/photos").is_some());
        assert!(f.open(1, READ_ALL, f.base.join("b/photos")).is_some());
        assert_eq!(f.open(1, READ_ALL, "../out/to-b/photos"), None);
    }

    /// 外側の共有では隠し属性のフォルダーの中で開けない場所も、内側の共有で開ければそちらで開く。
    #[cfg(target_os = "macos")]
    #[test]
    fn a_target_hidden_from_the_outer_share_opens_in_the_inner_one() {
        let mut f = Fixture::new("hidden-outer");
        let inner = f.base.join("b/library/shared");
        std::fs::create_dir_all(inner.join("x")).expect("フォルダーを作れなかった");
        let status = std::process::Command::new("chflags")
            .arg("hidden")
            .arg(f.base.join("b/library"))
            .status()
            .expect("chflags を実行できなかった");
        assert!(status.success());
        assert_eq!(f.open(1, READ_ALL, "../b/library/shared/x"), None);

        f.roots.push(Root {
            id: 4,
            name: "share-4".to_string(),
            path: inner,
        });
        let paths: Vec<PathBuf> = f.roots.iter().map(|root| root.path.clone()).collect();
        f.hidden = Hidden::for_test(&[], &paths);
        let mut access = READ_ALL.to_vec();
        access.push((4, ShareAccess::Read));
        assert_eq!(
            f.open(1, &access, "../b/library/shared/x"),
            Some((4, "x".to_string(), true))
        );
    }

    /// 戻ってこない場所を通るリンクだけを、戻るまで開けないものにし、辿り終わった分は渡す。
    #[test]
    fn only_links_through_a_stuck_place_are_refused_until_it_answers() {
        let stuck = LinkWalk::default();
        assert!(stuck.touch(FsPath::new("/stuck-test/ok")));
        assert!(stuck.finish(None));
        assert!(stuck.touch(FsPath::new("/stuck-test/nas")));
        assert_eq!(stuck.give_up().len(), 1);

        let next = LinkWalk::default();
        assert!(!next.touch(FsPath::new("/stuck-test/nas/photos")));
        assert!(next.touch(FsPath::new("/stuck-test/nas2")));

        assert!(!stuck.finish(None), "もう待たれていない");
        assert!(next.touch(FsPath::new("/stuck-test/nas/photos")));

        let f = Fixture::new("stuck");
        let stuck = LinkWalk::default();
        assert!(stuck.touch(&f.base.join("b")));
        stuck.give_up();
        assert_eq!(f.open(1, READ_ALL, "../b/photos"), None);
        stuck.finish(None);
        assert!(f.open(1, READ_ALL, "../b/photos").is_some());
    }

    /// 途中のリンクも辿る。共有の外のリンクを通っても、着いた先で決める。
    #[test]
    fn links_on_the_way_are_followed() {
        let f = Fixture::new("chain");
        symlink(f.base.join("b"), f.base.join("out/to-b")).expect("リンクを作れなかった");
        symlink("../out", f.base.join("b/to-out")).expect("リンクを作れなかった");
        assert_eq!(
            f.open(1, READ_ALL, "../out/to-b/photos"),
            Some((3, "photos".to_string(), true))
        );
        // リンクの先の `..` は、着いた場所の親。
        assert_eq!(
            f.open(1, READ_ALL, "../out/to-b/../a/docs"),
            Some((1, "docs".to_string(), true))
        );
        assert_eq!(f.open(1, READ_ALL, "../b/to-out/o.txt"), None);
    }

    #[test]
    fn a_place_that_may_not_be_touched_stops_the_walk() {
        let f = Fixture::new("touch");
        let link = f.base.join("a/link");
        symlink(f.base.join("out/o.txt"), &link).expect("リンクを作れなかった");
        let out = f.base.join("out");
        assert_eq!(follow(&link, |_| true), Some(out.join("o.txt")));
        assert_eq!(follow(&link, |path| path != out), None);
    }
}
