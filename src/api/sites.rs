//! フォルダーを Web サイトとして開く (`contents.web_site`)。
//!
//! 中の HTML は、作った人のスクリプトごと、ふつうの Web サーバーから出したときと同じに動かす。
//! そのため WebLAV の画面とは別のポート (別のオリジン) で配り、WebLAV の画面と API を読めないようにする。
//! ブラウザーは Cookie をポートで分けないので、ログインしているかはこのポートでも分かり、公開範囲は
//! ファイル1つごとに確かめる。逆に、中のスクリプトが WebLAV の API へ送る要求にも Cookie が付くので、
//! WebLAV の側で要求元を確かめて断る (→ `crate::origin_guard`)。
//!
//! 道は2つ。
//! - WebLAV のポートの `/sites/{id}/…` (`entry_router`): 画面のリンク・QR コード・ブックマークが指す、変わらないアドレス。
//!   公開範囲を確かめてから、今のサイト用のポートへ送る。
//! - サイト用のポートの `/~{id}/…` (`serve_site`): ファイルを出すだけで、ほかの口は持たない。

use std::path::{Path as FsPath, PathBuf};

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use html_escape::{encode_double_quoted_attribute, encode_text};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use tower::ServiceExt;
use tower_http::services::ServeFile;
use utoipa_axum::router::OpenApiRouter;

use super::contents::{ContentType, ensure_viewable, folder_path, resolve_path};
use crate::auth::Viewer;
use crate::error::{AppError, run_blocking};
use crate::state::AppState;

/// パスの1区切りとして書けない文字だけを `%XX` にする。
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// フォルダーを開いたときに出すファイル。先にあるものを使う。
const INDEX_FILES: [&str; 2] = ["index.html", "index.htm"];

/// 一覧に出す題を読む、HTML の先頭のバイト数。
const TITLE_SNIFF_BYTES: u64 = 64 * 1024;

/// WebLAV のポートに置く入口。
pub(super) fn entry_router() -> OpenApiRouter<AppState> {
    super::browser::redirecting_errors(
        OpenApiRouter::new()
            .route("/sites/{id}", get(enter_site))
            .route("/sites/{id}/", get(enter_site))
            .route("/sites/{id}/{*path}", get(enter_site)),
    )
}

/// 開いてよいかを確かめ、サイト用のポートの同じ場所へ送る。見られないものは、ほかの閲覧の口と同じく
/// ログインの画面かホームへ送る (→ `super::browser`)。
async fn enter_site(
    viewer: Viewer,
    State(state): State<AppState>,
    uri: Uri,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let target = SiteTarget::parse(uri.path(), "/sites/").ok_or(AppError::NotFound)?;
    site_root(&state, &viewer, target.id).await?;
    let Some(origin) = site_origin(&state, &uri, &headers) else {
        // エラーのステータスで返すと `redirecting_errors` がホームへ送り、直し方を読めない。
        return Ok(message_page(
            &headers,
            StatusCode::OK,
            Message::NoSiteAddress,
        ));
    };
    let query = uri.query().map(|q| format!("?{q}")).unwrap_or_default();
    let location = format!("{origin}/~{}/{}{query}", target.id, target.raw_rest);
    let mut response = Redirect::to(&location).into_response();
    // ポートを変えた後に、前のポートへ送り続けないようにする。
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

/// サイト用のアドレスの、スキームからポートまで。`config.toml` に書いてあればそれ (HTTPS の前段を置いた構成)。
/// 無ければ、今開いているアドレスのホストのまま、ポートだけを替える。Cookie がホストごとに分かれるため。
fn site_origin(state: &AppState, uri: &Uri, headers: &HeaderMap) -> Option<String> {
    if let Some(url) = state.site_port.public_url() {
        return Some(url.trim_end_matches('/').to_string());
    }
    // 前段越しに開いているときは、サイト用のポートに直に届くとは限らず、`Secure` の Cookie も HTTP では送られない。
    if super::local::is_forwarded(headers) || state.site_port.requires_public_url() {
        return None;
    }
    let host = uri
        .authority()
        .map(|authority| authority.as_str())
        .or_else(|| headers.get(header::HOST)?.to_str().ok())?;
    let port = state.site_port.ensure_open()?;
    Some(format!(
        "http://{}:{port}",
        super::local::host_without_port(host)
    ))
}

/// `/~5/a/b.html` のような、サイトの中の場所。
struct SiteTarget<'a> {
    id: i64,
    /// id の後の `/` から先。アドレスに書かれたまま (`%XX` を戻していない)。
    raw_rest: &'a str,
    /// id の後に `/` があるか。無いと、中の相対パスの起点が1つ上にずれる。
    has_slash: bool,
}

