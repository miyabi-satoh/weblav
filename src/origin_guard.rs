//! ほかのオリジンのページから、WebLAV を操作させない。
//!
//! セッションの Cookie は `SameSite=Strict` だが、同じホスト名の別のポートは「同じサイト」なので付く。
//! 同じ PC で動くほかの Web サーバーのページが、開いた人のログインのまま API を呼べてしまうので、
//! 書き換える要求は、どのページから来たかを見て断る。フォルダーを HTML ページとして開いたページ (→ `api::html_pages`) も、
//! `Origin: null` になるので、ここで断る。
//! 読む要求は、CORS を許していないのでページから中身を読めない。画像などとして埋め込むことは
//! `Cross-Origin-Resource-Policy` で断る (→ `crate::build_app`)。

use axum::extract::Request;
use axum::http::{HeaderMap, Method, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::error::AppError;

pub(crate) async fn reject_cross_origin_writes(request: Request, next: Next) -> Response {
    let safe = matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if !safe && !is_same_origin(request.uri(), request.headers()) {
        tracing::warn!(
            path = request.uri().path(),
            origin = ?request.headers().get(header::ORIGIN),
            "refused a request from another origin"
        );
        return AppError::Forbidden.into_response();
    }
    next.run(request).await
}

/// WebLAV 自身のページからの要求か、ブラウザーでないものからの要求か。
///
/// - `Sec-Fetch-Site` は、ブラウザーが必ず付け、ページからは書き換えられない。ただし HTTPS と localhost でしか付かない。
/// - 無ければ `Origin` のホストとポートを `Host` と比べる。書き換える要求には、LAN の HTTP でも必ず付く。
///   リバースプロキシが `Host` のポートを落とすと (nginx の `$host`)、80・443 番のほかでは一致せずに断る。
///   ポートを比べずに通すと、同じホストの別のポートのページを見分けられない。マニュアルで、落とさない書き方を案内する。
/// - どちらも無ければ、ブラウザーではない (`curl` など)。Cookie を勝手に付けることがないので通す。
fn is_same_origin(uri: &Uri, headers: &HeaderMap) -> bool {
    if let Some(site) = headers.get("sec-fetch-site") {
        return site == "same-origin" || site == "none";
    }
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let host = uri
        .authority()
        .map(|authority| authority.as_str())
        .or_else(|| headers.get(header::HOST)?.to_str().ok());
    // `null` (sandbox の iframe など) は `://` を持たないので、ここで落ちる。
    let origin = origin
        .to_str()
        .ok()
        .and_then(|origin| origin.split_once("://"))
        .map(|(_, authority)| authority);
    matches!((origin, host), (Some(origin), Some(host)) if origin.eq_ignore_ascii_case(host))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pages_of_the_same_host_and_port_are_same_origin() {
        for (headers, expected) in [
            (&[][..], true),
            (&[("origin", "http://pc.local:8370")][..], true),
            (&[("origin", "http://PC.local:8370")][..], true),
            (&[("origin", "http://pc.local:8360")][..], false),
            (&[("origin", "http://pc.local")][..], false),
            (&[("origin", "null")][..], false),
            (&[("sec-fetch-site", "same-origin")][..], true),
            (&[("sec-fetch-site", "none")][..], true),
            (&[("sec-fetch-site", "same-site")][..], false),
            (&[("sec-fetch-site", "cross-site")][..], false),
            // 前段が `Host` を書き換えていても、`Sec-Fetch-Site` があればそちらで決まる。
            (
                &[
                    ("sec-fetch-site", "same-origin"),
                    ("origin", "https://weblav.example"),
                ][..],
                true,
            ),
            // 80 番のリバースプロキシ越しに見ているとき、同じホストの別のポートのページからは断る。
            (
                &[
                    ("host", "pc.local"),
                    ("x-forwarded-for", "192.168.1.5"),
                    ("origin", "http://pc.local:3000"),
                ][..],
                false,
            ),
        ] {
            let mut map = HeaderMap::new();
            map.insert(
                header::HOST,
                "pc.local:8370".parse().expect("ヘッダー値にできるはず"),
            );
            for (name, value) in headers {
                map.insert(*name, value.parse().expect("ヘッダー値にできるはず"));
            }
            assert_eq!(
                is_same_origin(&Uri::from_static("/api/v1/contents"), &map),
                expected,
                "{headers:?}"
            );
        }
    }
}
