//! ページを動かすプロセスが続けて落ちたときに、ウィンドウに出す案内 (→ docs/architecture.md「アプリのウィンドウ」)。
//! WebLAV の画面を開くとまた落ちることがあるので、画面の部品もスクリプトも使わない。

use html_escape::{encode_double_quoted_attribute, encode_text};

use super::super::TrayLocale;

/// `page` は落ちたページ (分からなければ再読み込みを出さない)、`home` はホームの URL。
pub fn html(locale: TrayLocale, page: Option<&str>, home: &str) -> String {
    let (lang, title, text, reload, go_home) = match locale {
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
    let link = |url: &str, label: &str| {
        format!(
            "<p><a href=\"{}\">{}</a></p>",
            encode_double_quoted_attribute(url),
            encode_text(label)
        )
    };
    let reload = page.map(|url| link(url, reload)).unwrap_or_default();
    let home = link(home, go_home);
    format!(
        "<!doctype html><html lang=\"{lang}\"><head><meta charset=\"utf-8\"><title>{title}</title>\
         <style>{STYLE}</style></head><body><main><h1>{title}</h1><p>{text}</p>{reload}{home}</main></body></html>"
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_lead_back_to_the_page_and_home() {
        let page = "http://localhost:8370/s/1?preview=a\"b&x=<1>";
        let html = html(TrayLocale::En, Some(page), "http://localhost:8370/");
        assert!(
            html.contains(
                "<a href=\"http://localhost:8370/s/1?preview=a&quot;b&amp;x=&lt;1&gt;\">"
            )
        );
        assert!(html.contains("<a href=\"http://localhost:8370/\">Back to home</a>"));
    }

    #[test]
    fn an_unknown_page_offers_only_home() {
        let html = html(TrayLocale::Ja, None, "http://localhost:8370/");
        assert!(!html.contains("再読み込み"));
        assert_eq!(html.matches("<a ").count(), 1);
        assert!(html.contains("lang=\"ja\""));
    }
}
