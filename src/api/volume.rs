//! フォルダーのあるディスクの種類を調べる。

use std::path::Path;

/// 中のものを足したり消したりしても、フォルダーの更新日時が変わらないことがある場所か (→ docs/archive.md「スキャン」)。
///
/// FAT・exFAT では、Windows がフォルダーの更新日時を書き換えず、一番上のフォルダーは更新日時そのものを持たない。
/// USB メモリーやメモリーカードは Windows で書き換えてからほかの OS につなぐこともあるので、どの OS でも同じに扱う。
/// 調べられなければ、更新日時が変わる場所とみなす。
pub(super) fn stamps_may_stay(path: &Path) -> bool {
    platform_is_fat(path).unwrap_or(false)
}

#[cfg(windows)]
fn platform_is_fat(path: &Path) -> Option<bool> {
    Some(is_fat_name(&file_system_name(path)?))
}

/// Windows の `FAT`・`FAT32`・`exFAT` と、macOS の `msdos`・`exfat`。
#[cfg(any(windows, target_os = "macos", test))]
fn is_fat_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("fat") || name == "msdos"
}

#[cfg(windows)]
fn file_system_name(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{GetVolumeInformationW, GetVolumePathNameW};
    use windows::core::PCWSTR;

    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // ドライブのルートだけでなく、フォルダーに割り当てたディスクの場所も返る。元のパスより長くはならない (末尾の `\` を除く)。
    let mut volume = vec![0u16; path.len() + 1];
    // SAFETY: `path` は NUL で終わり、書き込み先は大きさとともに渡している。
    unsafe { GetVolumePathNameW(PCWSTR(path.as_ptr()), &mut volume) }.ok()?;
    // 名前の長さの上限は MAX_PATH + 1 (Win32 の資料)。
    let mut name = [0u16; 261];
    // SAFETY: `volume` は上の呼び出しが NUL で終わらせている。
    unsafe {
        GetVolumeInformationW(
            PCWSTR(volume.as_ptr()),
            None,
            None,
            None,
            None,
            Some(&mut name),
        )
    }
    .ok()?;
    let len = name.iter().position(|&unit| unit == 0)?;
    Some(String::from_utf16_lossy(&name[..len]))
}

#[cfg(target_os = "macos")]
fn platform_is_fat(path: &Path) -> Option<bool> {
    let stats = statfs(path)?;
    let name: Vec<u8> = stats
        .f_fstypename
        .iter()
        .take_while(|&&unit| unit != 0)
        .map(|&unit| unit as u8)
        .collect();
    Some(is_fat_name(&String::from_utf8_lossy(&name)))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_is_fat(path: &Path) -> Option<bool> {
    /// `MSDOS_SUPER_MAGIC`・`EXFAT_SUPER_MAGIC` (linux/magic.h)。libc は exFAT の値を持たない。
    const FAT_MAGICS: [i64; 2] = [0x4d44, 0x2011_bab0];

    let stats = statfs(path)?;
    // f_type の型は CPU と libc の種類で違うので、広げてから比べる。
    #[allow(clippy::unnecessary_cast)]
    Some(FAT_MAGICS.contains(&(stats.f_type as i64)))
}

#[cfg(unix)]
pub(in crate::api) fn statfs(path: &Path) -> Option<libc::statfs> {
    use std::os::unix::ffi::OsStrExt;

    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stats = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `path` は NUL で終わる文字列で、`stats` は statfs が書く大きさの領域。
    if unsafe { libc::statfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statfs が成功したので、`stats` は書き終わっている。
    Some(unsafe { stats.assume_init() })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実際のパス (Windows では `\\?\` の付いた形) で、ファイルシステムを読める。開発と CI のディスクは FAT ではない。
    #[test]
    fn the_file_system_of_a_real_folder_can_be_read() {
        let tmp = crate::test_support::project_temp_dir("volume", "read");
        let path = std::fs::canonicalize(tmp.path()).expect("canonicalize できなかった");
        assert_eq!(platform_is_fat(&path), Some(false));
        assert!(!stamps_may_stay(&path.join("missing")));
    }

    #[test]
    fn fat_is_told_by_the_name_of_the_file_system() {
        for name in ["FAT", "FAT32", "exFAT", "exfat", "msdos"] {
            assert!(is_fat_name(name), "{name}");
        }
        for name in ["NTFS", "ReFS", "apfs", "hfs", "smbfs", ""] {
            assert!(!is_fat_name(name), "{name}");
        }
    }
}
