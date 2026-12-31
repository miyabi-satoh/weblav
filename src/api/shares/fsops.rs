//! 共有の中のファイルを作る・名前を変える・コピー・移動・削除する処理 (ブロッキング)。
//!
//! どれもブロッキングI/Oなので、呼び出し側は `run_blocking` の中で呼ぶこと。
//! パスはどれも、共有の中であることを確かめ済みの実体のパス (→ `paths::resolve_existing`)。
//!
//! シンボリックリンクは辿らない。コピーではリンクを飛ばし、削除ではリンクそのものだけを消す。
//! 共有の中のリンクは一覧にも出さないので (→ `api::hidden`)、リンクの先にある共有の外の
//! ものを、コピー・削除で巻き込まないため。

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::api::error_detail::ValidationDetail;
use crate::error::AppError;

/// 置き先に残しておく空き。ちょうど使い切ると、OS やほかのアプリが書けなくなって止まるため、
/// 置いた後にも 100MB は残るようにする。
const SPACE_RESERVE_BYTES: u64 = 100 * 1024 * 1024;

/// コピーで一度に読み書きする大きさ。大きなファイルでも、中止と進み具合が1秒たたずに効く程度。
const COPY_CHUNK_BYTES: usize = 1024 * 1024;

/// 作業中のコピーの名前の頭。`hidden::WORK_FILE_PREFIX` で始めて、サイトの設定によらず一覧に出さない。
const COPY_TEMP_PREFIX: &str = ".weblav-copy-";

/// 上書きで、置く用意ができたものと、ごみ箱を使えない場所で除けた今あるものの名前の頭。一覧には出ない。
/// 古い作業用の残りの片付け (`remove_stale_temps`) の対象にしない。動かしてきたものや写し終えたファイルは
/// 更新日時が古いので、対象にすると、置くまでの間に同じフォルダーへのアップロードの片付けで消えるため。
const PLACE_TEMP_PREFIX: &str = ".weblav-place-";

/// コピー・移動の進み具合と中止の合図。別のスレッドから読み書きする。
#[derive(Debug, Default)]
pub(super) struct TransferProgress {
    /// 写し終えたバイト数。
    pub(super) bytes: AtomicU64,
    /// 写し終えた・動かし終えたファイルとフォルダーの数。
    pub(super) items: AtomicU64,
    cancelled: AtomicBool,
}

impl TransferProgress {
    pub(super) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub(super) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    fn add_bytes(&self, bytes: u64) {
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
    }

    pub(super) fn add_item(&self) {
        self.items.fetch_add(1, Ordering::Relaxed);
    }
}

/// 置き先に同じ名前があるときの 422。
fn name_taken(name: &str) -> AppError {
    AppError::ValidationDetailed {
        message: "an entry with the same name already exists".to_string(),
        detail: ValidationDetail::EntryNameTaken {
            name: name.to_string(),
        },
    }
}

/// `path` がフォルダーでなければ 404。
///
/// ブロッキングI/Oを行うため、呼び出し側は `run_blocking` の中で呼ぶこと。
pub(super) fn ensure_dir(path: &Path) -> Result<(), AppError> {
    if !path.is_dir() {
        return Err(AppError::NotFound);
    }
    Ok(())
}

/// ファイル操作の失敗を、画面が直し方を伝えられる形にする。
pub(super) fn map_io_error(err: io::Error) -> AppError {
    match err.kind() {
        io::ErrorKind::NotFound => AppError::NotFound,
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            AppError::ShareReadOnly
        }
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => AppError::InsufficientStorage,
        io::ErrorKind::FileTooLarge => AppError::FileTooLargeForDisk,
        io::ErrorKind::ResourceBusy => AppError::EntryInUse,
        _ if is_sharing_violation(&err) => AppError::EntryInUse,
        _ => AppError::Io(err),
    }
}

/// `from` の名前の付け替え (`fs::rename`) の失敗を、`map_io_error` と同じ形にする。
///
/// 共有の書き込み権限は呼び出し元で確認済み。Windows は、中のファイルをほかのアプリが開いているフォルダーの
/// rename を `PermissionDenied` で拒むので、フォルダーのときは使用中として返す
/// (権限の設定を疑わせないため。名前の変更・移動・上書きのどれでも同じ)。
fn map_rename_error(err: io::Error, from: &Path) -> AppError {
    #[cfg(windows)]
    if err.kind() == io::ErrorKind::PermissionDenied && from.is_dir() {
        return AppError::EntryInUse;
    }
    #[cfg(not(windows))]
    let _ = from;
    map_io_error(err)
}

/// 書き終えた作業用のもの `from` に、本来の名前 `to` を付ける。
///
/// Windows は、中のファイルが1つでも開かれていると、フォルダーの rename を `PermissionDenied` で拒む。書いた直後の
/// ファイルはウイルス対策ソフトや検索の索引が短い間だけ開くので、間を置いてやり直す。それでも開かれたままなら使用中とする
/// (自分で書いたものなので、権限が無いわけではない)。
fn rename_written(from: &Path, to: &Path) -> Result<(), AppError> {
    /// やり直すまでの間。合わせて 3 秒ほどで、開いたままにしているアプリならそれ以上待っても変わらない。
    const WAITS_MS: [u64; 6] = [50, 100, 200, 400, 800, 1600];
    let held = |err: &io::Error| {
        cfg!(windows)
            && (err.kind() == io::ErrorKind::PermissionDenied || is_sharing_violation(err))
    };
    for wait in WAITS_MS {
        match fs::rename(from, to) {
            Err(err) if held(&err) => std::thread::sleep(std::time::Duration::from_millis(wait)),
            result => return result.map_err(map_io_error),
        }
    }
    fs::rename(from, to).map_err(|err| {
        if held(&err) {
            AppError::EntryInUse
        } else {
            map_io_error(err)
        }
    })
}

/// Windows で、ほかのアプリが開いているために触れないか。std はこの2つを `ErrorKind` に割り当てていない。
fn is_sharing_violation(err: &io::Error) -> bool {
    /// `ERROR_SHARING_VIOLATION`・`ERROR_LOCK_VIOLATION` (winerror.h)。
    const SHARING_VIOLATIONS: [i32; 2] = [32, 33];
    cfg!(windows)
        && err
            .raw_os_error()
            .is_some_and(|code| SHARING_VIOLATIONS.contains(&code))
}

/// リンクを辿らずに、何かがあるか (壊れたリンクもあるとみなす)。
pub(super) fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// `name` を名前と拡張子に分ける。拡張子は `.` を含む。ドットで始まる名前や拡張子の無い名前は、全部が名前。
fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    }
}

/// `dir` の中で `name` が空いていればそのまま、ふさがっていれば `名前 (1).拡張子` のように番号を付けた最初の空き。
/// フォルダーには拡張子を考えない (`2026.04` が `2026 (1).04` にならないように)。
///
/// 大文字小文字を区別しないファイルシステムでは、ファイルシステムに聞くので、そのとおりに空きを判定する。
pub(super) fn free_name(dir: &Path, name: &str, is_dir: bool) -> String {
    let (stem, extension) = if is_dir {
        (name, "")
    } else {
        split_extension(name)
    };
    let stem = crate::api::validate::first_free_name(stem, |candidate| {
        exists(&dir.join(format!("{candidate}{extension}")))
    });
    format!("{stem}{extension}")
}

/// 先頭のバイトで見分けた画像の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ImageKind {
    Jpeg,
    Png,
    Gif,
    Webp,
    Heic,
    Heif,
    Bmp,
    Tiff,
}

/// 画像の拡張子。拡張子を直すのは、これのどれかが付いているか、拡張子が無いファイルだけ。
/// ほかの拡張子 (`.pdf` など) は、利用者が意図して付けたものとして触らない。
const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "jpe", "png", "gif", "webp", "heic", "heif", "bmp", "tif", "tiff",
];

impl ImageKind {
    fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Gif => "gif",
            Self::Webp => "webp",
            Self::Heic => "heic",
            Self::Heif => "heif",
            Self::Bmp => "bmp",
            Self::Tiff => "tif",
        }
    }

    /// `extension` (小文字) がこの種類に合っているか。
    fn accepts(self, extension: &str) -> bool {
        match self {
            Self::Jpeg => matches!(extension, "jpg" | "jpeg" | "jpe"),
            Self::Heic | Self::Heif => matches!(extension, "heic" | "heif"),
            Self::Tiff => matches!(extension, "tif" | "tiff"),
            _ => extension == self.extension(),
        }
    }
}

/// 先頭のバイトから画像の種類を見分ける。見分けに要るのは先頭の 32 バイトまで。
pub(super) fn sniff_image(head: &[u8]) -> Option<ImageKind> {
    match head {
        [0xFF, 0xD8, 0xFF, ..] => Some(ImageKind::Jpeg),
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, ..] => Some(ImageKind::Png),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(ImageKind::Gif),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(ImageKind::Webp),
        [b'I', b'I', 0x2A, 0x00, ..] | [b'M', b'M', 0x00, 0x2A, ..] => Some(ImageKind::Tiff),
        [_, _, _, _, b'f', b't', b'y', b'p', brand @ ..] if brand.len() >= 4 => match &brand[..4] {
            b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" => Some(ImageKind::Heic),
            b"mif1" | b"msf1" | b"heif" => Some(ImageKind::Heif),
            _ => None,
        },
        // "BM" だけでは文字のファイルと見分けられないので、続く情報の大きさ (DIB ヘッダー) も見る。
        [b'B', b'M', rest @ ..] if rest.len() >= 16 => {
            let dib = u32::from_le_bytes([rest[12], rest[13], rest[14], rest[15]]);
            matches!(dib, 12 | 40 | 52 | 56 | 64 | 108 | 124).then_some(ImageKind::Bmp)
        }
        _ => None,
    }
}

