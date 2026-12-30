//! 全部の API にかかる守り (ログイン・管理者の権限・この PC の中からだけの口・ほかのオリジンのページからの書き換え)。
//! 口ごとに要るかが違うものは、API の一覧を表にして回す。

use super::*;

/// ログインが要る API の一覧。`{id}` には存在しない ID を入れる (守りが先に効けば 404 にならない)。
/// 匿名でも公開範囲によって開ける閲覧の口 (`Viewer` を取るもの) は入れない。
const LOGIN_REQUIRED_APIS: &[(&str, &str)] = &[
    ("GET", "/api/v1/auth/me"),
    ("DELETE", "/api/v1/auth/account"),
    ("POST", "/api/v1/auth/confirm-password"),
    ("PUT", "/api/v1/auth/password"),
    ("PUT", "/api/v1/auth/username"),
    ("POST", "/api/v1/auth/recovery-code"),
    ("GET", "/api/v1/contents/manage"),
    ("POST", "/api/v1/contents"),
    ("POST", "/api/v1/contents/link-metadata"),
    ("PUT", "/api/v1/contents/9999"),
    ("DELETE", "/api/v1/contents/9999"),
    ("PUT", "/api/v1/contents/9999/creator"),
    ("GET", "/api/v1/contents/hidden"),
    ("POST", "/api/v1/contents/9999/rescan"),
    ("GET", "/api/v1/contents/9999/rescan"),
    ("DELETE", "/api/v1/contents/9999/rescan"),
    ("GET", "/api/v1/contents/9999/axes"),
    ("POST", "/api/v1/contents/9999/axes"),
    ("PUT", "/api/v1/contents/9999/axes"),
    ("POST", "/api/v1/contents/9999/axes/import/preview"),
    ("POST", "/api/v1/contents/9999/visibility-preview"),
    ("PUT", "/api/v1/contents/9999/axes/1"),
    ("DELETE", "/api/v1/contents/9999/axes/1"),
    ("GET", "/api/v1/contents/9999/axes/1/values"),
    ("PUT", "/api/v1/contents/9999/axes/1/values"),
    ("POST", "/api/v1/contents/9999/axes/1/values/preview"),
    ("GET", "/api/v1/contents/9999/dir-levels"),
    ("GET", "/api/v1/contents/9999/filename-words"),
    ("GET", "/api/v1/contents/9999/path-samples"),
    ("GET", "/api/v1/contents/9999/items/1/manage-download"),
    ("GET", "/api/v1/contents/9999/items/1/manage-thumbnail"),
    ("GET", "/api/v1/contents/9999/manage-archive"),
    ("GET", "/api/v1/contents/9999/excluded-items"),
    (
        "GET",
        "/api/v1/contents/9999/excluded-items/page?snapshot=x&offset=0",
    ),
    (
        "GET",
        "/api/v1/contents/9999/manage-archive/page?snapshot=x&offset=0",
    ),
    (
        "GET",
        "/api/v1/contents/9999/manage-archive/shuffle?snapshot=x",
    ),
    (
        "GET",
        "/api/v1/contents/9999/archive/manage-download?path=a.pdf",
    ),
    ("GET", "/api/v1/fs/dirs"),
    ("GET", "/api/v1/fs/count"),
    ("POST", "/api/v1/admin/backup/ticket"),
    ("GET", "/api/v1/admin/backup"),
    ("POST", "/api/v1/admin/backup/restore/stage"),
    ("POST", "/api/v1/admin/backup/restore"),
    ("GET", "/api/v1/admin/log-settings"),
    ("PUT", "/api/v1/admin/log-settings"),
    ("GET", "/api/v1/admin/logs"),
    ("GET", "/api/v1/admin/roots"),
    ("PUT", "/api/v1/admin/roots/9999"),
    ("DELETE", "/api/v1/admin/roots/9999"),
    ("PUT", "/api/v1/admin/roots/9999/access"),
    ("PUT", "/api/v1/admin/roots/9999/home"),
    ("GET", "/api/v1/admin/hidden-settings"),
    ("GET", "/api/v1/admin/operations"),
    ("GET", "/api/v1/admin/server-settings"),
    ("PUT", "/api/v1/admin/server-settings"),
    ("PUT", "/api/v1/admin/site-settings"),
    ("PUT", "/api/v1/admin/password-policy"),
    ("GET", "/api/v1/shares"),
    ("GET", "/api/v1/shares/9999/browse"),
    ("GET", "/api/v1/shares/9999/download?path=a.pdf"),
    ("GET", "/api/v1/shares/9999/thumbnail?path=a.jpg"),
    ("POST", "/api/v1/shares/9999/zip"),
    ("GET", "/api/v1/shares/9999/zip?ticket=x"),
    ("GET", "/api/v1/shares/9999/dirs"),
    ("POST", "/api/v1/shares/9999/upload"),
    ("POST", "/api/v1/shares/9999/folders"),
    ("POST", "/api/v1/shares/9999/rename"),
    ("POST", "/api/v1/shares/9999/list-on-home"),
    ("POST", "/api/v1/shares/9999/list-on-home/check"),
    ("POST", "/api/v1/shares/transfer/check"),
    ("POST", "/api/v1/shares/transfer"),
    ("POST", "/api/v1/shares/9999/delete/check"),
    ("POST", "/api/v1/shares/9999/delete"),
    ("GET", "/api/v1/shares/jobs"),
    ("GET", "/api/v1/shares/jobs/x"),
    ("DELETE", "/api/v1/shares/jobs/x"),
    ("GET", "/api/v1/admin/users"),
    ("POST", "/api/v1/admin/users"),
    ("DELETE", "/api/v1/admin/users/9999"),
    ("PUT", "/api/v1/admin/users/9999/password"),
    ("PUT", "/api/v1/admin/users/9999/role"),
    ("PUT", "/api/v1/admin/users/9999/username"),
];

