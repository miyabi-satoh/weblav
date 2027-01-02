//! ページを動かすプロセスが続けて落ちたときに、ウィンドウに出す案内 (→ docs/architecture.md「アプリのウィンドウ」)。
//! WebLAV の画面を開くとまた落ちることがあるので、画面の部品もスクリプトも使わない。

use super::super::TrayLocale;

/// 案内のリンクの行き先。ページの側では移らず、アプリが受けて開く (`AppWindow::new` の移動の判断)。
/// 案内のページから直に移ると、ほかのサイトからの移動とみなされて Cookie が付かず、ファイルを直に開いていたページに戻れないため。
pub const RELOAD_LINK: &str = "weblav-notice:reload";
pub const HOME_LINK: &str = "weblav-notice:home";

pub fn html(locale: TrayLocale) -> String {
    let (lang, title, text, reload, home) = match locale {
        TrayLocale::Ja => (
            "ja",
            "このページを表示できません",
            "ページの表示が、続けて停止しました。",
            "再読み込み",
            "ホームに戻る",
        ),
        TrayLocale::En => (
            "en",
            "Can't show this page",
            "The page stopped working several times in a row.",
            "Reload",
            "Back to home",
        ),
    };
    format!(
        "<!doctype html><html lang=\"{lang}\"><head><meta charset=\"utf-8\"><title>{title}</title>\
         <style>{STYLE}</style></head><body><main><h1>{title}</h1><p>{text}</p>\
         <p><a href=\"{RELOAD_LINK}\">{reload}</a></p><p><a href=\"{HOME_LINK}\">{home}</a></p>\
         </main></body></html>"
    )
}

/// 色は WebLAV の画面 (`frontend/src/routes/layout.css`) の中性色と差し色に合わせる。
const STYLE: &str = "\
:root{color-scheme:light dark}\
body{margin:0;background:light-dark(#f7f7f5,#161615);color:light-dark(#1a1a18,#ececea);font:16px/1.6 system-ui,sans-serif}\
main{max-width:48rem;margin:0 auto;padding:2rem 1rem}\
h1{margin:0 0 1rem;font-size:1.25rem}\
p{margin:0 0 .5rem}\
a{display:inline-block;padding:.625rem 0;color:light-dark(#146e6b,#5cc4bf);text-underline-offset:4px}";