/// 中身が画像なのに拡張子が合っていないとき、直した名前。直さないなら `None`。
///
/// iPhone の写真が JPEG に変換されたのに `.HEIC` のまま届く、拡張子の無い画像が届く、といったときに、
/// 拡張子から種類を決める画面 (プレビュー・縮小画像) で開けるようにするため。
pub(super) fn fixed_extension(name: &str, head: &[u8]) -> Option<String> {
    let kind = sniff_image(head)?;
    let (stem, extension) = split_extension(name);
    if extension.is_empty() {
        return Some(format!("{name}.{}", kind.extension()));
    }
    let extension = extension[1..].to_ascii_lowercase();
    if kind.accepts(&extension) || !IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        return None;
    }
    Some(format!("{stem}.{}", kind.extension()))
}

/// フォルダーを作る。同じ名前があれば 422 (`entryNameTaken`)。
pub(super) fn create_dir_new(path: &Path) -> Result<(), AppError> {
    fs::create_dir(path).map_err(|err| {
        if err.kind() == io::ErrorKind::AlreadyExists {
            name_taken(&file_name(path))
        } else {
            map_io_error(err)
        }
    })
}

pub(super) fn file_name(path: &Path) -> String {
    crate::api::fs::file_name_lossy(path).unwrap_or_default()
}

/// アップロードの途中のファイルの名前の頭。`hidden::WORK_FILE_PREFIX` で始めて、サイトの設定によらず一覧に出さない。
pub(super) const UPLOAD_TEMP_PREFIX: &str = ".weblav-upload-";

/// 作業用のファイルを、途中で止まった残りとみなすまでの時間。今まさに受け取っている大きなファイル
/// (遅い回線で数時間かかりうる) を消さないよう、1日にする。
const STALE_TEMP_AGE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// `dir` 直下の、途中で止まったアップロード・コピーの作業用の残り (古いもの) を消す。
/// 片付けられなくても、一覧には出ない名前なのでそのままにする。
pub(super) fn remove_stale_temps(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with(UPLOAD_TEMP_PREFIX) && !name.starts_with(COPY_TEMP_PREFIX) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > STALE_TEMP_AGE);
        if stale {
            let _ = remove_tree(&entry.path());
        }
    }
}

/// 受け取り終えた作業用のファイル `temp` を、`dir` の中に `name` (ふさがっていれば番号を付けた名前) で置く。
/// 置いた名前を返す。
///
/// 空きを確かめてから置くまでの間に、ほかの人が同じ名前を作っても上書きしないよう、置き先が無いときだけ
/// 成り立つ方法 (ハードリンク) で置く。ハードリンクを作れないファイルシステム (FAT・一部の NAS) では、
/// 確かめてから名前を変える (この間の行き違いだけは残る)。
/// WebLAV の中のアップロードどうしは、呼び出し側がフォルダーごとの鍵で順に置く。
pub(super) fn place_new_file(temp: &Path, dir: &Path, name: &str) -> Result<String, AppError> {
    let mut previous: Option<String> = None;
    loop {
        let candidate = free_name(dir, name, false);
        // 空いていると判定した名前が、置こうとするとふさがっている、が続けて起きたら、判定が当てにならない。
        if previous.as_deref() == Some(candidate.as_str()) {
            return Err(name_taken(&candidate));
        }
        match link_new(temp, &dir.join(&candidate)) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => previous = Some(candidate),
            Err(err) => return Err(map_io_error(err)),
        }
    }
}

/// `temp` を `target` に置く。`target` が既にあれば `AlreadyExists`。
fn link_new(temp: &Path, target: &Path) -> io::Result<()> {
    match fs::hard_link(temp, target) {
        Ok(()) => {
            // 置き終えているので、作業用の名前が残っても失敗にしない (古くなったら片付ける)。
            let _ = fs::remove_file(temp);
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Err(err),
        Err(_) => {
            if exists(target) {
                return Err(io::Error::from(io::ErrorKind::AlreadyExists));
            }
            fs::rename(temp, target)
        }
    }
}

/// `a` と `b` が同じものを指しているか。大文字小文字を区別しないファイルシステムで、
/// `a.txt` を `A.txt` に変えるときは、置き先が「既にある」ように見えるので見分ける。
pub(super) fn same_entry(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (fs::symlink_metadata(a), fs::symlink_metadata(b)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        match (fs::canonicalize(a), fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
    }
}

/// 名前を変える。同じフォルダーに同じ名前があれば 422 (`entryNameTaken`)。大文字小文字だけの変更は通す。
/// 変えた後のパスを返す。
///
/// 確かめてから変えるまでの間に同じ名前が作られると、ファイルなら上書きになりうる
/// (OS の rename は置き先のファイルを置き換えるため)。共有に書ける人どうしの行き違いに限られる。
pub(super) fn rename_entry(from: &Path, new_name: &str) -> Result<PathBuf, AppError> {
    let parent = from.parent().ok_or(AppError::NotFound)?;
    let to = parent.join(new_name);
    if to == from {
        return Ok(to);
    }
    if exists(&to) && !same_entry(from, &to) {
        return Err(name_taken(new_name));
    }
    fs::rename(from, &to).map_err(|err| map_rename_error(err, from))?;
    Ok(to)
}

/// フォルダーをそれ自身やその中へ移動・コピーしようとしていれば 422 (`transferIntoItself`)。
/// どちらも実体のパスであること。
pub(super) fn ensure_not_into_itself(src: &Path, dest_dir: &Path) -> Result<(), AppError> {
    if dest_dir.starts_with(src) {
        return Err(AppError::ValidationDetailed {
            message: "cannot move or copy a folder into itself".to_string(),
            detail: ValidationDetail::TransferIntoItself,
        });
    }
    Ok(())
}

/// 利用者が選んだ `path` の中のファイルの大きさの合計と、ファイル・フォルダーの数 (`path` 自身を含む)。リンクは数えない。
///
/// 権限で読めない所があれば、置き先に書けないとき (`ShareReadOnly`) と分けて、`path` の名前を返す。
/// 読めなかった所そのものの名前は、その利用者に表示していないもの (→ `api::hidden`) かもしれないので返さない。
pub(super) fn tree_size(path: &Path) -> Result<(u64, u64), AppError> {
    let walk_error = |err: walkdir::Error| match io::Error::from(err) {
        err if err.kind() == io::ErrorKind::PermissionDenied => {
            crate::api::fs::unreadable_dir(path)
        }
        err => map_io_error(err),
    };
    let mut bytes = 0;
    let mut items = 0;
    for entry in walkdir::WalkDir::new(path).follow_links(false) {
        let entry = entry.map_err(walk_error)?;
        let file_type = entry.file_type();
        if file_type.is_symlink() {
            continue;
        }
        items += 1;
        if file_type.is_file() {
            bytes += entry.metadata().map_err(walk_error)?.len();
        }
    }
    Ok((bytes, items))
}

/// `dir` に、あと `needed` バイトを置いても余裕が残るか。足りなければ 507。
pub(super) fn ensure_space(dir: &Path, needed: u64) -> Result<(), AppError> {
    let available = fs4::available_space(dir).map_err(map_io_error)?;
    if available < needed.saturating_add(SPACE_RESERVE_BYTES) {
        return Err(AppError::InsufficientStorage);
    }
    Ok(())
}

/// `dir` の中の、一覧に出ない作業用の名前。
fn temp_in(dir: &Path, prefix: &str) -> Result<PathBuf, AppError> {
    Ok(dir.join(format!("{prefix}{}", crate::api::random_hex::<8>()?)))
}

/// 作業用のものを片付ける。片付けに失敗しても、元の失敗の方を返せるよう黙って続ける
/// (一覧には出ない名前なので、利用者の目には触れない)。
fn discard_temp(temp: &Path) {
    if exists(temp) {
        let _ = remove_tree(temp);
    }
}

/// `src` を `dest_dir` の中の作業用の名前に写し、そのパスを返す。中止されたら `None`。
/// 中止と失敗では、写しかけを残さない。
fn copy_to_temp(
    src: &Path,
    dest_dir: &Path,
    progress: &TransferProgress,
) -> Result<Option<PathBuf>, AppError> {
    let temp = temp_in(dest_dir, COPY_TEMP_PREFIX)?;
    let copied = copy_entry(src, &temp, progress);
    if copied.is_ok() && !progress.is_cancelled() {
        return Ok(Some(temp));
    }
    discard_temp(&temp);
    copied.map(|()| None).map_err(map_io_error)
}

/// 置き先に同じ名前があるときの扱い (上書きは `copy_over`・`move_over`)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TakenName {
    /// 422 (`entryNameTaken`) にする。
    Refuse,
    /// 番号を付けた最初の空き (→ `free_name`) にする。
    Number,
}

impl TakenName {
    /// `dest_dir` に置く名前。`Refuse` は `name` のまま (ぶつかるかは置くときに見る)。
    fn resolve(self, dest_dir: &Path, name: &str, is_dir: bool) -> String {
        match self {
            Self::Refuse => name.to_string(),
            Self::Number => free_name(dest_dir, name, is_dir),
        }
    }
}

/// `src` (ファイルかフォルダー) を、`dest_dir` の中に `name` として写す。写した先を返す。中止されたら `None`。
///
/// 一覧に出ない作業用の名前に写してから、最後に名前を付ける。途中で止まったり失敗したりしても、
/// 半端なものが本来の名前で残らないようにするため (作業用のものは消す)。
/// 番号を付ける名前は、写し終えて名前を付けるときに選ぶ。始める前に選ぶと、同じ名前を同時に写したとき、
/// 後に終わったほうが、先に置かれた同じ番号の名前にぶつかって失敗するため。
pub(super) fn copy_tree(
    src: &Path,
    dest_dir: &Path,
    name: &str,
    taken: TakenName,
    progress: &TransferProgress,
) -> Result<Option<PathBuf>, AppError> {
    if taken == TakenName::Refuse && exists(&dest_dir.join(name)) {
        return Err(name_taken(name));
    }
    let is_dir = fs::symlink_metadata(src).map_err(map_io_error)?.is_dir();
    let Some(temp) = copy_to_temp(src, dest_dir, progress)? else {
        return Ok(None);
    };
    let placed = place_copied(&temp, dest_dir, name, is_dir, taken);
    if placed.is_err() {
        discard_temp(&temp);
    }
    placed.map(Some)
}

/// 写し終えた `temp` に、`dest_dir` の中の `name` (`taken` が `Number` なら、今の空き) を付ける。
fn place_copied(
    temp: &Path,
    dest_dir: &Path,
    name: &str,
    is_dir: bool,
    taken: TakenName,
) -> Result<PathBuf, AppError> {
    let name = taken.resolve(dest_dir, name, is_dir);
    let target = dest_dir.join(&name);
    if exists(&target) {
        return Err(name_taken(&name));
    }
    rename_written(temp, &target)?;
    Ok(target)
}

/// 上書きがどこまで進んだか。
#[derive(Debug, Default)]
pub(super) struct OverwriteOutcome {
    /// 今あるものを取り除いた。
    pub(super) target_removed: bool,
    /// 新しいものを置いた。
    pub(super) placed: bool,
}

/// 今ある `target` を除け、用意できた `ready` をその名前にする。`outcome` に結果を残す。
///
/// ごみ箱へ送れる場所では先に送る (置くのに失敗しても、今あるものはごみ箱に残る)。
/// 送れない場所では作業用の名前へ除けてから置き、置けなかったら戻す。完全に消すのは置けた後にする。
/// 送れる場所なのに断られたとき (Windows で、ごみ箱に入らない大きさのものなど) は、完全に消す形に切り替えない。
/// 始める前の確かめで、ごみ箱へ移すと伝えているため。
fn replace_target(
    ready: &Path,
    target: &Path,
    trash: &TrashPolicy,
    outcome: &mut OverwriteOutcome,
) -> Result<(), AppError> {
    if trash.available(target) {
        send_to_trash(&[target.to_path_buf()], trash).map_err(|err| match err {
            AppError::TrashUnavailable => AppError::OverwriteNotTrashed,
            err => err,
        })?;
        outcome.target_removed = true;
        rename_written(ready, target)?;
        outcome.placed = true;
        return Ok(());
    }
    let dest_dir = target.parent().ok_or(AppError::NotFound)?;
    let aside = temp_in(dest_dir, PLACE_TEMP_PREFIX)?;
    fs::rename(target, &aside).map_err(|err| map_rename_error(err, target))?;
    if let Err(err) = rename_written(ready, target) {
        if let Err(restore) = fs::rename(&aside, target) {
            tracing::error!(
                error = %restore,
                kept_at = %aside.display(),
                "an overwritten entry could not be put back after a failed overwrite"
            );
        }
        return Err(err);
    }
    outcome.target_removed = true;
    outcome.placed = true;
    // 置き終えているので、消せなくても失敗にしない (失敗にすると、動かしたものを元へ戻してしまう)。
    if let Err(err) = remove_tree(&aside) {
        tracing::warn!(
            error = %err,
            kept_at = %aside.display(),
            "an overwritten entry could not be removed"
        );
    }
    Ok(())
}

/// `src` を写して、今ある `target` と置き換える。置いたら真、中止されたら偽を返す。
///
/// 写し終えてから `target` を消すので、中止しても写すのに失敗しても `target` は残る。
/// `outcome` は、失敗で返るときも、そこまでにしたことを持っている (DB に映すため)。
pub(super) fn copy_over(
    src: &Path,
    target: &Path,
    progress: &TransferProgress,
    trash: &TrashPolicy,
    outcome: &mut OverwriteOutcome,
) -> Result<bool, AppError> {
    let dest_dir = target.parent().ok_or(AppError::NotFound)?;
    let ready = temp_in(dest_dir, PLACE_TEMP_PREFIX)?;
    let Some(temp) = copy_to_temp(src, dest_dir, progress)? else {
        return Ok(false);
    };
    let placed =
        rename_written(&temp, &ready).and_then(|()| replace_target(&ready, target, trash, outcome));
    if placed.is_err() {
        discard_temp(&temp);
        discard_temp(&ready);
    }
    placed.map(|()| true)
}

/// `src` を動かして、今ある `target` と置き換える。動かし終えたら真、中止されたら偽を返す。
///
/// 同じディスクの中では、先に `src` を作業用の名前に動かす。ほかのアプリが開いていて動かせないものは、
/// `target` に触る前に失敗するため。その後で失敗したら、`src` を元の場所へ戻す。
/// 別のディスクへは、`copy_over` で置き換えてから `src` を消す。
/// `outcome` は `copy_over` と同じ。別のディスクへは、置けたのに `src` を消せなければ、`placed` のまま失敗で返る。
pub(super) fn move_over(
    src: &Path,
    target: &Path,
    progress: &TransferProgress,
    trash: &TrashPolicy,
    outcome: &mut OverwriteOutcome,
) -> Result<bool, AppError> {
    if progress.is_cancelled() {
        return Ok(false);
    }
    let dest_dir = target.parent().ok_or(AppError::NotFound)?;
    let ready = temp_in(dest_dir, PLACE_TEMP_PREFIX)?;
    match fs::rename(src, &ready) {
        Ok(()) => {
            let placed = replace_target(&ready, target, trash, outcome);
            if placed.is_err()
                && let Err(err) = fs::rename(&ready, src)
            {
                tracing::error!(
                    error = %err,
                    kept_at = %ready.display(),
                    "a moved entry could not be put back after a failed overwrite"
                );
            }
            placed?;
            progress.add_item();
            Ok(true)
        }
        Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {
            ensure_movable_across(src, dest_dir)?;
            if !copy_over(src, target, progress, trash, outcome)? {
                return Ok(false);
            }
            remove_source(src)?;
            Ok(true)
        }
        Err(err) => Err(map_rename_error(err, src)),
    }
}

/// `src` を `dest` に写す。リンクとファイル・フォルダー以外のもの (ソケットなど) は飛ばす。
fn copy_entry(src: &Path, dest: &Path, progress: &TransferProgress) -> io::Result<()> {
    if progress.is_cancelled() {
        return Ok(());
    }
    let metadata = fs::symlink_metadata(src)?;
    let file_type = metadata.file_type();
    if file_type.is_dir() {
        fs::create_dir(dest)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_entry(&entry.path(), &dest.join(entry.file_name()), progress)?;
            if progress.is_cancelled() {
                return Ok(());
            }
        }
        #[cfg(target_os = "macos")]
        copy_xattrs(src, dest);
        // 読み取り専用のフォルダーでも中に写せるよう、属性は中身の後に写す。
        ignore_uncopied_permissions(dest, fs::set_permissions(dest, metadata.permissions()));
        progress.add_item();
    } else if file_type.is_file() {
        copy_file(src, dest, &metadata, progress)?;
        progress.add_item();
    }
    Ok(())
}

