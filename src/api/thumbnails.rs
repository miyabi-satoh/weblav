//! 画像のプレビュー (→ docs/ui.md「画像のプレビュー」)。
//!
//! - 一覧に出す画像の大きさ (`file_preview`)。ページ内のビューアーが開く前に要る。
//! - 一覧の行に出す縮小画像 (`thumbnail_response`)。作ったものは `Thumbnails::dir` に置いて使い回す。
//!   画像でないファイル (動画・PDF など) は OS に作らせる (`crate::os_thumbnail`)。

use std::cell::Cell;
use std::fs::{File, Metadata};
use std::io::{self, BufRead, BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use image::codecs::jpeg::JpegEncoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use utoipa::ToSchema;

use crate::config::create_owner_only_dir;
use crate::error::{AppError, run_blocking};
use crate::file_ext::has_extension_in;
use crate::os_thumbnail::Failure;

/// プレビューする画像の拡張子。どのブラウザーも表示でき、`image` crate で縮小画像を作れる形式に絞る。
const IMAGE_EXTENSIONS: [&str; 6] = ["jpg", "jpeg", "png", "gif", "webp", "bmp"];

/// 大きさを読むのに渡す先頭のバイト数。
/// FIX: `image` の JPEG デコーダーは生成時に入力を全部読むので、写真の並ぶ一覧で
/// 大きさだけを知りたいときも全体を読んでしまう。先頭だけを渡してヘッダーを読ませる。
/// EXIF (APP1) は 64KB までなので、大きさを持つ SOF はたいていこの中にある。
const HEADER_PREFIX_BYTES: u64 = 256 * 1024;

/// 縮小画像の一辺 (px)。行のアイコン枠 (最大 44px) を、画面密度 3 倍の端末でもぼやけずに埋める。
const THUMBNAIL_SIZE: u32 = 144;

/// 縮小画像の作り方を変えたら上げる。キャッシュのキーに入れ、前の作り方のものを使わない。
const THUMBNAIL_VERSION: u32 = 2;

/// 縮小画像とリンクのカードの画像を作るときに、デコードに使ってよいメモリの上限。
/// 1億画素 (RGBA で 400MB) 級のパノラマなどはプレビューせず、ファイルのアイコンのままにする。
/// 同時に作る数 (`Thumbnails::new` と `link_preview::LinkPreviews::new`) を掛けた分が、
/// サーバーの PC のメモリを圧迫しない大きさにする。
const DECODE_MAX_ALLOC: u64 = 256 * 1024 * 1024;

/// 縮小画像とリンクのカードの画像の JPEG の品質。どちらも小さく出すので、これ以上上げても見た目は変わらずサイズだけ増える。
const THUMBNAIL_JPEG_QUALITY: u8 = 80;

/// 縮小画像の口が作ろうとするファイルか。画像と、OS が縮小画像を作れる種類のファイル。
fn has_thumbnail(file_name: &str) -> bool {
    is_image_file_name(file_name) || crate::os_thumbnail::is_candidate(file_name)
}

/// 一覧の行に縮小画像を出してみるか。画像は大きさを読めたもの (`image`) だけにする。
/// OS が作るものは作ってみるまで分からないので、作れなければ画面がアイコンに戻す。
fn shows_thumbnail(file_name: &str, image: Option<ImageSize>) -> bool {
    image.is_some() || crate::os_thumbnail::is_candidate(file_name)
}

/// ファイル名から、プレビューする画像かを判定する。
pub(super) fn is_image_file_name(name: &str) -> bool {
    has_extension_in(name, &IMAGE_EXTENSIONS)
}

fn is_heif_file_name(name: &str) -> bool {
    has_extension_in(name, &["heic", "heif"])
}

/// 表示するときの画像の縦横 (px)。EXIF の向きを当てた後の値。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
pub(super) struct ImageSize {
    pub(super) width: u32,
    pub(super) height: u32,
}

/// 一覧の行に添える、プレビューのための情報。一覧ごとの型 (アーカイブのアイテム・フォルダーの
/// エントリ・ショートカット) に同じ名前のフィールドで写す。
pub(super) struct FilePreview {
    /// ページ内でプレビューする画像なら、その大きさ。
    pub(super) image: Option<ImageSize>,
    /// テキストのビューアーで見せるファイルか。
    pub(super) is_text: bool,
    /// 行に縮小画像を出してみるか。
    pub(super) thumbnail: bool,
}

/// ファイル `name` (中身は `path`、メタデータは `metadata`) のプレビューの情報。
/// 種類は `name` の拡張子で決める。
/// ブロッキング I/O なので `run_blocking` の中から呼ぶ。
pub(super) fn file_preview(name: &str, path: &Path, metadata: &Metadata) -> FilePreview {
    if super::cloud_files::is_online_only(metadata) {
        return unread_preview();
    }
    let size = metadata.len();
    let image = is_image_file_name(name)
        .then(|| read_image_size(path))
        .flatten();
    preview_from(
        name,
        image,
        super::text_files::is_text_file(name, path, size),
    )
}

/// スキャンで残す、プレビューの情報と写真の撮影日 (EXIF、Unix 秒)。撮影日は日付の軸が使う
/// (→ docs/archive.md「軸の定義」)。大きさと同じ先頭のバイトから読み、ファイルを二度読まない。
/// ブロッキング I/O なので `run_blocking` の中から呼ぶ。
pub(super) fn scan_preview(name: &str, path: &Path, metadata: &Metadata) -> ScannedPreview {
    if super::cloud_files::is_online_only(metadata) {
        return ScannedPreview {
            preview: unread_preview(),
            taken_at: None,
            read_failed: false,
        };
    }
    let failed = Cell::new(false);
    let (image, taken_at) = if is_image_file_name(name) {
        read_image_header(path, &failed)
    } else if is_heif_file_name(name) {
        let taken = open_tracked(path, &failed).and_then(|file| {
            let exif = exif::Reader::new()
                .read_from_container(&mut BufReader::new(file))
                .ok()?;
            // HEIC・HEIF は `DateTime` に落とさない (→ docs/archive.md「軸の定義」の日付)。
            exif_date(&exif, &[exif::Tag::DateTimeOriginal])
        });
        (None, taken)
    } else {
        (None, None)
    };
    let is_text =
        super::text_files::sniff_text_file(name, path, metadata.len()).unwrap_or_else(|_| {
            failed.set(true);
            false
        });
    ScannedPreview {
        preview: preview_from(name, image, is_text),
        taken_at,
        read_failed: failed.get(),
    }
}

/// スキャンで読んだもの。
pub(super) struct ScannedPreview {
    pub(super) preview: FilePreview,
    /// 撮影日 (Unix 秒)。
    pub(super) taken_at: Option<i64>,
    /// ファイルを読む途中で失敗したか (NAS が切れたなど)。読めたが画像やテキストでなかったものとは分ける。
    pub(super) read_failed: bool,
}

/// 読み取りに失敗したことを `failed` に残すファイル。`image`・`exif` のエラーは、壊れた中身と読めなかったことを
/// 見分けにくいので、読む所で見る。
struct TrackedFile<'a> {
    file: File,
    failed: &'a Cell<bool>,
}