const OWNER_WINDOW_ONLY_APIS: &[(&str, &str)] = &[
    ("PUT", "/api/v1/auth/owner-password"),
    ("DELETE", "/api/v1/auth/owner-password"),
    ("POST", "/api/v1/app/quit"),
    ("POST", "/api/v1/app/restart"),
    ("GET", "/api/v1/app/settings"),
    ("PATCH", "/api/v1/app/settings"),
];

/// 管理者だけの API のうち、この PC の中からだけの口 (`LOCAL_ONLY_APIS`) を除いたもの。
/// `{id}` は表を回すテストが実在する ID に差し替える。
const ADMIN_ONLY_APIS: &[(&str, &str)] = &[
    ("PUT", "/api/v1/contents/{content}/creator"),
    ("POST", "/api/v1/admin/backup/ticket"),
    ("GET", "/api/v1/admin/backup"),
    ("POST", "/api/v1/admin/backup/restore/stage"),
    ("POST", "/api/v1/admin/backup/restore"),
    ("GET", "/api/v1/admin/roots"),
    ("PUT", "/api/v1/admin/roots/9999"),
    ("DELETE", "/api/v1/admin/roots/9999"),
    ("PUT", "/api/v1/admin/roots/9999/access"),
    ("PUT", "/api/v1/admin/roots/9999/home"),
    ("GET", "/api/v1/admin/hidden-settings"),
    ("GET", "/api/v1/admin/operations"),
    ("GET", "/api/v1/admin/log-settings"),
    ("PUT", "/api/v1/admin/log-settings"),
    ("GET", "/api/v1/admin/logs"),
    ("GET", "/api/v1/admin/server-settings"),
    ("PUT", "/api/v1/admin/server-settings"),
    ("PUT", "/api/v1/admin/site-settings"),
    ("PUT", "/api/v1/admin/password-policy"),
    ("GET", "/api/v1/admin/users"),
    ("POST", "/api/v1/admin/users"),
    ("DELETE", "/api/v1/admin/users/{user}"),
    ("PUT", "/api/v1/admin/users/{user}/password"),
    ("PUT", "/api/v1/admin/users/{user}/role"),
    ("PUT", "/api/v1/admin/users/{user}/username"),
];

/// この PC の中からだけ使える口 (→ `api::local::LocalRequest`)。「共有」の追加は管理者だけの口でもある。
const LOCAL_ONLY_APIS: &[(&str, &str)] = &[
    ("GET", "/api/v1/auth/window"),
    ("POST", "/api/v1/app/show-window"),
    ("POST", "/api/v1/admin/roots"),
    ("POST", "/api/v1/admin/roots/pick"),
    ("GET", "/api/v1/admin/roots/pick/9999"),
    ("PUT", "/api/v1/admin/roots/9999/path"),
    ("PUT", "/api/v1/admin/roots/9999/exclude"),
    ("PUT", "/api/v1/admin/hidden-settings"),
];

/// この PC の中からだけの口のうち、管理者だけの口 (共有の追加・表示しないものの設定など)。
fn is_admin_api(uri: &str) -> bool {
    uri.starts_with("/api/v1/admin/")
}

