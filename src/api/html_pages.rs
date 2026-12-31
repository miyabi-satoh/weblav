//! フォルダーを HTML ページとして開く (`contents.html_pages`)。
//!
//! 中の HTML を、作った人のスクリプトごと動かす。手元の HTML ファイルをブラウザーで直接開いたのと同じくらいに
//! 動けばよいので、WebLAV と同じポートで配り、CSP の `sandbox` で WebLAV と別の、どこでもないオリジンにする。
//! スクリプトは WebLAV の画面・API・Cookie のどれにも届かない (代わりに `localStorage` も使えない)。
//!
//! どこでもないオリジンのページからの要求には、`SameSite=Strict` のセッションの Cookie が付かない。画像・CSS・
//! スクリプトも、中のリンクで移る次のページもそうなので、だれが見ているかを Cookie では確かめられない。
//! そこで道を2つに分ける。
//! - `/html/{id}/…` (`enter`): 画面のリンク・QR コード・ブックマークが指す、変わらないアドレス。
//!   Cookie で公開範囲を確かめ、推測できない鍵の入った下のアドレスへ送る。
//! - `/html-files/{id}/{鍵}/…` (`serve`): ファイルを出す。鍵を受け取った人として、公開範囲をファイル1つごとに確かめる。
//!   鍵は受け取った端末の IP アドレスでだけ使える。アドレスをほかの端末に送っても、`/html/{id}/…` へ送り直され、
//!   開いた人のログインで確かめられる。同じ IP アドレスに見える人 (同じ端末・同じ NAT の内側) がログインせずに
//!   開いたときだけは、サイトの中からの要求と見分けられず、鍵が切れるまで渡した相手として見える。

use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use html_escape::{encode_double_quoted_attribute, encode_text};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use tower_sessions::Session;
use utoipa_axum::router::OpenApiRouter;

use super::contents::{
    ContentType, ensure_viewable, folder_path, modified_at_millis, path_is_dir, resolve_path,
    serve_revalidated,
};
use crate::auth::{AuthUser, Viewer};
use crate::error::AppError;
use crate::state::AppState;

/// パスの1区切りとして書けない文字だけを `%XX` にする。
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// フォルダーを開いたときに出すファイル。先にあるものを使う。
pub(super) const INDEX_FILES: [&str; 2] = ["index.html", "index.htm"];

/// 一覧に出す題を読む、HTML の先頭のバイト数。
const TITLE_SNIFF_BYTES: u64 = 64 * 1024;

/// サイトのファイルに付ける CSP。`allow-same-origin` を付けないことで、WebLAV と別のオリジンにする。
/// `allow-popups-to-escape-sandbox` は、新しいタブで開いた外のサイトを、ふつうに動かすため。
const SANDBOX: &str = "sandbox allow-scripts allow-forms allow-modals allow-popups \
    allow-popups-to-escape-sandbox allow-downloads allow-pointer-lock allow-presentation";

/// 鍵を、最後に使ってからどれだけ残すか。開いたままのページで、後から読む画像が途切れない長さにする。
/// 切れても、次にページを開いたときに `enter` からやり直すので、見る人は気づかない。
const KEY_LIFETIME: Duration = Duration::from_secs(12 * 60 * 60);

/// 開いている HTML ページの鍵。プロセスを終えると消える (→ `restart_page`)。
#[derive(Default)]
pub struct PageKeys(Mutex<HashMap<String, Grant>>);

/// 鍵を渡した相手。
#[derive(Clone, PartialEq)]
struct Holder {
    content_id: i64,
    /// ログインしていれば、そのセッション。ログアウトすると鍵も使えなくなる。
    session: Option<tower_sessions::session::Id>,
    ip: Option<String>,
}

struct Grant {
    holder: Holder,
    last_used: Instant,
}

