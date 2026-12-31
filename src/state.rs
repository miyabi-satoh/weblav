use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use sqlx::SqlitePool;
use tokio::sync::Mutex;

use crate::auth::LoginRateLimiter;

/// axumハンドラ間で共有するアプリケーション状態。
/// `SqlitePool` は内部で`Arc`を持つため、`Clone`しても実体は共有される。
#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub login_rate_limiter: Arc<LoginRateLimiter>,
    /// リカバリコードでの再設定の試行を絞る (→ docs/access.md「リカバリコード」)。ログインとは別の枠。
    pub recovery_rate_limiter: Arc<LoginRateLimiter>,
    /// 画像の縮小画像の置き場と、同時に作る数の上限 (→ `api::thumbnails`)。
    pub thumbnails: Arc<crate::api::thumbnails::Thumbnails>,
    /// リンクのカードの画像の置き場と、同時に取りに行く数の上限 (→ `api::link_preview`)。
    pub link_previews: Arc<crate::api::link_preview::LinkPreviews>,
    /// weblav 自身の保存先 (`AppDirs` の設定とデータ)。設定ファイル・DB・セッション鍵などが入る。
    /// ここ自身とその中は、共有の中にあっても登録先・一覧・配信に使わせない
    /// (→ `api::roots::OwnDirs`、docs/folders.md「共有」)。
    pub own_dirs: Vec<PathBuf>,
    /// 共有が今読めるか (→ `folder_reach`)。NAS が落ちていても、配下を触る要求を止めないため。
    pub folder_reach: Arc<crate::folder_reach::FolderReach>,
    /// 管理画面から書き換える設定ファイル (`AppDirs::config_path()`、→ `api::server_settings`)。
    pub config_path: PathBuf,
    /// 今効いている、管理画面で変えられる設定のうち、ポート以外 (ポートは `listen` が持つ)。
    /// アップロードの1ファイルの上限もここから読む (→ `api::shares::write` の `UploadBody`)。
    pub running_settings: crate::api::server_settings::RunningSettings,
    /// 詳しいログの切り替えと、ログファイルの置き場 (→ `api::logs`)。
    pub log: crate::logging::LogControl,
    /// `config.toml` の読み・書き換えを直列化する。2人が同時に保存すると、片方の書き換えが消えるため。
    pub config_write_lock: Arc<Mutex<()>>,
    /// `contents`テーブルへの書き込みを直列化するための鍵。直列化が要る書き込みは次のとおり。
    /// - group階層の親付け替え(`validate_parent`の循環参照チェック→UPDATE)。
    ///   `validate_parent`は「親の祖先を辿ってselfが含まれないか」を検証するだけの
    ///   SELECTなので、検証とUPDATEの間に別リクエストの書き込みが挟まると、
    ///   双方の検証が通った直後に両方がコミットされてA→B→Aのような循環が
    ///   出来てしまう(SQLiteのDEFERREDトランザクションはSELECT時点では
    ///   書き込みロックを取らないため、アプリ側で直列化する必要がある)。
    /// - 作成と削除。親の検証の後、書き込む前に親が消えると外部キー制約違反 (500) になるため。
    ///   軸の追加・更新・削除・値の辞書の一括更新も、同じ理由で
    ///   アーカイブの存在確認から書き込みまでをこの鍵で直列化する。
    ///   値の辞書の一括更新は、公開範囲の判定 (他人の`private`なら
    ///   404) から書き込みまでをこの鍵の内側で行う。判定の後に公開範囲が変わるのを防ぐため。
    ///
    /// admin操作の頻度を考えると、目的が違う書き込み同士が互いを待たされても
    /// 無視できるオーバーヘッドであり、鍵を分けてロック順序を管理する複雑さを
    /// 避けるために1本化してある。単一プロセス内のみで意味を持つ
    /// (`SqlitePool`同様、複数プロセスでの共有運用は想定していない)。
    pub contents_write_lock: Arc<Mutex<()>>,
    /// アーカイブごとの走査の排他 (→ docs/archive.md「スキャン」)。
    pub archive_scans: Arc<ArchiveScans>,
    /// 共有の中のフォルダーごとの、アップロードしたファイルに名前を付けて置く順番 (→ `api::shares`)。
    pub share_dir_locks: Arc<DirLocks>,
    /// 共有の中のコピー・移動・削除の、裏で続く処理 (→ `api::shares`)。
    pub share_jobs: Arc<crate::api::ShareJobs>,
    /// 共有の中のものを zip にまとめて落とすときの、預かっている選択 (→ `api::shares`)。
    pub share_zips: Arc<crate::api::ShareZips>,
    /// 共有の中で消したものの行き先 (→ `api::TrashPolicy`)。
    pub share_trash: crate::api::TrashPolicy,
    /// 一覧の表示の、導出済みの全アイテム・区切って返す結果の集まり (→ docs/archive.md「大きなアーカイブの一覧」)。
    pub archive_index: Arc<crate::api::archive_index::ArchiveIndexCache>,
    /// ユーザーの行を確かめてから書き換える処理を直列化するための鍵。`users`テーブルへの書き込み全般ではなく、
    /// 確かめてから書くまでの間にほかのリクエストに行を変えられると困る処理が取る。
    /// admin数の不変条件 (→ docs/access.md「admin の最後の1人」) を検査する権限変更・削除、
    /// WebLAV を実行しているユーザーかの確かめ (`reject_owner`) や作成 (`ensure_owner_account`) の後に書く処理、
    /// ユーザーの削除と行き違うと外部キーで落ちる書き込み、バックアップを戻す処理がこれに当たる。
    /// 権限変更・削除は「adminの人数を数える→更新する」という2手順で、SQLiteの
    /// DEFERREDトランザクションはSELECT時点では書き込みロックを取らない。この鍵が
    /// 無いと、2人いるadminのうち別々のリクエストがそれぞれ相手を最後の1人と
    /// 誤認したまま両方の降格・削除を許してしまう(admin不在の状態が生まれる)、
    /// あるいは片方がSQLite側の書き込みロック競合で500になる。`contents`とは
    /// 無関係なテーブルのため`contents_write_lock`とは分ける。
    /// ただしコンテンツの側も書き換える処理 (ユーザーの削除で作成者の記録を消す (→ docs/access.md「ユーザーの削除と作成者」)・
    /// バックアップを戻す) は`contents_write_lock`も取る。両方を取るときの順は、この鍵が先。
    pub users_write_lock: Arc<Mutex<()>>,
    /// WebLAV を実行しているユーザーを使うときの設定（docs/access.md「WebLAV を実行しているユーザー」）。
    pub owner: Option<crate::owner::OwnerMode>,
    /// バックアップを作る・戻すときの作業用の置き場 (`AppDirs::backup_work_dir`)。
    pub backup_work_dir: PathBuf,
    /// 受け取って、戻すのを待っているバックアップ (→ `api::backup`)。
    pub restore_staging: Arc<crate::api::backup::RestoreStaging>,
    /// サーバーの PC にフォルダー選択の窓を出す手段 (→ `api::roots`、docs/folders.md「選び方」)。
    pub folder_picker: crate::folder_picker::FolderPicker,
    /// 開いている (か、最後に開いた) フォルダー選択の窓の結果 (→ `api::roots::RootPicks`)。
    pub root_picks: Arc<crate::api::roots::RootPicks>,
    /// 待ち受けのポート。管理画面から切り替える (→ `api::server_settings`)。
    pub listen: crate::listen::ListenPort,
    /// 開いている HTML ページの鍵 (→ `api::html_pages`)。
    pub html_page_keys: Arc<crate::api::html_pages::PageKeys>,
}

