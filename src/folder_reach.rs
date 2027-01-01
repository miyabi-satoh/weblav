//! 共有が今読めるかを、時間で打ち切って確かめる (→ docs/folders.md「NAS と外付けのディスク」)。
//!
//! NAS が落ちていると、その共有を触った所でファイル操作が長く戻らない。配下を触る前にここを通し、
//! 読めないフォルダーは待たずに外す。確かめる操作は、戻らなくても要求を待たせ続けないよう、
//! 決めた時間で待つのをやめる (操作そのものは止められないので、裏で戻るまで走らせておく)。
//! 同じフォルダーへの確かめは1本にまとめ、戻らないものが重なってスレッドを食い潰さないようにする。
//!
//! 共有やディスクごと外れているときは、OS につなぎ直しを頼んでから確かめ直す
//! (macOS はブックマークの解決、Ubuntu は `gio mount`。Windows の UNC パスは OS が自分でつなぐ)。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sqlx::SqlitePool;
use tokio::sync::watch;

/// フォルダーの今の様子。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// 読める。中身は canonicalize 済みのパス。
    Ready(PathBuf),
    /// 共有やディスクはあるが、フォルダーが無い・読めない。登録したまま消されたフォルダーと同じに扱う。
    Gone,
    /// 共有やディスクにつながらない (外れている・NAS が落ちている・時間内に返事が無い)。
    Unreachable,
}

/// 開こうとしているフォルダーを待つ時間。眠っている NAS やディスクの HDD が回り出すのに10秒ほど掛かるので、
/// それを越えて待つ。
pub const TARGET_WAIT: Duration = Duration::from_secs(20);

/// 一覧や検索で、開こうとしていないフォルダーを待つ時間。ほかのフォルダーのために、手元のフォルダーの要求を
/// 待たせないための短さ。間に合わなかったフォルダーは、その要求では外れているものとして扱う。
pub const OTHERS_WAIT: Duration = Duration::from_secs(1);

/// 読めると分かった結果を使い回す間。一覧の縮小画像のように、短い間に同じフォルダーへ要求が重なるため。
/// 長くすると、NAS が落ちた直後の要求が確かめを通らずに止まる。
const READY_FRESH: Duration = Duration::from_secs(2);

/// 読めないと分かった結果を使い回す間。つながらないフォルダーへの確かめを、要求ごとに繰り返さないため。
const FAILED_FRESH: Duration = Duration::from_secs(5);

/// つなぎ直しを頼む間隔。つながらない NAS へ、要求ごとにマウントを試みないため。
const RECONNECT_INTERVAL: Duration = Duration::from_secs(30);

/// 確かめの中身。引数は、パス・つなぎ直してよいか・つなぎ直しに使うブックマーク。2つ目の戻り値は、つなぎ直しを頼んだか。
/// テストで、戻らない確かめに差し替えられるようにしてある。
type Probe = dyn Fn(&str, bool, Option<Vec<u8>>) -> (Reach, bool) + Send + Sync;

pub struct FolderReach {
    entries: Mutex<HashMap<String, Entry>>,
    probe: Arc<Probe>,
}

impl Default for FolderReach {
    fn default() -> Self {
        Self::with_probe(Arc::new(probe))
    }
}

#[derive(Default)]
struct Entry {
    checked: Option<(Instant, Reach)>,
    /// 走っている確かめと、始めた時刻。終わると `Some` が入る。
    running: Option<(Instant, watch::Receiver<Option<Reach>>)>,
    reconnected_at: Option<Instant>,
    /// 最後に読めたときの実体のパス。読めなくなっても残す (→ `last_ready`)。
    last_ready: Option<PathBuf>,
}

enum Begin {
    Known(Reach),
    Waiting(Instant, watch::Receiver<Option<Reach>>),
}

impl FolderReach {
    pub(crate) fn with_probe(probe: Arc<Probe>) -> Self {
        Self {
            entries: Mutex::default(),
            probe,
        }
    }

