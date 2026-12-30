//! リンクの作成・編集時に、URL のページからタイトルと説明を取る。
//! リンクのカードに出す情報 (画像・サイト名・更新日時・アイコン) と画像も、ここで取る (→ `link_preview`)。
//!
//! 取れなかったときは呼び出し側が判断する (タイトルなら URL のホスト名にする等)。
//! 取得の失敗で呼び出し元の処理を止めないため、ここでは理由を返さずフィールドごとに
//! `None` にまとめる。
//!
//! 取得先はログイン済みなら誰でも指定できる。サーバーと同じ LAN の機器を突くのに
//! 使われないよう、公開アドレスにだけ接続する (`PublicOnlyResolver`)。リダイレクト先にも
//! 同じ判定が掛かる。外向きの通信はこのモジュールだけに閉じる (URL のファイルの中継も、開くのはここ)。

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::time::Duration;

use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use ureq::{Agent, ResponseExt};

use super::page_dates;
use crate::error::{AppError, run_blocking};

/// 取得全体の時間切れ。作成のボタンを押してから待たされる時間の上限になる。
const TIMEOUT: Duration = Duration::from_secs(5);

/// 読む本文の上限。`og:title` と `<title>` は `<head>` にあるので、巨大なページは先頭だけを読む。
/// YouTube の動画のページは `<head>` の前に 700KB ほどのスクリプトを置くので、それが収まる大きさにする。
/// 同時に取りに行くのは数件 (`link_preview::MAX_CONCURRENT_FETCHES`) なので、メモリは数 MB に収まる。
const MAX_BODY_BYTES: u64 = 2 * 1024 * 1024;

/// タイトルの長さの上限 (文字数)。長い `<title>` (SEO 用の文言など) をそのまま入れない。
const MAX_TITLE_CHARS: usize = 200;

/// 説明の長さの上限 (文字数)。`og:description` はタイトルより長いことが多いため別に持つ。
const MAX_DESCRIPTION_CHARS: usize = 500;

const MAX_REDIRECTS: u32 = 3;

/// URL のページから取ったタイトルと説明。それぞれ取れなかった・空だったときは `None`。
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct LinkMetadata {
    pub title: Option<String>,
    pub description: Option<String>,
    /// URL の拡張子で決まらないファイルの、相手の応答から決めた名前 (→ `remote_file::file_name_from_response`)。
    pub file_name: Option<String>,
}

/// ページのタイトルと説明を返す。取れない・読めないときはどちらも `None`。
pub(super) async fn fetch_link_metadata(url: &str) -> Result<LinkMetadata, AppError> {
    let url = url.to_string();
    run_blocking(move || fetch_link_metadata_blocking(&url)).await
}

fn fetch_link_metadata_blocking(url: &str) -> LinkMetadata {
    fetch_page(url).unwrap_or_default()
}

/// スキームが省かれた URL (`example.com/x`) に付けるスキームを決め、補った URL を返す。
/// 相手のページの中身も返す。取れなければ空のもの (試し終えているので、呼び出し側は取り直さない)。
/// - LAN の相手: 試さずに `http://`。LAN へは接続しない決まりで試せず、LAN の機器は http でしか応答しないものが多いため
/// - それ以外: `https://`、応答が無ければ `http://` を試す。どちらも無ければ `https://`
pub(super) async fn choose_scheme(
    without_scheme: &str,
) -> Result<(String, LinkMetadata), AppError> {
    let without_scheme = without_scheme.to_string();
    run_blocking(move || {
        if is_lan_host(&without_scheme) {
            return (format!("http://{without_scheme}"), LinkMetadata::default());
        }
        let (url, metadata) = choose_scheme_by_response(&without_scheme, fetch_page);
        (url, metadata.unwrap_or_default())
    })
    .await
}

fn choose_scheme_by_response(
    without_scheme: &str,
    fetch: impl Fn(&str) -> Option<LinkMetadata>,
) -> (String, Option<LinkMetadata>) {
    for scheme in ["https", "http"] {
        let url = format!("{scheme}://{without_scheme}");
        if let Some(metadata) = fetch(&url) {
            return (url, Some(metadata));
        }
    }
    (format!("https://{without_scheme}"), None)
}

/// ホストが LAN の相手か。IP ならそのアドレスで、名前なら `.local` か、引いた先がすべて公開アドレスでないかで決める。
/// 名前を引けなければ LAN とはみなさない。
fn is_lan_host(without_scheme: &str) -> bool {
    let Ok(uri) = format!("http://{without_scheme}").parse::<ureq::http::Uri>() else {
        return false;
    };
    let Some(host) = uri.host() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return !is_public(ip);
    }
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    if name.ends_with(".local") {
        return true;
    }
    match (name.as_str(), 0).to_socket_addrs() {
        Ok(addrs) => {
            let addrs: Vec<_> = addrs.collect();
            !addrs.is_empty() && addrs.iter().all(|addr| !is_public(addr.ip()))
        }
        Err(_) => false,
    }
}

/// ページと画像を取る口。全体を `TIMEOUT` で切る。
fn agent() -> Agent {
    public_only_agent(Agent::config_builder().timeout_global(Some(TIMEOUT)))
}

/// 公開アドレスにだけつなぐ取得の口。外へつなぐ取得は、どれもこれを通す。
/// 時間切れの決め方だけを呼び出し側が `config` で渡す。
fn public_only_agent(config: ureq::config::ConfigBuilder<ureq::typestate::AgentScope>) -> Agent {
    let config = config
        .max_redirects(MAX_REDIRECTS)
        .http_status_as_error(false)
        // 環境変数のプロキシを使うと、接続先の判定が回避される。
        .proxy(None)
        .user_agent("WebLAV")
        .tls_config(super::native_tls_config())
        .build();
    Agent::with_parts(config, DefaultConnector::default(), PublicOnlyResolver)
}

/// ファイルの中継で、応答の頭が届くまでの上限。ページの取得 (`TIMEOUT`) より長くするのは、
/// 動画の配信元などが Range の頭を返すまでに時間の掛かることがあるため。
const FILE_RESPONSE_TIMEOUT: Duration = Duration::from_secs(15);

/// ファイルの中継で、本文を受け取り終えるまでの上限。閲覧側が読む速さで受け取るので、
/// 動画を見ている間はつながったままになる。止まった相手のためにスレッドを持ち続けないための上限で、
/// 切れても動画はブラウザーが Range で続きを頼み直す。
const FILE_BODY_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// URL のファイルを中継するために開く (→ `remote_file`)。`range` は閲覧側の `Range` をそのまま渡す。
/// 応答が無ければ `None` (状態の判断は呼び出し側)。
pub(super) fn open_file_blocking(
    url: &str,
    range: Option<&str>,
) -> Option<ureq::http::Response<ureq::Body>> {
    let agent = public_only_agent(
        Agent::config_builder()
            .timeout_connect(Some(TIMEOUT))
            .timeout_recv_response(Some(FILE_RESPONSE_TIMEOUT))
            .timeout_recv_body(Some(FILE_BODY_TIMEOUT)),
    );
    let mut request = agent.get(url);
    if let Some(range) = range {
        request = request.header("Range", range);
    }
    request.call().ok()
}

/// ページを取り、タイトルと説明を返す。相手から応答が無い・本文を読み切れなければ `None`
/// (応答があれば、エラーの状態や HTML でないときも中身が空の `Some`)。
fn fetch_page(url: &str) -> Option<LinkMetadata> {
    let mut response = agent().get(url).call().ok()?;
    if !response.status().is_success() {
        return Some(LinkMetadata::default());
    }
    let Some(html) = read_html(&mut response).ok()? else {
        return Some(LinkMetadata {
            file_name: response_file_name(&response),
            ..LinkMetadata::default()
        });
    };
    Some(extract_metadata(&html))
}