impl<'a> SiteTarget<'a> {
    fn parse(path: &'a str, prefix: &str) -> Option<Self> {
        let rest = path.strip_prefix(prefix)?;
        let (id, raw_rest, has_slash) = match rest.split_once('/') {
            Some((id, rest)) => (id, rest, true),
            None => (rest, "", false),
        };
        // `+5` や `05` のように、同じものを指す別の書き方を作らない。
        let parsed: i64 = id.parse().ok()?;
        (parsed.to_string() == id).then_some(Self {
            id: parsed,
            raw_rest,
            has_slash,
        })
    }

    /// 登録したフォルダーからの相対パス。末尾の `/` は落とす。
    fn rel(&self) -> Option<String> {
        let decoded = percent_decode_str(self.raw_rest).decode_utf8().ok()?;
        (!decoded.contains('\0')).then(|| decoded.trim_end_matches('/').to_string())
    }
}

/// Web サイトとして開くコンテンツの、題と登録したフォルダー。見られなければ、ほかの閲覧の口と同じエラーにする。
async fn site_root(
    state: &AppState,
    viewer: &Viewer,
    id: i64,
) -> Result<(String, String), AppError> {
    let row = sqlx::query!(
        "SELECT title, path FROM contents WHERE id = ? AND type = ? AND web_site = 1",
        id,
        ContentType::Folder
    )
    .fetch_optional(&state.pool)
    .await?
    .ok_or(AppError::NotFound)?;
    ensure_viewable(&state.pool, viewer, id).await?;
    Ok((row.title, folder_path(row.path)?))
}

/// サイト用のポートに来た要求のすべてを受ける。
pub(crate) async fn serve_site(
    viewer: Viewer,
    State(state): State<AppState>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let uri = request.uri().clone();
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let Some(target) = SiteTarget::parse(uri.path(), "/~") else {
        return match rescue_root_path(&uri, &headers) {
            Some(location) => temporary_redirect(&location),
            None => message_page(&headers, StatusCode::NOT_FOUND, Message::NotFound),
        };
    };
    match site_response(&state, &viewer, &target, request).await {
        Ok(response) => response,
        Err(AppError::Unauthorized) => login_response(&state, &headers, &target),
        Err(AppError::NotFound) => message_page(&headers, StatusCode::NOT_FOUND, Message::NotFound),
        Err(err) => message_page(&headers, err.into_response().status(), Message::Unavailable),
    }
}

/// `/assets/app.js` のように、サイトの一番上から書いた参照を救う。1つのサイトだけを出すサーバーのつもりで
/// 作られたページは `/` から書くが、ここでは `/~{id}/` の下に置くため。どのサイトから来たかは `Referer` で分かる。
fn rescue_root_path(uri: &Uri, headers: &HeaderMap) -> Option<String> {
    let referer: Uri = headers.get(header::REFERER)?.to_str().ok()?.parse().ok()?;
    let host = headers.get(header::HOST)?.to_str().ok()?;
    if referer.authority()?.as_str() != host {
        return None;
    }
    let from = SiteTarget::parse(referer.path(), "/~")?;
    Some(format!("/~{}{}", from.id, uri.path_and_query()?))
}

/// メソッドを変えず、ブラウザーに覚えさせない転送。
fn temporary_redirect(location: &str) -> Response {
    let mut response = Redirect::temporary(location).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    // 行き先は、どのページから来たかで変わる。
    response
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Referer"));
    response
}

/// ログインが要るとき。ページを開いたのなら WebLAV の入口へ送り、ログインの後に戻って来られるようにする。
fn login_response(state: &AppState, headers: &HeaderMap, target: &SiteTarget) -> Response {
    let navigating = super::browser::wants_html(headers);
    let direct = state.site_port.public_url().is_none() && !super::local::is_forwarded(headers);
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    match host {
        Some(host) if navigating && direct => Redirect::to(&format!(
            "http://{}:{}/sites/{}/{}",
            super::local::host_without_port(host),
            state.listen.port(),
            target.id,
            target.raw_rest
        ))
        .into_response(),
        _ => message_page(headers, StatusCode::UNAUTHORIZED, Message::LoginRequired),
    }
}