/// フォルダーごとの鍵。同じフォルダーに同時に置くアップロードが、同じ空きの名前を選ばないよう順に並べる。
///
/// `std::sync::Mutex` を使う。鍵を持つのは `run_blocking` の中で名前を決めて置く間だけで、await しないため。
#[derive(Default)]
pub struct DirLocks {
    dirs: StdMutex<HashMap<PathBuf, Arc<StdMutex<()>>>>,
}

impl DirLocks {
    /// `dir` の鍵。使い終わった (ほかに持つ人のいない) 鍵は、ここで片付ける。
    pub fn get(&self, dir: &std::path::Path) -> Arc<StdMutex<()>> {
        let mut dirs = self.dirs.lock().expect("dir locks poisoned");
        dirs.retain(|_, lock| Arc::strong_count(lock) > 1);
        Arc::clone(dirs.entry(dir.to_path_buf()).or_default())
    }
}

/// 走査中のアーカイブidの集合。
///
/// `contents_write_lock` と分けているのは、走査が数十秒に及びうるためで、
/// その間コンテンツ全体の書き込みを止めるわけにいかない。粒度もアーカイブ単位で
/// よく、別のアーカイブの走査は並行してよい。
///
/// ADR: 待たせずに 409 を返す。走査は二重クリックで要求されるのが主なので、
/// 待たせて同じ走査をもう一度実行するより、実行中であることを伝える方がよい。
///
/// `tokio::sync::Mutex` ではなく `std::sync::Mutex` を使う。保持するのは集合を
/// 触る一瞬だけで、この鍵を持ったまま await しないため。
#[derive(Default)]
pub struct ArchiveScans {
    running: StdMutex<HashMap<i64, Arc<ScanProgress>>>,
    /// 走査の中止を頼んだ時刻 (UNIX 秒)。自動の再スキャンの見回りが、試したものとして数える
    /// (→ `crate::api::archive::spawn_auto_rescan`)。
    cancelled_at: StdMutex<HashMap<i64, i64>>,
    /// 終わった再スキャンの、要求の番号と結果。アーカイブごとに新しい `FINISHED_LIMIT` 件を持つ。応答を受け取れなかった
    /// 画面が、進み具合の口から受け取る (→ docs/archive.md「スキャン」)。
    finished: StdMutex<HashMap<i64, VecDeque<(i64, crate::api::FinishedRescanResponse)>>>,
    /// 名前だけを索引に足した後、裏で読もうとして読めなかったファイル (→ `crate::api::archive::refresh_changed_dirs`)。
    unreadable_files: StdMutex<HashMap<i64, HashSet<String>>>,
}