impl PageKeys {
    /// `holder` の鍵。同じ相手には同じ鍵を渡し、開き直してもページのアドレスが変わらないようにする。
    fn issue(&self, holder: Holder, now: Instant) -> Result<String, AppError> {
        let mut keys = crate::sync::locked(&self.0);
        keys.retain(|_, grant| now.duration_since(grant.last_used) < KEY_LIFETIME);
        if let Some((key, grant)) = keys.iter_mut().find(|(_, grant)| grant.holder == holder) {
            grant.last_used = now;
            return Ok(key.clone());
        }
        let key = super::random_hex::<16>()?;
        keys.insert(
            key.clone(),
            Grant {
                holder,
                last_used: now,
            },
        );
        Ok(key)
    }

    /// `key` を渡した相手。`content_id` のものでない・`ip` の端末に渡していない・期限が切れたものは `None`。
    fn holder(&self, key: &str, content_id: i64, ip: Option<&str>, now: Instant) -> Option<Holder> {
        let mut keys = crate::sync::locked(&self.0);
        let grant = keys.get_mut(key)?;
        if grant.holder.content_id != content_id
            || grant.holder.ip.as_deref() != ip
            || now.duration_since(grant.last_used) >= KEY_LIFETIME
        {
            return None;
        }
        grant.last_used = now;
        Some(grant.holder.clone())
    }
}

pub(super) fn router() -> OpenApiRouter<AppState> {
    super::browser::redirecting_errors(
        OpenApiRouter::new()
            .route("/html/{id}", get(enter))
            .route("/html/{id}/", get(enter))
            .route("/html/{id}/{*path}", get(enter)),
    )
    .merge(OpenApiRouter::new().route("/html-files/{id}/{*path}", get(serve)))
    .layer(axum::middleware::from_fn(super::operations::with_client_ip))
}

/// 開いてよいかを確かめ、鍵の入ったアドレスへ送る。見られないものは、ほかの閲覧の口と同じく
/// ログインの画面かホームへ送る (→ `super::browser`)。
async fn enter(
    viewer: Viewer,
    session: Session,
    State(state): State<AppState>,
    uri: Uri,
) -> Result<Response, AppError> {
    let target = PageTarget::parse(uri.path(), "/html/").ok_or(AppError::NotFound)?;
    pages_root(&state, &viewer, target.id).await?;
    let holder = Holder {
        content_id: target.id,
        session: session.id().filter(|_| viewer.is_authenticated()),
        ip: super::operations::current_client_ip(),
    };
    let key = state.html_page_keys.issue(holder, Instant::now())?;
    Ok(temporary_redirect(&format!(
        "/html-files/{}/{key}/{}{}",
        target.id,
        target.raw_rest,
        query_suffix(&uri)
    )))
}

/// 送り直す先に引き継ぐ `?…`。無ければ空。
fn query_suffix(uri: &Uri) -> String {
    uri.query().map(|q| format!("?{q}")).unwrap_or_default()
}

/// `/html/5/a/b.html` のような、サイトの中の場所。
struct PageTarget<'a> {
    id: i64,
    /// 登録したフォルダーから先。アドレスに書かれたまま (`%XX` を戻していない)。
    raw_rest: &'a str,
}

impl<'a> PageTarget<'a> {
    fn parse(path: &'a str, prefix: &str) -> Option<Self> {
        let rest = path.strip_prefix(prefix)?;
        let (id, raw_rest) = rest.split_once('/').unwrap_or((rest, ""));
        // `+5` や `05` のように、同じものを指す別の書き方を作らない。
        let parsed: i64 = id.parse().ok()?;
        (parsed.to_string() == id).then_some(Self {
            id: parsed,
            raw_rest,
        })
    }

    /// 登録したフォルダーからの相対パス。末尾の `/` は落とす。
    fn rel(&self) -> Option<String> {
        let decoded = percent_decode_str(self.raw_rest).decode_utf8().ok()?;
        (!decoded.contains('\0')).then(|| decoded.trim_end_matches('/').to_string())
    }
}