impl TrackedFile<'_> {
    fn track<T>(&self, result: io::Result<T>) -> io::Result<T> {
        if result
            .as_ref()
            .is_err_and(|err| err.kind() != io::ErrorKind::Interrupted)
        {
            self.failed.set(true);
        }
        result
    }
}

impl Read for TrackedFile<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let result = self.file.read(buf);
        self.track(result)
    }
}

impl Seek for TrackedFile<'_> {
    // 壊れた中身が指す変な位置への移動も失敗するので、移動の失敗は読めなかったことに数えない。
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.file.seek(pos)
    }
}

/// `path` を開く。開けなければ `failed` に残して `None`。
fn open_tracked<'a>(path: &Path, failed: &'a Cell<bool>) -> Option<TrackedFile<'a>> {
    match File::open(path) {
        Ok(file) => Some(TrackedFile { file, failed }),
        Err(_) => {
            failed.set(true);
            None
        }
    }
}

/// 中身が手元に無いファイル (OneDrive の「オンラインのみ」など) のプレビューの情報。読むとダウンロードが
/// 始まるので、中身は読まず、大きさの分からない画像・テキストでないファイルとして扱う。
/// 縮小画像も無いものとする。作る側 (`create_and_store`) が中身の無いファイルを読まないので、ありと返すと、
/// 開くたびに作れない縮小画像を頼ませるため。メタデータを読めなかったファイルも、中身を読まずにこれで扱う。
pub(super) fn unread_preview() -> FilePreview {
    FilePreview {
        image: None,
        is_text: false,
        thumbnail: false,
    }
}

/// 読んだ値 (スキャンで残しておいたものを含む) から、プレビューの情報を組み立てる。ファイルは開かない。
pub(super) fn preview_from(name: &str, image: Option<ImageSize>, is_text: bool) -> FilePreview {
    FilePreview {
        image,
        is_text,
        thumbnail: shows_thumbnail(name, image),
    }
}

/// `path` の画像の、表示するときの大きさ。読めないファイルは `None`。
/// 拡張子は見ないので、呼び出し側が名前で画像かを判定してから呼ぶ。
fn read_image_size(path: &Path) -> Option<ImageSize> {
    read_image_header(path, &Cell::new(false)).0
}

/// `path` の画像の大きさと撮影日。読めないものは `None`。読み取りの失敗は `failed` に残す。
fn read_image_header(path: &Path, failed: &Cell<bool>) -> (Option<ImageSize>, Option<i64>) {
    let mut prefix = Vec::new();
    let read = open_tracked(path, failed)
        .and_then(|file| file.take(HEADER_PREFIX_BYTES).read_to_end(&mut prefix).ok());
    if read.is_none() {
        return (None, None);
    }
    let truncated = prefix.len() as u64 == HEADER_PREFIX_BYTES;
    let taken_at = taken_at_from_exif(&prefix);
    let size = size_from_reader(Cursor::new(prefix)).or_else(|| {
        // 先頭だけでは読めない形式 (EXIF がファイルの後ろにある WebP など) は全体を読む。
        truncated
            .then(|| size_from_reader(BufReader::new(open_tracked(path, failed)?)))
            .flatten()
    });
    (size, taken_at)
}

/// EXIF の撮影日時 (`DateTimeOriginal`、無ければ `DateTime`) を Unix 秒で。
/// EXIF の日時は時差を持たないので、書かれた年月日と時刻をそのまま UTC として数える。
/// 日付の軸は年と月だけを取り出すので、カメラに合わせた日付のまま分けられる。
fn taken_at_from_exif(prefix: &[u8]) -> Option<i64> {
    let exif = exif::Reader::new()
        .read_from_container(&mut Cursor::new(prefix))
        .ok()?;
    exif_date(&exif, &[exif::Tag::DateTimeOriginal, exif::Tag::DateTime])
}

fn exif_date(exif: &exif::Exif, tags: &[exif::Tag]) -> Option<i64> {
    tags.iter().find_map(|tag| {
        let field = exif.get_field(*tag, exif::In::PRIMARY)?;
        let exif::Value::Ascii(ref values) = field.value else {
            return None;
        };
        let value = exif::DateTime::from_ascii(values.first()?).ok()?;
        let date = time::Date::from_calendar_date(
            i32::from(value.year),
            time::Month::try_from(value.month).ok()?,
            value.day,
        )
        .ok()?;
        let at = date
            .with_hms(value.hour, value.minute, value.second)
            .ok()?
            .assume_utc();
        Some(at.unix_timestamp())
    })
}

fn size_from_reader(reader: impl BufRead + Seek) -> Option<ImageSize> {
    let mut decoder = ImageReader::new(reader)
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let (width, height) = decoder.dimensions();
    let orientation = decoder.orientation().ok()?;
    Some(oriented_size(width, height, orientation))
}

/// ブラウザーは EXIF の向きを当てて表示するので、90度回すものは縦横を入れ替える。
fn oriented_size(width: u32, height: u32, orientation: Orientation) -> ImageSize {
    match orientation {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => ImageSize {
            width: height,
            height: width,
        },
        Orientation::NoTransforms
        | Orientation::Rotate180
        | Orientation::FlipHorizontal
        | Orientation::FlipVertical => ImageSize { width, height },
    }
}