/// ヘッダーの値。無い・文字列として読めないときは `None`。
fn header_str<'a>(headers: &'a ureq::http::HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// HTML でない応答の、ファイルとして開くときの名前 (→ `remote_file::file_name_from_response`)。
pub(super) fn response_file_name(response: &ureq::http::Response<ureq::Body>) -> Option<String> {
    let header = |name: &str| header_str(response.headers(), name);
    super::remote_file::file_name_from_response(
        &response.get_uri().to_string(),
        header("content-type"),
        header("content-disposition"),
        header("content-length").and_then(|value| value.parse().ok()),
    )
}

/// 本文を読み切れなかった (時間切れ・切断)。HTML でないページと分けるのは、空の情報で前回の情報を上書きしないため。
struct BodyReadFailed;

/// HTML の応答の本文を、先頭から `MAX_BODY_BYTES` まで読み、文字列にする。
/// HTML でない・宣言の文字コードで読めないときは `Ok(None)`。
fn read_html(
    response: &mut ureq::http::Response<ureq::Body>,
) -> Result<Option<String>, BodyReadFailed> {
    let content_type = header_str(response.headers(), "content-type").map(str::to_owned);
    let is_html = content_type
        .as_deref()
        .is_some_and(|value| value.to_ascii_lowercase().contains("html"));
    if !is_html {
        return Ok(None);
    }
    // `limit` は超えると読んだ分まで捨ててエラーにするので、先頭から上限までを自分で切り取る。
    // 大きいページ (GitHub など) でも、`<head>` は先頭にある。
    let mut body = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(MAX_BODY_BYTES)
        .read_to_end(&mut body)
        .map_err(|_| BodyReadFailed)?;
    Ok(decode_html(&body, content_type.as_deref()))
}

/// `<meta>` から文字コードを探す、本文の先頭の長さ。WHATWG の HTML の決まり (encoding sniffing の prescan) と同じ値。
const CHARSET_PRESCAN_BYTES: usize = 1024;

/// 本文を、ページが宣言した文字コードで読む。日本語のページには Shift_JIS・EUC-JP のものがまだあるため。
/// 宣言を探す順は WHATWG の HTML の決まりに倣う (BOM → HTTP の `Content-Type` の `charset` → 先頭の `<meta>`)。
/// 宣言が無ければ UTF-8 で読む。
///
/// 宣言の文字コードで読めない字があれば、化けた題を作らず諦める (呼び出し側がホスト名にする)。
/// 当て推量で別の文字コードを試すと、読めてしまった化けた題が残るため。
/// ただし上限で切った末尾の、途中で切れた1文字は落として読む。
pub(super) fn decode_html(body: &[u8], content_type: Option<&str>) -> Option<String> {
    let (encoding, bom_len) = encoding_rs::Encoding::for_bom(body).unwrap_or_else(|| {
        let declared = content_type
            .and_then(http_charset)
            .or_else(|| meta_charset(body));
        (declared.unwrap_or(encoding_rs::UTF_8), 0)
    });
    let body = &body[bom_len..];
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let mut text =
        String::with_capacity(decoder.max_utf8_buffer_length_without_replacement(body.len())?);
    // `last` を false にすると、末尾で途中まで来た1文字は誤りにせず、読まずに残る。
    match decoder.decode_to_string_without_replacement(body, &mut text, false) {
        (encoding_rs::DecoderResult::InputEmpty, _) => Some(text),
        _ => None,
    }
}

/// `Content-Type` の `charset` (`text/html; charset=Shift_JIS` など)。知らない名前なら `None`。
fn http_charset(content_type: &str) -> Option<&'static encoding_rs::Encoding> {
    content_type.split(';').skip(1).find_map(|param| {
        let (name, value) = param.split_once('=')?;
        if !name.trim().eq_ignore_ascii_case("charset") {
            return None;
        }
        encoding_rs::Encoding::for_label(
            value
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .as_bytes(),
        )
    })
}

/// 本文の先頭の `<meta charset="…">` か `<meta http-equiv="Content-Type" content="…; charset=…">`。
/// HTML の決まりどおり、ここで UTF-16 とあれば UTF-8 と読み、`x-user-defined` は windows-1252 と読む。
fn meta_charset(body: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    let head = body[..body.len().min(CHARSET_PRESCAN_BYTES)].to_ascii_lowercase();
    let mut rest = head.as_slice();
    while let Some(start) = find_bytes(rest, b"<meta") {
        let after = &rest[start + b"<meta".len()..];
        let end = after.iter().position(|&b| b == b'>').unwrap_or(after.len());
        let tag = &after[..end];
        rest = &after[end..];
        // `<metadata>` のような別の要素を拾わない。
        if !tag
            .first()
            .is_some_and(|&b| b.is_ascii_whitespace() || b == b'/')
        {
            continue;
        }
        if let Some(encoding) = charset_in_meta(tag) {
            return Some(match encoding {
                e if e == encoding_rs::UTF_16LE || e == encoding_rs::UTF_16BE => encoding_rs::UTF_8,
                e if e == encoding_rs::X_USER_DEFINED => encoding_rs::WINDOWS_1252,
                e => e,
            });
        }
    }
    None
}

/// `<meta` の後ろ (小文字にしたもの) から、文字コードの名前を読む。
/// `charset` の属性か、`http-equiv="content-type"` があるときの `content` の中の `charset=` を見る。
fn charset_in_meta(tag: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    let pragma =
        find_bytes(tag, b"http-equiv").is_some() && find_bytes(tag, b"content-type").is_some();
    let mut offset = 0;
    while let Some(found) = find_bytes(&tag[offset..], b"charset") {
        let at = offset + found;
        offset = at + b"charset".len();
        // `charset` の属性そのものは、前が空白か `/`。`content` の中なら、前は `;` か空白。
        let is_attribute = tag[..at]
            .last()
            .is_some_and(|&b| b.is_ascii_whitespace() || b == b'/');
        if !is_attribute && !pragma {
            continue;
        }
        let value = tag[offset..].trim_ascii_start();
        let Some(value) = value.strip_prefix(b"=") else {
            continue;
        };
        let value = value.trim_ascii_start();
        let value = value
            .strip_prefix(b"\"")
            .or_else(|| value.strip_prefix(b"'"))
            .unwrap_or(value);
        let len = value
            .iter()
            .position(|&b| matches!(b, b'"' | b'\'' | b';' | b'/') || b.is_ascii_whitespace())
            .unwrap_or(value.len());
        if let Some(encoding) = encoding_rs::Encoding::for_label(&value[..len]) {
            return Some(encoding);
        }
    }
    None
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// リンクのカードに出す、ページの情報。URL は相手のページを基準に解決した、`http`・`https` の絶対 URL。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct PageCard {
    pub title: Option<String>,
    /// ページの説明。リンクの詳しい表示に出す (→ docs/ui.md「リンクのカード」)。
    pub description: Option<String>,
    pub site_name: Option<String>,
    /// ページを最後に更新した日時 (無ければ公開した日時)。形は `page_dates::updated_at`。
    pub updated_at: Option<String>,
    pub image_url: Option<String>,
    pub icon_url: Option<String>,
    /// HTML でないファイルの、ファイルとして開くときの名前 (→ `remote_file::file_name_from_response`)。
    pub file_name: Option<String>,
}

/// キャッシュの決まり (RFC 9111) に使う応答のヘッダー。値は相手が送ったまま。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct CacheHeaders {
    pub cache_control: Option<String>,
    pub expires: Option<String>,
    pub date: Option<String>,
    pub age: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

