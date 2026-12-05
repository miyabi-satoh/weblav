use super::*;
use std::sync::Arc;
use weblav::owner::{OwnerMode, WindowKeys};

async fn owner_app(pool: SqlitePool) -> (Router, Arc<WindowKeys>) {
    let dir = next_app_dir();
    let keys = Arc::new(WindowKeys::default());
    let app = build_app(
        pool,
        Key::generate(),
        &Config::default(),
        &AppDirs {
            config_dir: dir.clone(),
            data_dir: dir.clone(),
        },
        None,
        FolderPicker::new(|| Ok(None)),
        TrashPolicy::Folder(dir.join("trash")),
        Some(OwnerMode {
            os_name: "owner".into(),
            keys: keys.clone(),
            created_on_startup: Default::default(),
        }),
    )
    .await
    .expect("アプリを組み立てられるはず");
    (app, keys)
}

async fn window_login(app: Router, keys: &WindowKeys) -> String {
    let key = keys.issue().expect("鍵を発行できるはず");
    let response = send_raw(
        app,
        from_loopback(build_request(
            "GET",
            &format!("/api/v1/auth/window?key={key}&next=%2Faccount"),
            None,
            None,
        )),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[header::LOCATION], "/account");
    set_cookie(&response)
}

#[sqlx::test]
async fn window_key_is_single_use_and_window_session_survives_password_changes(pool: SqlitePool) {
    let (app, keys) = owner_app(pool.clone()).await;
    let key = keys.issue().expect("鍵を発行できるはず");
    let uri = format!("/api/v1/auth/window?key={key}&next=%2Faccount");
    let response = send_raw(
        app.clone(),
        from_loopback(build_request("GET", &uri, None, None)),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let window = set_cookie(&response);
    let (status, _) = send(
        app.clone(),
        from_loopback(build_request("GET", &uri, None, None)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        app.clone(),
        from_loopback(build_request("GET", "/api/v1/auth/window", None, None)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let redirect_key = keys.issue().expect("鍵を発行できるはず");
    let response = send_raw(
        app.clone(),
        from_loopback(build_request(
            "GET",
            &format!("/api/v1/auth/window?key={redirect_key}&next=%2F%2Fevil.example"),
            None,
            None,
        )),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[header::LOCATION], "/");
    let (status, body) = send_empty(app.clone(), "GET", "/api/v1/auth/me", &window).await;
    assert_eq!(status, StatusCode::OK);
    let me = parse_json(&body);
    assert_eq!(me["isOwner"], true);
    assert_eq!(me["windowSession"], true);
    assert_eq!(me["hasPassword"], false);
    let (status, body) = send_json(
        app.clone(),
        "PUT",
        "/api/v1/auth/owner-password",
        &window,
        r#"{"newPassword":"new-password"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let browser = login(app.clone(), "owner", "new-password").await;
    let (status, body) = send_empty(
        app.clone(),
        "DELETE",
        "/api/v1/auth/owner-password",
        &window,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _) = send_empty(app.clone(), "GET", "/api/v1/auth/me", &browser).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, body) = send_empty(app, "GET", "/api/v1/auth/me", &window).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse_json(&body)["hasPassword"], false);
}

#[sqlx::test]
async fn owner_is_protected_and_only_window_skips_confirmation(pool: SqlitePool) {
    let (app, keys) = owner_app(pool.clone()).await;
    let window = window_login(app.clone(), &keys).await;
    let (_, body) = send_empty(app.clone(), "GET", "/api/v1/auth/me", &window).await;
    let id = parse_json(&body)["id"]
        .as_i64()
        .expect("本人の ID があるはず");
    let (status, _) = send_json(
        app.clone(),
        "PUT",
        "/api/v1/auth/owner-password",
        &window,
        r#"{"newPassword":"old-password"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let browser = login(app.clone(), "owner", "old-password").await;
    let hash = auth::hash_password("changed-password").expect("ハッシュを作れるはず");
    sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
        .bind(hash)
        .bind(id)
        .execute(&pool)
        .await
        .expect("ハッシュを書き換えられるはず");
    let (status, body) = send_json(
        app.clone(),
        "POST",
        "/api/v1/admin/users",
        &browser,
        r#"{"username":"test","password":"password123"}"#,
    )
    .await;
    assert_error(
        status,
        &body,
        StatusCode::FORBIDDEN,
        "password_confirmation_required",
    );
    let (status, body) = send_json(
        app.clone(),
        "POST",
        "/api/v1/admin/users",
        &window,
        r#"{"username":"test","password":"password123"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    for (method, path, json) in [
        (
            "PUT",
            format!("/api/v1/admin/users/{id}/role"),
            Some(r#"{"role":"user"}"#),
        ),
        (
            "PUT",
            format!("/api/v1/admin/users/{id}/password"),
            Some(r#"{"password":"password123"}"#),
        ),
        (
            "PUT",
            format!("/api/v1/admin/users/{id}/username"),
            Some(r#"{"username":"other"}"#),
        ),
        ("DELETE", format!("/api/v1/admin/users/{id}"), None),
        ("DELETE", "/api/v1/auth/account".to_string(), None),
        ("POST", "/api/v1/auth/recovery-code".to_string(), None),
    ] {
        let (status, body) = send(
            app.clone(),
            build_request(method, &path, Some(&window), json),
        )
        .await;
        assert_error(status, &body, StatusCode::CONFLICT, "owner_account_locked");
    }
    let (status, _) = send_empty(app, "DELETE", "/api/v1/auth/owner-password", &browser).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test]
async fn owner_can_change_own_username(pool: SqlitePool) {
    let (app, keys) = owner_app(pool).await;
    let window = window_login(app.clone(), &keys).await;
    let (status, body) = send_json(
        app.clone(),
        "PUT",
        "/api/v1/auth/username",
        &window,
        r#"{"username":"renamed"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = send_empty(app, "GET", "/api/v1/auth/me", &window).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse_json(&body)["username"], "renamed");
}