    /// `path` の様子。確かめを始めてから `wait` を過ぎても終わらなければ `Unreachable`。
    pub async fn check(self: &Arc<Self>, pool: &SqlitePool, path: &str, wait: Duration) -> Reach {
        let (mut receiver, started) = match self.begin(pool, path) {
            Begin::Known(reach) => return reach,
            Begin::Waiting(started, receiver) => (receiver, started),
        };
        // 待つ時間は、確かめを始めた時刻から数える。戻らない確かめに、後から来た要求まで
        // それぞれ `wait` ずつ待たされないようにするため。
        let wait = wait.saturating_sub(started.elapsed());
        let finished = tokio::time::timeout(wait, receiver.wait_for(Option::is_some)).await;
        match finished {
            Ok(Ok(reach)) => reach.clone().unwrap_or(Reach::Unreachable),
            // 待ちきれなかった・確かめのタスクが落ちた。
            _ => Reach::Unreachable,
        }
    }

    /// `path` を最後に読めたときの実体のパス。今は読めない・返事を待ちきれなかったときも返す。
    ///
    /// 表示しないものの判定 (→ `api::hidden::HiddenRules::load`) が、配る側と別に確かめて、NAS の返事が遅れた
    /// 共有の除外を落とさないようにするため。配る側が読めたものは、ここに残っている。
    pub fn last_ready(&self, path: &str) -> Option<PathBuf> {
        let entries = crate::sync::locked(&self.entries);
        entries.get(path).and_then(|entry| entry.last_ready.clone())
    }

    /// 使い回せる結果か、走っている確かめを返す。どちらも無ければ確かめを始める。
    /// 見てから始めるまでを1つの鍵の中で行い、同じパスの確かめが2本走らないようにする。
    fn begin(self: &Arc<Self>, pool: &SqlitePool, path: &str) -> Begin {
        let mut entries = crate::sync::locked(&self.entries);
        let entry = entries.entry(path.to_string()).or_default();
        if let Some((at, reach)) = &entry.checked {
            let fresh = match reach {
                Reach::Ready(_) => READY_FRESH,
                Reach::Gone | Reach::Unreachable => FAILED_FRESH,
            };
            if at.elapsed() < fresh {
                return Begin::Known(reach.clone());
            }
        }
        if let Some((started, receiver)) = &entry.running {
            return Begin::Waiting(*started, receiver.clone());
        }
        let reconnect = entry
            .reconnected_at
            .is_none_or(|at| at.elapsed() >= RECONNECT_INTERVAL);
        let (sender, receiver) = watch::channel(None);
        let started = Instant::now();
        entry.running = Some((started, receiver.clone()));
        drop(entries);

        let finish = Finish {
            reach: Arc::clone(self),
            path: path.to_string(),
            sender: Some(sender),
        };
        let pool = pool.clone();
        tokio::spawn(async move {
            // つなぎ直すときと、macOS でまだ許可を戻せていないときに読む。
            #[cfg(target_os = "macos")]
            let needs_bookmark = reconnect || !crate::folder_access::is_started(&finish.path);
            #[cfg(not(target_os = "macos"))]
            let needs_bookmark = reconnect;
            let bookmark = if needs_bookmark {
                crate::folder_access::load(&pool, &finish.path).await
            } else {
                None
            };
            let probe = Arc::clone(&finish.reach.probe);
            let probe_path = finish.path.clone();
            let result =
                tokio::task::spawn_blocking(move || probe(&probe_path, reconnect, bookmark)).await;
            let (reach, reconnected) = match result {
                Ok(result) => result,
                Err(err) => {
                    tracing::warn!(path = %finish.path, %err, "folder check failed");
                    (Reach::Unreachable, false)
                }
            };
            finish.done(reach, reconnected);
        });
        Begin::Waiting(started, receiver)
    }
}

/// 確かめの結果を残し、待っている要求に知らせる。確かめのタスクが結果を出さずに終わっても
/// (panic など)、`running` が残ってそのパスが確かめ直されなくならないよう、捨てられたら `Unreachable` を残す。
struct Finish {
    reach: Arc<FolderReach>,
    path: String,
    sender: Option<watch::Sender<Option<Reach>>>,
}

