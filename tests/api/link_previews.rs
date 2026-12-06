//! リンクのカードの情報 (→ docs/ui.md「リンクのカード」)。取りに行く決まりは `src/api/link_preview.rs` の単体テストで見る。
//! ここは外へつながないよう、期限の切れていない情報を先に入れておく。

use super::*;

const IMAGE_FILE: &str = "0000000000000000000000000000000000000000000000000000000000000000.jpg";

#[sqlx::test]
async fn home_list_carries_the_remembered_link_preview(pool: SqlitePool) {
    insert_link_by(&pool, "リンク", "public", None, None).await;
    insert_fresh_preview(&pool, "https://example.com", Some(IMAGE_FILE)).await;
    let app = test_app(pool).await;

    let (status, body) = send_anon(app, "GET", "/api/v1/contents").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let json = parse_json(&body);
    let preview = &json[0]["preview"];
    assert_eq!(preview["siteName"], "Example Site", "{json}");
    assert_eq!(
        preview["imageUrl"],
        format!("/api/v1/link-previews/files/{IMAGE_FILE}"),
        "{json}"
    );
}

/// 相手の応答から決めたファイル名も渡す。画面はこれで、拡張子の無い URL もファイルの行で出す (→ docs/ui.md「URL のファイル」)。
#[sqlx::test]
async fn home_list_carries_the_file_name_decided_from_the_response(pool: SqlitePool) {
    insert_link_by(&pool, "リンク", "public", None, None).await;
    insert_fresh_preview(&pool, "https://example.com", None).await;
    sqlx::query("UPDATE link_previews SET file_name = 'download.pdf' WHERE url = ?")
        .bind("https://example.com")
        .execute(&pool)
        .await
        .expect("ファイル名を入れられるはず");
    let app = test_app(pool).await;

    let (status, body) = send_anon(app, "GET", "/api/v1/contents").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let json = parse_json(&body);
    assert_eq!(json[0]["preview"]["fileName"], "download.pdf", "{json}");
}

/// 見られるリンクの今の情報を返す。見られない id を飛ばす場合分けは `contents::viewable_link_url` の単体テストで見る。
#[sqlx::test]
async fn refresh_answers_with_the_preview_of_a_visible_link(pool: SqlitePool) {
    let id = insert_link_by(&pool, "公開", "public", None, None).await;
    insert_fresh_preview(&pool, "https://example.com", Some(IMAGE_FILE)).await;
    let app = test_app(pool).await;

    let (status, body) = send_anon_json(
        app,
        "POST",
        "/api/v1/link-previews/refresh",
        &format!(r#"{{"contentIds":[{id}]}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let json = parse_ndjson(&body);
    assert_eq!(json[0]["url"], "https://example.com", "{json}");
    assert_eq!(json[0]["preview"]["title"], "Example", "{json}");
}

#[sqlx::test]
async fn refresh_rejects_too_many_links(pool: SqlitePool) {
    let app = test_app(pool).await;
    let ids = (1..=201)
        .map(|id| id.to_string())
        .collect::<Vec<_>>()
        .join(",");

    let (status, body) = send_anon_json(
        app,
        "POST",
        "/api/v1/link-previews/refresh",
        &format!(r#"{{"contentIds":[{ids}]}}"#),
    )
    .await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
}

#[sqlx::test]
async fn preview_files_are_served_only_by_hash_name_and_only_when_remembered(pool: SqlitePool) {
    let app = test_app(pool).await;

    let (status, body) =
        send_anon(app.clone(), "GET", "/api/v1/link-previews/files/weblav.db").await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = send_anon(
        app,
        "GET",
        &format!("/api/v1/link-previews/files/{IMAGE_FILE}"),
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
}

#[sqlx::test]
async fn stored_png_preview_is_served_with_immutable_cache(pool: SqlitePool) {
    let dir = next_app_dir();
    register_content_root(&pool).await;
    let previews = dir.join("link-previews");
    std::fs::create_dir_all(&previews).expect("ディレクトリを作れなかった");
    let name = format!("{}.png", "a".repeat(64));
    std::fs::write(previews.join(&name), b"png").expect("書けなかった");
    let app = app_in(pool, &Config::default(), &dir).await;
    let uri = format!("/api/v1/link-previews/files/{name}");
    let response = send_raw(app, build_request("GET", &uri, None, None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
    assert!(
        response.headers()[header::CACHE_CONTROL]
            .to_str()
            .expect("ヘッダーを読めなかった")
            .contains("immutable")
    );
}
