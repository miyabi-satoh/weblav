//! Windows のごみ箱へ送る (ブロッキング。→ docs/shares.md「ごみ箱へ送る方法」)。
//!
//! ADR: シェルの `ITransferSource::RecycleItem` で送る。よく使われる `IFileOperation::DeleteItem` は、
//! ごみ箱へ送れないものを完全に消すので使わない。`RecycleItem` は、送れないものを元の場所に残して理由を返す。

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf, Prefix};

use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Shell::{
    BHID_Transfer, COPYENGINE_E_ACCESS_DENIED_DEST, COPYENGINE_E_ACCESS_DENIED_SRC,
    COPYENGINE_E_ACCESSDENIED_READONLY, COPYENGINE_E_RECYCLE_BIN_NOT_FOUND,
    COPYENGINE_E_RECYCLE_FORCE_NUKE, COPYENGINE_E_RECYCLE_PATH_TOO_LONG,
    COPYENGINE_E_RECYCLE_SIZE_TOO_BIG, COPYENGINE_E_REQUIRES_ELEVATION,
    COPYENGINE_E_SHARING_VIOLATION_DEST, COPYENGINE_E_SHARING_VIOLATION_SRC,
    FOLDERID_RecycleBinFolder, IShellItem, ITransferSource, KF_FLAG_DEFAULT,
    SHCreateItemFromParsingName, SHGetKnownFolderItem, TSF_NORMAL,
};
use windows::core::{HRESULT, HSTRING};

use super::fsops::map_io_error;
use crate::error::AppError;

/// `paths` をごみ箱へ送る。
///
/// 送れない名前や無いものが1つでもあれば、どれも送らない。送り始めてから断られたものは元の場所に残し、
/// 残りを送ってから、最初に断られた理由を返す。
pub(super) fn send(paths: &[PathBuf]) -> Result<(), AppError> {
    let shell_paths = paths
        .iter()
        .map(|path| shell_path(path).ok_or(AppError::TrashUnavailable))
        .collect::<Result<Vec<_>, _>>()?;

    // 下で受け取るインターフェースより先に作る。変数は作った逆の順に手放されるので、COM の後始末が最後になる。
    let _apartment = Apartment::enter()?;
    let items = shell_paths
        .iter()
        .map(|path| unsafe { SHCreateItemFromParsingName(&HSTRING::from(path.as_path()), None) })
        .collect::<Result<Vec<IShellItem>, _>>()
        .map_err(|err| shell_error(err.code()))?;
    let bin: IShellItem =
        unsafe { SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None) }
            .map_err(|err| shell_error(err.code()))?;

    let mut refused = None;
    for (path, item) in paths.iter().zip(&items) {
        if let Err(err) = recycle(path, item, &bin) {
            refused.get_or_insert(err);
        }
    }
    refused.map_or(Ok(()), Err)
}

/// `path` を指す `item` を、ごみ箱 `bin` へ送る。
fn recycle(path: &Path, item: &IShellItem, bin: &IShellItem) -> Result<(), AppError> {
    let sent = unsafe {
        item.GetParent()
            .and_then(|parent| parent.BindToHandler::<_, ITransferSource>(None, &BHID_Transfer))
            .and_then(|source| source.RecycleItem(item, bin, TSF_NORMAL.0 as u32))
    };
    match sent {
        Ok(_) => Ok(()),
        // 成功しても、ごみ箱の中の項目を返さないことがある。windows クレートはそれを、コードが成功のままの `Err` にする。
        // 送らずに飛ばしたときも成功のコードなので、元の場所から無くなったかで見分ける。
        Err(err) if err.code().is_ok() => match fs::symlink_metadata(path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            // 残っているか、無くなったと言い切れない。
            _ => Err(AppError::Io(io::Error::other(
                "the shell reported success but may have left the item in place",
            ))),
        },
        Err(err) => Err(shell_error(err.code())),
    }
}

/// このスレッドで COM を使えるようにし、手放すときに後始末する。
struct Apartment {
    initialized: bool,
}

