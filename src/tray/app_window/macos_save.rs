//! ダウンロードを一時フォルダーに受け、終わってから、保存の窓で選んだ所へ移す。
//!
//! FIX: `WKDownload` は、保存先に既にファイルがあると必ず失敗するので、保存の窓で「置き換え」を選ぶと保存できない。
//! 先に消すと、途中で失敗したときに元のファイルを失い、共有の中の元のファイルを選んだときは、ダウンロードするもの自体が
//! 消える。そのため、受け終えるまで選んだ所に触れない。
//!
//! 途中で終了したときは、ウィンドウを捨てる所 (`window_set.rs` の `clear`) で一時フォルダーも消える。

use std::io;
use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2_foundation::{
    NSFileManager, NSSearchPathDirectory, NSSearchPathDomainMask, NSString, NSURL,
};

/// 保存の途中のダウンロード。捨てると一時フォルダーも消す。
pub struct Saving {
    folder: PathBuf,
    /// 選んだ保存先。
    chosen: PathBuf,
}

impl Saving {
    pub fn new(chosen: PathBuf) -> io::Result<Self> {
        let folder = replacement_folder(&chosen)?;
        Ok(Self { folder, chosen })
    }

    /// 受けている間のファイル。
    pub fn received(&self) -> PathBuf {
        self.folder.join("download")
    }

    pub fn chosen(&self) -> &Path {
        &self.chosen
    }

    /// 受け終えたファイルを、選んだ所へ移す。既にあれば置き換える。
    pub fn finish(self) -> io::Result<PathBuf> {
        let received = self.received();
        if let Err(error) = std::fs::rename(&received, &self.chosen) {
            // 一時フォルダーを同じボリュームに作れない保存先では、名前の変更で移せない。
            tracing::info!(%error, "could not move the download into place; copying it");
            std::fs::copy(&received, &self.chosen)?;
        }
        Ok(self.chosen.clone())
    }
}

impl Drop for Saving {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.folder) {
            tracing::warn!(%error, "could not remove the temporary download folder");
        }
    }
}

/// ファイルの URL。
pub fn file_url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&path.to_string_lossy()), false)
}

/// `chosen` を置き換えるための一時フォルダーを、OS に作らせる。できるだけ `chosen` と同じボリュームに作られるので、
/// 名前の変更だけで置き換えられる。
fn replacement_folder(chosen: &Path) -> io::Result<PathBuf> {
    let url = file_url(chosen);
    NSFileManager::defaultManager()
        .URLForDirectory_inDomain_appropriateForURL_create_error(
            NSSearchPathDirectory::ItemReplacementDirectory,
            NSSearchPathDomainMask::UserDomainMask,
            Some(&url),
            true,
        )
        .map_err(|error| io::Error::other(error.localizedDescription().to_string()))?
        .path()
        .map(|path| PathBuf::from(path.to_string()))
        .ok_or_else(|| io::Error::other("the temporary folder has no path"))
}

#[cfg(test)]
mod tests {
    use super::Saving;
    use crate::test_support::TempDir;

    #[test]
    fn finish_replaces_the_existing_file_and_removes_the_temporary_folder() {
        let dir = TempDir::new("macos-save-replace");
        let chosen = dir.path().join("メモ.txt");
        std::fs::write(&chosen, "old").expect("既存のファイルを書けなかった");

        let saving = Saving::new(chosen.clone()).expect("一時フォルダーを作れなかった");
        let folder = saving.folder.clone();
        std::fs::write(saving.received(), "new").expect("受けたファイルを書けなかった");
        assert_eq!(
            std::fs::read_to_string(&chosen).expect("既存のファイルを読めなかった"),
            "old"
        );

        assert_eq!(saving.finish().expect("置き換えられなかった"), chosen);
        assert_eq!(
            std::fs::read_to_string(&chosen).expect("置き換えたファイルを読めなかった"),
            "new"
        );
        assert!(!folder.exists());
    }

    #[test]
    fn dropping_an_unfinished_download_keeps_the_existing_file() {
        let dir = TempDir::new("macos-save-failed");
        let chosen = dir.path().join("note.txt");
        std::fs::write(&chosen, "old").expect("既存のファイルを書けなかった");

        let saving = Saving::new(chosen.clone()).expect("一時フォルダーを作れなかった");
        let folder = saving.folder.clone();
        std::fs::write(saving.received(), "ne").expect("途中のファイルを書けなかった");
        drop(saving);

        assert_eq!(
            std::fs::read_to_string(&chosen).expect("既存のファイルを読めなかった"),
            "old"
        );
        assert!(!folder.exists());
    }

    #[test]
    fn finish_fails_when_nothing_was_received() {
        let dir = TempDir::new("macos-save-missing");
        let chosen = dir.path().join("note.txt");
        std::fs::write(&chosen, "old").expect("既存のファイルを書けなかった");

        let saving = Saving::new(chosen.clone()).expect("一時フォルダーを作れなかった");
        assert!(saving.finish().is_err());
        assert_eq!(
            std::fs::read_to_string(&chosen).expect("既存のファイルを読めなかった"),
            "old"
        );
    }
}