/// HTML ページとして開くコンテンツの、題と登録したフォルダー。見られなければ、ほかの閲覧の口と同じエラーにする。
/// `contents::folder_root` で引いてから `html_pages` を見ると、HTML ページでないフォルダーのうち、ログインの
/// 要るものだけが 404 でなく 401 になるので、行を引くときに絞る。
async fn pages_root(
    state: &AppState,
    viewer: &Viewer,
    id: i64,
) -> Result<(String, String), AppError> {
    let row = sqlx::query!(
        "SELECT title, path FROM contents WHERE id = ? AND type = ? AND html_pages = 1",
        id,
        ContentType::Folder
    )
    .fetch_optional(&state.pool)
    .await?
    .ok_or(AppError::NotFound)?;
    ensure_viewable(&state.pool, viewer, id).await?;
    Ok((row.title, folder_path(row.path)?))
}

/// サイトのファイルを出す。エラーも、WebLAV の画面ではなく、その場の小さなページで伝える。
async fn serve(
    viewer: Viewer,
    session: Session,
    State(state): State<AppState>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let uri = request.uri().clone();
    let Some((target, key)) = PageTarget::parse(uri.path(), "/html-files/").and_then(|target| {
        // 鍵の後の `/` が無いと、中の相対パスの起点が1つ上にずれる。そのアドレスは配っていない。
        let (key, raw_rest) = target.raw_rest.split_once('/')?;
        Some((PageTarget { raw_rest, ..target }, key))
    }) else {
        return message_page(&headers, StatusCode::NOT_FOUND, Message::NotFound);
    };
    let ip = super::operations::current_client_ip();
    let holder = state
        .html_page_keys
        .holder(key, target.id, ip.as_deref(), Instant::now());
    let response = match holder {
        // 同じ端末を使うほかの人が、残っていたアドレスを開いた。自分のログインで入り直させる。
        // サイトの中のリンクや画像の要求には Cookie が付かないので、ここには当たらない。
        Some(holder) if viewer.is_authenticated() && session.id() != holder.session => {
            Err(AppError::Unauthorized)
        }
        Some(holder) => match viewer_of(&state, holder).await {
            Ok(viewer) => page_response(&state, &viewer, &target, request).await,
            Err(err) => Err(err),
        },
        None => Err(AppError::Unauthorized),
    };
    let mut response = match response {
        Ok(response) => response,
        // 鍵が使えない (期限切れ・再起動・ほかの端末から届いたアドレス) か、ログインが要る。
        Err(AppError::Unauthorized) if super::browser::wants_html(&headers) => {
            return restart_page(&headers, &target, &uri);
        }
        Err(AppError::Unauthorized) => {
            message_page(&headers, StatusCode::UNAUTHORIZED, Message::LoginRequired)
        }
        Err(AppError::NotFound) => message_page(&headers, StatusCode::NOT_FOUND, Message::NotFound),
        Err(err) => message_page(&headers, err.into_response().status(), Message::Unavailable),
    };
    allow_from_sandbox(&mut response);
    response
}

/// 鍵を渡した相手の、今の姿。渡した後のログアウト・削除・権限の変更が、次のファイルから効く。
async fn viewer_of(state: &AppState, holder: Holder) -> Result<Viewer, AppError> {
    let Some(id) = holder.session else {
        return Ok(Viewer::Anonymous);
    };
    let store = Arc::new(crate::session::Store::new(state.pool.clone()));
    Viewer::from_user(AuthUser::from_session(Session::new(Some(id), store, None), state).await)
}

/// サイトのページを別のオリジンにし、そのページから中のファイルを読めるようにする。
fn allow_from_sandbox(response: &mut Response) {
    let pdf = response.extensions().get::<ServedPdf>().is_some();
    let headers = response.headers_mut();
    if !pdf {
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(SANDBOX),
        );
    }
    // どこでもないオリジンから見ると、中のファイルもほかのサイトのもの。ES モジュール・フォント・`fetch` は CORS が要る。
    // 鍵を知らないページからは読めないので、だれにでも許してよい。
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("cross-origin"),
    );
}