/// この日数より使われていない縮小画像を消す。Jellyfin・Plex の画像のキャッシュの既定と同じ長さ。
/// 元のファイルが変わると古いキーのものは二度と使われないので、消さないと溜まり続ける。
const UNUSED_RETENTION: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// 使った印 (更新日時) を付け直す間隔。見るたびに書かないため。
/// `UNUSED_RETENTION` よりずっと短いので、使っているものを消すことはない。
const MARK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// 作れなかった印を信じる長さ。過ぎたら、次に見たときに作り直す。後から入れたアプリや OS の更新で、
/// 同じファイルの縮小画像を作れるようになることがあるため。
const UNAVAILABLE_RETRY: Duration = Duration::from_secs(24 * 60 * 60);

/// 使われていない縮小画像を消しに行く間隔。日単位で残す長さを決めているので、1日ごとで足りる。
const SWEEP_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// 縮小画像の置き場と、同時に作る数の上限。
pub struct Thumbnails {
    dir: PathBuf,
    /// デコードは CPU とメモリを大きく使うので、同時に作る数をコアの半分までに絞る。
    /// 教室の端末が一斉に同じフォルダーを開いても、配信や他の操作を止めないため。
    permits: Semaphore,
}

impl Thumbnails {
    /// `dir` の作成は最初に縮小画像を作るときまで遅らせる。
    pub fn new(dir: PathBuf) -> Self {
        let permits = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1));
        Self {
            dir,
            permits: Semaphore::new(permits),
        }
    }
}

/// 縮小画像の形式。透過のある画像を JPEG にすると透過部分が黒く塗られるので PNG にする。
#[derive(Clone, Copy)]
pub(super) enum ThumbnailFormat {
    Jpeg,
    Png,
}

impl ThumbnailFormat {
    pub(super) const ALL: [Self; 2] = [Self::Jpeg, Self::Png];

    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }

    pub(super) fn mime(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
        }
    }
}

/// 置き場から読んだもの。
enum Cached {
    Thumbnail(Vec<u8>, ThumbnailFormat),
    /// 前に作れなかった。一覧を開くたびに作り直そうとして OS を呼ばないよう、作れなかったことも置いておく。
    Unavailable,
}

/// `source` (配信の検証を通した実体のパス) の縮小画像を返す。
/// `file_name` は拡張子の判定に使う。
///
/// 元のファイルが変わるとキーが変わるので、ブラウザーには毎回 ETag で問い合わせさせる。
/// 縮小画像を作れないファイルは 404 にして、画面にはファイルのアイコンを出させる。
pub(super) async fn thumbnail_response(
    thumbnails: &Thumbnails,
    source: PathBuf,
    file_name: &str,
    request_headers: &HeaderMap,
) -> Result<Response, AppError> {
    if !has_thumbnail(file_name) {
        return Err(AppError::NotFound);
    }

    let key = {
        let source = source.clone();
        let file_name = file_name.to_owned();
        run_blocking(move || cache_key(&source, &file_name)).await??
    };
    let etag = HeaderValue::from_str(&format!("\"{key}\""))
        .map_err(|_| AppError::DataIntegrity("thumbnail key is not a valid header value"))?;

    if if_none_match_contains(request_headers, &etag) {
        // ブラウザーは毎回問い合わせ、置き場は読まずに 304 を返すので、ここでも使った印を付ける。
        // 付けないと、毎日見ている縮小画像も消える。
        let dir = thumbnails.dir.clone();
        // 印は付けられなくても 304 は返す (`mark_used` と同じ扱い)。
        if let Err(err) = run_blocking(move || mark_cached(&dir, &key)).await {
            tracing::debug!(error = %crate::error::error_chain(&err), "marking a thumbnail as used failed");
        }
        return Ok(with_cache_headers(
            StatusCode::NOT_MODIFIED.into_response(),
            etag,
        ));
    }

    let cached = {
        let dir = thumbnails.dir.clone();
        let key = key.clone();
        run_blocking(move || read_cached(&dir, &key)).await?
    };
    let thumbnail = match cached {
        Some(Cached::Thumbnail(bytes, format)) => (bytes, format),
        Some(Cached::Unavailable) => return Err(AppError::NotFound),
        None => {
            let _permit = thumbnails
                .permits
                .acquire()
                .await
                .map_err(|_| AppError::DataIntegrity("thumbnail semaphore is closed"))?;
            let dir = thumbnails.dir.clone();
            let file_name = file_name.to_owned();
            // 順番を待つ間に、同じ画像を別のリクエストが作り終えていることがある。
            run_blocking(move || match read_cached(&dir, &key) {
                Some(Cached::Thumbnail(bytes, format)) => Ok(Some((bytes, format))),
                Some(Cached::Unavailable) => Ok(None),
                None => create_and_store(&dir, &key, &source, &file_name),
            })
            .await??
            .ok_or(AppError::NotFound)?
        }
    };

    let (bytes, format) = thumbnail;
    let mut response = bytes.into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(format.mime()),
    );
    Ok(with_cache_headers(response, etag))
}

fn with_cache_headers(mut response: Response, etag: HeaderValue) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::ETAG, etag);
    headers.insert(header::CACHE_CONTROL, super::contents::PRIVATE_REVALIDATE);
    response
}

/// `If-None-Match` は弱い比較で見る (RFC 9110 13.1.2)。途中で `W/` を付けられた値や `*` も一致とする。
fn if_none_match_contains(headers: &HeaderMap, etag: &HeaderValue) -> bool {
    let etag = etag.to_str().unwrap_or_default();
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|tag| tag == "*" || tag.strip_prefix("W/").unwrap_or(tag) == etag)
}

