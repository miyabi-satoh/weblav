//! エクスプローラーと同じ Shell の仕組み (`IShellItemImageFactory`) で縮小画像を作る。

use std::ffi::OsString;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use image::{DynamicImage, RgbaImage};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_THUMBNAILONLY,
};
use windows::core::PCWSTR;

use super::{Failure, TIMEOUT};

/// 同時に `GetImage` を待つスレッドの上限。打ち切った後もスレッドは戻るまで残るので、
/// 固まるファイルを見るたびにスレッドが増え続けないよう、残っている数ごと数える。
/// 4 は、固まったスレッドが残っても数本で頭打ちになる大きさ。縮小画像を同時に作る数 (`Thumbnails` の
/// 順番待ち。コアの半分) はこれより多くなりうるので、埋まっているときは空くまで待つ (→ `Slots::acquire`)。
const MAX_RUNNING: usize = 4;

static RUNNING: Slots = Slots::new(MAX_RUNNING);

/// 数の決まった空きを、空くまで待って取る。
struct Slots {
    max: usize,
    running: Mutex<usize>,
    freed: Condvar,
}

impl Slots {
    const fn new(max: usize) -> Self {
        Self {
            max,
            running: Mutex::new(0),
            freed: Condvar::new(),
        }
    }

    /// 空きを `wait` まで待って取る。待っても空かなければ `None`。
    ///
    /// 埋まっていてすぐ断ると、コアの多い PC で一度に並べたタイルの一部が、作れるのに縮小画像を出さないため待つ。
    /// 埋まったままなのは固まったスレッドが残っているときで、そのときは待ち切って断る。
    fn acquire(&'static self, wait: Duration) -> Option<Running> {
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut running, _) = self
            .freed
            .wait_timeout_while(running, wait, |running| *running >= self.max)
            .unwrap_or_else(PoisonError::into_inner);
        if *running >= self.max {
            return None;
        }
        *running += 1;
        Some(Running(self))
    }
}

/// `Slots` から取った1つ分。スレッドが戻るときに手放す。
struct Running(&'static Slots);

impl Drop for Running {
    fn drop(&mut self) {
        let mut running = self
            .0
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *running -= 1;
        self.0.freed.notify_one();
    }
}

/// Shell は `path` の拡張子で縮小画像を作るアプリを選ぶ。
pub(super) fn thumbnail(path: &Path, size: u32) -> Result<DynamicImage, Failure> {
    // 待っても埋まっているのは固まったスレッドが残っているときなので、作れなかったとは決めず、次に見たときに頼み直す。
    let running = RUNNING.acquire(TIMEOUT).ok_or(Failure::TimedOut)?;
    let target = path.to_path_buf();

    // `GetImage` は待つ長さを指定できず、縮小画像を作るアプリが固まると戻らない。
    // 別のスレッドで呼んで待つ長さを区切る。固まったスレッドは、戻ったときに片付く。
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _running = running;
        let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let image = shell_thumbnail(&target, size);
        if initialized {
            unsafe { CoUninitialize() };
        }
        let _ = sender.send(image);
    });
    match receiver.recv_timeout(TIMEOUT) {
        Ok(Some(image)) => Ok(image),
        Ok(None) | Err(RecvTimeoutError::Disconnected) => Err(Failure::Unavailable),
        Err(RecvTimeoutError::Timeout) => Err(Failure::TimedOut),
    }
}

fn shell_thumbnail(path: &Path, size: u32) -> Option<DynamicImage> {
    let wide: Vec<u16> = without_verbatim_prefix(path)
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let factory: IShellItemImageFactory =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }.ok()?;
    let side = i32::try_from(size).ok()?;
    // 縮小画像を作れないとき、代わりにファイルの種類のアイコンを返させない。
    let bitmap =
        unsafe { factory.GetImage(SIZE { cx: side, cy: side }, SIIGBF_THUMBNAILONLY) }.ok()?;
    let image = bitmap_to_image(bitmap);
    unsafe {
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
    }
    image
}

/// FIX: `SHCreateItemFromParsingName` は verbatim パス (`\\?\C:\...`) を解釈できず失敗する。
/// 渡ってくるパスは `canonicalize` 済みでこの形になっているので、接頭辞を外して渡す。
fn without_verbatim_prefix(path: &Path) -> PathBuf {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return path.to_path_buf();
    };
    let mut plain = match prefix.kind() {
        Prefix::VerbatimDisk(disk) => PathBuf::from(format!("{}:\\", char::from(disk))),
        Prefix::VerbatimUNC(server, share) => {
            let mut root = OsString::from(r"\\");
            root.push(server);
            root.push(r"\");
            root.push(share);
            root.push(r"\");
            PathBuf::from(root)
        }
        _ => return path.to_path_buf(),
    };
    plain.extend(components.filter(|component| !matches!(component, Component::RootDir)));
    plain
}

fn bitmap_to_image(bitmap: HBITMAP) -> Option<DynamicImage> {
    let mut info = BITMAP::default();
    let read = unsafe {
        GetObjectW(
            HGDIOBJ(bitmap.0),
            i32::try_from(std::mem::size_of::<BITMAP>()).ok()?,
            Some((&raw mut info).cast()),
        )
    };
    if read == 0 {
        return None;
    }
    let width = u32::try_from(info.bmWidth).ok()?;
    let height = info.bmHeight.unsigned_abs();

    let mut header = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).ok()?,
            biWidth: info.bmWidth,
            // 負の高さで、上の行から順に受け取る。
            biHeight: -i32::try_from(height).ok()?,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0u8; usize::try_from(u64::from(width) * u64::from(height) * 4).ok()?];
    let dc = unsafe { GetDC(None) };
    let lines = unsafe {
        GetDIBits(
            dc,
            bitmap,
            0,
            height,
            Some(pixels.as_mut_ptr().cast()),
            &raw mut header,
            DIB_RGB_COLORS,
        )
    };
    unsafe { ReleaseDC(None, dc) };
    if lines == 0 {
        return None;
    }

    // 並びは BGRA。透過を持たない縮小画像は、アルファがすべて 0 で返る。
    let opaque = pixels.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        if opaque {
            pixel[3] = u8::MAX;
        }
    }
    RgbaImage::from_raw(width, height, pixels).map(DynamicImage::ImageRgba8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_wait_for_a_free_one_instead_of_refusing_at_once() {
        static SLOTS: Slots = Slots::new(1);
        let first = SLOTS.acquire(Duration::ZERO).expect("空いているはず");
        assert!(SLOTS.acquire(Duration::ZERO).is_none(), "埋まっているはず");
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(first);
        });
        assert!(
            SLOTS.acquire(Duration::from_secs(10)).is_some(),
            "手放されたら取れるはず"
        );
        release.join().expect("手放すスレッドが落ちた");
    }

    #[test]
    fn without_verbatim_prefix_turns_verbatim_paths_into_plain_ones() {
        assert_eq!(
            without_verbatim_prefix(Path::new(r"\\?\C:\Users\me\clip.mp4")),
            Path::new(r"C:\Users\me\clip.mp4")
        );
        assert_eq!(
            without_verbatim_prefix(Path::new(r"\\?\UNC\server\share\docs\print.pdf")),
            Path::new(r"\\server\share\docs\print.pdf")
        );
        assert_eq!(
            without_verbatim_prefix(Path::new(r"C:\Users\me\clip.mp4")),
            Path::new(r"C:\Users\me\clip.mp4")
        );
    }
}