/// カードの情報を取り直した結果。
#[derive(Debug)]
pub(super) enum CardFetch {
    /// 前回から変わっていない (304)。
    NotModified(CacheHeaders),
    Fetched {
        card: PageCard,
        headers: CacheHeaders,
    },
    /// ページが無くなっていた (404・410)。
    Gone(CacheHeaders),
    /// 応答が無い・エラーの状態だった。前回の情報を使い続ける。
    Failed,
}

/// カードの情報を取る。前回の検証子 (`ETag`・`Last-Modified`) があれば、条件付きで取り直す。
pub(super) fn fetch_card_blocking(
    url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> CardFetch {
    let mut request = agent().get(url);
    if let Some(etag) = etag {
        request = request.header("If-None-Match", etag);
    }
    if let Some(last_modified) = last_modified {
        request = request.header("If-Modified-Since", last_modified);
    }
    let Ok(mut response) = request.call() else {
        return CardFetch::Failed;
    };
    let headers = cache_headers(response.headers());
    if response.status() == ureq::http::StatusCode::NOT_MODIFIED {
        return CardFetch::NotModified(headers);
    }
    if matches!(
        response.status(),
        ureq::http::StatusCode::NOT_FOUND | ureq::http::StatusCode::GONE
    ) {
        return CardFetch::Gone(headers);
    }
    if !response.status().is_success() {
        return CardFetch::Failed;
    }
    // 相対の URL は、リダイレクトを辿った後のページを基準に解決する。
    let base = url::Url::parse(&response.get_uri().to_string()).ok();
    // 本文を読み切れなければ、前回の情報を使い続ける。空のカードで上書きすると、相手の更新の目印も覚えてしまい、
    // 次からは「変わっていない」と返されて空のまま戻らないため。
    let Ok(html) = read_html(&mut response) else {
        return CardFetch::Failed;
    };
    let mut card = match (html, base) {
        (Some(html), Some(base)) => extract_card(&html, &base),
        // HTML でないページ (PDF など) は、ホスト名とアイコンだけのカードになる。
        // 開き方の決まる種類なら、ファイルの行で出すための名前を覚える (→ docs/ui.md「URL のファイル」)。
        (_, base) => PageCard {
            icon_url: base.and_then(|base| default_icon(&base)),
            file_name: response_file_name(&response),
            ..PageCard::default()
        },
    };
    // ページに日時の書き込みが無ければ、HTTP の最終更新を使う。PDF などの HTML でないものも、これで日時が付く。
    if card.updated_at.is_none() {
        card.updated_at = headers.last_modified.as_deref().and_then(|last_modified| {
            page_dates::from_last_modified(last_modified, headers.date.as_deref())
        });
    }
    CardFetch::Fetched { card, headers }
}

fn cache_headers(headers: &ureq::http::HeaderMap) -> CacheHeaders {
    let get = |name: &str| header_str(headers, name).map(str::to_string);
    CacheHeaders {
        cache_control: get("cache-control"),
        expires: get("expires"),
        date: get("date"),
        age: get("age"),
        etag: get("etag"),
        last_modified: get("last-modified"),
    }
}

/// 画像を `max_bytes` まで読む。画像でない・大きすぎる・取れないときは `None`。
pub(super) fn fetch_image_blocking(url: &str, max_bytes: u64) -> Option<Vec<u8>> {
    let mut response = agent().get(url).call().ok()?;
    if !response.status().is_success() {
        return None;
    }
    // `image/*` と言わないものも、中身で画像と分かれば使う (favicon.ico を別の型で返すサーバーがある)。
    // HTML などの明らかに画像でないものだけを弾く。
    let is_text = header_str(response.headers(), "content-type")
        .is_some_and(|value| value.to_ascii_lowercase().starts_with("text/"));
    if is_text {
        return None;
    }
    response
        .body_mut()
        .with_config()
        .limit(max_bytes)
        .read_to_vec()
        .ok()
}

/// HTML からカードの情報を取り出す。
fn extract_card(html: &str, base: &url::Url) -> PageCard {
    let lower = html.to_ascii_lowercase();
    let image = extract_meta_content(html, &lower, "og:image", MAX_URL_CHARS)
        .or_else(|| extract_meta_content(html, &lower, "og:image:url", MAX_URL_CHARS))
        .or_else(|| extract_meta_content(html, &lower, "twitter:image", MAX_URL_CHARS));
    PageCard {
        title: extract_page_title(html, &lower),
        description: extract_page_description(html, &lower),
        site_name: extract_meta_content(html, &lower, "og:site_name", MAX_TITLE_CHARS),
        updated_at: page_dates::updated_at(html, &lower),
        image_url: image.and_then(|image| resolve_web_url(base, &image)),
        icon_url: extract_icon_href(html, &lower)
            .and_then(|href| resolve_web_url(base, &href))
            .or_else(|| default_icon(base)),
        file_name: None,
    }
}

/// `og:image` やアイコンの URL の長さの上限 (文字数)。これより長いものは壊れているとみなす。
const MAX_URL_CHARS: usize = 2048;

/// 相手のページを基準に URL を解決する。`http`・`https` 以外 (`data:` など) は使わない。
fn resolve_web_url(base: &url::Url, href: &str) -> Option<String> {
    let url = base.join(href.trim()).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
}

/// アイコンの指定が無いときに、ブラウザーと同じく探す場所。
fn default_icon(base: &url::Url) -> Option<String> {
    resolve_web_url(base, "/favicon.ico")
}

/// `<link rel="icon">` の `href`。SVG は縮められないので飛ばし、`icon` の指定が無ければ
/// `apple-touch-icon` を使う。
fn extract_icon_href(html: &str, lower: &str) -> Option<String> {
    let mut touch_icon = None;
    for attrs in tags(html, lower, "link") {
        let value = |name: &str| attr(&attrs, name).map(str::trim);
        let Some(href) = value("href").filter(|href| !href.is_empty()) else {
            continue;
        };
        let is_svg = value("type").is_some_and(|ty| ty.eq_ignore_ascii_case("image/svg+xml"))
            || href
                .to_ascii_lowercase()
                .split(['?', '#'])
                .next()
                .is_some_and(|path| path.ends_with(".svg"));
        if is_svg {
            continue;
        }
        let rel = value("rel").unwrap_or_default().to_ascii_lowercase();
        let mut tokens = rel.split_ascii_whitespace();
        if tokens.clone().any(|token| token == "icon") {
            return Some(decode_entities(href));
        }
        if touch_icon.is_none() && tokens.any(|token| token.starts_with("apple-touch-icon")) {
            touch_icon = Some(decode_entities(href));
        }
    }
    touch_icon
}

/// HTML からタイトルと説明を取り出す。本文の小文字化は 1 回だけ行い、各抽出で使い回す
/// (`<meta>`・`<title>` の位置探しに使う。長さは変わらないので位置は元の文字列でも合う)。
fn extract_metadata(html: &str) -> LinkMetadata {
    let lower = html.to_ascii_lowercase();
    LinkMetadata {
        title: extract_page_title(html, &lower),
        description: extract_page_description(html, &lower),
        file_name: None,
    }
}

/// 名前解決の結果から、公開アドレス以外を除く。
#[derive(Debug)]
struct PublicOnlyResolver;

impl Resolver for PublicOnlyResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let resolved = DefaultResolver::default().resolve(uri, config, timeout)?;
        // IPv4 を先に試す。ureq は先頭のアドレスに接続の持ち時間の大半を割くので、IPv6 に届かない
        // 回線で IPv6 が先に来ると、時間切れまで待ってから IPv4 を試す余裕が残らない。
        let mut kept = self.empty();
        // ADR: テストのビルドだけ、生きている TestServer のポートのループバックへつなぐ。取得の道筋を
        // 手元で確かめるためで、ほかのループバックや LAN は今までどおり断る (断ることのテストも残る)。
        // 通常のビルドでは `allows` が常に偽なので、公開アドレスに限る決まりは変わらない。
        let public = resolved
            .iter()
            .filter(|addr| is_public(addr.ip()) || test_server::allows(addr));
        for addr in public.clone().filter(|addr| addr.is_ipv4()) {
            kept.push(*addr);
        }
        for addr in public.filter(|addr| addr.is_ipv6()) {
            kept.push(*addr);
        }
        if kept.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(kept)
    }
}