/// アーカイブごとに持つ、終わった再スキャンの結果の数。応答の途切れた端末がつながり直すまでに、
/// ほかの端末が再スキャンしても残ればよい。
const FINISHED_LIMIT: usize = 5;

impl ArchiveScans {
    /// 走っている走査が無いか。
    pub fn is_idle(&self) -> bool {
        self.running
            .lock()
            .expect("archive_scans lock poisoned")
            .is_empty()
    }

    /// `id` の排他を誰かが取っているか (走査・場所の変更・削除など)。
    pub fn is_running(&self, id: i64) -> bool {
        self.running
            .lock()
            .expect("archive_scans lock poisoned")
            .contains_key(&id)
    }

    /// `id` の走査を開始する。既に走査中なら `ScanRunning`。
    /// 返り値を保持している間だけ排他が有効で、drop すると解放される。
    pub fn acquire(self: &Arc<Self>, id: i64) -> Result<ArchiveScanGuard, crate::error::AppError> {
        let mut running = self.running.lock().expect("archive_scans lock poisoned");
        if running.contains_key(&id) {
            return Err(crate::error::AppError::ScanRunning);
        }
        let progress = Arc::new(ScanProgress::new());
        running.insert(id, Arc::clone(&progress));
        Ok(ArchiveScanGuard {
            scans: Arc::clone(self),
            id,
            progress,
        })
    }

    /// `id` の走査に中止を頼む。走査のスレッドが次に見たところで止まる。
    /// 進み具合を出していない排他 (場所の変更・削除など) は止めない。止めると保存が抜けるため。
    pub fn cancel(&self, id: i64) {
        let running = self.running.lock().expect("archive_scans lock poisoned");
        if let Some(progress) = running.get(&id)
            && progress.phase.load(Ordering::Relaxed) != PHASE_NONE
        {
            progress.cancelled.store(true, Ordering::Relaxed);
            self.cancelled_at
                .lock()
                .expect("archive_scans lock poisoned")
                .insert(id, crate::auth::unix_now());
        }
    }

    /// 中止を頼んだ時刻・終わった再スキャンの結果・読めなかったファイルのうち、`keep` が真のアーカイブの分だけを残す。自動の再スキャンの見回りが、
    /// 消したアーカイブの分を捨てて、記録が増え続けないようにするのに使う。
    pub fn retain_records(&self, keep: impl Fn(i64) -> bool) {
        self.cancelled_at
            .lock()
            .expect("archive_scans lock poisoned")
            .retain(|id, _| keep(*id));
        self.finished
            .lock()
            .expect("archive_scans lock poisoned")
            .retain(|id, _| keep(*id));
        self.unreadable_files
            .lock()
            .expect("archive_scans lock poisoned")
            .retain(|id, _| keep(*id));
    }

    /// 裏で読もうとして読めなかった `id` のファイルを覚える。
    pub fn add_unreadable_files(&self, id: i64, rel_paths: impl IntoIterator<Item = String>) {
        self.unreadable_files
            .lock()
            .expect("archive_scans lock poisoned")
            .entry(id)
            .or_default()
            .extend(rel_paths);
    }