/// 本文を付けずに送る。本文の検証より先にログインを確かめていなければ、401 でなく 415・422 などになる。
/// 「共有」の追加は LAN からだと 404 になるので、この PC の中から送る。
#[sqlx::test]
async fn login_required_apis_reject_requests_without_a_session(pool: SqlitePool) {
    let app = test_app(pool).await;

    let roots = LOCAL_ONLY_APIS
        .iter()
        .filter(|(_, uri)| is_admin_api(uri))
        .map(|(method, uri)| (*method, *uri, true));
    let cases = LOGIN_REQUIRED_APIS
        .iter()
        .chain(OWNER_WINDOW_ONLY_APIS)
        .map(|(method, uri)| (*method, *uri, false))
        .chain(roots);
    for (method, uri, local) in cases {
        let request = build_request(method, uri, None, None);
        let request = if local {
            from_loopback(request)
        } else {
            request
        };
        let (status, body) = send(app.clone(), request).await;
        assert_error_case(
            status,
            &body,
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            &format!("{method} {uri}"),
        );
    }
}

/// 一般ユーザーには 403 を返す。未ログインの 401 と区別できるコードにする
/// (frontend は 401 をセッション切れとしてログイン画面へ送るため)。拒んだ操作は何も変えない。
#[sqlx::test]
async fn admin_apis_reject_regular_users(pool: SqlitePool) {
    insert_user(&pool, "taro", "password").await;
    insert_user(&pool, "other", "password").await;
    let user_id = db_user_id(&pool, "other").await;
    let content_id = insert_link_by(&pool, "社内Wiki", "public", None, None).await;
    let app = test_app(pool.clone()).await;
    let cookie = login(app.clone(), "taro", "password").await;

    let roots = LOCAL_ONLY_APIS
        .iter()
        .filter(|(_, uri)| is_admin_api(uri))
        .map(|(method, uri)| (*method, uri.to_string(), true));
    let cases = ADMIN_ONLY_APIS
        .iter()
        .map(|(method, uri)| {
            let uri = uri
                .replace("{user}", &user_id.to_string())
                .replace("{content}", &content_id.to_string());
            (*method, uri, false)
        })
        .chain(roots);
    for (method, uri, local) in cases {
        let request = build_request(method, &uri, Some(&cookie), None);
        let request = if local {
            from_loopback(request)
        } else {
            request
        };
        let (status, body) = send(app.clone(), request).await;
        assert_error_case(
            status,
            &body,
            StatusCode::FORBIDDEN,
            "forbidden",
            &format!("{method} {uri}"),
        );
    }
    for (method, uri) in OWNER_WINDOW_ONLY_APIS {
        let (status, body) =
            send(app.clone(), build_request(method, uri, Some(&cookie), None)).await;
        assert_error_case(
            status,
            &body,
            StatusCode::FORBIDDEN,
            "forbidden",
            &format!("{method} {uri}"),
        );
    }

    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&pool)
        .await
        .expect("ユーザー数を数えられなかった");
    assert_eq!(users, 2);
    let role: String = sqlx::query_scalar("SELECT role FROM users WHERE id = ?")
        .bind(user_id)
        .fetch_one(&pool)
        .await
        .expect("役割を引けなかった");
    assert_eq!(role, "user");
    login(app, "other", "password").await;
}

/// LAN の端末には、この口があること自体を見せない。管理者でログインしていても同じ。
/// 壊れた JSON を付けて送る。ボディを読んでから弾くと 400・422 になり、この口が JSON を受けることが分かってしまう。
#[sqlx::test]
async fn local_only_apis_are_not_found_from_the_lan(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;

    for (method, uri) in LOCAL_ONLY_APIS {
        let body = (*method != "GET").then_some("{");
        let request = with_host(
            from_peer(
                build_request(method, uri, Some(&cookie), body),
                "192.168.1.10:50000",
            ),
            "192.168.1.5:3000",
        );
        let (status, body) = send(app.clone(), request).await;
        assert_error_case(
            status,
            &body,
            StatusCode::NOT_FOUND,
            "not_found",
            &format!("{method} {uri}"),
        );
    }
}

/// ほかのオリジンのページからの、書き換える要求を断る (→ `weblav::origin_guard`)。
#[sqlx::test]
async fn writes_from_another_origin_are_refused(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let mut request = build_request("POST", "/api/v1/auth/logout", Some(&cookie), None);
    request.headers_mut().insert(
        header::ORIGIN,
        "null".parse().expect("ヘッダー値にできるはず"),
    );
    let (status, body) = send(app.clone(), request).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
    let (status, body) = send_empty(app, "GET", "/api/v1/auth/me", &cookie).await;
    assert_eq!(status, StatusCode::OK, "ログインしたままのはず: {body}");
}
