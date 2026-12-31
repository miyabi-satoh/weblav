//! ウィンドウのダウンロードを受け持つ (→ docs/architecture.md「アプリのウィンドウ」)。
//!
//! FIX: wry (0.58.2) のダウンロードの delegate は使わない。終わりの知らせが URL と成否しか渡さず、同じ URL を2つ同時に
//! 保存すると、どちらが終わったか分からない。URL ごとに数えても足りない。保存の窓で取りやめたものと、保存先を聞く前に
//! 失敗したものにも、同じ失敗の知らせが来るため。また、保存の窓を出している間に次のダウンロードが始まると、
//! wry の中で二重に借用して落ちる。始まったダウンロード (`WKDownload`) に、自分の delegate を付ける。

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Once;

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Imp, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_foundation::{NSComparisonResult, NSData, NSError, NSString, NSURL, NSURLResponse};
use objc2_web_kit::{WKDownload, WKDownloadDelegate, WKWebView};

use super::super::{DownloadOutcome, Hooks, file_name};
use super::save::Saving;

thread_local! {
    /// 開いているウィンドウの WebView (アドレス) ごとの delegate。
    static DELEGATES: RefCell<HashMap<usize, Retained<Delegate>>> = RefCell::default();
    /// 保存の窓を出しているか。
    static ASKING: Cell<bool> = const { Cell::new(false) };
    /// 保存の窓を待っているダウンロード。
    static WAITING: RefCell<VecDeque<Waiting>> = RefCell::default();
}

/// 保存先が決まっていないダウンロード。答えるまでの間に通信が切れても、WebKit は答えた後に失敗を知らせる。
struct Waiting {
    delegate: Retained<Delegate>,
    download: Retained<WKDownload>,
    name: String,
    /// 保存先を WebKit に答える。答えないまま捨てると、WebKit がアプリを落とす。
    answer: RcBlock<dyn Fn(*mut NSURL)>,
}

impl Waiting {
    fn ask(self) {
        let ivars = self.delegate.ivars();
        let received = ivars.choose(&self.name).map(|saving| {
            let received = saving.received();
            ivars.saving.borrow_mut().push((self.download, saving));
            received
        });
        ivars.hooks.close_if_unshown("a download");
        // `url` は、呼び終わるまで生きている。
        let url = received.map(|path| {
            NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&path.to_string_lossy()), false)
        });
        self.answer.call((url
            .as_ref()
            .map_or(ptr::null_mut(), |url| Retained::as_ptr(url).cast_mut()),));
    }
}

struct Ivars {
    hooks: Hooks,
    /// 受けている途中のダウンロード。
    saving: RefCell<Vec<(Retained<WKDownload>, Saving)>>,
}

impl Ivars {
    /// 保存先を選ばせ、受ける用意をする。取りやめたか、用意できなければ `None`。
    fn choose(&self, name: &str) -> Option<Saving> {
        // 待つ間にウィンドウがなくなった。
        self.hooks.window.upgrade()?;
        let chosen = super::save_as(self.hooks.shown_window().as_deref(), &suggested_path(name))?;
        self.hooks.download_started();
        match Saving::new(chosen.clone()) {
            Ok(saving) => {
                self.hooks.download_saving(saving.chosen());
                Some(saving)
            }
            Err(error) => {
                tracing::warn!(%error, "could not prepare a folder for the download");
                self.hooks
                    .download_finished(DownloadOutcome::failed(&chosen));
                None
            }
        }
    }

    /// `download` の受けている途中のものを取り出す。保存先を決めていないもの (取りやめたものなど) は `None`。
    fn take(&self, download: &WKDownload) -> Option<Saving> {
        let mut saving = self.saving.borrow_mut();
        let index = saving
            .iter()
            .position(|(other, _)| ptr::eq(&raw const **other, download))?;
        Some(saving.swap_remove(index).1)
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WeblavDownloadDelegate"]
    #[ivars = Ivars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl WKDownloadDelegate for Delegate {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn decide_destination(
            &self,
            download: &WKDownload,
            _response: &NSURLResponse,
            name: &NSString,
            answer: &DynBlock<dyn Fn(*mut NSURL)>,
        ) {
            WAITING.with_borrow_mut(|waiting| {
                waiting.push_back(Waiting {
                    delegate: self.retain(),
                    download: download.retain(),
                    name: name.to_string(),
                    answer: answer.copy(),
                });
            });
            // 保存の窓を出している間にも、次のダウンロードがここに来る。窓は1つずつ出す。
            if ASKING.replace(true) {
                return;
            }
            while let Some(next) = WAITING.with_borrow_mut(VecDeque::pop_front) {
                next.ask();
            }
            ASKING.set(false);
        }