    /// `id` の、裏で読もうとして読めなかったファイル。
    pub fn unreadable_files(&self, id: i64) -> HashSet<String> {
        self.unreadable_files
            .lock()
            .expect("archive_scans lock poisoned")
            .get(&id)
            .cloned()
            .unwrap_or_default()
    }

    /// `id` の再スキャンの結果を覚える。排他を外す前に呼ぶ。後にすると、走っていないのに結果も無い間ができ、
    /// 応答を待っていた画面が失敗と読むため。
    pub fn finish(&self, id: i64, request_id: i64, result: crate::api::FinishedRescanResponse) {
        let mut finished = self.finished.lock().expect("archive_scans lock poisoned");
        let results = finished.entry(id).or_default();
        results.push_back((request_id, result));
        if results.len() > FINISHED_LIMIT {
            results.pop_front();
        }
    }

    /// `id` の、`request_id` を付けて頼まれた再スキャンの結果。
    pub fn finished(&self, id: i64, request_id: i64) -> Option<crate::api::FinishedRescanResponse> {
        let finished = self.finished.lock().expect("archive_scans lock poisoned");
        let (_, result) = finished
            .get(&id)?
            .iter()
            .find(|(finished_id, _)| *finished_id == request_id)?;
        Some(result.clone())
    }

    /// `id` の走査の中止を最後に頼んだ時刻 (UNIX 秒)。
    pub fn cancelled_at(&self, id: i64) -> Option<i64> {
        self.cancelled_at
            .lock()
            .expect("archive_scans lock poisoned")
            .get(&id)
            .copied()
    }

    /// `id` の走査の進み具合。走査していなければ `None`。
    pub fn progress(&self, id: i64) -> Option<ScanProgressSnapshot> {
        let running = self.running.lock().expect("archive_scans lock poisoned");
        running.get(&id)?.snapshot()
    }
}

/// 走査の進み具合 (→ docs/archive.md「スキャン」)。走査のスレッドが書き、進み具合の口が読む。
///
/// 排他は場所の変更・削除も取るので、走査が段階を書くまでは「走査していない」と同じに見せる。
pub struct ScanProgress {
    phase: AtomicU8,
    done: AtomicU64,
    total: AtomicU64,
    cancelled: AtomicBool,
    /// 排他を取った時刻。経過時間をサーバーで数えるのは、画面を開き直しても続きから出せるようにするため。
    started: Instant,
}

/// 走査の段階。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanPhase {
    /// フォルダーの中を辿って、ファイルを集めている。件数は分からない。
    Listing,
    /// 集めたファイルを1つずつ見て、プレビューの情報を読んでいる。
    Reading,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanProgressSnapshot {
    pub phase: ScanPhase,
    pub done: u64,
    pub total: u64,
    pub elapsed: Duration,
}

const PHASE_NONE: u8 = 0;
const PHASE_LISTING: u8 = 1;
const PHASE_READING: u8 = 2;

impl ScanProgress {
    fn new() -> Self {
        Self {
            phase: AtomicU8::new(PHASE_NONE),
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
            cancelled: AtomicBool::new(false),
            started: Instant::now(),
        }
    }

    pub fn start_listing(&self) {
        self.phase.store(PHASE_LISTING, Ordering::Relaxed);
    }