/// 元のファイルの場所・大きさ・更新日時・拡張子と、縮小画像の作り方から決まるキー。
/// どれかが変われば別のキーになるので、古い縮小画像を返さない。
/// 拡張子は `file_name` から取る。縮小画像の作り方 (画像として読むか、OS にどの種類として頼むか) は拡張子で決まるため。
fn cache_key(source: &Path, file_name: &str) -> Result<String, AppError> {
    let metadata = std::fs::metadata(source)?;
    let modified = super::fs::modified_ns(&metadata).unwrap_or(0);
    let extension = crate::file_ext::extension(file_name)
        .unwrap_or_default()
        .to_lowercase();
    let mut hasher = Sha256::new();
    hasher.update(
        format!(
            "{THUMBNAIL_VERSION}\0{THUMBNAIL_SIZE}\0{}\0{}\0{modified}\0{extension}",
            source.to_string_lossy(),
            metadata.len()
        )
        .as_bytes(),
    );
    Ok(super::hex_encode(&hasher.finalize()))
}

/// キーの先頭2文字で分ける。1つのディレクトリに数万のファイルが並ぶのを避けるため。
/// `extension` は縮小画像の形式か、作れなかった印 (`UNAVAILABLE_EXTENSION`)。
fn cache_path(dir: &Path, key: &str, extension: &str) -> PathBuf {
    dir.join(&key[..2]).join(format!("{key}.{extension}"))
}

/// 作れなかった印の拡張子。中身は空。
const UNAVAILABLE_EXTENSION: &str = "none";

/// 縮小画像を読めたら、使った印を付ける。作れなかった印には付けない。更新日時を、試した日時のまま残すため。
fn read_cached(dir: &Path, key: &str) -> Option<Cached> {
    for format in ThumbnailFormat::ALL {
        let path = cache_path(dir, key, format.extension());
        if let Ok(bytes) = std::fs::read(&path) {
            mark_used(&path, SystemTime::now());
            return Some(Cached::Thumbnail(bytes, format));
        }
    }
    let marker = cache_path(dir, key, UNAVAILABLE_EXTENSION);
    let tried = std::fs::metadata(&marker).ok()?.modified().ok()?;
    is_retry_waiting(tried, SystemTime::now()).then_some(Cached::Unavailable)
}

/// 作れなかった印を、まだ信じるか。更新日時が未来 (時計が戻った) のものは、いつ試したか分からないので信じない。
fn is_retry_waiting(tried: SystemTime, now: SystemTime) -> bool {
    now.duration_since(tried)
        .is_ok_and(|age| age < UNAVAILABLE_RETRY)
}

/// 304 を返すときに、置いてある縮小画像に使った印を付ける。
/// 作れなかった印は 404 で返し ETag を渡していないので、304 にはならない。
fn mark_cached(dir: &Path, key: &str) {
    if let Some(path) = ThumbnailFormat::ALL
        .into_iter()
        .map(|format| cache_path(dir, key, format.extension()))
        .find(|path| path.is_file())
    {
        mark_used(&path, SystemTime::now());
    }
}

/// 更新日時を使った印にする。OS の最終アクセス日時は記録しない設定が多いので使わない。
/// 印が `MARK_INTERVAL` より新しければ書かない。付けられなくても配信は続ける。
fn mark_used(path: &Path, now: SystemTime) {
    let result = (|| {
        let modified = std::fs::metadata(path)?.modified()?;
        if needs_mark(modified, now) {
            File::options().write(true).open(path)?.set_modified(now)?;
        }
        Ok::<_, std::io::Error>(())
    })();
    if let Err(err) = result {
        tracing::debug!(path = %path.display(), error = %err, "marking a thumbnail as used failed");
    }
}

/// 更新日時が未来 (時計が戻った) のときは付け直さない。
fn needs_mark(modified: SystemTime, now: SystemTime) -> bool {
    now.duration_since(modified)
        .is_ok_and(|age| age >= MARK_INTERVAL)
}

/// 更新日時が未来 (時計が戻った) のものは、いつ使ったか分からないので消さない。
fn is_unused(modified: SystemTime, now: SystemTime) -> bool {
    now.duration_since(modified)
        .is_ok_and(|age| age > UNUSED_RETENTION)
}

/// `dir` の下の、`UNUSED_RETENTION` より使われていないファイルを消し、消した数を返す。
/// 書きかけの一時ファイル (`.tmp`) と作れなかった印 (`.none`) も、更新日時から同じ日数で消す。
fn sweep_unused(dir: &Path, now: SystemTime) -> std::io::Result<u64> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        // まだ1枚も作っていない。
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(err),
    };
    let mut removed = 0;
    for entry in entries {
        // 1件で止めると、その先の古いものが毎日残る。作っている最中に名前が変わったものなどは飛ばして続ける。
        match sweep_entry(entry, now) {
            Ok(count) => removed += count,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                tracing::warn!(dir = %dir.display(), error = %err, "removing an unused thumbnail failed")
            }
        }
    }
    Ok(removed)
}

fn sweep_entry(entry: std::io::Result<std::fs::DirEntry>, now: SystemTime) -> std::io::Result<u64> {
    let entry = entry?;
    let metadata = entry.metadata()?;
    if metadata.is_dir() {
        return sweep_unused(&entry.path(), now);
    }
    if metadata.is_file() && is_unused(metadata.modified()?, now) {
        std::fs::remove_file(entry.path())?;
        return Ok(1);
    }
    Ok(0)
}

/// 起動したときと1日ごとに、使われていない縮小画像を消す。
pub(crate) fn spawn_sweep(thumbnails: Arc<Thumbnails>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(SWEEP_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            // 1回目はすぐに来るので、起動したときの分になる。
            ticker.tick().await;
            let dir = thumbnails.dir.clone();
            match run_blocking(move || sweep_unused(&dir, SystemTime::now())).await {
                Ok(Ok(0)) => {}
                Ok(Ok(removed)) => tracing::info!(removed, "removed unused thumbnails"),
                Ok(Err(err)) => tracing::warn!(error = %err, "removing unused thumbnails failed"),
                Err(err) => {
                    tracing::warn!(error = %crate::error::error_chain(&err), "removing unused thumbnails failed")
                }
            }
        }
    });
}