impl Finish {
    fn done(mut self, reach: Reach, reconnected: bool) {
        self.record(reach, reconnected);
    }

    fn record(&mut self, reach: Reach, reconnected: bool) {
        let Some(sender) = self.sender.take() else {
            return;
        };
        if reach == Reach::Unreachable {
            tracing::info!(path = %self.path, "a shared folder is not reachable");
        }
        {
            let mut entries = crate::sync::locked(&self.reach.entries);
            let entry = entries.entry(self.path.clone()).or_default();
            if let Reach::Ready(canonical) = &reach {
                entry.last_ready = Some(canonical.clone());
            }
            entry.checked = Some((Instant::now(), reach.clone()));
            entry.running = None;
            if reconnected {
                entry.reconnected_at = Some(Instant::now());
            }
        }
        // 待っている要求がもう無ければ、送れなくてよい。
        let _ = sender.send(Some(reach));
    }
}

impl Drop for Finish {
    fn drop(&mut self) {
        self.record(Reach::Unreachable, false);
    }
}

/// 確かめる。2つ目の値は、つなぎ直しを頼んだか。
fn probe(path: &str, reconnect: bool, bookmark: Option<Vec<u8>>) -> (Reach, bool) {
    #[cfg(target_os = "linux")]
    if let (Ok(fstab), Ok(mounts)) = (
        std::fs::read_to_string("/etc/fstab"),
        std::fs::read_to_string("/proc/self/mounts"),
    ) && fstab_mount_missing(Path::new(path), &fstab, &mounts)
    {
        return (Reach::Unreachable, false);
    }
    if let Some(bookmark) = &bookmark {
        crate::folder_access::start_if_needed(path, bookmark);
    }
    // macOS のサンドボックスで、ブックマークから読む許可を戻せなかった (別の Mac のバックアップを戻したときなど)。
    // 中を読む所で断られるのは許可が無いからなので、つながっているとはみなさず、選び直しを促す「見つからない」にする。
    #[cfg(target_os = "macos")]
    let access_lost = bookmark.is_some() && !crate::folder_access::is_started(path);
    #[cfg(not(target_os = "macos"))]
    let access_lost = false;
    if let Ok(canonical) = readable(Path::new(path), access_lost) {
        return (Reach::Ready(canonical), false);
    }
    let Some(volume) = volume_root(path) else {
        return (Reach::Gone, false);
    };
    // 共有やディスクはつながっていて、フォルダーだけが無い。
    if volume_present(&volume, access_lost) {
        return (Reach::Gone, false);
    }
    if !reconnect {
        return (Reach::Unreachable, false);
    }
    if let Err(err) = reconnect_volume(path, bookmark.as_deref()) {
        tracing::info!(%path, %err, "failed to reconnect a shared folder");
        return (Reach::Unreachable, true);
    }
    #[cfg(target_os = "macos")]
    crate::folder_access::mark_started(path);
    match readable(Path::new(path), false) {
        Ok(canonical) => (Reach::Ready(canonical), true),
        Err(_) => (Reach::Unreachable, true),
    }
}

/// 共有やディスクそのものはあるか。
///
/// `access_lost` (読む許可を戻せなかった) は、起動した時に共有が外れていたときにも起きる。共有ごと無ければ
/// 無いと答え、つなぎ直しに進ませる。許可が無くて調べられないだけなら、あるものとする。
fn volume_present(volume: &Path, access_lost: bool) -> bool {
    match std::fs::metadata(volume) {
        Ok(_) => true,
        Err(err) => access_lost && err.kind() != std::io::ErrorKind::NotFound,
    }
}