    pub fn start_reading(&self, total: u64) {
        self.done.store(0, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
        self.phase.store(PHASE_READING, Ordering::Relaxed);
    }

    pub fn advance(&self) {
        self.done.fetch_add(1, Ordering::Relaxed);
    }

    /// 中止を頼まれたか。走査のスレッドが、ファイルを1つ見るごとに確かめる。
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    fn snapshot(&self) -> Option<ScanProgressSnapshot> {
        let phase = match self.phase.load(Ordering::Relaxed) {
            PHASE_NONE => return None,
            PHASE_LISTING => ScanPhase::Listing,
            _ => ScanPhase::Reading,
        };
        Some(ScanProgressSnapshot {
            phase,
            done: self.done.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
            elapsed: self.started.elapsed(),
        })
    }
}

/// `ArchiveScans::acquire` の返り値。drop で解放する。
///
/// 早期 return の多いハンドラで解放を書き漏らさないよう、明示的な解放関数は持たない。
pub struct ArchiveScanGuard {
    scans: Arc<ArchiveScans>,
    id: i64,
    progress: Arc<ScanProgress>,
}

impl ArchiveScanGuard {
    /// 走査の進み具合を書く先。走査のスレッドへ渡せるよう `Arc` で返す。
    pub fn progress(&self) -> Arc<ScanProgress> {
        Arc::clone(&self.progress)
    }
}

impl Drop for ArchiveScanGuard {
    fn drop(&mut self) {
        // 鍵が毒されていても解放は諦めてよい。毒されるのは他スレッドが集合を
        // 触っている最中に panic した場合で、そのプロセスは既に壊れている。
        if let Ok(mut running) = self.scans.running.lock() {
            running.remove(&self.id);
        }
    }
}

/// テストでハンドラや走査を直に呼ぶための状態。置き場は `dir` の下に作る。
#[cfg(test)]
pub(crate) fn test_state(pool: sqlx::SqlitePool, dir: &std::path::Path) -> AppState {
    use std::sync::Arc;
    let dirs = crate::config::AppDirs {
        config_dir: dir.join("config"),
        data_dir: dir.join("data"),
    };
    let config = crate::config::Config::default();
    AppState {
        pool,
        login_rate_limiter: Arc::new(crate::auth::LoginRateLimiter::new(
            5,
            30,
            std::time::Duration::from_secs(60),
        )),
        recovery_rate_limiter: Arc::new(crate::auth::LoginRateLimiter::new(
            5,
            30,
            std::time::Duration::from_secs(60),
        )),
        thumbnails: Arc::new(crate::api::thumbnails::Thumbnails::new(
            dirs.thumbnails_dir(),
        )),
        link_previews: Arc::new(crate::api::link_preview::LinkPreviews::new(
            dirs.link_previews_dir(),
        )),
        own_dirs: dirs.own_dirs(),
        folder_reach: Arc::default(),
        config_path: dirs.config_path(),
        running_settings: crate::api::server_settings::RunningSettings::from_config(&config),
        log: crate::logging::LogControl::current_or_detached(&config, &dirs),
        config_write_lock: Arc::default(),
        contents_write_lock: Arc::default(),
        archive_scans: Arc::default(),
        share_dir_locks: Arc::default(),
        share_jobs: Arc::default(),
        share_zips: Arc::default(),
        share_trash: crate::api::TrashPolicy::Folder(dir.join("trash")),
        archive_index: Arc::default(),
        users_write_lock: Arc::default(),
        owner: None,
        backup_work_dir: dirs.backup_work_dir(),
        restore_staging: Arc::default(),
        listen: crate::listen::ListenPort::detached(
            (std::net::Ipv4Addr::LOCALHOST, config.server.port).into(),
            None,
        ),
        folder_picker: crate::folder_picker::FolderPicker::new(|| Ok(None)),
        root_picks: Arc::default(),
        html_page_keys: Arc::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_progress_is_visible_only_while_a_scan_reports_it() {
        let scans = Arc::new(ArchiveScans::default());
        let guard = scans.acquire(1).expect("走査を始められるはず");
        // 場所の変更・削除も排他を取るので、段階を書くまでは走査していないのと同じに見せる。
        assert_eq!(scans.progress(1), None);

        let progress = guard.progress();
        progress.start_listing();
        assert_eq!(
            scans.progress(1).map(|snapshot| snapshot.phase),
            Some(ScanPhase::Listing)
        );
        progress.start_reading(3);
        progress.advance();
        let snapshot = scans
            .progress(1)
            .expect("読んでいる間は進み具合が見えるはず");
        assert_eq!(
            (snapshot.phase, snapshot.done, snapshot.total),
            (ScanPhase::Reading, 1, 3)
        );

        drop(guard);
        assert_eq!(scans.progress(1), None);
    }

    #[test]
    fn cancel_reaches_only_a_scan_that_reports_progress() {
        let scans = Arc::new(ArchiveScans::default());
        let guard = scans.acquire(1).expect("走査を始められるはず");
        let progress = guard.progress();
        // 場所の変更・削除の排他は止めない。
        scans.cancel(1);
        assert!(!progress.is_cancelled());

        assert_eq!(scans.cancelled_at(1), None);

        progress.start_listing();
        scans.cancel(1);
        assert!(progress.is_cancelled());
        assert!(
            scans.cancelled_at(1).is_some(),
            "中止を頼んだ時刻を覚えるはず"
        );
        scans.retain_records(|id| id != 1);
        assert_eq!(
            scans.cancelled_at(1),
            None,
            "消したアーカイブの記録は捨てるはず"
        );
    }
}