#[cfg(not(test))]
mod test_server {
    #[inline]
    pub(super) fn allows(_: &std::net::SocketAddr) -> bool {
        false
    }
}

#[cfg(test)]
pub(crate) mod test_server {
    use std::collections::HashSet;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, LazyLock, Mutex};
    use std::thread::{self, JoinHandle};

    static PORTS: LazyLock<Mutex<HashSet<u16>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

    pub(super) fn allows(addr: &SocketAddr) -> bool {
        addr.ip().is_loopback()
            && PORTS
                .lock()
                .expect("ポートを読めるはず")
                .contains(&addr.port())
    }

    pub(crate) struct TestServer {
        addr: SocketAddr,
        requests: Arc<Mutex<Vec<String>>>,
        stopping: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl TestServer {
        pub(crate) fn start(responses: Vec<Vec<u8>>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("待ち受けられるはず");
            let addr = listener.local_addr().expect("アドレスを読めるはず");
            PORTS
                .lock()
                .expect("ポートを登録できるはず")
                .insert(addr.port());
            let requests = Arc::new(Mutex::new(Vec::new()));
            let stopping = Arc::new(AtomicBool::new(false));
            let thread_requests = Arc::clone(&requests);
            let thread_stopping = Arc::clone(&stopping);
            let thread = thread::spawn(move || {
                let mut responses = responses.into_iter();
                for stream in listener.incoming() {
                    let mut stream = stream.expect("接続を受けられるはず");
                    if thread_stopping.load(Ordering::SeqCst) {
                        break;
                    }
                    let mut head = Vec::new();
                    let mut byte = [0; 1];
                    // 要求を送らずに閉じる接続 (ほかのテストが空きのポートを確かめるときなど) は飛ばす
                    let mut complete = true;
                    while !head.ends_with(b"\r\n\r\n") {
                        if stream.read_exact(&mut byte).is_err() {
                            complete = false;
                            break;
                        }
                        head.push(byte[0]);
                    }
                    if !complete {
                        continue;
                    }
                    thread_requests
                        .lock()
                        .expect("要求を記録できるはず")
                        .push(String::from_utf8(head).expect("要求は UTF-8 のはず"));
                    let response = responses.next().expect("応答が足りるはず");
                    stream.write_all(&response).expect("応答を送れるはず");
                }
            });
            Self {
                addr,
                requests,
                stopping,
                thread: Some(thread),
            }
        }

        pub(crate) fn url(&self, path: &str) -> String {
            format!("http://{}{path}", self.addr)
        }

        pub(crate) fn requests(&self) -> Vec<String> {
            self.requests.lock().expect("要求を読めるはず").clone()
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            PORTS
                .lock()
                .expect("ポートを解除できるはず")
                .remove(&self.addr.port());
            self.stopping.store(true, Ordering::SeqCst);
            // テストが落ちて巻き戻している途中にもう一度 panic すると、プロセスごと止まって
            // どのテストが落ちたか分からなくなる。そのときはサーバーの後始末の失敗を問わない
            let connected = TcpStream::connect(self.addr);
            let joined = self.thread.take().map(JoinHandle::join);
            if !thread::panicking() {
                // サーバーの側で落ちていれば、そちらの理由を先に出す
                if let Some(joined) = joined {
                    joined.expect("サーバーは正常終了するはず");
                }
                connected.expect("待ち受けを終了できるはず");
            }
        }
    }
}

/// インターネット上の相手として接続してよいアドレスか。
/// `IpAddr::is_global` は安定版に無いため、除くものを自前で挙げる。
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => match embedded_v4(ip) {
            Some(embedded) => is_public_v4(embedded),
            None => is_public_v6(ip),
        },
    }
}

/// IPv6 の中に IPv4 が入っている形から、その IPv4 を取り出す。
/// IPv4-mapped (`::ffff:a.b.c.d`)、IPv4-compatible (`::a.b.c.d`)、NAT64 (`64:ff9b::/96`)、
/// 6to4 (`2002:aabb:ccdd::/48`) は、届く先が中の IPv4 になる。
fn embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = ip.segments();
    let v4_at = |hi: u16, lo: u16| {
        let [a, b] = hi.to_be_bytes();
        let [c, d] = lo.to_be_bytes();
        Ipv4Addr::new(a, b, c, d)
    };
    match s {
        [0, 0, 0, 0, 0, 0xffff, hi, lo] | [0, 0, 0, 0, 0, 0, hi, lo] => Some(v4_at(hi, lo)),
        [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] => Some(v4_at(hi, lo)),
        [0x2002, hi, lo, ..] => Some(v4_at(hi, lo)),
        _ => None,
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        // 「このネットワーク」(0.0.0.0/8) と、予約済みの 240.0.0.0/4。
        || a == 0
        || a >= 240
        // 共有アドレス空間 (100.64.0.0/10)。プロバイダ内の機器に当たる。
        || (a == 100 && (64..128).contains(&b))
        // IETF の特別用途 (192.0.0.0/24) と、機器の試験用 (198.18.0.0/15)。
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b == 18 || b == 19)))
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    // グローバルユニキャスト (2000::/3) だけを許す。ユニークローカル・リンクローカル・
    // 廃止されたサイトローカル (fec0::/10) など、それ以外は一括で除く。
    ip.segments()[0] & 0xe000 == 0x2000
}

/// ページのタイトル。`og:title` があればそれ、無ければ `<title>`。
/// `og:title` はサイト名を除いた短いタイトルになっていることが多いため、先に見る。
fn extract_page_title(html: &str, lower: &str) -> Option<String> {
    extract_meta_content(html, lower, "og:title", MAX_TITLE_CHARS)
        .or_else(|| extract_title(html, lower))
}

/// ページの説明。`og:description` があればそれ、無ければ `<meta name="description">`。
fn extract_page_description(html: &str, lower: &str) -> Option<String> {
    extract_meta_content(html, lower, "og:description", MAX_DESCRIPTION_CHARS)
        .or_else(|| extract_meta_content(html, lower, "description", MAX_DESCRIPTION_CHARS))
}

/// `<meta property="{name}" content="...">` (または `name="{name}"`) の `content` を
/// 整形して返す。`name` に一致し中身が空でない最初の `<meta>` を採る (空の `og:*` があっても
/// フォールバック先を塞がないよう、整形して空になるものは読み飛ばす)。
fn extract_meta_content(html: &str, lower: &str, name: &str, max_chars: usize) -> Option<String> {
    meta_contents(html, lower, name).find_map(|content| normalize_text(&content, max_chars))
}

/// `property` か `name` が `name` の `<meta>` の `content` を、出てくる順に生のまま返す。
/// 整形と、読めない値を読み飛ばすのは呼び出し側がする。属性の並びと引用符は問わない。
pub(super) fn meta_contents<'a>(
    html: &'a str,
    lower: &'a str,
    name: &'a str,
) -> impl Iterator<Item = String> + 'a {
    tags(html, lower, "meta").filter_map(move |attrs| {
        let matches_name = attrs.iter().any(|(attr, value)| {
            (attr == "property" || attr == "name") && value.trim().eq_ignore_ascii_case(name)
        });
        if !matches_name {
            return None;
        }
        attrs
            .into_iter()
            .find(|(attr, _)| attr == "content")
            .map(|(_, content)| content)
    })
}