        #[unsafe(method(downloadDidFinish:))]
        fn did_finish(&self, download: &WKDownload) {
            let Some(saving) = self.ivars().take(download) else {
                return;
            };
            let failed = DownloadOutcome::failed(saving.chosen());
            let outcome = saving.finish().map_or_else(
                |error| {
                    tracing::warn!(%error, "could not save the download");
                    failed
                },
                DownloadOutcome::Saved,
            );
            self.ivars().hooks.download_finished(outcome);
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn did_fail(&self, download: &WKDownload, error: &NSError, _resume_data: Option<&NSData>) {
            let saving = self.ivars().take(download);
            tracing::info!(
                code = error.code(),
                started = saving.is_some(),
                "a download did not finish"
            );
            if let Some(saving) = saving {
                let failed = DownloadOutcome::failed(saving.chosen());
                // 受けかけのファイルを消してから知らせる。
                drop(saving);
                self.ivars().hooks.download_finished(failed);
            }
        }
    }
);

/// ウィンドウのダウンロードを受け持つ。捨てると、受けかけのファイルを消す。
pub struct Downloads {
    webview: usize,
}

impl Downloads {
    pub fn attach(webview: &WKWebView, hooks: &Hooks, mtm: MainThreadMarker) -> Self {
        let delegate = Delegate::alloc(mtm).set_ivars(Ivars {
            hooks: hooks.clone(),
            saving: RefCell::default(),
        });
        // SAFETY: ivar を初期化済みで、NSObject の初期化を呼ぶ。
        let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
        let webview_key = key(webview);
        DELEGATES.with_borrow_mut(|delegates| delegates.insert(webview_key, delegate));
        replace_delegate_methods(webview);
        Self {
            webview: webview_key,
        }
    }
}

impl Drop for Downloads {
    fn drop(&mut self) {
        let delegate = DELEGATES.with_borrow_mut(|delegates| delegates.remove(&self.webview));
        if let Some(delegate) = delegate {
            // WebKit などが delegate をまだ持っていても、ここで一時フォルダーを消す。
            drop(delegate.ivars().saving.take());
        }
    }
}

fn key(webview: &WKWebView) -> usize {
    ptr::from_ref(webview).addr()
}

type BecameDownload =
    unsafe extern "C-unwind" fn(&AnyObject, Sel, &WKWebView, &AnyObject, &WKDownload);

/// wry の navigation delegate の、ダウンロードが始まった知らせを受けるメソッドを差し替える。
fn replace_delegate_methods(webview: &WKWebView) {
    static REPLACED: Once = Once::new();
    // SAFETY: メインスレッドで、wry が作った直後の WebView の delegate を取る。
    let Some(delegate) = (unsafe { webview.navigationDelegate() }) else {
        tracing::error!("the web view has no navigation delegate; downloads are unavailable");
        return;
    };
    REPLACED.call_once(|| {
        // SAFETY: 生きているオブジェクトのクラスに、`WKNavigationDelegate` の宣言と同じ引数のメソッドを置く。
        unsafe {
            let object: *const AnyObject = Retained::as_ptr(&delegate).cast();
            let class = objc2::ffi::object_getClass(object) as *mut _;
            let imp: Imp = std::mem::transmute(became_download as BecameDownload);
            for selector in [
                sel!(webView:navigationAction:didBecomeDownload:),
                sel!(webView:navigationResponse:didBecomeDownload:),
            ] {
                objc2::ffi::class_replaceMethod(class, selector, imp, c"v@:@@@".as_ptr());
            }
        }
    });
    // WebKit は、delegate がどのメソッドを持つかを付けたときに調べて覚えるので、置いた後に付け直す。
    // SAFETY: 同じ delegate を付け直すだけ。wry が WebView と一緒に持ち続ける。
    unsafe { webview.setNavigationDelegate(Some(&delegate)) };
}