// Linux の /etc/fstab を読む。テストは道の扱いが Linux と同じ Unix でだけ組み込む (Windows の Path では、この比べ方が Linux と同じにならない)
#[cfg(any(target_os = "linux", all(test, unix)))]
fn unescape_mount_field(field: &str) -> String {
    let mut result = String::new();
    let mut chars = field.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let digits: String = chars.by_ref().take(3).collect();
            if digits.len() == 3
                && digits.chars().all(|c| ('0'..='7').contains(&c))
                && let Ok(value) = u8::from_str_radix(&digits, 8)
            {
                result.push(char::from(value));
                continue;
            }
            result.push(c);
            result.push_str(&digits);
        } else {
            result.push(c);
        }
    }
    result
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn fstab_mount_missing(path: &Path, fstab: &str, mounts: &str) -> bool {
    let point = fstab
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let source = fields.next()?;
            if source.starts_with('#') {
                return None;
            }
            let target = fields.next()?;
            let kind = fields.next()?;
            if target == "/" || target == "none" || kind == "swap" || source == "none" {
                return None;
            }
            let target = PathBuf::from(unescape_mount_field(target));
            (target.is_absolute() && path.starts_with(&target)).then_some(target)
        })
        .max_by_key(|point| point.components().count());
    point.is_some_and(|point| {
        !mounts
            .lines()
            .filter_map(|line| line.split_whitespace().nth(1))
            .any(|target| Path::new(&unescape_mount_field(target)) == point)
    })
}

/// canonicalize して、中を1件読む。マウントの一覧に残ったまま NAS が落ちていると、
/// フォルダーの属性はキャッシュから返っても、中を読む所で止まるため。
///
/// 中を読む権限が無いだけなら読めるものとする。つながってはいて、その先の操作がそれぞれの理由で断るため。
/// ただし `access_lost` (読む許可を戻せなかった) なら、権限が無いのはそのためなので読めないものとする。
fn readable(path: &Path, access_lost: bool) -> std::io::Result<PathBuf> {
    let canonical = std::fs::canonicalize(path)?;
    match std::fs::read_dir(&canonical).and_then(|mut entries| entries.next().transpose()) {
        Ok(_) => Ok(canonical),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied && !access_lost => {
            Ok(canonical)
        }
        Err(err) => Err(err),
    }
}

/// 外れることのある共有やディスクの根元。外れていると、ここごと無くなる。
/// 当たらないもの (システムのディスクの中) は `None`。
///
/// - macOS: `/Volumes/<名前>` (外付けのディスク・マウントした共有)
/// - Ubuntu: `/run/user/<uid>/gvfs/<共有>` (ファイルで開いた共有)・`/media/<ユーザー>/<名前>` (外付けのディスク)
/// - Arch・Fedora など: `/run/media/<ユーザー>/<名前>` (外付けのディスク)
/// - Windows: UNC パスの `\\<サーバー>\<共有>`・ドライブ (`E:\`)
fn volume_root(path: &str) -> Option<PathBuf> {
    if cfg!(windows) {
        return windows_volume_root(path);
    }
    let parts: Vec<&str> = path.split('/').collect();
    let depth = match parts.as_slice() {
        ["", "Volumes", name, ..] if !name.is_empty() => 3,
        ["", "run", "user", _, "gvfs", share, ..] if !share.is_empty() => 6,
        ["", "media", _, name, ..] if !name.is_empty() => 4,
        ["", "run", "media", _, name, ..] if !name.is_empty() => 5,
        _ => return None,
    };
    Some(PathBuf::from(parts[..depth].join("/")))
}

/// 調べると、つながらない相手を待ったり、知らない相手につなぎに行ったりしうる場所か。
/// どこに何がマウントされているかは調べずに、よく使われる場所の名前だけで見る (`volume_root` より広い)。
///
/// Windows は、ドライブの割り当てやデバイスのパス (`\\?\GLOBALROOT\...`) でもほかの PC へつながるので、どこも当てる。
pub(crate) fn may_be_detached(path: &Path) -> bool {
    if cfg!(windows) {
        return true;
    }
    let path = path.to_string_lossy();
    if cfg!(target_os = "macos") {
        // 大文字小文字を区別しないファイルシステムでは、`/volumes` でも開ける。
        let path = path.to_lowercase();
        return [
            "/volumes/",
            "/system/volumes/",
            "/network/",
            "/net/",
            "/home/",
        ]
        .iter()
        .any(|dir| path.starts_with(dir));
    }
    ["/media/", "/run/media/", "/run/user/", "/mnt/", "/net/"]
        .iter()
        .any(|dir| path.starts_with(dir))
}