impl Apartment {
    fn enter() -> Result<Self, AppError> {
        match unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) } {
            // このスレッドが別の形で初期化済み。そのまま使え、後始末はしてはいけない。
            RPC_E_CHANGED_MODE => Ok(Self { initialized: false }),
            code if code.is_ok() => Ok(Self { initialized: true }),
            code => Err(shell_error(code)),
        }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { CoUninitialize() };
        }
    }
}

/// `path` を、シェルに渡せる `\\?\` の無い形にする。同じものを指すと言い切れなければ `None`。
///
/// シェルは `\\?\` の付いたパスを受け取らない。一方、外すと Windows が名前を読み替えることがあり
/// (末尾の `.` と空白を落とす・`CON` などを機器とみなす)、頼まれたものと別のファイルを消しうる。
/// そうした名前は WSL やほかの OS から書いたものなどに限られるので、送らずに断る。
fn shell_path(path: &Path) -> Option<PathBuf> {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return None;
    };
    // ネットワーク上の場所 (UNC) にはごみ箱が無い。
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return None;
    };
    if components.next() != Some(Component::RootDir) {
        return None;
    }
    let mut plain = PathBuf::from(format!("{}:\\", char::from(letter)));
    for component in components {
        match component {
            Component::Normal(name) if keeps_its_meaning(name) => plain.push(name),
            _ => return None,
        }
    }
    Some(plain)
}

/// `\\?\` を外しても、Windows が `name` を別の名前に読み替えないか。
fn keeps_its_meaning(name: &OsStr) -> bool {
    /// 拡張子を付けても機器を指す名前 (Microsoft の「Naming Files, Paths, and Namespaces」)。
    const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    /// 後ろに 1〜9 か上付きの 1〜3 が付くと機器を指す名前。
    const NUMBERED_DEVICES: [&str; 2] = ["COM", "LPT"];

    let trimmed_by_windows = |unit: u16| unit == u16::from(b'.') || unit == u16::from(b' ');
    if name.encode_wide().last().is_none_or(trimmed_by_windows) {
        return false;
    }
    let name = name.to_string_lossy();
    if name.contains(|c: char| c < ' ' || r#"<>:"/\|?*"#.contains(c)) {
        return false;
    }
    // 名前の最初の `.` より前で決まる。その間の空白は無視される (`CON .txt` も機器)。
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let numbered = NUMBERED_DEVICES.iter().any(|device| {
        stem.strip_prefix(device).is_some_and(|rest| {
            matches!(rest, "¹" | "²" | "³") || matches!(rest.as_bytes(), [b'1'..=b'9'])
        })
    });
    !numbered && !DEVICES.contains(&stem.as_str())
}

/// シェルのファイル操作の HRESULT を、画面が直し方を伝えられる形にする。
///
/// `COPYENGINE_E_*` は Win32 のエラー番号ではないので、そのまま `io::Error` にすると、
/// ほかのアプリが開いているファイルなのに「使用中」と見分けられない。
fn shell_error(code: HRESULT) -> AppError {
    /// `FACILITY_WIN32` の HRESULT (`0x8007xxxx`)。下の16ビットが Win32 のエラー番号。
    const FACILITY_WIN32: u32 = 7;

    let bits = code.0 as u32;
    match code {
        COPYENGINE_E_SHARING_VIOLATION_SRC | COPYENGINE_E_SHARING_VIOLATION_DEST => {
            AppError::EntryInUse
        }
        // 画面は「元に戻せません」の確かめに切り替える。
        COPYENGINE_E_RECYCLE_FORCE_NUKE
        | COPYENGINE_E_RECYCLE_SIZE_TOO_BIG
        | COPYENGINE_E_RECYCLE_PATH_TOO_LONG
        | COPYENGINE_E_RECYCLE_BIN_NOT_FOUND => AppError::TrashUnavailable,
        COPYENGINE_E_ACCESS_DENIED_SRC
        | COPYENGINE_E_ACCESS_DENIED_DEST
        | COPYENGINE_E_ACCESSDENIED_READONLY
        | COPYENGINE_E_REQUIRES_ELEVATION => AppError::ShareReadOnly,
        _ if (bits >> 16) & 0x1FFF == FACILITY_WIN32 => {
            map_io_error(io::Error::from_raw_os_error((bits & 0xFFFF) as i32))
        }
        _ => AppError::Io(io::Error::other(format!("windows error {bits:#010x}"))),
    }
}