async fn site_response(
    state: &AppState,
    viewer: &Viewer,
    target: &SiteTarget<'_>,
    request: Request,
) -> Result<Response, AppError> {
    let (title, root) = site_root(state, viewer, target.id).await?;
    let rel = target.rel().ok_or(AppError::NotFound)?;
    let path = resolve_path(state, &root, &rel, Some(target.id)).await?;
    if !is_dir(&path).await? {
        return serve_file(&path, request).await;
    }
    let ends_with_slash =
        target.has_slash && (target.raw_rest.is_empty() || target.raw_rest.ends_with('/'));
    if !ends_with_slash {
        // 題の付いたフォルダーを `/` なしで開くと、中の相対パスが1つ上を起点に読まれる。
        return Ok(temporary_redirect(&format!("{}/", request.uri().path())));
    }
    for name in INDEX_FILES {
        match resolve_path(
            state,
            &root,
            &super::fs::join_rel(&rel, name),
            Some(target.id),
        )
        .await
        {
            Ok(index) if !is_dir(&index).await? => return serve_file(&index, request).await,
            Ok(_) | Err(AppError::NotFound) => {}
            Err(err) => return Err(err),
        }
    }
    let heading = match super::fs::rel_file_name(&rel) {
        "" => title,
        name => name.to_string(),
    };
    let pages = pages_in(state, target.id, path, rel).await?;
    Ok(list_page(request.headers(), &heading, &pages))
}

async fn is_dir(path: &FsPath) -> Result<bool, AppError> {
    let path = path.to_path_buf();
    run_blocking(move || path.is_dir()).await
}

/// ファイルを、ふつうの Web サーバーと同じに出す。WebLAV の画面で付ける制限 (添付にする・CSP) は付けない。
async fn serve_file(path: &FsPath, request: Request) -> Result<Response, AppError> {
    let name = super::fs::file_name_lossy(path).unwrap_or_default();
    let mime = super::contents::with_utf8_charset(path, super::contents::mime_for(&name)).await;
    let mut response = ServeFile::new_with_mime(path, &mime)
        .oneshot(request)
        .await
        .into_response();
    // 書き直したらすぐ出るよう、毎回確かめさせる。公開範囲を確かめて出すので、共有のキャッシュには置かせない。
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-cache"),
    );
    Ok(response)
}

/// index.html の無いフォルダーを開いたときに並べるもの。
struct Page {
    href: String,
    title: String,
    modified_ms: i64,
}

/// `dir` の直下の、開けるページ。HTML のファイルと、index.html を持つフォルダー。新しい順。
/// `_` で始まるものは、部品を置く場所として使われる名前なので並べない (開くことはできる)。
async fn pages_in(
    state: &AppState,
    id: i64,
    dir: PathBuf,
    rel: String,
) -> Result<Vec<Page>, AppError> {
    let filter = super::file_filter::FileFilter::load(&state.pool, id).await?;
    super::hidden::with_hidden(state, move |hidden| {
        let entries = std::fs::read_dir(&dir).map_err(|_| AppError::NotFound)?;
        let mut pages: Vec<Page> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let (name, kind) = hidden.visible_entry(&entry)?;
                let rel = super::fs::join_rel(&rel, &name);
                if name.starts_with('_') || !filter.allows(&rel, kind.is_dir()) {
                    return None;
                }
                let encoded = utf8_percent_encode(&name, SEGMENT);
                let (file, href) = if kind.is_dir() {
                    let index = INDEX_FILES.into_iter().find(|index| {
                        filter.allows(&super::fs::join_rel(&rel, index), false)
                            && entry.path().join(index).is_file()
                    })?;
                    (entry.path().join(index), format!("{encoded}/"))
                } else if crate::file_ext::has_extension_in(&name, &["html", "htm"]) {
                    (entry.path(), encoded.to_string())
                } else {
                    return None;
                };
                let title = super::fs::read_head(&file, TITLE_SNIFF_BYTES)
                    .ok()
                    .and_then(|head| super::link_title::html_title(&String::from_utf8_lossy(&head)))
                    .unwrap_or(name);
                let modified_ms = std::fs::metadata(&file)
                    .ok()
                    .and_then(|metadata| super::fs::modified_ns(&metadata))
                    .unwrap_or_default()
                    / 1_000_000;
                Some(Page {
                    href,
                    title,
                    modified_ms,
                })
            })
            .collect();
        pages.sort_by(|a, b| {
            b.modified_ms
                .cmp(&a.modified_ms)
                .then_with(|| a.title.cmp(&b.title))
        });
        Ok(pages)
    })
    .await
}

#[derive(Clone, Copy)]
enum Message {
    NotFound,
    LoginRequired,
    Unavailable,
    NoSiteAddress,
    NoPages,
}

/// 画面の表示言語。WebLAV の画面で選んだ言語の Cookie はこのポートにも届くので、それに合わせる。
fn is_japanese(headers: &HeaderMap) -> bool {
    let chosen = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| pair.trim().strip_prefix("WEBLAV_LOCALE="));
    match chosen {
        Some(locale) => locale == "ja",
        None => headers
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|languages| languages.trim_start().starts_with("ja")),
    }
}