/// ファイルを少しずつ写す。`fs::copy` は1回で写し切るので、大きなファイルの途中で中止も進み具合も効かないため。
fn copy_file(
    src: &Path,
    dest: &Path,
    metadata: &fs::Metadata,
    progress: &TransferProgress,
) -> io::Result<()> {
    let mut reader = File::open(src)?;
    let mut writer = File::create_new(dest)?;
    let mut buffer = vec![0; COPY_CHUNK_BYTES];
    loop {
        if progress.is_cancelled() {
            return Ok(());
        }
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        writer.write_all(&buffer[..read])?;
        progress.add_bytes(read as u64);
    }
    // 更新日時より先に写す。付加情報の書き込みでも変わるファイルシステムがあるため。
    #[cfg(target_os = "macos")]
    copy_xattrs(src, dest);
    // 更新日時を残す。一覧の「新しい順」が、写した時刻で並び替わらないように。
    if let Ok(modified) = metadata.modified()
        && let Err(err) = writer.set_modified(modified)
    {
        if !times_cannot_be_set(&err) {
            return Err(err);
        }
        tracing::debug!(path = %dest.display(), error = %err, "the modification time was not copied");
    }
    ignore_uncopied_permissions(dest, writer.set_permissions(metadata.permissions()));
    Ok(())
}

/// 権限を写せなくても、コピーは続ける。権限を変えられない置き先 (GNOME のファイルで開いた NAS など) があり、
/// 中身は写し終えているため。
fn ignore_uncopied_permissions(dest: &Path, result: io::Result<()>) {
    if let Err(err) = result {
        tracing::debug!(path = %dest.display(), error = %err, "the permissions were not copied");
    }
}

/// 更新日時を付けられなかった理由が、置き先が対応していないか許していないことか。そのときだけ、日時を写さずに続ける。
///
/// ほかの失敗は見逃さない。書いた中身を後から送る NAS は、空きが足りないことを日時を付けるときに初めて返すことがあり、
/// 見逃すと、別のディスクへの移動で、置けていないのに元を消すため。
fn times_cannot_be_set(err: &io::Error) -> bool {
    if matches!(
        err.kind(),
        io::ErrorKind::Unsupported | io::ErrorKind::PermissionDenied
    ) {
        return true;
    }
    // std が `Unsupported` に割り当てていない番号。macOS では ENOTSUP と EOPNOTSUPP の番号が違う。
    #[cfg(unix)]
    let unsupported = [libc::ENOTSUP, libc::ENOTTY];
    // ERROR_INVALID_FUNCTION・ERROR_NOT_SUPPORTED (winerror.h)。
    #[cfg(windows)]
    let unsupported = [1, 50];
    err.raw_os_error()
        .is_some_and(|code| unsupported.contains(&code))
}