/// `enter` からやり直させるページ。転送 (3xx) では、サイトの中のリンクから来たときに Cookie が付かないまま
/// `/html/` に届き、ログインしていない扱いになる。WebLAV のオリジンのこのページから移れば付く。
fn restart_page(headers: &HeaderMap, target: &PageTarget, uri: &Uri) -> Response {
    let location = format!(
        "/html/{}/{}{}",
        target.id,
        target.raw_rest,
        query_suffix(uri)
    );
    let ja = is_japanese(headers);
    // `<meta>` の移動はアドレスの `#…` を落とすので、スクリプトで足して移る。
    page_with_head(
        ja,
        "WebLAV",
        &format!(
            "<link rel=\"next\" href=\"{location}\">\
             <script>location.replace(document.querySelector('link').href+location.hash)</script>\
             <noscript><meta http-equiv=\"refresh\" content=\"0;url={location}\"></noscript>",
            location = encode_double_quoted_attribute(&location)
        ),
        "",
    )
    .into_response()
}

/// ブラウザーに覚えさせない転送。鍵が切れた後に、前の鍵へ送り続けないようにする。
fn temporary_redirect(location: &str) -> Response {
    let mut response = Redirect::to(location).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn page_response(
    state: &AppState,
    viewer: &Viewer,
    target: &PageTarget<'_>,
    request: Request,
) -> Result<Response, AppError> {
    let (title, root) = pages_root(state, viewer, target.id).await?;
    let rel = target.rel().ok_or(AppError::NotFound)?;
    let path = resolve_path(state, &root, &rel, Some(target.id)).await?;
    if !path_is_dir(&path).await? {
        return serve_file(&path, request).await;
    }
    if !target.raw_rest.is_empty() && !target.raw_rest.ends_with('/') {
        // 題の付いたフォルダーを `/` なしで開くと、中の相対パスが1つ上を起点に読まれる。
        return Ok(temporary_redirect(&format!(
            "{}/{}",
            request.uri().path(),
            query_suffix(request.uri())
        )));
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
            Ok(index) if !path_is_dir(&index).await? => return serve_file(&index, request).await,
            Ok(_) | Err(AppError::NotFound) => {}
            Err(err) => return Err(err),
        }
    }
    let (rel, pages) = pages_in(state, target.id, root, path).await?;
    let heading = match super::fs::rel_file_name(&rel) {
        "" => title,
        name => name.to_string(),
    };
    Ok(list_page(request.headers(), &heading, &pages))
}

/// PDF を出した応答の印。`sandbox` を付けるとブラウザーが表示しないので、外すのに使う (中のスクリプトは、
/// ブラウザーのページとしては動かない)。変わっていないと答える応答 (304) には種類が付かず、アドレスの名前は
/// 中身と違いうる (`a.pdf/index.html`・リンク) ので、出したファイルの種類で付ける。
#[derive(Clone)]
struct ServedPdf;

/// ファイルを、ふつうの Web サーバーと同じに出す。WebLAV の画面で付ける制限 (添付にする・CSP) は付けない。
async fn serve_file(path: &FsPath, request: Request) -> Result<Response, AppError> {
    let name = super::fs::file_name_lossy(path).unwrap_or_default();
    let mime = super::contents::with_utf8_charset(path, super::contents::mime_for(&name)).await;
    let mut response = serve_revalidated(path, &mime, request).await;
    if mime == "application/pdf" {
        response.extensions_mut().insert(ServedPdf);
    }
    Ok(response)
}

/// index.html の無いフォルダーを開いたときに並べるもの。
struct Page {
    href: String,
    title: String,
    /// index.html の無いフォルダー。開くと、その中の一覧が出る。
    listing: bool,
    modified_ms: i64,
}

/// 一覧の並び順。ファイルを新しい順に、その後にフォルダーを名前の順に並べる。
fn compare_pages(a: &Page, b: &Page) -> std::cmp::Ordering {
    // フォルダーの題の末尾の `/` は比べない。`trip` が `trip 2024` の後に来るため。
    let name = |page: &Page| page.title.trim_end_matches('/').to_owned();
    a.listing
        .cmp(&b.listing)
        .then_with(|| match a.listing {
            // フォルダーどうしは更新日時を比べない。
            true => std::cmp::Ordering::Equal,
            false => b.modified_ms.cmp(&a.modified_ms),
        })
        .then_with(|| name(a).cmp(&name(b)))
}