/// タグの属性のうち、名前が `name` (小文字) の最初の値。
pub(super) fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(attr, _)| attr == name)
        .map(|(_, value)| value.as_str())
}

/// 名前の直後の文字が、名前の終わりか (空白・`>`・`/`)。`<metadata` を `<meta`、`</abbr` を `</a` と取り違えないため。
/// 文書の終わりも終わりとみなす (そこから先にタグは無いので、取り違えは起きない)。
fn ends_name(rest: &str) -> bool {
    rest.chars()
        .next()
        .is_none_or(|c| c.is_ascii_whitespace() || matches!(c, '>' | '/'))
}

/// `<name ...>` のタグを順に探し、属性を返す。`lower` は `html` を小文字にしたもの。
pub(super) fn tags<'a>(
    html: &'a str,
    lower: &'a str,
    name: &'a str,
) -> impl Iterator<Item = Vec<(String, String)>> + 'a {
    let open = format!("<{name}");
    let starts: Vec<usize> = lower
        .match_indices(open.as_str())
        .map(|(at, _)| at + open.len())
        .collect();
    starts
        .into_iter()
        .map_while(move |start| {
            // `to_ascii_lowercase` は長さを変えないので、位置は元の文字列でもそのまま使える。
            let tag = &html[start..];
            if !ends_name(tag) {
                return Some(None);
            }
            // 閉じの無いタグより後ろには、閉じたタグも無い。
            let end = tag.find('>')?;
            Some(Some(parse_attributes(&tag[..end])))
        })
        .flatten()
}

/// 中身を持つ要素 (`<a>`・`<title>`・`<script>`)。`inner` は開きタグと閉じタグの間の位置。
pub(super) struct Element {
    pub attrs: Vec<(String, String)>,
    pub inner: std::ops::Range<usize>,
}

/// `<name ...>...</name>` の要素を順に探す。`lower` は `html` を小文字にしたもの。
/// 次の要素は閉じタグの後ろから探す。`<script>` の中の文字列にある `<script` を、要素と取り違えないため。
/// 閉じタグの無い要素より後ろには、閉じた要素も無いので、そこで終える。
pub(super) fn elements<'a>(
    html: &'a str,
    lower: &'a str,
    name: &'a str,
) -> impl Iterator<Item = Element> + 'a {
    let open = format!("<{name}");
    let close = format!("</{name}");
    let mut from = 0;
    std::iter::from_fn(move || {
        loop {
            let start = from + lower[from..].find(open.as_str())? + open.len();
            from = start;
            if !ends_name(&lower[start..]) {
                continue;
            }
            let tag_end = start + lower[start..].find('>')?;
            let inner_start = tag_end + 1;
            let inner_end = lower[inner_start..]
                .match_indices(close.as_str())
                .map(|(at, _)| inner_start + at)
                .find(|&at| ends_name(&lower[at + close.len()..]))?;
            from = inner_end + close.len();
            return Some(Element {
                attrs: parse_attributes(&html[start..tag_end]),
                inner: inner_start..inner_end,
            });
        }
    })
}

/// タグの中の `名前=値` を順に取る。名前は小文字にする。値は `"..."`・`'...'`・引用符なしのどれか。
fn parse_attributes(tag: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let mut rest = tag.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
    while !rest.is_empty() {
        let name_end = rest
            .find(|c: char| c == '=' || c.is_whitespace() || c == '/')
            .unwrap_or(rest.len());
        let name = rest[..name_end].to_ascii_lowercase();
        rest = rest[name_end..].trim_start();
        let mut value = String::new();
        if let Some(after_eq) = rest.strip_prefix('=') {
            let after_eq = after_eq.trim_start();
            let (raw, tail) = match after_eq.chars().next() {
                Some(quote @ ('"' | '\'')) => {
                    let inner = &after_eq[1..];
                    match inner.find(quote) {
                        Some(end) => (&inner[..end], &inner[end + 1..]),
                        None => (inner, ""),
                    }
                }
                _ => {
                    let end = after_eq
                        .find(|c: char| c.is_whitespace())
                        .unwrap_or(after_eq.len());
                    (&after_eq[..end], &after_eq[end..])
                }
            };
            value = raw.to_string();
            rest = tail;
        }
        if !name.is_empty() {
            attrs.push((name, value));
        }
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
    }
    attrs
}

/// 実体参照を戻し、1行にして `max_chars` 文字で切る。空なら `None`。
fn normalize_text(raw: &str, max_chars: usize) -> Option<String> {
    let text = one_line(&decode_entities(raw), max_chars);
    (!text.is_empty()).then_some(text)
}

/// 空白の並び (改行を含む) を1つの空白にし、制御文字を除いて、`max` 文字で切る。
pub(super) fn one_line(text: &str, max: usize) -> String {
    // 制御文字は空白をつめる前に除く。後で除くと、両側の空白が2つ並んで残る。改行やタブは空白として扱う。
    let text: String = text
        .chars()
        .filter(|c| c.is_whitespace() || !c.is_control())
        .collect();
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

/// HTML のファイルの `<title>` (→ `html_pages` の一覧)。
pub(super) fn html_title(html: &str) -> Option<String> {
    extract_title(html, &html.to_ascii_lowercase())
}

/// 最初の `<title>` の中身。実体参照を戻し、空白をつめる。
fn extract_title(html: &str, lower: &str) -> Option<String> {
    let title = elements(html, lower, "title").next()?;
    normalize_text(&html[title.inner], MAX_TITLE_CHARS)
}

/// 名前の実体参照 (`&mdash;` など) と、数値参照 (`&#8211;`・`&#x2013;`) を文字に戻す。
/// 知らない名前と、文字にならない値は、そのまま残す。
/// 戻した文字は読み直さないので、`&amp;lt;` は `&lt;` になる (二重には戻さない)。
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let decoded = match rest.strip_prefix("&#") {
            Some(after) => numeric_reference(after).map(|(ch, tail)| {
                out.push(ch);
                tail
            }),
            None => named_reference(rest).map(|(name, tail)| {
                out.push_str(&name);
                tail
            }),
        };
        rest = decoded.unwrap_or_else(|| {
            out.push('&');
            &rest[1..]
        });
    }
    out.push_str(rest);
    out
}

/// 先頭の `&名前;` を読み、文字と残りを返す。知らない名前は `None`。
fn named_reference(text: &str) -> Option<(std::borrow::Cow<'_, str>, &str)> {
    /// いちばん長い名前 (`CounterClockwiseContourIntegral`) の長さ。
    const MAX_NAME: usize = 31;
    let len = text[1..]
        .bytes()
        .take(MAX_NAME + 1)
        .take_while(u8::is_ascii_alphanumeric)
        .count();
    let tail = text[1 + len..].strip_prefix(';')?;
    let reference = &text[..len + 2];
    let decoded = html_escape::decode_html_entities(reference);
    (decoded != reference).then_some((decoded, tail))
}

/// `&#` の後ろの `N;` か `xH;` を読み、文字と残りを返す。
/// 数字の並びは HTML の仕様 (WHATWG「numeric character reference」) と同じく、先頭の 0 を含めて長さを問わず、
/// 数字だけを受ける (`+` は受けない)。数字の並びを1回だけ読むので、`;` の無い `&#` が並ぶ細工したページでも
/// `&#` ごとに残り全部を探さない。
fn numeric_reference(after: &str) -> Option<(char, &str)> {
    let (radix, body) = match after.strip_prefix(['x', 'X']) {
        Some(hex) => (16, hex),
        None => (10, after),
    };
    let len = body
        .bytes()
        .take_while(|byte| char::from(*byte).is_digit(radix))
        .count();
    if len == 0 {
        return None;
    }
    let tail = body[len..].strip_prefix(';')?;
    // 先頭の 0 を落としてから読む。残りが長すぎるものは u32 に収まらず、parse が断る。
    let digits = body[..len].trim_start_matches('0');
    let code = u32::from_str_radix(if digits.is_empty() { "0" } else { digits }, radix).ok()?;
    Some((referenced_char(code), tail))
}