/// Finder のタグやコメントなどの付加情報 (拡張属性) を写す。別のディスクへの移動は写してから元を消すので、
/// 写さないと無くなるため。
///
/// 写せないものは飛ばす。付加情報を持てないディスクや、サンドボックスのアプリには書けない属性
/// (`com.apple.quarantine` など) があり、それだけで中身のコピーを失敗にしないため。
#[cfg(target_os = "macos")]
fn copy_xattrs(src: &Path, dest: &Path) {
    use std::ffi::{CStr, CString};
    use std::os::unix::ffi::OsStrExt;

    let (Ok(src), Ok(dest)) = (
        CString::new(src.as_os_str().as_bytes()),
        CString::new(dest.as_os_str().as_bytes()),
    ) else {
        return;
    };
    // 大きさを聞いてから読む。聞いた後に増えたら読めずに負の値が返り、飛ばすことになる。
    // SAFETY: どの呼び出しも、NUL で終わる文字列と、渡した長さの分だけ書ける領域を渡す。
    let names = unsafe {
        let size = libc::listxattr(src.as_ptr(), std::ptr::null_mut(), 0, libc::XATTR_NOFOLLOW);
        let Ok(size) = usize::try_from(size) else {
            return;
        };
        let mut names = vec![0_u8; size];
        let read = libc::listxattr(
            src.as_ptr(),
            names.as_mut_ptr().cast(),
            names.len(),
            libc::XATTR_NOFOLLOW,
        );
        let Ok(read) = usize::try_from(read) else {
            return;
        };
        names.truncate(read);
        names
    };
    for name in names.split_inclusive(|byte| *byte == 0) {
        let Ok(name) = CStr::from_bytes_with_nul(name) else {
            continue;
        };
        // SAFETY: 上と同じ。
        let copied = unsafe {
            let size = libc::getxattr(
                src.as_ptr(),
                name.as_ptr(),
                std::ptr::null_mut(),
                0,
                0,
                libc::XATTR_NOFOLLOW,
            );
            let Ok(size) = usize::try_from(size) else {
                continue;
            };
            let mut value = vec![0_u8; size];
            let read = libc::getxattr(
                src.as_ptr(),
                name.as_ptr(),
                value.as_mut_ptr().cast(),
                value.len(),
                0,
                libc::XATTR_NOFOLLOW,
            );
            let Ok(read) = usize::try_from(read) else {
                continue;
            };
            libc::setxattr(
                dest.as_ptr(),
                name.as_ptr(),
                value.as_ptr().cast(),
                read,
                0,
                libc::XATTR_NOFOLLOW,
            )
        };
        if copied != 0 {
            tracing::debug!(name = %name.to_string_lossy(), error = %io::Error::last_os_error(), "an extended attribute was not copied");
        }
    }
}

/// 動かした結果。
#[derive(Debug)]
pub(super) struct Moved {
    /// 動かした先。
    pub(super) to: PathBuf,
    /// 別のディスクへ写し終えたが、元を消し切れなかった (→ `remove_source`)。
    pub(super) source_left: bool,
}

/// `src` を `dest_dir` の中に `name` として動かす。中止されたら `None`。
///
/// 同じディスクの中なら名前を付け替えるだけで済む。別のディスクへは、写してから元を消す
/// (写し終えるまでは元を消さないので、途中で止まっても元は残る)。
pub(super) fn move_entry(
    src: &Path,
    dest_dir: &Path,
    name: &str,
    taken: TakenName,
    progress: &TransferProgress,
) -> Result<Option<Moved>, AppError> {
    let is_dir = fs::symlink_metadata(src).map_err(map_io_error)?.is_dir();
    let same_disk_name = taken.resolve(dest_dir, name, is_dir);
    let target = dest_dir.join(&same_disk_name);
    if exists(&target) && !same_entry(src, &target) {
        return Err(name_taken(&same_disk_name));
    }
    match fs::rename(src, &target) {
        Ok(()) => {
            progress.add_item();
            Ok(Some(Moved {
                to: target,
                source_left: false,
            }))
        }
        Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {
            ensure_movable_across(src, dest_dir)?;
            let Some(to) = copy_tree(src, dest_dir, name, taken, progress)? else {
                return Ok(None);
            };
            let source_left = match remove_source(src) {
                Ok(()) => false,
                Err(AppError::MoveSourceLeft) => true,
                Err(err) => return Err(err),
            };
            Ok(Some(Moved { to, source_left }))
        }
        Err(err) => Err(map_rename_error(err, src)),
    }
}

/// 別のディスクへ写す前に、動かせるものかを確かめる。どちらも、同じディスクの中かは名前を付け替えようとして
/// 初めて分かるので、移動はここで見る。
/// - 中にリンク (シンボリックリンク・ジャンクション) があれば `MoveContainsLinks`。写すときはリンクを飛ばすので
///   (→ モジュールの説明)、元を消すとリンクが黙って無くなるため。同じディスクの中なら、リンクごと名前を付け替えるので失わない。
/// - 置き先に `src` の分の空きがあるか (コピーと同じ。→ `ensure_space`)。見ないと、置き先のディスクを空きが 0 になるまで
///   書いてから失敗し、その間 OS や WebLAV 自身の DB も書けなくなる。
fn ensure_movable_across(src: &Path, dest_dir: &Path) -> Result<(), AppError> {
    let mut bytes = 0;
    for entry in walkdir::WalkDir::new(src).follow_links(false) {
        let entry = entry.map_err(|err| map_io_error(io::Error::from(err)))?;
        let file_type = entry.file_type();
        if file_type.is_symlink() {
            return Err(AppError::MoveContainsLinks);
        }
        if file_type.is_file() {
            bytes += entry
                .metadata()
                .map_err(|err| map_io_error(io::Error::from(err)))?
                .len();
        }
    }
    ensure_space(dest_dir, bytes)
}

/// 別のディスクへ写し終えた後に、元を消す。消し切れなければ `MoveSourceLeft` にする。
/// 置き先は完全なので、ふつうの失敗と分けて伝え、やり直しの上書きで完全な写しを壊させないため。
/// 呼び出し側は、置き先の `dest_dir.join(name)` (上書きなら `target`) へ動いたものとして扱う。
///
/// 中止を見ない。置き先はもう完全なので、途中でやめても、元に半端なものが残って2か所に分かれるだけのため。
fn remove_source(src: &Path) -> Result<(), AppError> {
    remove_tree(src).map_err(|err| {
        tracing::warn!(error = %err, source = %src.display(), "moved to another disk, but the source could not be removed completely");
        AppError::MoveSourceLeft
    })
}

/// リンクを辿らずに消す。フォルダーなら中身ごと (`fs::remove_dir_all` は中のリンクを辿らない)。
fn remove_tree(path: &Path) -> io::Result<()> {
    let file_type = fs::symlink_metadata(path)?.file_type();
    if !file_type.is_dir() {
        return remove_non_dir(path, file_type);
    }
    #[cfg(windows)]
    clear_read_only(path)?;
    fs::remove_dir_all(path)
}

/// ファイルかリンクを消す。リンクは、先でなくそのものを消す。
fn remove_non_dir(path: &Path, file_type: fs::FileType) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        // フォルダーを指すリンクとジャンクションは、フォルダーとして消す (中は辿らない)。
        if file_type.is_symlink_dir() {
            return fs::remove_dir(path);
        }
        clear_read_only(path)?;
    }
    #[cfg(not(windows))]
    let _ = file_type;
    fs::remove_file(path)
}