// ごみ箱へ送れることは、利用者のごみ箱に入れてしまうので、ここでは見ない (→ e2e/msix/folders.test.mjs)。
// ここで見るのは、断られるものと、送る前に決まるものだけ。
#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::process::Command;
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;
    use crate::test_support::TempDir;

    fn temp_dir(name: &str) -> TempDir {
        crate::test_support::project_temp_dir("shares-recycle-bin", name)
    }

    /// Windows に付属のコマンドを実行する。
    fn run(program: &str, args: &[&OsStr]) {
        let output = Command::new(program)
            .args(args)
            .output()
            .unwrap_or_else(|err| panic!("{program} を起動できなかった: {err}"));
        assert!(output.status.success(), "{program}: {output:?}");
    }

    /// 送る。ダイアログが出て止まっても、テストが終わるようにする。
    fn send_within_a_minute(path: &Path) -> Result<(), AppError> {
        let (sender, receiver) = mpsc::channel();
        let paths = [path.to_path_buf()];
        std::thread::spawn(move || sender.send(send(&paths)));
        receiver
            .recv_timeout(Duration::from_secs(60))
            .expect("1分たっても戻らない (ダイアログが出ているかもしれない)")
    }

    #[test]
    fn a_path_is_passed_to_the_shell_without_the_verbatim_prefix() {
        for (path, expected) in [
            (r"\\?\C:\教材\1章.pdf", r"C:\教材\1章.pdf"),
            (r"C:\Users\me\clip.mp4", r"C:\Users\me\clip.mp4"),
            // 先頭や途中の `.` と空白は、読み替えられない。
            (r"\\?\D:\.config\a b.tar.gz", r"D:\.config\a b.tar.gz"),
            // 機器の名前で始まるだけの、ふつうの名前。
            (r"\\?\C:\CONTENTS\COM10.txt", r"C:\CONTENTS\COM10.txt"),
            (r"\\?\C:\COM\LPT0", r"C:\COM\LPT0"),
        ] {
            assert_eq!(
                shell_path(Path::new(path)).as_deref(),
                Some(Path::new(expected)),
                "{path}"
            );
        }
    }

    /// `\\?\` を外すと別のものを指しうるパスは、断る。
    #[test]
    fn a_path_that_could_mean_another_file_is_refused() {
        for path in [
            r"\\?\C:\教材\a.",
            r"\\?\C:\教材\a ",
            r"\\?\C:\教材.\a.txt",
            r"\\?\C:\教材 \a.txt",
            r"\\?\C:\教材\a.txt:stream",
            r"\\?\C:\教材\a?.txt",
            r"\\?\C:\教材\a/b",
            "\\\\?\\C:\\教材\\a\u{1}",
            r"\\?\C:\教材\CON",
            r"\\?\C:\教材\nul.txt",
            r"\\?\C:\教材\aux .tar.gz",
            r"\\?\C:\com1\a.txt",
            r"\\?\C:\教材\LPT³.txt",
            r"\\?\C:\教材\conin$",
            r"\\?\UNC\server\share\a.txt",
            r"\\server\share\a.txt",
            r"C:a.txt",
            r"a.txt",
        ] {
            assert_eq!(shell_path(Path::new(path)), None, "{path}");
        }
    }

    /// 末尾の `.` を落とした名前のファイルが隣にあっても、それを消さない。
    #[test]
    fn a_name_the_shell_would_shorten_is_refused_and_its_neighbor_stays() {
        let dir = temp_dir("shortened-name");
        // `TempDir` のパスは `\\?\` が付いているので、末尾が `.` の名前でも作れる。
        let (asked, neighbor) = (dir.join("a.txt."), dir.join("a.txt"));
        fs::write(&asked, b"asked").expect("書けなかった");
        fs::write(&neighbor, b"neighbor").expect("書けなかった");

        let result = send_within_a_minute(&asked);

        assert!(
            matches!(result, Err(AppError::TrashUnavailable)),
            "{result:?}"
        );
        assert_eq!(fs::read(&asked).expect("残っているはず"), b"asked");
        assert_eq!(fs::read(&neighbor).expect("残っているはず"), b"neighbor");
    }

    #[test]
    fn a_missing_file_is_not_found() {
        let dir = temp_dir("missing");
        let result = send_within_a_minute(&dir.join("none.txt"));
        assert!(matches!(result, Err(AppError::NotFound)), "{result:?}");
    }

    /// 削除を拒んだフォルダー。手放すときに、片付けられるよう戻す。
    struct Undeletable(PathBuf);

    impl Undeletable {
        /// `dir` とその中のものを消せなくする。
        fn new(dir: &Path) -> Self {
            // 途中で失敗しても戻せるよう、拒む前に作る。
            let guard = Self(shell_path(dir).expect("シェルに渡せるパスのはず"));
            // S-1-1-0 は Everyone。DE はそのものの削除、DC は中のものの削除。
            run(
                "icacls",
                &[
                    guard.0.as_os_str(),
                    OsStr::new("/deny"),
                    OsStr::new("*S-1-1-0:(OI)(CI)(DE,DC)"),
                ],
            );
            guard
        }
    }

    impl Drop for Undeletable {
        fn drop(&mut self) {
            let output = Command::new("icacls")
                .arg(&self.0)
                .args(["/remove:d", "*S-1-1-0"])
                .output();
            if !output.as_ref().is_ok_and(|output| output.status.success()) {
                eprintln!(
                    "{} を消せる状態に戻せなかった: {output:?}",
                    self.0.display()
                );
            }
        }
    }

    #[test]
    fn a_file_without_permission_to_delete_is_refused_and_stays() {
        let dir = temp_dir("no-permission");
        let locked = dir.join("locked");
        fs::create_dir(&locked).expect("作れなかった");
        let file = locked.join("a.txt");
        fs::write(&file, b"a").expect("書けなかった");
        let _undeletable = Undeletable::new(&locked);

        let result = send_within_a_minute(&file);

        assert!(matches!(result, Err(AppError::ShareReadOnly)), "{result:?}");
        assert_eq!(fs::read(&file).expect("残っているはず"), b"a");
    }

    /// ごみ箱に入らない大きさのものは、完全に消さずに断る。
    #[test]
    fn a_file_too_large_for_the_recycle_bin_is_refused_and_stays() {
        // どのディスクの全体よりも大きい、NTFS で作れる大きさ (上限は 16TiB)。
        const SIZE: u64 = 1 << 43;
        let dir = temp_dir("too-large");
        let path = dir.join("large.bin");
        File::create_new(&path).expect("作れなかった");
        // スパースにすると、大きさだけあってディスクを使わない。
        let plain = shell_path(&path).expect("シェルに渡せるパスのはず");
        run(
            "fsutil",
            &[
                OsStr::new("sparse"),
                OsStr::new("setflag"),
                plain.as_os_str(),
            ],
        );
        File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_len(SIZE))
            .expect("大きさを変えられなかった");

        let result = send_within_a_minute(&path);

        assert!(
            matches!(result, Err(AppError::TrashUnavailable)),
            "{result:?}"
        );
        assert_eq!(fs::metadata(&path).expect("残っているはず").len(), SIZE);
    }

    #[test]
    fn shell_errors_are_mapped_to_what_the_screen_can_act_on() {
        for code in [0x8027_0036u32, 0x8027_0037, 0x8027_0038, 0x8027_003A] {
            assert!(
                matches!(
                    shell_error(HRESULT(code as i32)),
                    AppError::TrashUnavailable
                ),
                "{code:#x}"
            );
        }
        // 0x8007_0005 は、Win32 の ERROR_ACCESS_DENIED を包んだ HRESULT。
        for code in [
            0x8027_0002u32,
            0x8027_0021,
            0x8027_0022,
            0x8027_003F,
            0x8007_0005,
        ] {
            assert!(
                matches!(shell_error(HRESULT(code as i32)), AppError::ShareReadOnly),
                "{code:#x}"
            );
        }
        // シェルのファイル操作の「使用中」と、Win32 の ERROR_SHARING_VIOLATION を包んだ HRESULT。
        for code in [0x8027_0027u32, 0x8027_0028, 0x8007_0020] {
            assert!(
                matches!(shell_error(HRESULT(code as i32)), AppError::EntryInUse),
                "{code:#x}"
            );
        }
    }
}
