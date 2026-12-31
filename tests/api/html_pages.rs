//! フォルダーを HTML ページとして開く (`/html/{id}/…` と `/html-files/{id}/{鍵}/…`)。

use super::*;

const RESOURCE_POLICY: &str = "cross-origin-resource-policy";

/// 見せ方を HTML ページにしたフォルダーを1つ用意し、idを返す。
async fn insert_html_folder(pool: &SqlitePool, dir: &std::path::Path, visibility: &str) -> i64 {
    std::fs::create_dir_all(dir.join("sub")).expect("フォルダーを作れなかった");
    for (name, body) in [
        ("index.html", "<title>表紙</title>"),
        ("app.js", "export {}"),
        ("sub/index.html", "<title>中のページ</title>"),
        ("secret.txt", "x"),
        (".env", "x"),
    ] {
        std::fs::write(dir.join(name), body).expect("ファイルを作れなかった");
    }
    let id = insert_folder_by(pool, "資料", dir, visibility, None, None).await;
    sqlx::query("UPDATE contents SET html_pages = 1, exclude_patterns = 'secret.txt' WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .expect("見せ方を変えられなかった");
    id
}

async fn get(app: &Router, uri: &str, cookie: Option<&str>) -> Response {
    send_raw(app.clone(), build_request("GET", uri, cookie, None)).await
}

/// `/html/{id}/` から入り、鍵の入ったアドレスを返す。
async fn enter(app: &Router, id: i64, cookie: Option<&str>) -> String {
    let response = get(app, &format!("/html/{id}/"), cookie).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let location = location(&response).to_string();
    assert!(
        location.starts_with(&format!("/html-files/{id}/")),
        "{location}"
    );
    location
}

/// 入口で確かめた後は、Cookie の付かない要求にも、鍵だけでファイルを出す。どれも WebLAV と別のオリジンになる。
#[sqlx::test]
async fn files_are_served_by_the_key_and_isolated_from_weblav(pool: SqlitePool) {
    let dir = temp_test_dir("html-serve");
    let (app, cookie) = admin_app(&pool).await;
    let id = insert_html_folder(&pool, &dir, "authenticated").await;
    let base = enter(&app, id, Some(&cookie)).await;

    for (path, mime) in [
        ("", "text/html"),
        ("sub/", "text/html"),
        ("app.js", "text/javascript"),
    ] {
        let response = get(&app, &format!("{base}{path}"), None).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let headers = response.headers();
        let csp = headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .expect("CSP を文字列にできるはず");
        assert!(csp.starts_with("sandbox "), "{path}: {csp}");
        assert!(!csp.contains("allow-same-origin"), "{path}: {csp}");
        assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*", "{path}");
        assert_eq!(headers[RESOURCE_POLICY], "cross-origin", "{path}");
        let content_type = headers[header::CONTENT_TYPE]
            .to_str()
            .expect("種類を文字列にできるはず");
        assert!(content_type.starts_with(mime), "{path}: {content_type}");
    }
    let response = get(&app, &format!("{base}sub"), None).await;
    assert_eq!(location(&response), format!("{base}sub/"));

    // ほかの応答は、別のオリジンのページに画像などとして埋め込ませない。
    let response = get(&app, "/api/v1/contents", Some(&cookie)).await;
    assert_eq!(response.headers()[RESOURCE_POLICY], "same-origin");
}

/// 見せないもの・フォルダーの外・ほかのコンテンツは、鍵があっても 404 か 401。
#[sqlx::test]
async fn the_key_does_not_open_hidden_files_or_other_contents(pool: SqlitePool) {
    let dir = temp_test_dir("html-hidden");
    let other_dir = temp_test_dir("html-hidden-other");
    let (app, cookie) = admin_app(&pool).await;
    let id = insert_html_folder(&pool, &dir, "authenticated").await;
    let other = insert_html_folder(&pool, &other_dir, "authenticated").await;
    let base = enter(&app, id, Some(&cookie)).await;

    for path in ["secret.txt", ".env", "%2e%2e/", "missing.html"] {
        let response = get(&app, &format!("{base}{path}"), None).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
    let key = base.split('/').nth(3).expect("鍵があるはず");
    for uri in [
        format!("/html-files/{other}/{key}/app.js"),
        format!("/html-files/{id}/0/app.js"),
    ] {
        let response = get(&app, &uri, None).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{uri}");
    }
}

/// 公開範囲は入口でもファイルごとにも効き、後から狭めたもの・ログアウトした人には、渡した鍵でも出さない。
#[sqlx::test]
async fn visibility_and_logout_take_effect_on_a_key_already_given(pool: SqlitePool) {
    let dir = temp_test_dir("html-visibility");
    let (app, cookie) = admin_app(&pool).await;
    let id = insert_html_folder(&pool, &dir, "public").await;
    let anonymous = enter(&app, id, None).await;
    let admin = enter(&app, id, Some(&cookie)).await;
    assert_ne!(anonymous, admin);
    let status = async |base: &str| get(&app, &format!("{base}app.js"), None).await.status();
    assert_eq!(status(&anonymous).await, StatusCode::OK);

    sqlx::query("UPDATE contents SET visibility = 'authenticated' WHERE id = ?")
        .bind(id)
        .execute(&pool)
        .await
        .expect("公開範囲を変えられなかった");
    assert_eq!(status(&anonymous).await, StatusCode::UNAUTHORIZED);
    assert_eq!(status(&admin).await, StatusCode::OK);

    let (logout, body) = send_empty(app.clone(), "POST", "/api/v1/auth/logout", &cookie).await;
    assert!(logout.is_success(), "{logout} {body}");
    assert_eq!(status(&admin).await, StatusCode::UNAUTHORIZED);
}

/// 使えない鍵のアドレスをブラウザーで開くと、入口からやり直す。画像などの要求には 401 を返すだけにする。
#[sqlx::test]
async fn opening_a_page_with_an_unusable_key_starts_over_from_the_entry(pool: SqlitePool) {
    let dir = temp_test_dir("html-restart");
    let app = test_app(pool.clone()).await;
    let id = insert_html_folder(&pool, &dir, "public").await;
    let uri = format!("/html-files/{id}/0/sub/?a=1");
    let response = get_with_headers(app, &uri, &[(header::ACCEPT, "text/html")]).await;
    let status = response.status();
    let body = body_string(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.contains(&format!("href=\"/html/{id}/sub/?a=1\"")),
        "{body}"
    );
}

/// `/` なしで開いたフォルダーは、`?…` を残して `/` 付きへ送る。
#[sqlx::test]
async fn a_folder_opened_without_a_trailing_slash_keeps_the_query(pool: SqlitePool) {
    let dir = temp_test_dir("html-slash");
    let app = test_app(pool.clone()).await;
    let id = insert_html_folder(&pool, &dir, "public").await;
    let base = enter(&app, id, None).await;
    let response = get(&app, &format!("{base}sub?a=1"), None).await;
    assert_eq!(location(&response), format!("{base}sub/?a=1"));
}

/// index.html のないフォルダーの一覧は、アドレスの書き方によらず外れるものを出さず、題はページの文字コードで読む。
#[sqlx::test]
async fn the_list_of_pages_hides_excluded_files_and_reads_titles(pool: SqlitePool) {
    let dir = temp_test_dir("html-list");
    std::fs::create_dir_all(dir.join("a/b")).expect("フォルダーを作れなかった");
    // 「題」の Shift_JIS は 0x91 0xE8。
    std::fs::write(
        dir.join("a/b/sjis.html"),
        b"<meta charset=\"Shift_JIS\"><title>\x91\xe8</title>",
    )
    .expect("ファイルを作れなかった");
    std::fs::write(dir.join("a/b/hidden.html"), "<title>外すページ</title>")
        .expect("ファイルを作れなかった");
    let app = test_app(pool.clone()).await;
    let id = insert_html_folder(&pool, &dir, "public").await;
    sqlx::query("UPDATE contents SET exclude_patterns = 'a/b/hidden.html' WHERE id = ?")
        .bind(id)
        .execute(&pool)
        .await
        .expect("パターンを書けなかった");
    let base = enter(&app, id, None).await;
    for path in ["a/b/", "a//b/"] {
        let (status, body) = send_anon(app.clone(), "GET", &format!("{base}{path}")).await;
        assert_eq!(status, StatusCode::OK, "{path} {body}");
        assert!(body.contains(">題</a>"), "{path} {body}");
        assert!(!body.contains("外すページ"), "{path} {body}");
    }
}

/// index.html のないフォルダーの一覧は、中のフォルダーをページの後に並べ、奥のページへ辿れるようにする。
#[sqlx::test]
async fn the_list_of_pages_leads_into_folders_without_an_index(pool: SqlitePool) {
    let dir = temp_test_dir("html-list-folders");
    for folder in ["games/puzzle", "trip", "_parts", "secret"] {
        std::fs::create_dir_all(dir.join(folder)).expect("フォルダーを作れなかった");
    }
    for (file, title) in [
        ("top.html", "一番上"),
        ("trip/index.html", "旅の記録"),
        ("games/puzzle/quiz.html", "クイズ"),
    ] {
        std::fs::write(dir.join(file), format!("<title>{title}</title>"))
            .expect("ファイルを作れなかった");
        // フォルダーより古くし、更新日時の順では前に来ないようにする。
        std::fs::File::options()
            .write(true)
            .open(dir.join(file))
            .and_then(|f| f.set_modified(std::time::UNIX_EPOCH))
            .expect("更新日時を変えられなかった");
    }
    let app = test_app(pool.clone()).await;
    let id = insert_html_folder(&pool, &dir, "public").await;
    std::fs::remove_file(dir.join("index.html")).expect("表紙を消せなかった");
    sqlx::query("UPDATE contents SET exclude_patterns = 'secret/' WHERE id = ?")
        .bind(id)
        .execute(&pool)
        .await
        .expect("パターンを書けなかった");
    let base = enter(&app, id, None).await;

    let (status, body) = send_anon(app.clone(), "GET", &base).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let folder = body
        .find("<a href=\"games/\">games/</a>")
        .expect("index.html のないフォルダーが並んでいない");
    for page in [">一番上</a>", "<a href=\"trip/\">旅の記録</a>"] {
        let at = body.find(page).expect("ページが並んでいない");
        assert!(at < folder, "{page} {body}");
    }
    assert!(!body.contains("_parts"), "{body}");
    assert!(!body.contains("secret"), "{body}");

    let (status, body) = send_anon(app, "GET", &format!("{base}games/puzzle/")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("<a href=\"quiz.html\">クイズ</a>"), "{body}");
}

/// 見せ方が HTML ページでないフォルダーは、中に HTML があっても開かない。
#[sqlx::test]
async fn a_folder_shown_another_way_is_not_opened_as_pages(pool: SqlitePool) {
    let dir = temp_test_dir("html-other-view");
    std::fs::write(dir.join("index.html"), "x").expect("ファイルを作れなかった");
    let id = insert_folder_by(&pool, "資料", &*dir, "public", None, None).await;
    let app = test_app(pool).await;
    let response = get(&app, &format!("/html/{id}/"), None).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

/// 見せ方は1つだけ。HTML ページにするとライブラリでなくなり、ライブラリに戻すと HTML ページでなくなる。
#[sqlx::test]
async fn html_pages_and_library_replace_each_other(pool: SqlitePool) {
    let dir = temp_test_dir("html-view");
    std::fs::write(dir.join("index.html"), "x").expect("ファイルを作れなかった");
    let (app, cookie, id) = setup_archive(&pool, &dir, None).await;
    let path = json_string(&canonical_path_as_api_returns_it(&dir));
    for (change, list_view, html_pages) in [
        (r#""htmlPages":true"#, false, true),
        (r#""listView":true"#, true, false),
    ] {
        let (status, body) = send_json(
            app.clone(),
            "PUT",
            &format!("/api/v1/contents/{id}"),
            &cookie,
            &format!(r#"{{"title":"資料","path":{path},"visibility":"public",{change}}}"#),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let json = parse_json(&body);
        assert_eq!(json["listView"], list_view, "{body}");
        assert_eq!(json["htmlPages"], html_pages, "{body}");
    }
}

/// 登録の前に数えるとき、HTML ページとして開ける (index.html がある) ことを伝える。
#[sqlx::test]
async fn counting_before_registration_tells_whether_pages_can_be_opened(pool: SqlitePool) {
    let dir = temp_test_dir("html-count");
    std::fs::create_dir_all(dir.join("report")).expect("フォルダーを作れなかった");
    std::fs::write(dir.join("memo.html"), "x").expect("ファイルを作れなかった");
    let (app, cookie) = admin_app(&pool).await;
    let uri = format!(
        "/api/v1/fs/count?path={}",
        utf8_percent_encode(&canonical_path_as_api_returns_it(&dir), NON_ALPHANUMERIC)
    );
    let (_, body) = send_empty(app.clone(), "GET", &uri, &cookie).await;
    assert_eq!(parse_json(&body)["hasHtmlPages"], false, "{body}");

    std::fs::write(dir.join("report/index.html"), "x").expect("ファイルを作れなかった");
    let (_, body) = send_empty(app, "GET", &uri, &cookie).await;
    assert_eq!(parse_json(&body)["hasHtmlPages"], true, "{body}");
}

/// フォルダーの画面と検索の応答は、中の HTML をページとして開くフォルダーかを伝える。
#[sqlx::test]
async fn browsing_and_searching_tell_that_html_opens_as_pages(pool: SqlitePool) {
    let dir = temp_test_dir("html-rows");
    let plain_dir = temp_test_dir("html-rows-plain");
    std::fs::write(plain_dir.join("index.html"), "x").expect("ファイルを作れなかった");
    let id = insert_html_folder(&pool, &dir, "public").await;
    let plain = insert_folder_by(&pool, "素材", &*plain_dir, "public", None, None).await;
    let app = test_app(pool).await;

    for (content, html_pages) in [(id, true), (plain, false)] {
        let uri = format!("/api/v1/contents/{content}/browse");
        let (status, body) = send_anon(app.clone(), "GET", &uri).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(parse_json(&body)["htmlPages"], html_pages, "{body}");
    }
    let (status, body) = send_anon(app, "GET", "/api/v1/search?q=index.html").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let json = parse_json(&body);
    let mut hits: Vec<(i64, bool)> = json["files"]
        .as_array()
        .expect("files は配列")
        .iter()
        .map(|hit| {
            (
                hit["contentId"].as_i64().expect("contentId は数"),
                hit["htmlPages"].as_bool().expect("htmlPages は真偽値"),
            )
        })
        .collect();
    hits.sort_unstable();
    // `insert_html_folder` は、一番上と sub の2つを置く。
    assert_eq!(hits, [(id, true), (id, true), (plain, false)], "{body}");
}