/// HTML のファイルの題。無い・読めないときは `None`。
/// 中身が手元に無いファイルも、読まずに `None` にする。読むとダウンロードが始まり、一覧を開くだけで全部が落ちてくるため
/// (→ docs/ui.md「画像のプレビュー」)。
fn page_title(file: &FsPath, metadata: &std::fs::Metadata) -> Option<String> {
    if super::cloud_files::is_online_only(metadata) {
        return None;
    }
    let head = super::fs::read_head(file, TITLE_SNIFF_BYTES).ok()?;
    let html = super::link_title::decode_html(&head, None)?;
    super::link_title::html_title(&html)
}

/// `dir` の直下の、開けるもの。HTML のファイルと index.html を持つフォルダーを新しい順に、その後にほかのフォルダーを名前の順に並べる。
/// ほかのフォルダーも並べるのは、Web サーバーの自動の一覧 (Apache・nginx など) と同じに、奥のページへ辿れるようにするため。
/// 中に HTML があるかは見ない。奥まで数えると、一覧を開くたびに中のすべてを読むことになる。
/// `_` で始まるものは、部品を置く場所として使われる名前なので並べない (開くことはできる)。
/// `root` は登録したフォルダー。`root` からの `dir` の相対パスと一緒に返す。
async fn pages_in(
    state: &AppState,
    id: i64,
    root: String,
    dir: PathBuf,
) -> Result<(String, Vec<Page>), AppError> {
    let filter = super::file_filter::FileFilter::load(&state.pool, id).await?;
    super::hidden::with_hidden(state, move |hidden| {
        // パターンは実体の綴りで照らす。アドレスの綴り (`a//b`・大文字と小文字の違い) では、外れるはずのものが出る。
        let root = std::fs::canonicalize(&root).map_err(|_| AppError::NotFound)?;
        let dir_rel = super::fs::rel_of(&root, &dir)?;
        let entries = std::fs::read_dir(&dir).map_err(|_| AppError::NotFound)?;
        let mut pages: Vec<Page> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let (name, kind) = hidden.visible_entry(&entry)?;
                let rel = super::fs::join_rel(&dir_rel, &name);
                if name.starts_with('_') || !filter.allows(&rel, kind.is_dir()) {
                    return None;
                }
                let encoded = utf8_percent_encode(&name, SEGMENT);
                let (file, href, listing) = if kind.is_dir() {
                    // 開いたときと同じ条件で選ぶ。リンクで外を指す index.html の題を、一覧に出さないため。
                    let index = INDEX_FILES.into_iter().find_map(|index| {
                        let file = super::fs::resolve_within(
                            &dir,
                            &super::fs::join_rel(&name, index),
                            hidden,
                        )
                        .ok()?;
                        (filter.allows(&super::fs::join_rel(&rel, index), false) && file.is_file())
                            .then_some(file)
                    });
                    let listing = index.is_none();
                    (
                        index.unwrap_or_else(|| entry.path()),
                        format!("{encoded}/"),
                        listing,
                    )
                } else if crate::file_ext::has_extension_in(&name, &["html", "htm"]) {
                    (entry.path(), encoded.to_string(), false)
                } else {
                    return None;
                };
                let metadata = std::fs::metadata(&file).ok();
                let title = if listing {
                    format!("{name}/")
                } else {
                    metadata
                        .as_ref()
                        .and_then(|metadata| page_title(&file, metadata))
                        .unwrap_or(name)
                };
                let modified_ms = metadata
                    .and_then(|metadata| modified_at_millis(&metadata))
                    .unwrap_or_default();
                Some(Page {
                    href,
                    title,
                    listing,
                    modified_ms,
                })
            })
            .collect();
        pages.sort_by(compare_pages);
        Ok((dir_rel, pages))
    })
    .await
}

#[derive(Clone, Copy)]
enum Message {
    NotFound,
    LoginRequired,
    Unavailable,
    NoPages,
}

/// 画面の表示言語。WebLAV の画面で選んだ言語の Cookie が付いていれば、それに合わせる (サイトの中のリンクから来たときは付かない)。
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
    page_with_head(ja, title, "", body)
}