/// 縮小画像を作って置く。作れなければ `Ok(None)`。
fn create_and_store(
    dir: &Path,
    key: &str,
    source: &Path,
    file_name: &str,
) -> Result<Option<(Vec<u8>, ThumbnailFormat)>, AppError> {
    // 中身が手元に無いファイルは読まず、作れなかったとも覚えない。手元に戻った後に作れるようにする。
    if std::fs::metadata(source).is_ok_and(|metadata| super::cloud_files::is_online_only(&metadata))
    {
        return Ok(None);
    }
    match create_thumbnail(source, file_name) {
        Ok((bytes, format)) => {
            store(&cache_path(dir, key, format.extension()), key, &bytes)?;
            Ok(Some((bytes, format)))
        }
        Err(Failure::Unavailable) => {
            store(&cache_path(dir, key, UNAVAILABLE_EXTENSION), key, &[])?;
            Ok(None)
        }
        Err(Failure::TimedOut | Failure::Unreadable) => Ok(None),
    }
}

/// `dest` に書く。`key` は書きかけの一時ファイルの名前に使う。リンクのカードの画像の置き場でも使う。
pub(super) fn store(dest: &Path, key: &str, bytes: &[u8]) -> Result<(), AppError> {
    let parent = dest
        .parent()
        .ok_or(AppError::DataIntegrity("thumbnail path has no parent"))?;
    create_owner_only_dir(parent)?;
    // 書きかけのファイルを別のリクエストに読ませないよう、別名で書いてから置き換える。
    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let temp = parent.join(format!(
        "{key}.{}.{}.tmp",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&temp, bytes)?;
    if let Err(err) = std::fs::rename(&temp, dest) {
        let _ = std::fs::remove_file(&temp);
        // 同じキーを別のリクエストが先に置き終えていれば、中身は同じなのでそれで足りる。
        if !dest.is_file() {
            return Err(err.into());
        }
    }
    Ok(())
}

/// 正方形に切り抜いて縮める。行の枠は正方形で、画面側も切り抜いて見せるため。
///
/// 元のファイルを読み切れなかったときは `Unavailable` にしない。作れないものとして覚えると、NAS がつながり直しても
/// アイコンのままになるため。
fn create_thumbnail(source: &Path, file_name: &str) -> Result<(Vec<u8>, ThumbnailFormat), Failure> {
    let (image, anchor) = if is_image_file_name(file_name) {
        (decode_image(source)?, CropAnchor::Center)
    } else {
        // 短い辺が縮小画像の一辺に届くよう、収める四角を広めに頼む (OS は長い辺をこの大きさに収める)。
        // OS は読めなかったことを分けて返さないので、作れなかったときは読めるかを見る。
        let image = crate::os_thumbnail::thumbnail(source, file_name, THUMBNAIL_SIZE * 2).map_err(
            |failure| match failure {
                Failure::Unavailable if !is_readable(source) => Failure::Unreadable,
                failure => failure,
            },
        )?;
        let anchor = if crate::os_thumbnail::is_document(file_name) {
            CropAnchor::Top
        } else {
            CropAnchor::Center
        };
        (image, anchor)
    };

    let thumbnail = fill_square(&image, THUMBNAIL_SIZE, anchor);
    encode(&thumbnail, false).ok_or(Failure::Unavailable)
}

/// 縮めた画像を書き出す。透過があるか `always_png` なら PNG、無ければ JPEG にする。
pub(super) fn encode(image: &DynamicImage, always_png: bool) -> Option<(Vec<u8>, ThumbnailFormat)> {
    let mut bytes = Vec::new();
    if always_png || has_transparency(image) {
        image
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .ok()?;
        Some((bytes, ThumbnailFormat::Png))
    } else {
        JpegEncoder::new_with_quality(&mut bytes, THUMBNAIL_JPEG_QUALITY)
            .encode_image(&image.to_rgb8())
            .ok()?;
        Some((bytes, ThumbnailFormat::Jpeg))
    }
}

/// 透過する画素があるか。
fn has_transparency(image: &DynamicImage) -> bool {
    image.color().has_alpha() && image.to_rgba8().pixels().any(|pixel| pixel[3] < u8::MAX)
}

fn decode_image(source: &Path) -> Result<DynamicImage, Failure> {
    let failed = Cell::new(false);
    open_tracked(source, &failed)
        .and_then(|file| decode(BufReader::new(file)))
        .ok_or_else(|| {
            if failed.get() {
                Failure::Unreadable
            } else {
                Failure::Unavailable
            }
        })
}

fn is_readable(path: &Path) -> bool {
    File::open(path)
        .and_then(|mut file| file.read(&mut [0]))
        .is_ok()
}

/// メモリの上限を付けて読み、写真の向き (Exif) を直す。
pub(super) fn decode(source: impl BufRead + Seek) -> Option<DynamicImage> {
    decode_within(source, DECODE_MAX_ALLOC)
}

fn decode_within(source: impl BufRead + Seek, max_alloc: u64) -> Option<DynamicImage> {
    let mut reader = ImageReader::new(source).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(max_alloc);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    // FIX: `into_decoder` の後の `from_decoder` は、画像全体のバッファーを確保する前に上限を確かめない
    // (確かめるのは `ImageReader::decode` だけ。image 0.25.10)。向きを読むためにこの読み方をしているので、ここで断る。
    if decoder.total_bytes() > max_alloc {
        return None;
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    Some(image)
}

/// 正方形に切り抜くとき、長い辺のどこを残すか。
#[derive(Clone, Copy)]
enum CropAnchor {
    Center,
    /// 縦長なら上を残す。横長は真ん中。
    Top,
}

/// 短い辺を `side` に合わせて縮め、長い辺を `anchor` の位置で切り抜く。
/// 先に縮めてから切り抜くのは、元の大きさのまま切り抜くと写真1枚分の複製が要るため。
/// `side` より小さい画像は拡大しない。
fn fill_square(image: &DynamicImage, side: u32, anchor: CropAnchor) -> DynamicImage {
    let (width, height) = (image.width(), image.height());
    let shorter = width.min(height);
    if shorter == 0 {
        return image.clone();
    }
    let side = side.min(shorter);
    let scale = |length: u32| {
        u32::try_from(u64::from(length) * u64::from(side) / u64::from(shorter))
            .unwrap_or(u32::MAX)
            .max(side)
    };
    let resized = image.thumbnail_exact(scale(width), scale(height));
    let (resized_width, resized_height) = (resized.width(), resized.height());
    let top = match anchor {
        CropAnchor::Center => (resized_height - side) / 2,
        CropAnchor::Top => 0,
    };
    resized.crop_imm((resized_width - side) / 2, top, side, side)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage, Rgba, RgbaImage};

    /// 画像全体が上限を超えるなら、確保する前に断ってアイコンのままにする。
    #[test]
    fn decode_refuses_an_image_larger_than_the_limit() {
        let mut png = Vec::new();
        RgbaImage::new(100, 100)
            .write_to(&mut std::io::Cursor::new(&mut png), ImageFormat::Png)
            .expect("PNG を作れなかった");

        assert!(decode_within(std::io::Cursor::new(&png), 100 * 100 * 4 - 1).is_none());
        assert!(decode_within(std::io::Cursor::new(&png), 100 * 100 * 4).is_some());
    }

    /// 撮影日時 (`DateTimeOriginal`) だけを持つ EXIF の APP1 を付けた、JPEG の頭。
    fn jpeg_head_with_taken_at(taken_at: &str) -> Vec<u8> {
        // TIFF (リトルエンディアン): 頭 8 バイト、IFD0 は Exif IFD への1項目、Exif IFD は撮影日時の1項目。
        let mut tiff = Vec::new();
        tiff.extend_from_slice(b"II*\0");
        tiff.extend_from_slice(&8u32.to_le_bytes());
        // IFD0: 項目1つ (ExifIFDPointer = 0x8769, LONG)、次の IFD は無し。
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x8769u16.to_le_bytes());
        tiff.extend_from_slice(&4u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        let exif_ifd_offset = 8 + 2 + 12 + 4;
        tiff.extend_from_slice(&(exif_ifd_offset as u32).to_le_bytes());
        tiff.extend_from_slice(&0u32.to_le_bytes());
        // Exif IFD: 項目1つ (DateTimeOriginal = 0x9003, ASCII, 20 バイト)。値は IFD の後ろに置く。
        let value_offset = exif_ifd_offset + 2 + 12 + 4;
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x9003u16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&20u32.to_le_bytes());
        tiff.extend_from_slice(&(value_offset as u32).to_le_bytes());
        tiff.extend_from_slice(&0u32.to_le_bytes());
        tiff.extend_from_slice(taken_at.as_bytes());
        tiff.push(0);

        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&tiff);
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        jpeg.extend_from_slice(
            &u16::try_from(app1.len() + 2)
                .expect("APP1 が大きすぎる")
                .to_be_bytes(),
        );
        jpeg.extend_from_slice(&app1);
        jpeg
    }

    #[test]
    fn heif_extensions_are_read_for_dates_but_not_previewed_as_images() {
        for name in ["photo.heic", "photo.HEIF"] {
            assert!(is_heif_file_name(name));
            assert!(!is_image_file_name(name));
        }
        assert!(!is_heif_file_name("photo.jpg"));
    }

    #[test]
    fn taken_at_reads_the_exif_shooting_date_as_written() {
        let head = jpeg_head_with_taken_at("2015:07:25 18:30:00");
        // 2015-07-25 18:30:00 を UTC として数えた値。
        assert_eq!(taken_at_from_exif(&head), Some(1_437_849_000));
        assert_eq!(taken_at_from_exif(b"not a jpeg"), None);
    }

    fn temp_dir(name: &str) -> crate::test_support::TempDir {
        crate::test_support::project_temp_dir("thumbnails", name)
    }

    #[test]
    fn if_none_match_contains_uses_weak_comparison() {
        let etag = HeaderValue::from_static("\"abc\"");
        let matches = |value: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static(value));
            if_none_match_contains(&headers, &etag)
        };
        assert!(matches("\"abc\""));
        assert!(matches("W/\"abc\""));
        assert!(matches("\"xyz\", W/\"abc\""));
        assert!(matches("*"));
        assert!(!matches("\"xyz\""));
        assert!(!matches("W/\"xyz\""));
    }

    #[test]
    fn is_image_file_name_matches_known_extensions_case_insensitively() {
        assert!(is_image_file_name("photo.JPG"));
        assert!(is_image_file_name("scan.webp"));
        assert!(!is_image_file_name("notes.pdf"));
        assert!(!is_image_file_name("photo.heic"));
        assert!(!is_image_file_name("jpg"));
    }

    fn preview_of(name: &str, path: &Path) -> FilePreview {
        let metadata = std::fs::metadata(path).expect("failed to stat file");
        file_preview(name, path, &metadata)
    }

    #[test]
    fn file_preview_reads_png_dimensions_and_shows_a_thumbnail() {
        let dir = temp_dir("thumbnails-size");
        let path = dir.join("wide.png");
        RgbImage::new(300, 100)
            .save(&path)
            .expect("failed to write png");
        let preview = preview_of("wide.png", &path);
        assert_eq!(
            preview.image,
            Some(ImageSize {
                width: 300,
                height: 100
            })
        );
        assert!(preview.thumbnail);
        assert!(!preview.is_text);
    }

    #[test]
    fn file_preview_ignores_files_that_are_not_images() {
        let dir = temp_dir("thumbnails-not-image");
        let path = dir.join("broken.jpg");
        std::fs::write(&path, b"not an image").expect("failed to write file");
        let broken = preview_of("broken.jpg", &path);
        assert_eq!(broken.image, None);
        assert!(!broken.thumbnail);
        let pdf = dir.join("doc.pdf");
        std::fs::write(&pdf, b"%PDF-1.4").expect("failed to write file");
        assert_eq!(preview_of("doc.pdf", &pdf).image, None);
    }

    /// OneDrive の「オンラインのみ」のファイルは、一覧のプレビューのために読むと全部ダウンロードされるので読まない。
    #[cfg(windows)]
    #[test]
    fn previews_of_online_only_files_do_not_download_them() {
        let mut png = Vec::new();
        RgbImage::new(300, 100)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("failed to encode png");
        let root = super::super::cloud_files::placeholders::SyncRoot::new(
            "thumbnails-online-only",
            &[
                ("wide.png", &png),
                ("notes.txt", b"hello"),
                ("clip.mp4", &png),
            ],
        );
        let path = |name: &str| root.path().join(name);

        let image = preview_of("wide.png", &path("wide.png"));
        assert_eq!(image.image, None);
        assert!(!image.thumbnail);
        let metadata = std::fs::metadata(path("wide.png")).expect("failed to stat file");
        let scanned = scan_preview("wide.png", &path("wide.png"), &metadata);
        assert_eq!(scanned.preview.image, None);
        assert_eq!(scanned.taken_at, None);
        assert!(!scanned.read_failed);
        assert!(!preview_of("notes.txt", &path("notes.txt")).is_text);
        // 動画などの縮小画像も作らないので、一覧は縮小画像なしと返す (開くたびに作れない縮小画像を頼ませないため)。
        let video = preview_of("clip.mp4", &path("clip.mp4"));
        assert!(!video.thumbnail);
        let _ = crate::os_thumbnail::thumbnail(&path("clip.mp4"), "clip.mp4", 128);
        // 前に手元で読んだ大きさを残すアーカイブは、行から縮小画像を頼むことがある。作らず、作れなかったとも覚えない。
        let cache = temp_dir("thumbnails-online-only-cache");
        let created = create_and_store(&cache, "key", &path("wide.png"), "wide.png")
            .expect("failed to store");
        assert!(created.is_none());
        assert!(!cache_path(&cache, "key", UNAVAILABLE_EXTENSION).exists());

        assert_eq!(root.fetches(), 0, "プレビューのために中身を取りに来た");
    }

    #[test]
    fn oriented_size_swaps_dimensions_for_quarter_turns() {
        assert_eq!(
            oriented_size(400, 300, Orientation::Rotate90),
            ImageSize {
                width: 300,
                height: 400
            }
        );
        assert_eq!(
            oriented_size(400, 300, Orientation::Rotate180),
            ImageSize {
                width: 400,
                height: 300
            }
        );
    }

    #[test]
    fn fill_square_crops_the_center_to_the_requested_side() {
        let mut image = RgbImage::new(600, 200);
        // 中央の 200x200 だけを白くして、切り抜いた結果が中央だけになることを確かめる。
        for x in 200..400 {
            for y in 0..200 {
                image.put_pixel(x, y, Rgb([255, 255, 255]));
            }
        }
        let thumbnail = fill_square(&DynamicImage::ImageRgb8(image), 100, CropAnchor::Center);
        assert_eq!((thumbnail.width(), thumbnail.height()), (100, 100));
        let rgb = thumbnail.to_rgb8();
        assert_eq!(rgb.get_pixel(5, 50), &Rgb([255, 255, 255]));
        assert_eq!(rgb.get_pixel(95, 50), &Rgb([255, 255, 255]));
    }

    #[test]
    fn fill_square_keeps_the_top_of_tall_documents() {
        let mut image = RgbImage::new(200, 600);
        // 上の 200x200 だけを白くして、上を残して切り抜くことを確かめる。
        for x in 0..200 {
            for y in 0..200 {
                image.put_pixel(x, y, Rgb([255, 255, 255]));
            }
        }
        let thumbnail = fill_square(&DynamicImage::ImageRgb8(image), 100, CropAnchor::Top);
        let rgb = thumbnail.to_rgb8();
        assert_eq!(rgb.get_pixel(50, 5), &Rgb([255, 255, 255]));
        assert_eq!(rgb.get_pixel(50, 95), &Rgb([255, 255, 255]));
    }

    #[test]
    fn opaque_rgba_thumbnails_become_jpeg() {
        let dir = temp_dir("thumbnails-opaque-rgba");
        let source = dir.join("opaque-rgba.png");
        RgbaImage::from_pixel(300, 300, Rgba([10, 20, 30, 255]))
            .save(&source)
            .expect("failed to write png");
        let (_, format) =
            create_thumbnail(&source, "opaque-rgba.png").expect("thumbnail of opaque rgba png");
        assert_eq!(format.mime(), "image/jpeg");
    }

    #[test]
    fn fill_square_does_not_upscale_small_images() {
        let thumbnail = fill_square(
            &DynamicImage::ImageRgb8(RgbImage::new(40, 20)),
            144,
            CropAnchor::Center,
        );
        assert_eq!((thumbnail.width(), thumbnail.height()), (20, 20));
    }

    #[test]
    fn create_thumbnail_keeps_transparency_as_png() {
        let dir = temp_dir("thumbnails-alpha");
        let opaque = dir.join("opaque.png");
        RgbImage::new(300, 300)
            .save(&opaque)
            .expect("failed to write png");
        let transparent = dir.join("transparent.png");
        RgbaImage::from_pixel(300, 300, Rgba([0, 0, 0, 0]))
            .save(&transparent)
            .expect("failed to write png");

        let (_, format) = create_thumbnail(&opaque, "opaque.png").expect("thumbnail of opaque png");
        assert_eq!(format.mime(), "image/jpeg");
        let (_, format) = create_thumbnail(&transparent, "transparent.png")
            .expect("thumbnail of transparent png");
        assert_eq!(format.mime(), "image/png");
    }

    #[test]
    fn create_and_store_reuses_the_cached_thumbnail() {
        let dir = temp_dir("thumbnails-cache");
        let source = dir.join("photo.png");
        RgbImage::new(300, 200)
            .save(&source)
            .expect("failed to write png");
        let cache = dir.join("thumbnails");
        let key = cache_key(&source, "photo.png").expect("cache key");

        assert!(read_cached(&cache, &key).is_none());
        let (created, _) = create_and_store(&cache, &key, &source, "photo.png")
            .expect("store thumbnail")
            .expect("source is an image");
        let Some(Cached::Thumbnail(cached, _)) = read_cached(&cache, &key) else {
            panic!("thumbnail should be cached");
        };
        assert_eq!(created, cached);
    }

    #[test]
    fn create_and_store_remembers_files_without_a_thumbnail() {
        let dir = temp_dir("thumbnails-unavailable");
        let source = dir.join("broken.png");
        std::fs::write(&source, b"not a png").expect("failed to write file");
        let cache = dir.join("thumbnails");
        let key = cache_key(&source, "broken.png").expect("cache key");

        let created = create_and_store(&cache, &key, &source, "broken.png").expect("store marker");
        assert!(created.is_none());
        assert!(matches!(
            read_cached(&cache, &key),
            Some(Cached::Unavailable)
        ));
    }

    /// 作れなかったことは、見ても延びず、1日で忘れる。作り直してまた作れなければ、また1日覚える。
    #[test]
    fn unavailable_mark_expires_a_day_after_the_attempt() {
        let dir = temp_dir("thumbnails-unavailable-retry");
        let source = dir.join("broken.png");
        std::fs::write(&source, b"not a png").expect("failed to write file");
        let cache = dir.join("thumbnails");
        let key = cache_key(&source, "broken.png").expect("cache key");
        let marker = cache_path(&cache, &key, UNAVAILABLE_EXTENSION);
        create_and_store(&cache, &key, &source, "broken.png").expect("store marker");

        let tried = SystemTime::now() - DAY / 2;
        set_modified(&marker, tried);
        assert!(matches!(
            read_cached(&cache, &key),
            Some(Cached::Unavailable)
        ));
        assert_eq!(modified(&marker), tried);

        // 時計が戻って未来になった印も、残り続けない。
        for tried in [SystemTime::now() - DAY, SystemTime::now() + DAY] {
            set_modified(&marker, tried);
            assert!(read_cached(&cache, &key).is_none());
        }
        create_and_store(&cache, &key, &source, "broken.png").expect("store marker again");
        assert!(matches!(
            read_cached(&cache, &key),
            Some(Cached::Unavailable)
        ));
    }

    /// 読めなかったファイルは、作れないものとして覚えない。読めるようになったら作れるようにするため。
    #[test]
    fn create_and_store_does_not_remember_unreadable_files() {
        let dir = temp_dir("thumbnails-unreadable");
        let cache = dir.join("thumbnails");
        // 開けても中を読めないものの代わりに、フォルダーを使う (Windows では開くところで断られる)。
        let folder = dir.join("folder.png");
        std::fs::create_dir(&folder).expect("failed to create dir");
        for (key, source) in [("gone", dir.join("gone.png")), ("folder", folder)] {
            let created =
                create_and_store(&cache, key, &source, "photo.png").expect("nothing is stored");
            assert!(created.is_none(), "{key}");
            assert!(read_cached(&cache, key).is_none(), "{key}");
        }
    }

    /// スキャンは、読めなかったことと、読めたが画像やテキストでなかったことを分ける。
    #[test]
    fn scan_preview_tells_a_failed_read_from_a_broken_file() {
        let dir = temp_dir("thumbnails-scan-failed");
        let broken = dir.join("broken.jpg");
        std::fs::write(&broken, b"not an image").expect("failed to write file");
        let metadata = std::fs::metadata(&broken).expect("failed to stat file");
        for name in ["broken.jpg", "broken.heic", "broken.txt"] {
            assert!(
                !scan_preview(name, &broken, &metadata).read_failed,
                "{name}"
            );
            assert!(
                scan_preview(name, &dir.join("gone"), &metadata).read_failed,
                "{name}"
            );
        }
        assert!(!scan_preview("a.mp4", &dir.join("gone"), &metadata).read_failed);
    }

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    fn set_modified(path: &Path, time: SystemTime) {
        File::options()
            .write(true)
            .open(path)
            .expect("failed to open file")
            .set_modified(time)
            .expect("failed to set modified time");
    }

    fn modified(path: &Path) -> SystemTime {
        std::fs::metadata(path)
            .expect("failed to read metadata")
            .modified()
            .expect("failed to read modified time")
    }

    /// ファイルシステムによって更新日時の細かさが違うので、秒の単位で比べる。
    fn assert_near(actual: SystemTime, expected: SystemTime) {
        let diff = actual
            .duration_since(expected)
            .unwrap_or_else(|err| err.duration());
        assert!(diff < Duration::from_secs(2), "{actual:?} != {expected:?}");
    }

    #[test]
    fn sweep_removes_only_files_unused_for_more_than_30_days() {
        let dir = temp_dir("thumbnails-sweep");
        let now = SystemTime::now();
        let sub = dir.join("ab");
        std::fs::create_dir_all(&sub).expect("failed to create dir");
        let files = [
            ("old.jpg", now - 31 * DAY, false),
            ("old.none", now - 31 * DAY, false),
            ("old.1.0.tmp", now - 31 * DAY, false),
            ("recent.png", now - 29 * DAY, true),
            ("future.jpg", now + 10 * DAY, true),
        ];
        for (name, time, _) in files {
            let path = sub.join(name);
            std::fs::write(&path, b"x").expect("failed to write file");
            set_modified(&path, time);
        }

        assert_eq!(sweep_unused(&dir, now).expect("sweep"), 3);
        for (name, _, kept) in files {
            assert_eq!(sub.join(name).exists(), kept, "{name}");
        }
    }

    #[test]
    fn sweep_does_nothing_before_the_first_thumbnail() {
        let dir = temp_dir("thumbnails-sweep-missing");
        assert_eq!(
            sweep_unused(&dir.join("thumbnails"), SystemTime::now()).expect("sweep"),
            0
        );
    }

    #[test]
    fn mark_used_rewrites_the_mark_only_after_a_day() {
        let dir = temp_dir("thumbnails-mark");
        let path = dir.join("photo.jpg");
        std::fs::write(&path, b"x").expect("failed to write file");
        let now = SystemTime::now();

        let recent = now - Duration::from_secs(60 * 60);
        set_modified(&path, recent);
        mark_used(&path, now);
        assert_near(modified(&path), recent);

        set_modified(&path, now - DAY);
        mark_used(&path, now);
        assert_near(modified(&path), now);

        let future = now + DAY;
        set_modified(&path, future);
        mark_used(&path, now);
        assert_near(modified(&path), future);
    }

    #[test]
    fn cache_key_changes_when_the_source_changes() {
        let dir = temp_dir("thumbnails-key");
        let source = dir.join("photo.png");
        RgbImage::new(10, 10)
            .save(&source)
            .expect("failed to write png");
        let before = cache_key(&source, "photo.png").expect("cache key");
        RgbImage::new(20, 10)
            .save(&source)
            .expect("failed to rewrite png");
        assert_ne!(before, cache_key(&source, "photo.png").expect("cache key"));
        assert_ne!(
            cache_key(&source, "photo.png").expect("cache key"),
            cache_key(&source, "photo.heic").expect("cache key")
        );
    }
}