impl Message {
    fn text(self, ja: bool) -> &'static str {
        match (self, ja) {
            (Self::NotFound, true) => "ページが見つかりません。",
            (Self::NotFound, false) => "Page not found.",
            (Self::LoginRequired, true) => "ログインが必要です。WebLAV から開いてください。",
            (Self::LoginRequired, false) => "Log in and open this page from WebLAV.",
            (Self::Unavailable, true) => "ページを開けません。",
            (Self::Unavailable, false) => "This page can't be opened.",
            (Self::NoSiteAddress, true) => {
                "このアドレスからは開けません。config.toml の [sites] に public_url を書いてください。"
            }
            (Self::NoSiteAddress, false) => {
                "This page can't be opened from this address. Set public_url under [sites] in config.toml."
            }
            (Self::NoPages, true) => "ページがありません。",
            (Self::NoPages, false) => "No pages.",
        }
    }
}

fn message_page(headers: &HeaderMap, status: StatusCode, message: Message) -> Response {
    let ja = is_japanese(headers);
    let text = message.text(ja);
    (
        status,
        page(ja, text, &format!("<p>{}</p>", encode_text(text))),
    )
        .into_response()
}

fn list_page(headers: &HeaderMap, heading: &str, pages: &[Page]) -> Response {
    let ja = is_japanese(headers);
    let body = if pages.is_empty() {
        format!("<p>{}</p>", Message::NoPages.text(ja))
    } else {
        let items: String = pages
            .iter()
            .map(|page| {
                format!(
                    "<li><a href=\"{}\">{}</a></li>",
                    encode_double_quoted_attribute(&page.href),
                    encode_text(&page.title)
                )
            })
            .collect();
        format!("<ul>{items}</ul>")
    };
    let body = format!("<h1>{}</h1>{body}", encode_text(heading));
    page(ja, heading, &body).into_response()
}

fn page(ja: bool, title: &str, body: &str) -> impl IntoResponse + use<> {
    let html = format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{}</title><style>{PAGE_STYLE}</style></head><body><main>{body}</main></body></html>",
        if ja { "ja" } else { "en" },
        encode_text(title),
    );
    (
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Html(html),
    )
}

/// 色は WebLAV の画面 (`frontend/src/routes/layout.css`) の中性色と差し色に合わせる。
const PAGE_STYLE: &str = "\
:root{color-scheme:light dark}\
body{margin:0;background:light-dark(#f7f7f5,#161615);color:light-dark(#1a1a18,#ececea);font:16px/1.6 system-ui,sans-serif}\
main{max-width:48rem;margin:0 auto;padding:2rem 1rem}\
h1{margin:0 0 1rem;font-size:1.25rem}\
ul{margin:0;padding:0;list-style:none;border-top:1px solid light-dark(#e4e4df,#33332f)}\
li{border-bottom:1px solid light-dark(#e4e4df,#33332f)}\
a{display:block;padding:.625rem .25rem;color:light-dark(#146e6b,#5cc4bf);text-decoration:none}\
a:hover{text-decoration:underline}";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_target_splits_the_id_and_the_rest() {
        for (path, expected) in [
            ("/~5/", Some((5, "", true))),
            ("/~5", Some((5, "", false))),
            ("/~5/a/b.html", Some((5, "a/b.html", true))),
            ("/~05/", None),
            ("/~+5/", None),
            ("/~x/", None),
            ("/5/", None),
        ] {
            let parsed = SiteTarget::parse(path, "/~").map(|t| (t.id, t.raw_rest, t.has_slash));
            assert_eq!(parsed, expected, "{path}");
        }
    }

    #[test]
    fn root_paths_are_rescued_only_from_a_page_of_a_site() {
        let rescued = |referer: Option<&str>| {
            let mut headers = HeaderMap::new();
            headers.insert(header::HOST, HeaderValue::from_static("pc.local:8360"));
            if let Some(referer) = referer {
                headers.insert(
                    header::REFERER,
                    referer.parse().expect("ヘッダー値にできるはず"),
                );
            }
            rescue_root_path(&Uri::from_static("/assets/app.js?v=1"), &headers)
        };
        assert_eq!(
            rescued(Some("http://pc.local:8360/~5/docs/")).as_deref(),
            Some("/~5/assets/app.js?v=1")
        );
        assert_eq!(rescued(None), None);
        assert_eq!(rescued(Some("http://pc.local:8370/~5/")), None);
        assert_eq!(rescued(Some("http://pc.local:8360/other")), None);
    }
}