fn page_with_head(ja: bool, title: &str, head: &str, body: &str) -> impl IntoResponse + use<> {
    let html = format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{}</title>{head}<style>{PAGE_STYLE}</style></head><body><main>{body}</main></body></html>",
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

    /// OneDrive の「オンラインのみ」のファイルは、一覧の題のために読むと全部ダウンロードされるので読まない。
    #[cfg(windows)]
    #[test]
    fn the_title_of_an_online_only_page_is_not_read() {
        let root = super::super::cloud_files::placeholders::SyncRoot::new(
            "html-pages-online-only",
            &[("report.html", b"<title>Report</title>")],
        );
        let file = root.path().join("report.html");
        let metadata = std::fs::metadata(&file).expect("ファイルの情報を読めなかった");
        assert_eq!(page_title(&file, &metadata), None);
        assert_eq!(root.fetches(), 0, "題のために中身を取りに来た");
    }

    #[test]
    fn pages_are_sorted_newest_first_and_then_folders_by_name() {
        let page = |title: &str, listing, modified_ms| Page {
            href: String::new(),
            title: title.to_owned(),
            listing,
            modified_ms,
        };
        let mut pages = [
            page("trip 2024/", true, 9),
            page("old", false, 1),
            page("trip/", true, 1),
            page("b", false, 2),
            page("a", false, 2),
        ];
        pages.sort_by(compare_pages);
        let titles: Vec<_> = pages.iter().map(|page| page.title.as_str()).collect();
        assert_eq!(titles, ["a", "b", "old", "trip/", "trip 2024/"]);
    }

    #[test]
    fn page_target_splits_the_id_and_the_rest() {
        for (path, expected) in [
            ("/html/5", Some((5, ""))),
            ("/html/5/", Some((5, ""))),
            ("/html/5/a/b.html", Some((5, "a/b.html"))),
            ("/html/05/", None),
            ("/html/+5/", None),
            ("/html/x/", None),
        ] {
            let parsed = PageTarget::parse(path, "/html/").map(|t| (t.id, t.raw_rest));
            assert_eq!(parsed, expected, "{path}");
        }
    }

    #[test]
    fn a_key_works_only_for_its_content_and_device_until_it_expires() {
        let keys = PageKeys::default();
        let start = Instant::now();
        let holder = Holder {
            content_id: 5,
            session: None,
            ip: Some("192.168.1.10".to_string()),
        };
        let key = keys.issue(holder.clone(), start).expect("鍵を作れるはず");
        let ip = Some("192.168.1.10");
        assert!(keys.holder(&key, 5, ip, start).is_some());
        assert!(keys.holder(&key, 6, ip, start).is_none(), "ほかのサイト");
        assert!(
            keys.holder(&key, 5, Some("192.168.1.11"), start).is_none(),
            "ほかの端末"
        );
        assert!(keys.holder("0", 5, ip, start).is_none(), "知らない鍵");
        assert_eq!(
            keys.issue(holder.clone(), start).expect("鍵を作れるはず"),
            key,
            "同じ相手には同じ鍵"
        );
        for other in [
            Holder {
                content_id: 6,
                ..holder.clone()
            },
            Holder {
                session: Some(tower_sessions::session::Id(1)),
                ..holder.clone()
            },
            Holder {
                ip: Some("192.168.1.11".to_string()),
                ..holder.clone()
            },
        ] {
            assert_ne!(
                keys.issue(other, start).expect("鍵を作れるはず"),
                key,
                "違う相手には違う鍵"
            );
        }
        // 使うたびに延びる。
        let used = start + KEY_LIFETIME - Duration::from_secs(1);
        assert!(keys.holder(&key, 5, ip, used).is_some());
        let used_again = used + KEY_LIFETIME - Duration::from_secs(1);
        assert!(keys.holder(&key, 5, ip, used_again).is_some());
        let expired = used_again + KEY_LIFETIME;
        assert!(keys.holder(&key, 5, ip, expired).is_none(), "期限切れ");
        assert_ne!(keys.issue(holder, expired).expect("鍵を作れるはず"), key);
    }
}