/// `remove_tree` と同じものを、1つ消すごとに `cancelled` を見ながら消す。消し終えたら真、中止で残したら偽を返す。
///
/// `fs::remove_dir_all` は途中で止められないので、中を自分で辿る。代わりに、辿っている間にフォルダーをリンクに
/// 差し替えられたときの守りは、入る直前に種類を見直す所までになる (→ docs/shares.md「確認してから操作するまでの間 (残る隙間)」)。
fn remove_tree_until(path: &Path, cancelled: &mut dyn FnMut() -> bool) -> io::Result<bool> {
    if cancelled() {
        return Ok(false);
    }
    let file_type = fs::symlink_metadata(path)?.file_type();
    if !file_type.is_dir() {
        return remove_non_dir(path, file_type).map(|()| true);
    }
    // 消しながら続きを読むと、読み飛ばすファイルシステムがあるので、先に読み切る。
    for entry in fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()? {
        match remove_child_until(&entry, cancelled) {
            Ok(true) => {}
            Ok(false) => return Ok(false),
            // ほかの人が先に消した。
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    // 空になったフォルダー。Windows では、消したばかりのものを開いているアプリがあると `remove_dir` が失敗するので、
    // やり直しを持つ `remove_dir_all` で消す。
    remove_tree(path).map(|()| true)
}

fn remove_child_until(
    entry: &fs::DirEntry,
    cancelled: &mut dyn FnMut() -> bool,
) -> io::Result<bool> {
    let file_type = entry.file_type()?;
    if file_type.is_dir() {
        return remove_tree_until(&entry.path(), cancelled);
    }
    if cancelled() {
        return Ok(false);
    }
    remove_non_dir(&entry.path(), file_type).map(|()| true)
}

/// `path` とその中の、読み取り専用の属性を外す (リンクは辿らず、触らない)。
/// Windows は読み取り専用のファイルを消さない (`DeleteFileW` が断る)。std の `remove_dir_all` は NTFS では
/// 属性によらず消すが、それができないファイルシステム (exFAT・NAS の共有) では途中で止まるため。
#[cfg(windows)]
fn clear_read_only(path: &Path) -> io::Result<()> {
    for entry in walkdir::WalkDir::new(path).follow_links(false) {
        let entry = entry?;
        if entry.file_type().is_symlink() {
            continue;
        }
        let mut permissions = entry.metadata()?.permissions();
        if permissions.readonly() {
            // Windows では読み取り専用の属性を外すだけ (Unix のように誰でも書けるようにはならない)。
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            fs::set_permissions(entry.path(), permissions)?;
        }
    }
    Ok(())
}

/// 消したものの行き先。動いている WebLAV は OS のごみ箱を使う。
///
/// テストでは、利用者のごみ箱へ本物のファイルを送らないよう、決まったフォルダーへ動かすか、
/// ごみ箱の無い場所として扱う。
#[derive(Debug, Clone)]
pub enum TrashPolicy {
    /// OS のごみ箱。使えるかは場所で決まる (→ `trash_available`)。
    System,
    /// どこでも使えるものとして、このフォルダーへ動かす。テスト用。
    Folder(PathBuf),
    /// どこにも無い。テスト用。
    Unavailable,
    /// 使える場所だが、送ると断られる (Windows で、ごみ箱に入らない大きさのものなど)。テスト用。
    Refusing,
}

impl TrashPolicy {
    /// `path` のある場所で、ごみ箱へ送れるか。ブロッキングI/Oを行うことがある。
    pub(super) fn available(&self, path: &Path) -> bool {
        match self {
            Self::System => trash_available(path),
            Self::Folder(_) | Self::Refusing => true,
            Self::Unavailable => false,
        }
    }

    fn send(&self, paths: &[PathBuf]) -> Result<(), AppError> {
        match self {
            Self::System => send_to_system_trash(paths),
            Self::Folder(dir) => {
                fs::create_dir_all(dir).map_err(map_io_error)?;
                for path in paths {
                    let name = format!("{}-{}", crate::api::random_hex::<8>()?, file_name(path));
                    fs::rename(path, dir.join(name)).map_err(map_io_error)?;
                }
                Ok(())
            }
            Self::Unavailable | Self::Refusing => Err(AppError::TrashUnavailable),
        }
    }
}

/// 完全に消す。消し終えたら真、中止されて残したものがあれば偽を返す。
pub(super) fn delete_permanently(
    path: &Path,
    progress: &TransferProgress,
) -> Result<bool, AppError> {
    remove_tree_until(path, &mut || progress.is_cancelled()).map_err(map_io_error)
}

/// ごみ箱へ送る。ごみ箱を使えない場所なら 409 (`trash_unavailable`)。黙って完全に消さない。
pub(super) fn send_to_trash(paths: &[PathBuf], trash: &TrashPolicy) -> Result<(), AppError> {
    if !paths.iter().all(|path| trash.available(path)) {
        return Err(AppError::TrashUnavailable);
    }
    trash.send(paths)
}

/// macOS は、許可の要らない NSFileManager で送る。Finder に頼む形は、ほかのアプリを操作する許可を求めるダイアログを出す。
/// サーバーとして動く WebLAV では、PC の前に誰もいないことがあるため。
#[cfg(target_os = "macos")]
fn send_to_system_trash(paths: &[PathBuf]) -> Result<(), AppError> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::ptr::NonNull;

    use objc2::rc::autoreleasepool;
    use objc2_foundation::{NSFileManager, NSURL};

    let manager = NSFileManager::defaultManager();
    for path in paths {
        let bytes = CString::new(path.as_os_str().as_bytes())
            .map_err(|err| AppError::Io(io::Error::other(err)))?;
        let is_dir = fs::symlink_metadata(path).map_err(map_io_error)?.is_dir();
        let pointer = NonNull::new(bytes.as_ptr().cast_mut())
            .ok_or_else(|| AppError::Io(io::Error::other("null path")))?;
        // Foundation が中で作る一時的なものを、1つ送るごとに放す。
        // 処理用のスレッドには autorelease pool が無く、囲まないとスレッドが終わるまで溜まるため。
        autoreleasepool(|_| {
            // 文字列からでなくバイト列から作る。文字列からだと、名前の濁点の分け方が変わることがあるため。
            // SAFETY: `pointer` は、呼び出しの間生きている NUL で終わる文字列を指す。
            let url = unsafe {
                NSURL::fileURLWithFileSystemRepresentation_isDirectory_relativeToURL(
                    pointer, is_dir, None,
                )
            };
            manager
                .trashItemAtURL_resultingItemURL_error(&url, None)
                .map_err(|err| macos_trash_error(&err))
        })?;
    }
    Ok(())
}

/// NSFileManager の失敗を、画面が直し方を伝えられる形にする。
#[cfg(target_os = "macos")]
fn macos_trash_error(err: &objc2_foundation::NSError) -> AppError {
    use objc2::Message;
    use objc2_foundation::{NSCocoaErrorDomain, NSPOSIXErrorDomain};

    // SAFETY: どちらも Foundation が持つ定数。
    let (cocoa, posix) = unsafe { (NSCocoaErrorDomain, NSPOSIXErrorDomain) };
    let mut current = Some(err.retain());
    // 外側の番号で決まらなければ、元になった失敗を見る。
    while let Some(err) = current {
        let domain = err.domain();
        let mapped = if *domain == *cocoa {
            cocoa_trash_error(err.code())
        } else if *domain == *posix {
            i32::try_from(err.code())
                .ok()
                .map(|code| map_io_error(io::Error::from_raw_os_error(code)))
        } else {
            None
        };
        match mapped {
            Some(AppError::Io(_)) | None => current = underlying_error(&err),
            Some(mapped) => return mapped,
        }
    }
    AppError::Io(io::Error::other(err.to_string()))
}

#[cfg(target_os = "macos")]
fn underlying_error(
    err: &objc2_foundation::NSError,
) -> Option<objc2::rc::Retained<objc2_foundation::NSError>> {
    // SAFETY: Foundation が持つ定数。
    let key = unsafe { objc2_foundation::NSUnderlyingErrorKey };
    err.userInfo().objectForKey(key)?.downcast().ok()
}

/// `NSCocoaErrorDomain` の番号 (FoundationErrors.h)。見分けないものは `None`。
#[cfg(target_os = "macos")]
fn cocoa_trash_error(code: isize) -> Option<AppError> {
    match code {
        // NSFileNoSuchFileError・NSFileReadNoSuchFileError
        4 | 260 => Some(AppError::NotFound),
        // NSFileLockingError
        255 => Some(AppError::EntryInUse),
        // NSFileWriteNoPermissionError・NSFileWriteVolumeReadOnlyError
        513 | 642 => Some(AppError::ShareReadOnly),
        // NSFileWriteOutOfSpaceError
        640 => Some(AppError::InsufficientStorage),
        // NSFeatureUnsupportedError (ごみ箱を持てないディスク)
        3328 => Some(AppError::TrashUnavailable),
        _ => None,
    }
}

#[cfg(windows)]
fn send_to_system_trash(paths: &[PathBuf]) -> Result<(), AppError> {
    super::recycle_bin::send(paths)
}

/// Linux は、GNOME のファイルや `gio trash` と同じ GLib の実装で送る。送れないものは、消さずに理由を返す。
#[cfg(target_os = "linux")]
fn send_to_system_trash(paths: &[PathBuf]) -> Result<(), AppError> {
    use gtk::gio;
    use gtk::prelude::FileExt;

    for path in paths {
        gio::File::for_path(path)
            .trash(gio::Cancellable::NONE)
            .map_err(|err| gio_trash_error(&err))?;
    }
    Ok(())
}

/// GLib の失敗を、画面が直し方を伝えられる形にする。
///
/// ごみ箱に添える情報 (`.trashinfo`) の書き込みの失敗だけは、`IOErrorEnum` でなく `FileError` で返る。
/// ディスクがいっぱいのときは、ふつうこちらになる。
#[cfg(target_os = "linux")]
fn gio_trash_error(err: &gtk::glib::Error) -> AppError {
    use gtk::gio::IOErrorEnum;
    use gtk::glib::FileError;

    match err.kind::<FileError>() {
        Some(FileError::Nospc) => return AppError::InsufficientStorage,
        Some(FileError::Acces | FileError::Perm | FileError::Rofs) => {
            return AppError::ShareReadOnly;
        }
        // `.trashinfo` を付けると長すぎる名前は、ごみ箱に置けない。
        Some(FileError::Nametoolong) => return AppError::TrashUnavailable,
        _ => {}
    }
    match err.kind::<IOErrorEnum>() {
        Some(IOErrorEnum::NotFound) => AppError::NotFound,
        Some(IOErrorEnum::PermissionDenied | IOErrorEnum::ReadOnly) => AppError::ShareReadOnly,
        Some(IOErrorEnum::NoSpace) => AppError::InsufficientStorage,
        Some(IOErrorEnum::Busy) => AppError::EntryInUse,
        Some(IOErrorEnum::NotSupported | IOErrorEnum::FilenameTooLong) => {
            AppError::TrashUnavailable
        }
        _ => AppError::Io(io::Error::other(err.to_string())),
    }
}

/// `path` のある場所で、ごみ箱へ送れるか。確かに送れると分かる場所だけ真にする。
/// 送れない場所で送ろうとすると、OS によっては黙って完全に消すため (Windows のネットワークのドライブなど)。
///
/// - Windows: この PC に据え付けたドライブ (`DRIVE_FIXED`) なら送れる。USB メモリーや SD カード (`DRIVE_REMOVABLE`)・
///   ネットワーク上の場所 (UNC・ネットワークのドライブ) は、ごみ箱を持たないことがある
/// - macOS: この Mac のディスク (`MNT_LOCAL`) なら送れる
/// - そのほか (Linux など): ホームフォルダーとごみ箱 (`$XDG_DATA_HOME/Trash`) の両方と同じディスクなら送れる。
///   GLib は、ホームと同じディスクのものをごみ箱へ動かし、ごみ箱が別のディスクにあると断るため。ほかのディスクの
///   ごみ箱 (`.Trash-<uid>`) は、作れるか・デスクトップから見えるかがディスクによって違うので使わない
fn trash_available(path: &Path) -> bool {
    platform_trash_available(path)
}

#[cfg(windows)]
fn platform_trash_available(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Prefix};
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows::core::PCWSTR;

    /// `DRIVE_FIXED` (winbase.h)。この定数のためだけに Win32_System_WindowsProgramming を足さない。
    const DRIVE_FIXED: u32 = 3;

    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let drive = match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
        // UNC (`\\server\share`) はネットワーク上。
        _ => return false,
    };
    let root: Vec<u16> = std::ffi::OsStr::new(&format!("{}:\\", drive as char))
        .encode_wide()
        .chain([0])
        .collect();
    let drive_type = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
    drive_type == DRIVE_FIXED
}

#[cfg(target_os = "macos")]
fn platform_trash_available(path: &Path) -> bool {
    crate::api::volume::statfs(path)
        .is_some_and(|stats| stats.f_flags & libc::MNT_LOCAL as u32 != 0)
}

#[cfg(target_os = "linux")]
fn platform_trash_available(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    let Some(home) = std::env::var_os("HOME") else {
        return false;
    };
    let trash = gtk::glib::user_data_dir().join("Trash");
    match (
        fs::metadata(path),
        fs::metadata(home),
        future_device(&trash),
    ) {
        (Ok(path), Ok(home), Some(trash)) => path.dev() == home.dev() && path.dev() == trash,
        _ => false,
    }
}