fn windows_volume_root(path: &str) -> Option<PathBuf> {
    use std::path::{Component, Prefix};

    let path = Path::new(path);
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    // システムのドライブも当てるが、ドライブがある限り「フォルダーだけが無い」になる。
    match prefix.kind() {
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) | Prefix::Disk(_) | Prefix::VerbatimDisk(_) => {}
        _ => return None,
    }
    let mut root = PathBuf::from(prefix.as_os_str());
    root.push(std::path::MAIN_SEPARATOR_STR);
    Some(root)
}

/// OS に共有をつなぎ直してもらう。パスワードは OS が保存したもの (キーチェーンなど) を使い、窓は出さない。
fn reconnect_volume(path: &str, bookmark: Option<&[u8]>) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        let bookmark = bookmark.ok_or("no bookmark to reconnect with")?;
        return crate::folder_access::reconnect(bookmark);
    }
    if cfg!(target_os = "linux") {
        let url = gvfs_smb_url(path).ok_or("not a network share opened by Files")?;
        return gio_mount(&url);
    }
    // Windows は、UNC パスを開くときに OS がつなぐ。
    Err("reconnecting is left to the OS".to_string())
}

/// `/run/user/<uid>/gvfs/smb-share:server=<サーバー>,share=<共有>[,user=<ユーザー>]/...` の共有の URL。
/// gvfs が付ける名前の形で、`gio mount` に渡せる。
fn gvfs_smb_url(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    let ["", "run", "user", _, "gvfs", mount, ..] = parts.as_slice() else {
        return None;
    };
    let params = mount.strip_prefix("smb-share:")?;
    let mut server = None;
    let mut share = None;
    let mut user = None;
    for param in params.split(',') {
        match param.split_once('=') {
            Some(("server", value)) => server = Some(value),
            Some(("share", value)) => share = Some(value),
            Some(("user", value)) => user = Some(value),
            _ => {}
        }
    }
    let user = user.map(|user| format!("{user}@")).unwrap_or_default();
    Some(format!("smb://{user}{}/{}", server?, share?))
}

/// `gio mount` が戻るのを待つ上限。つながらないサーバーでは、gio 自身があきらめるまで戻らないため。
const GIO_MOUNT_TIMEOUT: Duration = Duration::from_secs(30);