/// HTML の決まりどおりに、数値参照の番号を文字にする。0・サロゲート・範囲の外は U+FFFD、
/// 0x80〜0x9F は windows-1252 の文字に読み替える (古いページが `&#150;` でダッシュを書くため)。
fn referenced_char(code: u32) -> char {
    if let Ok(byte @ 0x80..=0x9F) = u8::try_from(code) {
        let bytes = [byte];
        let (decoded, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(&bytes);
        return decoded
            .chars()
            .next()
            .unwrap_or(char::REPLACEMENT_CHARACTER);
    }
    match code {
        0 => char::REPLACEMENT_CHARACTER,
        _ => char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER),
    }
}

/// URL のホスト名。タイトルを取れなかったときの代わりに使う。
pub(super) fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(bracketed) = host_port.strip_prefix('[') {
        // IPv6 は `[::1]:8080` の形。括弧の中だけがホスト。
        bracketed.split(']').next().unwrap_or(bracketed)
    } else {
        host_port.split(':').next().unwrap_or(host_port)
    };
    host.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(status: &str, headers: &str, body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    #[test]
    fn test_server_allows_only_loopback_on_a_registered_port_while_live() {
        let server = test_server::TestServer::start(Vec::new());
        let url = url::Url::parse(&server.url("/")).expect("URL を読めるはず");
        let port = url.port().expect("ポートがあるはず");
        let loopback = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let private = std::net::SocketAddr::from(([192, 168, 1, 1], port));
        assert!(test_server::allows(&loopback));
        assert!(!test_server::allows(&private));
        drop(server);
        assert!(!test_server::allows(&loopback));
    }

    /// 登録していないループバックの相手は、待ち受けていても断り、つなぎにも行かない。
    #[test]
    fn a_live_loopback_server_that_is_not_a_test_server_is_refused() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("待ち受けられるはず");
        listener
            .set_nonblocking(true)
            .expect("待たずに受けられるはず");
        let url = format!(
            "http://{}/",
            listener.local_addr().expect("アドレスを読めるはず")
        );
        assert!(matches!(
            fetch_card_blocking(&url, None, None),
            CardFetch::Failed
        ));
        assert_eq!(fetch_link_metadata_blocking(&url), LinkMetadata::default());
        assert_eq!(fetch_image_blocking(&url, 10), None);
        assert!(listener.accept().is_err(), "接続が来ていないはず");
    }

    #[test]
    fn fetch_card_sends_conditional_headers_and_handles_statuses() {
        for status in [
            "304 Not Modified",
            "404 Not Found",
            "410 Gone",
            "500 Internal Server Error",
        ] {
            let server = test_server::TestServer::start(vec![response(status, "", "")]);
            let result = fetch_card_blocking(
                &server.url("/"),
                Some("\"old\""),
                Some("Wed, 21 Oct 2015 07:28:00 GMT"),
            );
            match status {
                "304 Not Modified" => assert!(matches!(result, CardFetch::NotModified(_))),
                "404 Not Found" | "410 Gone" => assert!(matches!(result, CardFetch::Gone(_))),
                _ => assert!(matches!(result, CardFetch::Failed)),
            }
            let requests = server.requests();
            let head = requests
                .first()
                .expect("要求があるはず")
                .to_ascii_lowercase();
            assert!(head.contains("if-none-match: \"old\"\r\n"));
            assert!(head.contains("if-modified-since: wed, 21 oct 2015 07:28:00 gmt\r\n"));
        }
    }

    #[test]
    fn fetch_card_resolves_relative_urls_against_the_redirect_destination_and_uses_last_modified() {
        let html = "<title>Example</title><meta property=\"og:image\" content=\"image.png\"><link rel=\"icon\" href=\"icon.png\">";
        let server = test_server::TestServer::start(vec![
            response("302 Found", "Location: /final/page\r\n", ""),
            response(
                "200 OK",
                "Content-Type: text/html\r\nLast-Modified: Wed, 21 Oct 2015 07:28:00 GMT\r\n",
                html,
            ),
        ]);
        let CardFetch::Fetched { card, .. } =
            fetch_card_blocking(&server.url("/start"), None, None)
        else {
            panic!("カードを取得できるはず")
        };
        assert_eq!(card.title.as_deref(), Some("Example"));
        assert_eq!(
            card.image_url.as_deref(),
            Some(server.url("/final/image.png").as_str())
        );
        assert_eq!(
            card.icon_url.as_deref(),
            Some(server.url("/final/icon.png").as_str())
        );
        assert_eq!(card.updated_at.as_deref(), Some("2015-10-21T07:28:00Z"));
    }

    #[test]
    fn fetch_card_uses_the_response_filename_and_default_icon_for_a_pdf() {
        let server = test_server::TestServer::start(vec![response(
            "200 OK",
            "Content-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"report.pdf\"\r\n",
            "pdf",
        )]);
        let CardFetch::Fetched { card, .. } =
            fetch_card_blocking(&server.url("/download"), None, None)
        else {
            panic!("カードを取得できるはず")
        };
        assert_eq!(card.file_name.as_deref(), Some("report.pdf"));
        assert_eq!(
            card.icon_url.as_deref(),
            Some(server.url("/favicon.ico").as_str())
        );
    }

    #[tokio::test]
    async fn fetch_link_metadata_reads_the_title_and_description() {
        let server = test_server::TestServer::start(vec![response(
            "200 OK",
            "Content-Type: text/html\r\n",
            "<title>Example</title><meta name=\"description\" content=\"Details\">",
        )]);
        let metadata = fetch_link_metadata(&server.url("/"))
            .await
            .expect("取得できるはず");
        assert_eq!(metadata.title.as_deref(), Some("Example"));
        assert_eq!(metadata.description.as_deref(), Some("Details"));
    }

    #[test]
    fn fetch_image_refuses_text_and_oversized_bodies_and_returns_image_bytes() {
        for (content_type, limit, expected) in [
            ("text/plain", 10, None),
            ("image/png", 2, None),
            ("image/png", 3, Some(b"abc".to_vec())),
        ] {
            let server = test_server::TestServer::start(vec![response(
                "200 OK",
                &format!("Content-Type: {content_type}\r\n"),
                "abc",
            )]);
            assert_eq!(fetch_image_blocking(&server.url("/image"), limit), expected);
        }
    }

    #[test]
    fn one_line_drops_control_characters_without_leaving_double_spaces() {
        assert_eq!(one_line("a \u{1} b\n\tc \u{7}", usize::MAX), "a b c");
        assert_eq!(one_line("abcdef", 3), "abc");
    }

    // 抽出関数は本文の小文字化を呼び出し側から受け取る。テストでは毎回書かずに済ませる。
    fn page_title(html: &str) -> Option<String> {
        extract_page_title(html, &html.to_ascii_lowercase())
    }
    fn page_description(html: &str) -> Option<String> {
        extract_page_description(html, &html.to_ascii_lowercase())
    }
    fn title_element(html: &str) -> Option<String> {
        extract_title(html, &html.to_ascii_lowercase())
    }

    /// 上限で切った本文の末尾で、途中で切れた1文字だけを落とす。途中に壊れた字があるものは読まない。
    #[test]
    fn decode_html_drops_only_a_character_cut_at_the_end() {
        let cut = &"タイトル".as_bytes()[..10];
        assert_eq!(
            decode_html(cut, Some("text/html")).as_deref(),
            Some("タイト")
        );
        assert_eq!(decode_html(&[b'a', 0xff, b'b'], Some("text/html")), None);
    }

    /// 「日本語」を Shift_JIS・EUC-JP で書いたバイト列。
    const SHIFT_JIS_NIHONGO: &[u8] = b"\x93\xfa\x96\x7b\x8c\xea";
    const EUC_JP_NIHONGO: &[u8] = b"\xc6\xfc\xcb\xdc\xb8\xec";

    fn page(head: &str, title: &[u8]) -> Vec<u8> {
        [head.as_bytes(), b"<title>", title, b"</title></head>"].concat()
    }

    #[test]
    fn decode_html_reads_the_charset_of_the_http_header() {
        let body = page("<html><head>", SHIFT_JIS_NIHONGO);
        let html = decode_html(&body, Some("text/html; charset=Shift_JIS"))
            .expect("Shift_JIS で読めるはず");
        assert_eq!(title_element(&html).as_deref(), Some("日本語"));
        let body = page("<html><head>", EUC_JP_NIHONGO);
        let html =
            decode_html(&body, Some("text/html; charset=\"euc-jp\"")).expect("EUC-JP で読めるはず");
        assert_eq!(title_element(&html).as_deref(), Some("日本語"));
    }

    #[test]
    fn decode_html_reads_the_charset_of_meta_elements() {
        let body = page(
            "<html><head><meta charset=\"Shift_JIS\">",
            SHIFT_JIS_NIHONGO,
        );
        let html = decode_html(&body, Some("text/html")).expect("Shift_JIS で読めるはず");
        assert_eq!(title_element(&html).as_deref(), Some("日本語"));
        let body = page(
            "<html><head><META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=EUC-JP\">",
            EUC_JP_NIHONGO,
        );
        let html = decode_html(&body, Some("text/html")).expect("EUC-JP で読めるはず");
        assert_eq!(title_element(&html).as_deref(), Some("日本語"));
    }

    /// HTTP の宣言は `<meta>` より優先する (WHATWG の HTML の決まりの順)。
    #[test]
    fn decode_html_prefers_the_http_header_over_meta_elements() {
        let body = page("<html><head><meta charset=\"euc-jp\">", SHIFT_JIS_NIHONGO);
        let html = decode_html(&body, Some("text/html; charset=shift_jis"))
            .expect("Shift_JIS で読めるはず");
        assert_eq!(title_element(&html).as_deref(), Some("日本語"));
    }

    /// 宣言と中身が違うページ・宣言の無い Shift_JIS のページは、化けた題を作らず諦める。
    #[test]
    fn decode_html_gives_up_when_the_declared_charset_does_not_fit() {
        let body = page("<html><head><meta charset=\"euc-jp\">", "日本語".as_bytes());
        assert_eq!(decode_html(&body, Some("text/html")), None);
        let body = page("<html><head>", SHIFT_JIS_NIHONGO);
        assert_eq!(decode_html(&body, Some("text/html")), None);
        assert_eq!(decode_html(&body, Some("text/html; charset=utf-8")), None);
    }

    #[test]
    fn meta_charset_ignores_other_elements_and_reads_utf16_as_utf8() {
        assert_eq!(meta_charset(b"<metadata charset=\"shift_jis\">"), None);
        assert_eq!(
            meta_charset(b"<meta name=\"x\" content=\"charset=shift_jis\">"),
            None
        );
        assert_eq!(
            meta_charset(b"<meta charset=utf-16le>"),
            Some(encoding_rs::UTF_8)
        );
    }

    fn card(html: &str) -> PageCard {
        extract_card(
            html,
            &url::Url::parse("https://news.example/articles/1").expect("URL"),
        )
    }

    #[test]
    fn extract_card_resolves_relative_urls_against_the_page() {
        let card = card(
            r#"<head><meta property="og:image" content="/img/a.jpg?x=1&amp;y=2">
               <meta property="og:site_name" content="Example News">
               <meta property="article:published_time" content="2026-10-05T09:00:00+09:00">
               <meta property="og:description" content="About &quot;Hello&quot;">
               <link rel="shortcut icon" href="favicon.png"><title>Hello</title></head>"#,
        );
        assert_eq!(card.title.as_deref(), Some("Hello"));
        assert_eq!(card.description.as_deref(), Some("About \"Hello\""));
        assert_eq!(card.site_name.as_deref(), Some("Example News"));
        assert_eq!(card.updated_at.as_deref(), Some("2026-10-05T00:00:00Z"));
        assert_eq!(
            card.image_url.as_deref(),
            Some("https://news.example/img/a.jpg?x=1&y=2")
        );
        assert_eq!(
            card.icon_url.as_deref(),
            Some("https://news.example/articles/favicon.png")
        );
    }

    /// 縮められない SVG と、`http`・`https` 以外の URL は使わない。アイコンの指定が無ければ `/favicon.ico` を探す。
    #[test]
    fn extract_card_skips_unusable_images_and_icons() {
        let skipped = card(
            r#"<meta property="og:image" content="data:image/png;base64,AAAA">
               <link rel="icon" type="image/svg+xml" href="/icon.svg">
               <link rel="icon" href="/icon.svg?v=2">"#,
        );
        assert_eq!(skipped.image_url, None);
        assert_eq!(
            skipped.icon_url.as_deref(),
            Some("https://news.example/favicon.ico")
        );

        let touch = card(r#"<link rel="apple-touch-icon" sizes="180x180" href="/apple.png">"#);
        assert_eq!(
            touch.icon_url.as_deref(),
            Some("https://news.example/apple.png")
        );
    }

    /// 実際に HTTPS で取れること。ネットワークが要るので、手元で `--ignored` を付けて流す。
    #[test]
    #[ignore = "needs network access"]
    fn the_title_of_a_real_https_page_is_fetched() {
        assert_eq!(
            fetch_link_metadata_blocking("https://example.com/")
                .title
                .as_deref(),
            Some("Example Domain")
        );
    }

    /// 実際に https・http の順に試すこと。ネットワークが要るので、手元で `--ignored` を付けて流す。
    #[test]
    #[ignore = "needs network access"]
    fn the_scheme_of_a_real_site_is_chosen_by_its_response() {
        let choose = |without_scheme| choose_scheme_by_response(without_scheme, fetch_page).0;
        assert_eq!(choose("example.com/"), "https://example.com/");
        // httpforever.com は http でしか応答しない。
        assert_eq!(choose("httpforever.com/"), "http://httpforever.com/");
    }

    #[test]
    fn lan_hosts_are_told_apart_without_connecting() {
        assert!(is_lan_host("192.168.0.10/wiki"));
        assert!(is_lan_host("10.0.0.1:8080"));
        assert!(is_lan_host("[::1]:3000/x"));
        assert!(is_lan_host("nas.local:5000"));
        assert!(is_lan_host("NAS.local./"));
        assert!(is_lan_host("localhost:8080"));
        assert!(!is_lan_host("8.8.8.8/"));
        assert!(!is_lan_host("[2001:4860:4860::8888]/"));
    }

    fn metadata(title: &str) -> LinkMetadata {
        LinkMetadata {
            title: Some(title.to_string()),
            description: None,
            file_name: None,
        }
    }

    #[test]
    fn https_is_chosen_when_it_responds() {
        let chosen = choose_scheme_by_response("example.com/x", |_| Some(metadata("t")));
        assert_eq!(
            chosen,
            ("https://example.com/x".to_string(), Some(metadata("t")))
        );
    }

    #[test]
    fn http_is_chosen_when_only_it_responds() {
        let chosen = choose_scheme_by_response("example.com", |url| {
            url.starts_with("http://").then(|| metadata("t"))
        });
        assert_eq!(
            chosen,
            ("http://example.com".to_string(), Some(metadata("t")))
        );
    }

    #[test]
    fn https_is_chosen_when_neither_responds() {
        let chosen = choose_scheme_by_response("example.com", |_| None);
        assert_eq!(chosen, ("https://example.com".to_string(), None));
    }

    #[test]
    fn a_loopback_address_is_never_fetched() {
        assert_eq!(
            fetch_link_metadata_blocking("http://127.0.0.1:9/"),
            LinkMetadata::default()
        );
        assert_eq!(
            fetch_link_metadata_blocking("http://localhost/"),
            LinkMetadata::default()
        );
    }

    #[test]
    fn the_title_is_taken_from_the_title_element() {
        let html = "<html><head><TITLE lang=ja>\n  A &amp; B \n  C </TITLE></head></html>";
        assert_eq!(title_element(html).as_deref(), Some("A & B C"));
    }

    #[test]
    fn numeric_character_references_are_decoded() {
        let html = "<title>Foo &#8211; Bar &#x300C;x&#X300D; &#xZZ; &nbsp;end</title>";
        assert_eq!(
            title_element(html).as_deref(),
            Some("Foo – Bar 「x」 &#xZZ; end")
        );
    }

    #[test]
    fn named_references_are_decoded_once() {
        assert_eq!(
            decode_entities("A &mdash; B&hellip; &eacute;t&eacute; &laquo;x&raquo; &copy;"),
            "A — B… été «x» ©"
        );
        assert_eq!(
            decode_entities("&amp;lt; &#38;lt; &quot;&apos;"),
            "&lt; &lt; \"'"
        );
        // 知らない名前と、`;` の無いものはそのまま残す。
        assert_eq!(
            decode_entities("R&D &nosuchname; &mdash &; &"),
            "R&D &nosuchname; &mdash &; &"
        );
    }

    /// `;` の無い `&#` が並んでも、`&#` ごとに残り全部を探さない。探すと 2MB のページで数十秒かかる。
    /// 上限は、ほかのテストと並べて流して遅くなっても超えず、二乗の時間 (数十秒) とは見分けられる長さにする。
    #[test]
    fn many_unterminated_numeric_references_are_decoded_in_linear_time() {
        let text = "&#1&a&".repeat(250_000);
        let started = std::time::Instant::now();
        assert_eq!(decode_entities(&text), text);
        let elapsed = started.elapsed();
        assert!(elapsed < std::time::Duration::from_secs(5), "{elapsed:?}");
    }

    #[test]
    fn numeric_references_with_leading_zeros_are_decoded() {
        assert_eq!(decode_entities("&#000065;&#x0001F600;"), "A😀");
    }

    #[test]
    fn numeric_references_follow_the_html_replacements() {
        assert_eq!(
            decode_entities("A&#150;B&#0;&#xD800;&#x110000;"),
            "A\u{2013}B\u{FFFD}\u{FFFD}\u{FFFD}"
        );
    }

    #[test]
    fn numeric_references_with_a_sign_are_kept() {
        assert_eq!(decode_entities("&#+65;&#x+41;"), "&#+65;&#x+41;");
    }

    #[test]
    fn a_tag_that_only_starts_with_title_is_skipped() {
        let html = "<titlebar>x</titlebar><title>real</title>";
        assert_eq!(title_element(html).as_deref(), Some("real"));
    }

    #[test]
    fn a_closing_tag_that_only_starts_with_title_does_not_cut_the_title() {
        let html = "<title>A </titlefoo> B</title>";
        assert_eq!(title_element(html).as_deref(), Some("A </titlefoo> B"));
    }

    #[test]
    fn a_tag_that_only_starts_with_meta_is_skipped() {
        // `<metadata>` は別タグ。meta として拾わない。
        let html = r#"<metadata name="description" content="nope">
            <meta name="description" content="real">"#;
        assert_eq!(page_description(html).as_deref(), Some("real"));
    }

    #[test]
    fn og_title_is_preferred_over_the_title_element() {
        let html = r#"<head><title>Site - Page</title>
            <meta content='Page &amp; more' property=og:title><meta name="x" content="y"></head>"#;
        assert_eq!(page_title(html).as_deref(), Some("Page & more"));
        let reversed = r#"<META PROPERTY="og:title" CONTENT="Big" />"#;
        assert_eq!(page_title(reversed).as_deref(), Some("Big"));
    }

    #[test]
    fn the_title_element_is_used_without_og_title() {
        let html = r#"<meta property="og:description" content="d"><title>T</title>"#;
        assert_eq!(page_title(html).as_deref(), Some("T"));
        let empty = r#"<meta property="og:title" content="  "><title>T</title>"#;
        assert_eq!(page_title(empty).as_deref(), Some("T"));
    }

    #[test]
    fn an_empty_leading_og_title_falls_back_to_a_later_valid_one() {
        // og:title が重複し、先頭が空でも、後続の有効な og:title を採る。
        let html = r#"<meta property="og:title" content="  ">
            <meta property="og:title" content="Real Title"><title>Site</title>"#;
        assert_eq!(page_title(html).as_deref(), Some("Real Title"));
    }

    #[test]
    fn og_description_is_preferred_over_the_meta_description() {
        let html = r#"<meta name="description" content="fallback">
            <meta property="og:description" content="Page &amp; more">"#;
        assert_eq!(page_description(html).as_deref(), Some("Page & more"));
    }

    #[test]
    fn the_meta_description_is_used_without_og_description() {
        let html = r#"<meta name="description" content="plain description">"#;
        assert_eq!(page_description(html).as_deref(), Some("plain description"));
    }

    #[test]
    fn an_empty_og_description_falls_back_to_the_meta_description() {
        // 空の og:description があっても、meta description へのフォールバックを塞がない。
        let html = r#"<meta property="og:description" content="  ">
            <meta name="description" content="real description">"#;
        assert_eq!(page_description(html).as_deref(), Some("real description"));
    }

    #[test]
    fn a_page_without_any_description_gives_none() {
        assert_eq!(page_description("<html><body>x</body></html>"), None);
        assert_eq!(
            page_description(r#"<meta name="description" content="  ">"#),
            None
        );
    }

    #[test]
    fn a_page_without_a_title_gives_none() {
        assert_eq!(title_element("<html><body>x</body></html>"), None);
        assert_eq!(title_element("<title>  </title>"), None);
    }

    #[test]
    fn a_long_title_is_cut() {
        let html = format!("<title>{}</title>", "あ".repeat(MAX_TITLE_CHARS + 50));
        assert_eq!(
            title_element(&html).map(|title| title.chars().count()),
            Some(MAX_TITLE_CHARS)
        );
    }

    #[test]
    fn the_host_drops_scheme_credentials_port_and_path() {
        assert_eq!(host_of("https://example.com/a?b#c"), "example.com");
        assert_eq!(host_of("http://user:pw@example.com:8080/x"), "example.com");
        assert_eq!(host_of("http://[::1]:8080/x"), "::1");
    }

    #[test]
    fn only_public_addresses_are_allowed() {
        for private in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.1.1",
            "::192.168.1.1",
            "64:ff9b::7f00:1",
            "2002:c0a8:101::1",
            "0.1.2.3",
            "240.0.0.1",
            "fec0::1",
            "fc00::1",
            "192.0.0.8",
            "198.18.0.1",
        ] {
            assert!(
                !is_public(private.parse().expect("アドレスを読めるはず")),
                "{private}"
            );
        }
        for public in ["8.8.8.8", "93.184.216.34", "2606:2800:220:1::1"] {
            assert!(
                is_public(public.parse().expect("アドレスを読めるはず")),
                "{public}"
            );
        }
    }
}