/// `path` のあるディスク。まだ無ければ、作ったときに置かれるディスク (今ある一番近い親のもの)。
#[cfg(target_os = "linux")]
fn future_device(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;

    path.ancestors()
        .find_map(|dir| fs::metadata(dir).ok())
        .map(|metadata| metadata.dev())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> crate::test_support::TempDir {
        crate::test_support::project_temp_dir("shares-fsops", name)
    }

    /// 作業中のファイルは、サイトの設定によらず隠す頭 (`hidden::WORK_FILE_PREFIX`) で始める。
    /// 外れると、ドット始まりを見せる設定にしたときに作りかけが見える。
    #[test]
    fn work_files_start_with_the_hidden_prefix() {
        use crate::api::hidden::WORK_FILE_PREFIX;
        for prefix in [COPY_TEMP_PREFIX, PLACE_TEMP_PREFIX, UPLOAD_TEMP_PREFIX] {
            assert!(prefix.starts_with(WORK_FILE_PREFIX), "{prefix}");
        }
    }

    #[test]
    fn a_new_file_is_placed_under_a_free_name() {
        let dir = temp_dir("place-new");
        fs::write(dir.join("写真.jpg"), b"old").expect("書けなかった");
        let temp = dir.join(format!("{UPLOAD_TEMP_PREFIX}x.part"));
        fs::write(&temp, b"new").expect("書けなかった");

        let name = place_new_file(&temp, &dir, "写真.jpg").expect("置けるはず");

        assert_eq!(name, "写真 (1).jpg");
        assert_eq!(
            fs::read(dir.join("写真.jpg")).expect("読めなかった"),
            b"old"
        );
        assert_eq!(fs::read(dir.join(&name)).expect("読めなかった"), b"new");
        assert!(!temp.exists(), "作業用のファイルは残さない");
    }

    #[test]
    fn only_old_temps_are_removed() {
        let dir = temp_dir("stale-temps");
        let old = dir.join(format!("{UPLOAD_TEMP_PREFIX}old.part"));
        let fresh = dir.join(format!("{UPLOAD_TEMP_PREFIX}fresh.part"));
        let other = dir.join("memo.txt");
        let placing = dir.join(format!("{PLACE_TEMP_PREFIX}x"));
        for path in [&old, &fresh, &other, &placing] {
            fs::write(path, b"x").expect("書けなかった");
        }
        let two_days_ago =
            std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 24 * 60 * 60);
        File::options()
            .write(true)
            .open(&old)
            .and_then(|file| file.set_modified(two_days_ago))
            .expect("更新日時を変えられなかった");
        fs::write(&other, b"x").expect("書けなかった");
        for path in [&other, &placing] {
            File::options()
                .write(true)
                .open(path)
                .and_then(|file| file.set_modified(two_days_ago))
                .expect("更新日時を変えられなかった");
        }

        remove_stale_temps(&dir);

        assert!(!old.exists());
        assert!(fresh.exists());
        assert!(other.exists(), "作業用でないものは消さない");
        assert!(placing.exists(), "上書きで置く直前のものは消さない");
    }

    #[test]
    fn a_taken_name_gets_the_first_free_number_before_the_extension() {
        let dir = temp_dir("free-name");
        fs::write(dir.join("写真.jpg"), b"").expect("書けなかった");
        fs::write(dir.join("写真 (1).jpg"), b"").expect("書けなかった");
        fs::create_dir(dir.join("2026.04")).expect("作れなかった");
        assert_eq!(free_name(&dir, "写真.jpg", false), "写真 (2).jpg");
        assert_eq!(free_name(&dir, "メモ.txt", false), "メモ.txt");
        assert_eq!(free_name(&dir, "2026.04", true), "2026.04 (1)");
        assert_eq!(free_name(&dir, "a.tar.gz", false), "a.tar.gz");
    }

    #[test]
    fn image_kinds_are_told_from_their_first_bytes() {
        let mut bmp = b"BM".to_vec();
        bmp.extend([0; 12]);
        bmp.extend(40u32.to_le_bytes());
        let cases: &[(&[u8], Option<ImageKind>)] = &[
            (&[0xFF, 0xD8, 0xFF, 0xE0], Some(ImageKind::Jpeg)),
            (b"\x89PNG\r\n\x1a\n", Some(ImageKind::Png)),
            (b"GIF89a", Some(ImageKind::Gif)),
            (b"RIFF\0\0\0\0WEBPVP8 ", Some(ImageKind::Webp)),
            (b"\0\0\0\x18ftypheic", Some(ImageKind::Heic)),
            (b"\0\0\0\x18ftypmif1", Some(ImageKind::Heif)),
            (b"\0\0\0\x18ftypisom", None),
            (b"II*\0", Some(ImageKind::Tiff)),
            (&bmp, Some(ImageKind::Bmp)),
            // "BM" で始まるだけの文字は画像としない。
            (b"BM is not a bitmap header", None),
            (b"%PDF-1.7", None),
        ];
        for (head, kind) in cases {
            assert_eq!(sniff_image(head), *kind, "{head:?}");
        }
    }

    /// 画像の拡張子が中身と食い違うか、拡張子が無いときだけ直す。
    #[test]
    fn only_image_or_missing_extensions_are_fixed() {
        let jpeg = [0xFF, 0xD8, 0xFF, 0xE0];
        assert_eq!(
            fixed_extension("IMG_0001.HEIC", &jpeg).as_deref(),
            Some("IMG_0001.jpg")
        );
        assert_eq!(fixed_extension("写真", &jpeg).as_deref(), Some("写真.jpg"));
        assert_eq!(fixed_extension("写真.JPEG", &jpeg), None);
        assert_eq!(fixed_extension("資料.pdf", &jpeg), None);
        assert_eq!(fixed_extension("メモ.txt", b"plain text"), None);
        assert_eq!(fixed_extension("IMG.heif", b"\0\0\0\x18ftypheic"), None);
        assert_eq!(
            fixed_extension("a.jpg", b"\x89PNG\r\n\x1a\n").as_deref(),
            Some("a.png")
        );
        assert_eq!(fixed_extension("a", b"GIF89a").as_deref(), Some("a.gif"));
        assert_eq!(fixed_extension("a.tiff", b"II*\0"), None);
    }

    #[test]
    fn a_new_folder_does_not_replace_an_existing_one() {
        let dir = temp_dir("create-dir");
        create_dir_new(&dir.join("教材")).expect("作れるはず");
        let err = create_dir_new(&dir.join("教材")).expect_err("同じ名前は作れないはず");
        assert!(matches!(
            err,
            AppError::ValidationDetailed {
                detail: ValidationDetail::EntryNameTaken { ref name },
                ..
            } if name == "教材"
        ));
    }

    #[test]
    fn a_rename_refuses_a_taken_name() {
        let dir = temp_dir("rename");
        fs::write(dir.join("a.txt"), b"a").expect("書けなかった");
        fs::write(dir.join("b.txt"), b"b").expect("書けなかった");
        assert!(rename_entry(&dir.join("a.txt"), "b.txt").is_err());
        assert_eq!(fs::read(dir.join("b.txt")).expect("読めなかった"), b"b");
        let renamed = rename_entry(&dir.join("a.txt"), "c.txt").expect("変えられるはず");
        assert_eq!(renamed, dir.join("c.txt"));
        assert!(!dir.join("a.txt").exists());
        // 大文字小文字だけの変更は通す (区別しないファイルシステムでも)。
        rename_entry(&dir.join("c.txt"), "C.txt").expect("変えられるはず");
        assert!(dir.join("C.txt").exists());
    }

    #[test]
    fn a_folder_is_copied_with_its_contents_and_without_links() {
        let dir = temp_dir("copy");
        let src = dir.join("src");
        fs::create_dir_all(src.join("sub")).expect("作れなかった");
        fs::write(src.join("a.txt"), b"hello").expect("書けなかった");
        fs::write(src.join("sub").join("b.txt"), b"world!").expect("書けなかった");
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc", src.join("link")).expect("リンクを作れなかった");
        let dest = dir.join("dest");
        fs::create_dir(&dest).expect("作れなかった");

        let progress = TransferProgress::default();
        let copied = copy_tree(&src, &dest, "src", TakenName::Refuse, &progress)
            .expect("写せるはず")
            .expect("中止していない");
        assert_eq!(copied, dest.join("src"));
        assert_eq!(
            fs::read(copied.join("a.txt")).expect("読めなかった"),
            b"hello"
        );
        assert_eq!(
            fs::read(copied.join("sub").join("b.txt")).expect("読めなかった"),
            b"world!"
        );
        assert!(!exists(&copied.join("link")));
        assert_eq!(progress.bytes.load(Ordering::Relaxed), 11);
        assert_eq!(progress.items.load(Ordering::Relaxed), 4);
        assert_eq!(tree_size(&src).expect("数えられるはず"), (11, 4));
        // 作業用の名前は残らない。
        assert_eq!(fs::read_dir(&dest).expect("読めなかった").count(), 1);

        assert!(copy_tree(&src, &dest, "src", TakenName::Refuse, &progress).is_err());
    }

    #[test]
    fn tree_size_of_a_missing_entry_is_not_found() {
        let root = temp_dir("tree-size-missing");
        let err =
            tree_size(&root.path().join("missing")).expect_err("無いフォルダーは失敗するはず");
        assert!(matches!(err, AppError::NotFound));
    }

    #[cfg(unix)]
    #[test]
    fn tree_size_names_the_chosen_folder_when_something_inside_cannot_be_read() {
        let root = temp_dir("tree-size-unreadable");
        let locked = root.path().join("教材/locked");
        fs::create_dir_all(&locked).expect("フォルダーを作れなかった");
        let _locked = crate::test_support::Unreadable::new(locked);
        let err =
            tree_size(&root.path().join("教材")).expect_err("読めないフォルダーは失敗するはず");
        assert!(matches!(
            err,
            AppError::ValidationDetailed {
                detail: ValidationDetail::FolderUnreadable { ref name },
                ..
            } if name == "教材"
        ));
    }

    #[test]
    fn a_failed_placement_after_trashing_reports_the_target_removed_but_not_placed() {
        let root = temp_dir("place-fail-trash");
        let dir = root.path();
        let trash_dir = dir.join("trash");
        fs::create_dir(&trash_dir).expect("ごみ箱を作れなかった");
        let target = dir.join("old.txt");
        fs::write(&target, b"old").expect("今あるファイルを作れなかった");
        let mut outcome = OverwriteOutcome::default();

        let result = replace_target(
            &dir.join("missing"),
            &target,
            &TrashPolicy::Folder(trash_dir.clone()),
            &mut outcome,
        );

        assert!(result.is_err());
        assert!(outcome.target_removed);
        assert!(!outcome.placed);
        let trashed = fs::read_dir(&trash_dir)
            .expect("ごみ箱を読めなかった")
            .count();
        assert_eq!(trashed, 1, "ごみ箱に残る");
    }

    #[test]
    fn a_failed_placement_puts_the_old_target_back_where_there_is_no_trash() {
        let root = temp_dir("place-fail");
        let dir = root.path();
        let target = dir.join("old.txt");
        fs::write(&target, b"old").expect("今あるファイルを作れなかった");
        let mut outcome = OverwriteOutcome::default();

        let result = replace_target(
            &dir.join("missing"),
            &target,
            &TrashPolicy::Unavailable,
            &mut outcome,
        );

        assert!(result.is_err());
        assert!(!outcome.target_removed);
        assert_eq!(
            fs::read(&target).expect("今あるファイルが戻っていない"),
            b"old"
        );
    }

    #[test]
    fn a_cancelled_copy_leaves_nothing_behind() {
        let dir = temp_dir("copy-cancel");
        fs::write(dir.join("a.txt"), b"hello").expect("書けなかった");
        let dest = dir.join("dest");
        fs::create_dir(&dest).expect("作れなかった");
        let progress = TransferProgress::default();
        progress.cancel();
        assert!(
            copy_tree(
                &dir.join("a.txt"),
                &dest,
                "a.txt",
                TakenName::Refuse,
                &progress
            )
            .expect("失敗はしない")
            .is_none()
        );
        assert_eq!(fs::read_dir(&dest).expect("読めなかった").count(), 0);
    }

    #[test]
    fn an_entry_is_moved_and_a_folder_cannot_go_into_itself() {
        let dir = temp_dir("move");
        let src = dir.join("教材");
        fs::create_dir_all(src.join("英検")).expect("作れなかった");
        let dest = dir.join("dest");
        fs::create_dir(&dest).expect("作れなかった");

        assert!(matches!(
            ensure_not_into_itself(&src, &src.join("英検")),
            Err(AppError::ValidationDetailed {
                detail: ValidationDetail::TransferIntoItself,
                ..
            })
        ));
        assert!(ensure_not_into_itself(&src, &dest).is_ok());
        let moved = move_entry(
            &src,
            &dest,
            "教材",
            TakenName::Refuse,
            &TransferProgress::default(),
        )
        .expect("動かせるはず")
        .expect("中止していない");
        assert!(moved.to.join("英検").is_dir());
        assert!(!moved.source_left);
        assert!(!src.exists());
    }

    /// 番号を付ける名前は、写し終えて置くときの空きで選ぶ。写している間にほかのコピーが同じ番号の名前を置いても、
    /// ぶつからずに次の番号で置く。
    #[test]
    fn a_numbered_copy_takes_the_name_free_when_it_is_placed() {
        let dir = temp_dir("copy-numbered");
        let dest = dir.join("dest");
        fs::create_dir(&dest).expect("作れなかった");
        fs::write(dest.join("a.txt"), b"old").expect("書けなかった");
        let temp = dest.join(format!("{COPY_TEMP_PREFIX}test"));
        fs::write(&temp, b"new").expect("書けなかった");
        // 始めたときの空きは「a (1).txt」だったが、写している間にほかのコピーが置いた。
        fs::write(dest.join("a (1).txt"), b"other").expect("書けなかった");

        let placed = place_copied(&temp, &dest, "a.txt", false, TakenName::Number)
            .expect("次の番号で置けるはず");

        assert_eq!(placed, dest.join("a (2).txt"));
        assert_eq!(fs::read(&placed).expect("読めなかった"), b"new");
        assert_eq!(
            fs::read(dest.join("a (1).txt")).expect("読めなかった"),
            b"other"
        );
        let refused = place_copied(&placed, &dest, "a.txt", false, TakenName::Refuse);
        assert!(matches!(
            refused,
            Err(AppError::ValidationDetailed {
                detail: ValidationDetail::EntryNameTaken { .. },
                ..
            })
        ));
    }

    /// 別のディスクへ写すときはリンクを飛ばすので、中にリンクのあるものは動かさない。
    #[cfg(unix)]
    #[test]
    fn a_move_across_disks_is_refused_when_links_are_inside() {
        let dir = temp_dir("move-links");
        let src = dir.join("教材");
        fs::create_dir_all(src.join("sub")).expect("作れなかった");
        fs::write(src.join("sub").join("a.txt"), b"a").expect("書けなかった");
        let dest = dir.join("dest");
        fs::create_dir(&dest).expect("作れなかった");
        ensure_movable_across(&src, &dest).expect("リンクが無ければ動かせるはず");

        std::os::unix::fs::symlink("/etc", src.join("sub").join("link"))
            .expect("リンクを作れなかった");

        assert!(matches!(
            ensure_movable_across(&src, &dest),
            Err(AppError::MoveContainsLinks)
        ));
    }

    /// Windows は読み取り専用のファイルを消さないので、属性を外してから消す。
    /// NTFS 以外 (exFAT・NAS の共有) では std の `remove_dir_all` も止まるため。
    #[cfg(windows)]
    #[test]
    fn read_only_entries_are_removed_on_windows() {
        let dir = temp_dir("remove-read-only");
        let folder = dir.join("教材");
        fs::create_dir_all(folder.join("sub")).expect("作れなかった");
        let inner = folder.join("sub").join("a.txt");
        let single = dir.join("b.txt");
        for file in [&inner, &single] {
            fs::write(file, b"a").expect("書けなかった");
            let mut permissions = fs::metadata(file).expect("読めなかった").permissions();
            permissions.set_readonly(true);
            fs::set_permissions(file, permissions).expect("属性を付けられなかった");
        }

        remove_tree(&folder).expect("フォルダーごと消せるはず");
        remove_tree(&single).expect("ファイルを消せるはず");

        assert!(!exists(&folder));
        assert!(!exists(&single));
    }

    /// 写した後に元を消し切れなければ、ふつうの失敗でなく `MoveSourceLeft` にする。
    #[cfg(unix)]
    #[test]
    fn a_source_that_cannot_be_removed_is_reported_as_left() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("move-source-left");
        let src = dir.join("教材");
        let locked = src.join("鍵");
        fs::create_dir_all(&locked).expect("作れなかった");
        fs::write(locked.join("a.txt"), b"a").expect("書けなかった");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555))
            .expect("権限を変えられなかった");

        let result = remove_source(&src);

        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755))
            .expect("権限を戻せなかった");
        assert!(
            matches!(result, Err(AppError::MoveSourceLeft)),
            "{result:?}"
        );
    }

    /// 上書きを試す場所。`a.txt` (新) と、置き先に同じ名前の `dest/a.txt` (旧)。
    fn overwrite_fixture(name: &str) -> (crate::test_support::TempDir, PathBuf, PathBuf) {
        let dir = temp_dir(name);
        let src = dir.join("a.txt");
        fs::write(&src, b"new").expect("書けなかった");
        fs::create_dir(dir.join("dest")).expect("作れなかった");
        let target = dir.join("dest").join("a.txt");
        fs::write(&target, b"old").expect("書けなかった");
        (dir, src, target)
    }

    /// 送ろうとすると失敗するごみ箱。置き場になるはずの所がファイルなので作れない。
    fn broken_trash(dir: &Path) -> TrashPolicy {
        let blocker = dir.join("blocker");
        fs::write(&blocker, b"").expect("書けなかった");
        TrashPolicy::Folder(blocker.join("trash"))
    }

    /// `dest` の中の名前。作業用のものが残っていないことを見る。
    fn names_in_dest(target: &Path) -> Vec<String> {
        fs::read_dir(target.parent().expect("親があるはず"))
            .expect("読めなかった")
            .map(|entry| {
                entry
                    .expect("読めなかった")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    }

    #[test]
    fn an_overwriting_copy_replaces_the_target_and_keeps_the_source() {
        let (_dir, src, target) = overwrite_fixture("copy-over");
        let mut outcome = OverwriteOutcome::default();
        let placed = copy_over(
            &src,
            &target,
            &TransferProgress::default(),
            &TrashPolicy::Unavailable,
            &mut outcome,
        )
        .expect("上書きできるはず");
        assert!(placed);
        assert!(outcome.target_removed);
        assert_eq!(fs::read(&target).expect("読めなかった"), b"new");
        assert!(src.exists());
        assert_eq!(names_in_dest(&target), vec!["a.txt"]);
    }

    #[test]
    fn a_cancelled_overwriting_copy_keeps_the_old_target() {
        let (_dir, src, target) = overwrite_fixture("copy-over-cancel");
        let progress = TransferProgress::default();
        progress.cancel();
        let mut outcome = OverwriteOutcome::default();
        let placed = copy_over(
            &src,
            &target,
            &progress,
            &TrashPolicy::Unavailable,
            &mut outcome,
        )
        .expect("失敗はしない");
        assert!(!placed);
        assert!(!outcome.target_removed);
        assert_eq!(fs::read(&target).expect("読めなかった"), b"old");
        assert_eq!(names_in_dest(&target), vec!["a.txt"]);
    }

    #[test]
    fn a_failed_overwriting_copy_keeps_the_old_target() {
        let (dir, _src, target) = overwrite_fixture("copy-over-fail");
        let mut outcome = OverwriteOutcome::default();
        let result = copy_over(
            &dir.join("無いもの"),
            &target,
            &TransferProgress::default(),
            &TrashPolicy::Unavailable,
            &mut outcome,
        );
        assert!(matches!(result, Err(AppError::NotFound)));
        assert!(!outcome.target_removed);
        assert_eq!(fs::read(&target).expect("読めなかった"), b"old");
        assert_eq!(names_in_dest(&target), vec!["a.txt"]);
    }

    #[test]
    fn a_failed_delete_on_an_overwriting_copy_removes_the_copy() {
        let (dir, src, target) = overwrite_fixture("copy-over-delete-fail");
        let mut outcome = OverwriteOutcome::default();
        copy_over(
            &src,
            &target,
            &TransferProgress::default(),
            &broken_trash(&dir),
            &mut outcome,
        )
        .expect_err("消せないはず");
        assert!(!outcome.target_removed);
        assert_eq!(fs::read(&target).expect("読めなかった"), b"old");
        assert_eq!(names_in_dest(&target), vec!["a.txt"]);
    }

    #[test]
    fn an_overwriting_move_replaces_the_target() {
        let (_dir, src, target) = overwrite_fixture("move-over");
        let mut outcome = OverwriteOutcome::default();
        let moved = move_over(
            &src,
            &target,
            &TransferProgress::default(),
            &TrashPolicy::Unavailable,
            &mut outcome,
        )
        .expect("上書きできるはず");
        assert!(moved);
        assert!(outcome.target_removed);
        assert_eq!(fs::read(&target).expect("読めなかった"), b"new");
        assert!(!src.exists());
        assert_eq!(names_in_dest(&target), vec!["a.txt"]);
    }

    #[test]
    fn a_failed_delete_on_an_overwriting_move_restores_the_source() {
        let (dir, src, target) = overwrite_fixture("move-over-delete-fail");
        let mut outcome = OverwriteOutcome::default();
        move_over(
            &src,
            &target,
            &TransferProgress::default(),
            &broken_trash(&dir),
            &mut outcome,
        )
        .expect_err("消せないはず");
        assert!(!outcome.target_removed);
        assert_eq!(fs::read(&src).expect("読めなかった"), b"new");
        assert_eq!(fs::read(&target).expect("読めなかった"), b"old");
        assert_eq!(names_in_dest(&target), vec!["a.txt"]);
    }

    /// 動かせないものは、置き先に触る前に失敗する。
    #[test]
    fn an_overwriting_move_that_cannot_take_the_source_leaves_the_target() {
        let (dir, _src, target) = overwrite_fixture("move-over-busy");
        let mut outcome = OverwriteOutcome::default();
        move_over(
            &dir.join("無いもの"),
            &target,
            &TransferProgress::default(),
            &TrashPolicy::Unavailable,
            &mut outcome,
        )
        .expect_err("動かせないはず");
        assert!(!outcome.target_removed);
        assert_eq!(fs::read(&target).expect("読めなかった"), b"old");
    }

    #[test]
    fn a_permanent_delete_removes_folders_and_leaves_link_targets() {
        let dir = temp_dir("delete");
        let target = dir.join("target");
        fs::create_dir_all(&target).expect("作れなかった");
        fs::write(target.join("keep.txt"), b"keep").expect("書けなかった");
        let doomed = dir.join("doomed");
        fs::create_dir_all(doomed.join("sub")).expect("作れなかった");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, doomed.join("link")).expect("リンクを作れなかった");
        fs::write(dir.join("a.txt"), b"a").expect("書けなかった");

        for path in [&doomed, &dir.join("a.txt")] {
            let removed =
                delete_permanently(path, &TransferProgress::default()).expect("消せるはず");
            assert!(removed);
            assert!(!exists(path));
        }
        assert!(target.join("keep.txt").exists());
    }

    /// 中止は、フォルダーの中の1つごとに効く。残りは消さない。
    #[test]
    fn a_permanent_delete_stops_inside_a_folder_when_cancelled() {
        let dir = temp_dir("delete-cancel");
        let doomed = dir.join("doomed");
        fs::create_dir_all(doomed.join("sub")).expect("作れなかった");
        let files: Vec<PathBuf> = (0..4)
            .map(|n| doomed.join(format!("{n}.txt")))
            .chain((0..4).map(|n| doomed.join("sub").join(format!("{n}.txt"))))
            .collect();
        for file in &files {
            fs::write(file, b"x").expect("書けなかった");
        }
        let left = || files.iter().filter(|file| file.exists()).count();

        let mut checks = 0;
        let removed = remove_tree_until(&doomed, &mut || {
            checks += 1;
            checks > 4
        })
        .expect("失敗はしない");

        assert!(!removed);
        assert!(left() > 0 && left() < files.len(), "{} 個残った", left());

        let removed = remove_tree_until(&doomed, &mut || false).expect("失敗はしない");
        assert!(removed);
        assert!(!doomed.exists());
    }

    /// ごみ箱を使えない場所では、ごみ箱へ送ろうとしても消さない。
    #[test]
    fn a_trash_delete_is_refused_where_there_is_no_trash() {
        let dir = temp_dir("no-trash");
        fs::write(dir.join("a.txt"), b"a").expect("書けなかった");
        assert!(matches!(
            send_to_trash(&[dir.join("a.txt")], &TrashPolicy::Unavailable),
            Err(AppError::TrashUnavailable)
        ));
        assert!(dir.join("a.txt").exists());
    }

    /// テストのごみ箱は、決まったフォルダーへ動かす。
    #[test]
    fn a_trash_delete_moves_entries_into_the_test_trash() {
        let dir = temp_dir("test-trash");
        fs::create_dir_all(dir.join("doomed")).expect("作れなかった");
        let trash = dir.join("trash");
        send_to_trash(&[dir.join("doomed")], &TrashPolicy::Folder(trash.clone()))
            .expect("送れるはず");
        assert!(!dir.join("doomed").exists());
        assert_eq!(fs::read_dir(&trash).expect("読めなかった").count(), 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_home_folder_has_a_trash() {
        let home = std::env::var_os("HOME").expect("HOME があるはず");
        assert!(trash_available(Path::new(&home)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn glib_errors_are_mapped_to_what_the_screen_can_act_on() {
        use gtk::gio::IOErrorEnum;

        let mapped = |kind| gio_trash_error(&gtk::glib::Error::new(kind, "failed"));
        assert!(matches!(mapped(IOErrorEnum::NotFound), AppError::NotFound));
        for kind in [IOErrorEnum::PermissionDenied, IOErrorEnum::ReadOnly] {
            assert!(matches!(mapped(kind), AppError::ShareReadOnly), "{kind:?}");
        }
        assert!(matches!(
            mapped(IOErrorEnum::NoSpace),
            AppError::InsufficientStorage
        ));
        assert!(matches!(mapped(IOErrorEnum::Busy), AppError::EntryInUse));
        for kind in [IOErrorEnum::NotSupported, IOErrorEnum::FilenameTooLong] {
            assert!(
                matches!(mapped(kind), AppError::TrashUnavailable),
                "{kind:?}"
            );
        }
        assert!(matches!(mapped(IOErrorEnum::Failed), AppError::Io(_)));
    }

    /// `.trashinfo` の書き込みの失敗は、別の種類 (`FileError`) で返る。
    #[cfg(target_os = "linux")]
    #[test]
    fn glib_file_errors_are_mapped_to_what_the_screen_can_act_on() {
        use gtk::glib::FileError;

        let mapped = |kind| gio_trash_error(&gtk::glib::Error::new(kind, "failed"));
        assert!(matches!(
            mapped(FileError::Nospc),
            AppError::InsufficientStorage
        ));
        for kind in [FileError::Acces, FileError::Perm, FileError::Rofs] {
            assert!(matches!(mapped(kind), AppError::ShareReadOnly), "{kind:?}");
        }
        assert!(matches!(
            mapped(FileError::Nametoolong),
            AppError::TrashUnavailable
        ));
        assert!(matches!(mapped(FileError::Failed), AppError::Io(_)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_folder_is_on_the_disk_of_its_nearest_parent() {
        use std::os::unix::fs::MetadataExt;

        let dir = temp_dir("future-device");
        let disk = fs::metadata(&*dir).expect("読めなかった").dev();
        assert_eq!(future_device(&dir.join("まだ無い/Trash")), Some(disk));
        // /proc は、どのディスクとも別のもの。
        assert_ne!(future_device(Path::new("/proc/none/Trash")), Some(disk));
    }

    #[test]
    fn io_errors_become_errors_the_screen_can_explain() {
        let kind = |kind: io::ErrorKind| map_io_error(io::Error::from(kind));
        assert!(matches!(
            kind(io::ErrorKind::PermissionDenied),
            AppError::ShareReadOnly
        ));
        assert!(matches!(
            kind(io::ErrorKind::StorageFull),
            AppError::InsufficientStorage
        ));
        assert!(matches!(
            kind(io::ErrorKind::FileTooLarge),
            AppError::FileTooLargeForDisk
        ));
        assert!(matches!(
            kind(io::ErrorKind::ResourceBusy),
            AppError::EntryInUse
        ));
        assert!(matches!(kind(io::ErrorKind::NotFound), AppError::NotFound));
    }

    /// 日時を写せないことを見逃すのは、対応していないか許していないときだけ。空きの不足などは失敗のままにする。
    #[test]
    fn only_unsupported_or_denied_times_are_ignored() {
        for kind in [io::ErrorKind::Unsupported, io::ErrorKind::PermissionDenied] {
            assert!(times_cannot_be_set(&io::Error::from(kind)), "{kind:?}");
        }
        for kind in [
            io::ErrorKind::StorageFull,
            io::ErrorKind::QuotaExceeded,
            io::ErrorKind::StaleNetworkFileHandle,
            io::ErrorKind::TimedOut,
            io::ErrorKind::InvalidInput,
        ] {
            assert!(!times_cannot_be_set(&io::Error::from(kind)), "{kind:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn unix_codes_for_unsupported_times_are_ignored() {
        for code in [
            libc::EPERM,
            libc::EACCES,
            libc::ENOSYS,
            libc::ENOTSUP,
            libc::EOPNOTSUPP,
            libc::ENOTTY,
        ] {
            let err = io::Error::from_raw_os_error(code);
            assert!(times_cannot_be_set(&err), "{err}");
        }
        for code in [libc::ENOSPC, libc::EDQUOT, libc::EIO] {
            let err = io::Error::from_raw_os_error(code);
            assert!(!times_cannot_be_set(&err), "{err}");
        }
    }

    #[test]
    fn there_is_space_for_nothing_but_not_for_everything() {
        let dir = temp_dir("space");
        ensure_space(&dir, 0).expect("空きはあるはず");
        assert!(matches!(
            ensure_space(&dir, u64::MAX),
            Err(AppError::InsufficientStorage)
        ));
    }
}