fn gio_mount(url: &str) -> Result<(), String> {
    use std::process::{Command, Stdio};

    // パスワードを聞かれたら、入力が無いので失敗させる (保存していない共有はつなげない)。
    let mut child = Command::new("gio")
        .args(["mount", url])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("failed to run gio: {err}"))?;
    let deadline = Instant::now() + GIO_MOUNT_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("gio mount exited with {status}")),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(200));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("gio mount timed out".to_string());
            }
            Err(err) => return Err(format!("failed to wait for gio: {err}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_that_may_be_detached_are_known_by_name() {
        let cases: &[(&str, bool)] = if cfg!(windows) {
            &[
                (r"C:\Users\taro", true),
                (r"\\?\GLOBALROOT\Device\Mup\pc\x", true),
            ]
        } else if cfg!(target_os = "macos") {
            &[
                ("/Volumes/nas/x", true),
                ("/volumes/nas", true),
                ("/System/Volumes/Data/Volumes/nas", true),
                ("/net/nas/x", true),
                ("/Network/x", true),
                ("/home/x", true),
                ("/Volumes", false),
                ("/Users/taro/x", false),
            ]
        } else {
            &[
                ("/media/taro/USB", true),
                ("/run/media/taro/USB", true),
                ("/run/user/1000/gvfs/smb-share:server=nas,share=x", true),
                ("/mnt/nas", true),
                ("/mnt", false),
                ("/home/taro/x", false),
            ]
        };
        for (path, expected) in cases {
            assert_eq!(may_be_detached(Path::new(path)), *expected, "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn fstab_mounts_use_longest_matching_path_and_decode_spaces() {
        let fstab = "# comment\n/dev/root / ext4 defaults 0 1\nserver /mnt/nas nfs defaults 0 0\nserver /mnt/nas/My\\040Share nfs defaults 0 0\nnone none swap sw 0 0\n";
        let mounts = "root / ext4 rw 0 0\nserver /mnt/nas nfs rw 0 0\n";
        assert!(!fstab_mount_missing(
            Path::new("/mnt/nas/other"),
            fstab,
            mounts
        ));
        assert!(fstab_mount_missing(
            Path::new("/mnt/nas/My Share/photos"),
            fstab,
            mounts
        ));
        assert!(!fstab_mount_missing(
            Path::new("/mnt/nas/My Share/photos"),
            fstab,
            &format!("{mounts}server /mnt/nas/My\\040Share nfs rw 0 0\n")
        ));
        assert!(!fstab_mount_missing(Path::new("/mnt/nas2"), fstab, mounts));
    }

    #[test]
    #[cfg(not(windows))]
    fn the_volume_root_is_the_mounted_share_or_disk() {
        assert_eq!(
            volume_root("/Volumes/share/Backup/Pictures"),
            Some(PathBuf::from("/Volumes/share"))
        );
        assert_eq!(
            volume_root("/run/user/1000/gvfs/smb-share:server=nas.local,share=media/Movies"),
            Some(PathBuf::from(
                "/run/user/1000/gvfs/smb-share:server=nas.local,share=media"
            ))
        );
        assert_eq!(
            volume_root("/media/taro/USB/photos"),
            Some(PathBuf::from("/media/taro/USB"))
        );
        assert_eq!(
            volume_root("/run/media/taro/USB/photos"),
            Some(PathBuf::from("/run/media/taro/USB"))
        );
        assert_eq!(volume_root("/run/media/taro"), None);
        assert_eq!(volume_root("/Users/taro/Pictures"), None);
        assert_eq!(volume_root("/Volumes"), None);
    }

    #[test]
    #[cfg(windows)]
    fn the_volume_root_is_the_share_or_a_removable_drive() {
        assert_eq!(
            volume_root(r"\\nas\share\Movies"),
            Some(PathBuf::from(r"\\nas\share\"))
        );
        assert_eq!(volume_root(r"E:\photos"), Some(PathBuf::from(r"E:\")));
    }

    #[test]
    fn a_gvfs_share_becomes_the_url_gio_mounts() {
        assert_eq!(
            gvfs_smb_url("/run/user/1000/gvfs/smb-share:server=nas.local,share=media/Movies")
                .as_deref(),
            Some("smb://nas.local/media")
        );
        assert_eq!(
            gvfs_smb_url(
                "/run/user/1000/gvfs/smb-share:server=192.168.1.210,share=share,user=taro"
            )
            .as_deref(),
            Some("smb://taro@192.168.1.210/share")
        );
        assert_eq!(
            gvfs_smb_url("/run/user/1000/gvfs/sftp:host=nas.local"),
            None
        );
        assert_eq!(gvfs_smb_url("/Volumes/share"), None);
    }

    /// 起動した時に共有が外れていると、読む許可も戻せない。そのときも「フォルダーが無い」にせず、つなぎ直しに進む。
    #[test]
    fn a_detached_volume_is_absent_even_when_access_was_lost() {
        let dir = crate::test_support::project_temp_dir("folder-reach-tests", "volume-present");
        let missing = dir.path().join("detached");
        assert!(!volume_present(&missing, true));
        assert!(!volume_present(&missing, false));
        assert!(volume_present(dir.path(), true));
        assert!(volume_present(dir.path(), false));
    }

    async fn memory_pool() -> SqlitePool {
        SqlitePool::connect("sqlite::memory:")
            .await
            .expect("メモリの DB を開けるはず")
    }

    #[tokio::test]
    async fn checks_of_the_same_folder_share_one_probe_and_its_result() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let reach = Arc::new(FolderReach::with_probe(Arc::new(move |path, _, _| {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(100));
            (Reach::Ready(PathBuf::from(path)), false)
        })));
        let pool = memory_pool().await;
        let checks = (0..3).map(|_| {
            let reach = Arc::clone(&reach);
            let pool = pool.clone();
            tokio::spawn(async move { reach.check(&pool, "/nas", TARGET_WAIT).await })
        });
        for check in checks {
            let result = check.await.expect("確かめのタスクは落ちないはず");
            assert_eq!(result, Reach::Ready(PathBuf::from("/nas")));
        }
        // 終わった直後は、結果を使い回す。
        assert_eq!(
            reach.check(&pool, "/nas", TARGET_WAIT).await,
            Reach::Ready(PathBuf::from("/nas"))
        );
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// 一度読めた場所は、後で返事を待ちきれなくても、読めたときの実体のパスを覚えている。
    #[tokio::test]
    async fn the_last_ready_path_outlives_a_slow_answer() {
        let slow = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let slowed = Arc::clone(&slow);
        let reach = Arc::new(FolderReach::with_probe(Arc::new(move |_, _, _| {
            if slowed.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(300));
            }
            (Reach::Ready(PathBuf::from("/Volumes/nas")), false)
        })));
        let pool = memory_pool().await;
        assert_eq!(reach.last_ready("/nas"), None);
        assert_eq!(
            reach.check(&pool, "/nas", TARGET_WAIT).await,
            Reach::Ready(PathBuf::from("/Volumes/nas"))
        );

        slow.store(true, std::sync::atomic::Ordering::SeqCst);
        tokio::time::sleep(READY_FRESH).await;
        assert_eq!(
            reach.check(&pool, "/nas", Duration::from_millis(50)).await,
            Reach::Unreachable
        );
        assert_eq!(
            reach.last_ready("/nas"),
            Some(PathBuf::from("/Volumes/nas"))
        );
    }

    #[tokio::test]
    async fn a_probe_that_does_not_return_makes_later_checks_give_up_at_once() {
        let (release, released) = std::sync::mpsc::channel::<()>();
        let released = Mutex::new(released);
        let reach = Arc::new(FolderReach::with_probe(Arc::new(move |_, _, _| {
            let _ = crate::sync::locked(&released).recv();
            (Reach::Gone, false)
        })));
        let pool = memory_pool().await;
        let wait = Duration::from_millis(100);
        assert_eq!(reach.check(&pool, "/nas", wait).await, Reach::Unreachable);
        // 確かめを始めてから `wait` を過ぎているので、待たずに返る。
        let later = Instant::now();
        assert_eq!(reach.check(&pool, "/nas", wait).await, Reach::Unreachable);
        assert!(later.elapsed() < wait, "{:?}", later.elapsed());
        // 長く待つ要求は、始めた時刻から数えた残りだけ待ち、戻れば結果を受け取る。
        release.send(()).expect("確かめは待っているはず");
        assert_eq!(reach.check(&pool, "/nas", TARGET_WAIT).await, Reach::Gone);
    }

    #[tokio::test]
    async fn a_readable_folder_is_ready_and_a_missing_one_is_gone() {
        let pool = memory_pool().await;
        let dir = crate::test_support::TempDir::new("folder-reach");
        let reach = Arc::new(FolderReach::default());
        let path = dir.to_string_lossy().to_string();
        assert_eq!(
            reach.check(&pool, &path, TARGET_WAIT).await,
            Reach::Ready(dir.to_path_buf())
        );
        let missing = dir.join("missing").to_string_lossy().to_string();
        assert_eq!(reach.check(&pool, &missing, TARGET_WAIT).await, Reach::Gone);
    }
}
