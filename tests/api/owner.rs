use std::sync::Mutex;

use weblav::computer::{ComputerSettings, LoginItemState};
use weblav::config::TrayLanguage;

use super::*;

#[sqlx::test]
async fn window_key_is_single_use_and_window_session_survives_password_changes(pool: SqlitePool) {
    let (app, keys) = owner_app(pool.clone(), "owner").await;
    let (window, uri) = window_login(app.clone(), &keys, Some("/account")).await;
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
    let (app, keys) = owner_app(pool.clone(), "owner").await;
    let (window, _) = window_login(app.clone(), &keys, Some("/account")).await;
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
    let (app, keys) = owner_app(pool, "owner").await;
    let (window, _) = window_login(app.clone(), &keys, Some("/account")).await;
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

/// 重ねて起動した WebLAV が、動いているほうのウィンドウを前に出す。
#[sqlx::test]
async fn a_second_launch_asks_the_tray_to_show_the_window(pool: SqlitePool) {
    const URI: &str = "/api/v1/app/show-window";
    let (shown, requests) = std::sync::mpsc::channel();
    let (app, _) = owner_app_asking(pool.clone(), "owner", None, move |request| match request {
        AppRequest::ShowWindow(token) => shown.send(token).is_ok(),
        _ => false,
    })
    .await;
    for (body, expected) in [
        (r#"{"activationToken":"token"}"#, Some("token".to_string())),
        (r#"{"activationToken":null}"#, None),
    ] {
        let request = from_loopback(build_request("POST", URI, None, Some(body)));
        let (status, body) = send(app.clone(), request).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        assert_eq!(requests.try_recv().expect("トレイに伝わるはず"), expected);
    }

    // ほかのサイトのページが、事前の確認なしに送れる形 (フォームなど) は受けない。
    let mut form = from_loopback(build_request("POST", URI, None, Some("{}")));
    form.headers_mut().insert(
        header::CONTENT_TYPE,
        "text/plain".parse().expect("ヘッダの値を作れるはず"),
    );
    let (status, _) = send(app, form).await;
    assert!(status.is_client_error(), "{status}");
    assert!(requests.try_recv().is_err());

    // ウィンドウを持たないサーバー (weblav-service) では、口が無いのと同じにする。
    let request = from_loopback(build_request("POST", URI, None, Some("{}")));
    let (status, _) = send(test_app(pool).await, request).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// ユーザーメニューの再起動と終了を、トレイのイベントループに伝える。
#[sqlx::test]
async fn the_window_can_restart_and_quit(pool: SqlitePool) {
    let (asked, requests) = std::sync::mpsc::channel();
    let (app, keys) = owner_app_asking(pool, "owner", None, move |request| {
        let name = match request {
            AppRequest::Restart => "restart",
            AppRequest::Quit => "quit",
            _ => return false,
        };
        asked.send(name).is_ok()
    })
    .await;
    let (window, _) = window_login(app.clone(), &keys, None).await;
    for name in ["restart", "quit"] {
        let uri = format!("/api/v1/app/{name}");
        let (status, body) = send_empty(app.clone(), "POST", &uri, &window).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        assert_eq!(requests.try_recv().expect("トレイに伝わるはず"), name);
    }
}

/// ずらして起動した後にポートを変えると、ずれた知らせが、画面からもトレイからも消える。
#[sqlx::test]
async fn choosing_another_port_ends_the_moved_port_notice(pool: SqlitePool) {
    let (settled, requests) = std::sync::mpsc::channel();
    let (app, keys) = owner_app_asking(pool, "owner", Some(8369), move |request| {
        matches!(request, AppRequest::PortSettled) && settled.send(()).is_ok()
    })
    .await;
    let (window, _) = window_login(app.clone(), &keys, None).await;
    let (_, body) = send_empty(app.clone(), "GET", "/api/v1/auth/me", &window).await;
    assert_eq!(parse_json(&body)["movedPort"]["configured"], 8369);
    let (status, body) = send_json(
        app.clone(),
        "PUT",
        "/api/v1/admin/server-settings",
        &window,
        r#"{"port":3100,"uploadMaxSizeMb":null,"sessionExpiryDays":14}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    requests.try_recv().expect("トレイに伝わるはず");
    let (status, body) = send_empty(app, "GET", "/api/v1/auth/me", &window).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["movedPort"], serde_json::Value::Null);
}

/// このコンピューターの設定は、渡した項目だけを変え、変えた後の状態を返す。
#[sqlx::test]
async fn the_window_reads_and_changes_the_computer_settings(pool: SqlitePool) {
    const URI: &str = "/api/v1/app/settings";
    let settings = Mutex::new(ComputerSettings {
        os: "macos",
        login_item: Some(LoginItemState::NeedsApproval),
        menu_language: TrayLanguage::System,
    });
    let (app, keys) = owner_app_asking(pool, "owner", None, move |request| {
        let AppRequest::Settings(change, reply) = request else {
            return false;
        };
        let mut settings = settings.lock().expect("設定を取れるはず");
        if let Some(on) = change.login_item {
            settings.login_item = Some(if on {
                LoginItemState::On
            } else {
                LoginItemState::Off
            });
        }
        settings.menu_language = change.menu_language.unwrap_or(settings.menu_language);
        reply.send(*settings).is_ok()
    })
    .await;
    let (window, _) = window_login(app.clone(), &keys, None).await;
    let (status, body) = send_empty(app.clone(), "GET", URI, &window).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        parse_json(&body),
        serde_json::json!({ "os": "macos", "loginItem": "needs_approval", "menuLanguage": "system" })
    );
    for (change, expected) in [
        (
            r#"{"menuLanguage":"en"}"#,
            serde_json::json!({ "os": "macos", "loginItem": "needs_approval", "menuLanguage": "en" }),
        ),
        (
            r#"{"loginItem":true}"#,
            serde_json::json!({ "os": "macos", "loginItem": "on", "menuLanguage": "en" }),
        ),
    ] {
        let (status, body) = send_json(app.clone(), "PATCH", URI, &window, change).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(parse_json(&body), expected);
    }
    let (status, body) = send_json(app, "PATCH", URI, &window, r#"{"menuLanguage":"fr"}"#).await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
}

/// このコンピューターだけの操作は、同じ人でも、ブラウザーからは受け付けない。
/// ずらして起動していることも、ウィンドウにだけ返す。
#[sqlx::test]
async fn only_the_window_controls_the_app(pool: SqlitePool) {
    let (app, keys) = owner_app_asking(pool, "owner", Some(8370), |_| {
        panic!("ブラウザーからの頼みは伝わらないはず")
    })
    .await;
    let (window, _) = window_login(app.clone(), &keys, None).await;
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
    for (method, uri, body) in [
        ("POST", "/api/v1/app/quit", None),
        ("POST", "/api/v1/app/restart", None),
        ("GET", "/api/v1/app/settings", None),
        ("PATCH", "/api/v1/app/settings", Some("{}")),
    ] {
        let request = from_loopback(build_request(method, uri, Some(&browser), body));
        let (status, body) = send(app.clone(), request).await;
        assert_error_case(status, &body, StatusCode::FORBIDDEN, "forbidden", uri);
    }
    let (status, body) = send_empty(app.clone(), "GET", "/api/v1/auth/me", &browser).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["movedPort"], serde_json::Value::Null);
    let (status, body) = send_empty(app, "GET", "/api/v1/auth/me", &window).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["movedPort"]["configured"], 8370);
}

/// セットアップで作った管理者を引き継いだとき、前に作ったリカバリコードは、パスワードを変えると使えなくなる。
#[sqlx::test]
async fn changing_the_adopted_owner_password_revokes_the_old_recovery_code(pool: SqlitePool) {
    insert_admin(&pool, "admin", "admin-password").await;
    sqlx::query("UPDATE users SET recovery_code_hash = 'hash', recovery_code_created_at = '2026-12-01T00:00:00.000Z'")
        .execute(&pool)
        .await
        .expect("リカバリコードを入れられるはず");
    let (app, keys) = owner_app(pool.clone(), "owner").await;
    // ブラウザーからは、今までのパスワードで入れる。
    login(app.clone(), "admin", "admin-password").await;

    let (window, _) = window_login(app.clone(), &keys, None).await;
    let (status, body) = send_json(
        app,
        "PUT",
        "/api/v1/auth/owner-password",
        &window,
        r#"{"newPassword":"new-password"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let left: Option<String> = sqlx::query_scalar("SELECT recovery_code_hash FROM users")
        .fetch_one(&pool)
        .await
        .expect("読めるはず");
    assert_eq!(left, None);
}