unsafe extern "C-unwind" fn became_download(
    _: &AnyObject,
    _: Sel,
    webview: &WKWebView,
    _: &AnyObject,
    download: &WKDownload,
) {
    let delegate = DELEGATES.with_borrow(|delegates| delegates.get(&key(webview)).cloned());
    if let Some(delegate) = delegate {
        // SAFETY: メインスレッドで、始まったばかりのダウンロードに付ける。`DELEGATES` がウィンドウを捨てるまで持ち続ける。
        unsafe { download.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
    }
}

/// 保存の窓に初めから入れておく保存先。「ダウンロード」フォルダーの `name`。
fn suggested_path(name: &str) -> PathBuf {
    let folder = directories::UserDirs::new()
        .and_then(|dirs| dirs.download_dir().map(Path::to_path_buf))
        .unwrap_or_default();
    unused_path(&folder, name, &receiving())
}

/// すべてのウィンドウの、受けている途中のダウンロードの保存先。
fn receiving() -> Vec<PathBuf> {
    DELEGATES.with_borrow(|delegates| {
        delegates
            .values()
            .flat_map(|delegate| {
                let saving = delegate.ivars().saving.borrow();
                saving
                    .iter()
                    .map(|(_, saving)| saving.chosen().to_path_buf())
                    .collect::<Vec<_>>()
            })
            .collect()
    })
}

/// `folder` の `name`。使われていれば、拡張子の前に番号を付ける。
/// ADR: 受けている途中の保存先 (`receiving`) も使われているとみなす。終わるまでファイルができず、保存の窓が置き換えの
/// 確認を出さないので、同じ名前のまま保存すると、後に終わったほうが先のものを黙って上書きするため。
fn unused_path(folder: &Path, name: &str, receiving: &[PathBuf]) -> PathBuf {
    let base = Path::new(name);
    let stem = base.file_stem().unwrap_or_default().to_string_lossy();
    let extension = base
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()))
        .unwrap_or_default();
    let mut path = folder.join(name);
    let mut number = 1;
    while path.exists() || receiving.iter().any(|other| same_file(other, &path)) {
        path = folder.join(format!("{stem} ({number}){extension}"));
        number += 1;
    }
    path
}

/// 2つの保存先が同じファイルになるか。まだファイルがないので、フォルダーと名前で比べる。
/// サンドボックスの中の「ダウンロード」フォルダーは、コンテナの中のリンクなので、保存の窓が返す実体のパスに直して比べる。
/// macOS のファイル名は、ふつう大文字と小文字・濁点の持ち方を区別しない。
fn same_file(a: &Path, b: &Path) -> bool {
    let folder = |path: &Path| {
        let folder = path.parent().unwrap_or(path);
        folder.canonicalize().unwrap_or(folder.to_path_buf())
    };
    let name = |path: &Path| NSString::from_str(&file_name(path));
    name(a).caseInsensitiveCompare(&name(b)) == NSComparisonResult::Same && folder(a) == folder(b)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::unused_path;
    use crate::test_support::TempDir;

    #[test]
    fn unused_path_puts_the_number_before_the_extension() {
        let dir = TempDir::new("macos-downloads-number");
        for (name, numbered) in [
            ("2026.01.01 メモ.pdf", "2026.01.01 メモ (1).pdf"),
            ("report v1.2.pdf", "report v1.2 (1).pdf"),
            ("a.tar.gz", "a.tar (1).gz"),
            (".env", ".env (1)"),
            ("メモ", "メモ (1)"),
        ] {
            assert_eq!(unused_path(&dir, name, &[]), dir.join(name));
            std::fs::write(dir.join(name), "").expect("既存のファイルを書けなかった");
            assert_eq!(unused_path(&dir, name, &[]), dir.join(numbered));
        }
    }

    #[test]
    fn unused_path_skips_every_number_that_is_taken() {
        let dir = TempDir::new("macos-downloads-numbers");
        std::fs::write(dir.join("a.txt"), "").expect("既存のファイルを書けなかった");
        let receiving = [dir.join("a (1).txt")];
        assert_eq!(
            unused_path(&dir, "a.txt", &receiving),
            dir.join("a (2).txt")
        );
    }

    #[test]
    fn unused_path_avoids_the_destinations_of_running_downloads() {
        let dir = TempDir::new("macos-downloads-receiving");
        let folder = dir.join("Downloads");
        let link = dir.join("link");
        std::fs::create_dir(&folder).expect("フォルダーを作れなかった");
        std::os::unix::fs::symlink(&folder, &link).expect("リンクを作れなかった");
        let numbered = |name: &str, receiving: PathBuf| {
            unused_path(&link, name, &[receiving]) != link.join(name)
        };

        assert!(numbered("a.txt", link.join("a.txt")));
        assert!(numbered("a.txt", folder.join("a.txt")), "リンクの先");
        assert!(numbered("a.txt", folder.join("A.TXT")), "大文字と小文字");
        assert!(
            numbered("\u{304c}.txt", folder.join("\u{304b}\u{3099}.txt")),
            "濁点の持ち方"
        );
        assert!(!numbered("a.txt", folder.join("b.txt")), "別の名前");
        assert!(!numbered("a.txt", dir.join("a.txt")), "別のフォルダー");
    }
}
