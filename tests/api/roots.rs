//! 共有 (→ docs/folders.md「共有」)

use super::*;

#[sqlx::test]
async fn roots_can_be_registered_listed_and_deleted(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let dir = root_dir("roots-crud");
    let path = canonical_path_as_api_returns_it(&dir);

    let (status, body) = send(
        app.clone(),
        roots_request("POST", ROOTS_URI, &cookie, Some(&json_path(&path))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(body.contains(&json_string(&path)), "{body}");
    // 名前を省くとフォルダー名になる。
    let folder_name = dir
        .file_name()
        .expect("フォルダー名があるはず")
        .to_string_lossy()
        .into_owned();
    assert!(
        body.contains(&format!(r#""name":{}"#, json_string(&folder_name))),
        "{body}"
    );

    let (status, body) = send(app.clone(), roots_request("GET", ROOTS_URI, &cookie, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&json_string(&path)), "{body}");

    // テストの土台の登録 (→ `register_content_root`) も入っているので、パスで引く。
    let id: i64 = sqlx::query_scalar!(r#"SELECT id as "id!" FROM roots WHERE path = ?"#, path)
        .fetch_one(&pool)
        .await
        .expect("登録した行を読めなかった");
    let (status, body) = send(
        app.clone(),
        roots_request("DELETE", &format!("{ROOTS_URI}/{id}"), &cookie, None),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    let (status, body) = send(app, roots_request("GET", ROOTS_URI, &cookie, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.contains(&json_string(&path)), "{body}");

    // 行は削除済みの印を付けて残る (→ docs/folders.md「共有」)。
    let deleted: bool = sqlx::query_scalar!(
        r#"SELECT deleted_at IS NOT NULL as "deleted!: bool" FROM roots WHERE id = ?"#,
        id
    )
    .fetch_one(&pool)
    .await
    .expect("削除した行が残っていない");
    assert!(deleted);
}

/// 追加は PC の前だけだが、一覧・名前の変更・削除は LAN の端末の管理者もできる。
#[sqlx::test]
async fn a_lan_admin_can_list_rename_and_delete_roots(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let dir = root_dir("roots-lan");
    let path = canonical_path_as_api_returns_it(&dir);
    let (status, body) = send(
        app.clone(),
        roots_request("POST", ROOTS_URI, &cookie, Some(&json_path(&path))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let uri = format!("{ROOTS_URI}/{}", extract_id(&body));
    let from_lan = |method: &str, uri: &str, body: Option<&str>| {
        with_host(
            from_peer(
                build_request(method, uri, Some(&cookie), body),
                "192.168.1.10:50000",
            ),
            "192.168.1.5:3000",
        )
    };

    let (status, body) = send(app.clone(), from_lan("GET", ROOTS_URI, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&json_string(&path)), "{body}");

    let (status, body) = send(
        app.clone(),
        from_lan("PUT", &uri, Some(r#"{"name":"教材"}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(r#""name":"教材""#), "{body}");

    let (status, body) = send(app.clone(), from_lan("DELETE", &uri, None)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

/// 名前を変えられる。空ならフォルダー名に戻り、他と重なる名前は拒む。削除済みの名前は使える。
#[sqlx::test]
async fn a_root_can_be_renamed(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let base = temp_root_dir("roots-rename");
    let first = base.join("a");
    let second = base.join("b");
    std::fs::create_dir_all(&first).expect("フォルダーを作れなかった");
    std::fs::create_dir_all(&second).expect("フォルダーを作れなかった");
    let register = |dir: std::path::PathBuf, name: &'static str| {
        let app = app.clone();
        let cookie = cookie.clone();
        async move {
            let body = json_path_and_name(
                &canonical_path_as_api_returns_it(
                    &std::fs::canonicalize(&dir).expect("canonicalize できなかった"),
                ),
                name,
            );
            let (status, body) =
                send(app, roots_request("POST", ROOTS_URI, &cookie, Some(&body))).await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            extract_id(&body)
        }
    };
    let first_id = register(first.clone(), "教材").await;
    let second_id = register(second.clone(), "資料").await;
    let rename = |id: i64, name: &'static str| {
        let app = app.clone();
        let cookie = cookie.clone();
        async move {
            send(
                app,
                roots_request(
                    "PUT",
                    &format!("{ROOTS_URI}/{id}"),
                    &cookie,
                    Some(&format!(r#"{{"name":{}}}"#, json_string(name))),
                ),
            )
            .await
        }
    };

    let (status, body) = rename(first_id, " 教材2 ").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(r#""name":"教材2""#), "{body}");

    let (status, body) = rename(first_id, "資料").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains(r#""kind":"rootNameTaken""#), "{body}");

    // 自分自身の名前のままでもよい。
    let (status, body) = rename(second_id, "資料").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = rename(first_id, "").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(r#""name":"a""#), "{body}");

    // 削除済みの名前は、削除済みを除いて見るので使える。
    let (status, body) = send(
        app.clone(),
        roots_request("DELETE", &format!("{ROOTS_URI}/{second_id}"), &cookie, None),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = rename(first_id, "資料").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // 削除済みは名前を変えられない。
    let (status, body) = rename(second_id, "別名").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

/// 削除済みのフォルダーは、判定から外れ、中を辿れない
/// (行は場所の表示のためだけに残す → docs/folders.md「共有」)。
#[sqlx::test]
async fn a_deleted_root_is_left_out_of_every_check(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let dir = root_dir("roots-deleted-checks");
    let path = canonical_path_as_api_returns_it(&dir);

    let (status, created) = send(
        app.clone(),
        roots_request("POST", ROOTS_URI, &cookie, Some(&json_path(&path))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = extract_id(&created);
    let (status, body) = send(
        app.clone(),
        roots_request("DELETE", &format!("{ROOTS_URI}/{id}"), &cookie, None),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    // ピッカーの最初の一覧に出ず、中も辿れない。
    let dirs_uri = |query: &str| format!("/api/v1/fs/dirs?path={query}");
    let (status, body) = send_empty(app.clone(), "GET", &dirs_uri(""), &cookie).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.contains(&json_string(&path)), "{body}");
    let (status, body) = send_empty(app.clone(), "GET", &dirs_uri(&path), &cookie).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

/// 削除済みのパスを登録し直すと、番号は同じで、名前と設定は新しく登録したときと同じになる。
#[sqlx::test]
async fn re_registering_a_deleted_root_starts_from_the_defaults(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let dir = root_dir("roots-restore");
    let path = canonical_path_as_api_returns_it(&dir);
    let body = |name: &str| json_path_and_name(&path, name);

    let (status, created) = send(
        app.clone(),
        roots_request("POST", ROOTS_URI, &cookie, Some(&body("前の名前"))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = extract_id(&created);
    insert_user(&pool, "taro", "password").await;
    let taro = db_user_id(&pool, "taro").await;
    sqlx::query(
        "UPDATE roots SET editor_access = 'none', exclude_patterns = '*.bak', on_home = 0 WHERE id = ?",
    )
    .bind(id)
    .execute(&pool)
    .await
    .expect("共有の設定を変えられなかった");
    sqlx::query("INSERT INTO root_user_access (root_id, user_id, access) VALUES (?, ?, 'all')")
        .bind(id)
        .bind(taro)
        .execute(&pool)
        .await
        .expect("例外を足せなかった");
    let (status, deleted) = send(
        app.clone(),
        roots_request("DELETE", &format!("{ROOTS_URI}/{id}"), &cookie, None),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{deleted}");

    let (status, restored) = send(
        app,
        roots_request("POST", ROOTS_URI, &cookie, Some(&body("新しい名前"))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{restored}");
    let mut expected = parse_json(&created);
    expected["name"] = "新しい名前".into();
    assert_eq!(parse_json(&restored), expected);
}

const ROOTS_PICK_URI: &str = "/api/v1/admin/roots/pick";

/// 窓で選ばれたパスを、登録に渡せる形で返す。キャンセルなら `null`。登録はしない。
#[sqlx::test]
async fn picking_a_root_returns_the_chosen_path(pool: SqlitePool) {
    let dir = root_dir("roots-pick");
    let picked = dir.to_path_buf();
    let roots_pick_data = temp_test_dir("roots-pick-data");
    let app = app_with_picker(
        pool.clone(),
        &Config::default(),
        &roots_pick_data,
        FolderPicker::new(move || Ok(Some(picked.clone()))),
    )
    .await;
    let cookie = admin_cookie(app.clone(), &pool).await;

    let (status, body) = send(
        app.clone(),
        roots_request("POST", ROOTS_PICK_URI, &cookie, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let picked = parse_json(&body);
    let id = picked["id"].as_u64().expect("窓の番号が無い");
    assert_eq!(picked["open"], serde_json::json!(false), "{body}");
    assert_eq!(
        picked["path"],
        serde_json::json!(canonical_path_as_api_returns_it(&dir)),
        "{body}"
    );
    // 要求が打ち切られた後に待ち直しても、同じ結果を受け取れる。
    let (status, again) = send(
        app.clone(),
        roots_request("GET", &format!("{ROOTS_PICK_URI}/{id}"), &cookie, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again, body);
    let (status, body) = send(
        app.clone(),
        roots_request(
            "GET",
            &format!("{ROOTS_PICK_URI}/{}", id + 1),
            &cookie,
            None,
        ),
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (_, list) = send(app, roots_request("GET", ROOTS_URI, &cookie, None)).await;
    assert!(
        !list.contains(&json_string(&canonical_path_as_api_returns_it(&dir))),
        "{list}"
    );

    let roots_pick_cancel_data = temp_test_dir("roots-pick-cancel-data");
    let app = app_with_picker(
        pool.clone(),
        &Config::default(),
        &roots_pick_cancel_data,
        FolderPicker::new(|| Ok(None)),
    )
    .await;
    // アプリごとにセッション鍵が違うので、ログインし直す。
    let cookie = login(app.clone(), "admin-alice", "correct-password").await;
    let (status, body) = send(app, roots_request("POST", ROOTS_PICK_URI, &cookie, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let cancelled = parse_json(&body);
    assert_eq!(cancelled["open"], serde_json::json!(false), "{body}");
    assert_eq!(cancelled["path"], serde_json::Value::Null, "{body}");
}

/// macOS では、窓で選んだフォルダーのブックマークを残す (→ docs/distribution.md「ビルド・配布の方法」)。
/// 同じフォルダーを選び直したら書き直し、登録したフォルダーの分は起動時に戻せる。
#[cfg(target_os = "macos")]
#[sqlx::test]
async fn picking_a_root_keeps_a_bookmark_on_macos(pool: SqlitePool) {
    let dir = root_dir("roots-pick-bookmark");
    let picked = dir.to_path_buf();
    let data = temp_test_dir("roots-pick-bookmark-data");
    let app = app_with_picker(
        pool.clone(),
        &Config::default(),
        &data,
        FolderPicker::new(move || Ok(Some(picked.clone()))),
    )
    .await;
    let cookie = admin_cookie(app.clone(), &pool).await;
    let path = canonical_path_as_api_returns_it(&dir);

    for _ in 0..2 {
        let (status, body) = send(
            app.clone(),
            roots_request("POST", ROOTS_PICK_URI, &cookie, None),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let paths: Vec<String> = sqlx::query_scalar("SELECT path FROM folder_bookmarks")
        .fetch_all(&pool)
        .await
        .expect("ブックマークを読めなかった");
    assert_eq!(paths, vec![path.clone()]);

    let register = format!(r#"{{"path":{}}}"#, json_string(&path));
    let (status, body) = send(
        app,
        roots_request("POST", ROOTS_URI, &cookie, Some(&register)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    weblav::folder_access::restore(&pool).await;
}

/// 共有の id。
async fn registered_root_id(pool: &SqlitePool, dir: &std::path::Path) -> i64 {
    register_root(pool, dir).await;
    root_id_of(pool, &canonical_path_as_api_returns_it(dir)).await
}

/// 場所を選び直すと、中のフォルダーのコンテンツが新しい場所へ移り、名前と権限は残る。
/// 付け替えの決まり (頭の似た隣・一覧の表示) は `roots::rebase_contents` の単体テストで確かめる。
#[sqlx::test]
async fn moving_a_root_carries_its_contents_and_keeps_its_settings(pool: SqlitePool) {
    let old = root_dir("roots-move-old");
    let new = root_dir("roots-move-new");
    let id = registered_root_id(&pool, &old).await;
    sqlx::query("UPDATE roots SET editor_access = 'add' WHERE id = ?")
        .bind(id)
        .execute(&pool)
        .await
        .expect("権限を変えられなかった");
    let content = insert_folder_by(&pool, "英検", old.join("英検"), "public", None, None).await;
    let (app, cookie) = admin_app(&pool).await;
    let new_path = canonical_path_as_api_returns_it(&new);

    let (status, body) = send(
        app,
        roots_request(
            "PUT",
            &format!("{ROOTS_URI}/{id}/path"),
            &cookie,
            Some(&json_path(&new_path)),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let root = parse_json(&body);
    assert_eq!(root["path"], new_path.as_str(), "{body}");
    assert_eq!(root["editorAccess"], "add", "{body}");
    assert_eq!(root["contentCount"], 1, "{body}");
    let content_path: String = sqlx::query_scalar("SELECT path FROM contents WHERE id = ?")
        .bind(content)
        .fetch_one(&pool)
        .await
        .expect("登録先を読めなかった");
    assert_eq!(
        content_path,
        canonical_path_as_api_returns_it(&new.join("英検"))
    );
}

/// 今と同じフォルダーを選んでも、何も付け替えずに共有を返す。
#[sqlx::test]
async fn picking_the_same_place_again_returns_the_root_unchanged(pool: SqlitePool) {
    let dir = root_dir("roots-move-same");
    let id = registered_root_id(&pool, &dir).await;
    let path = canonical_path_as_api_returns_it(&dir);
    let (app, cookie) = admin_app(&pool).await;

    let (status, body) = send(
        app,
        roots_request(
            "PUT",
            &format!("{ROOTS_URI}/{id}/path"),
            &cookie,
            Some(&json_path(&path)),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["path"], path.as_str(), "{body}");
}

/// ほかの共有の場所は選べない。登録と同じ内訳で断る。
#[sqlx::test]
async fn moving_a_root_onto_another_root_is_rejected(pool: SqlitePool) {
    let dir = root_dir("roots-move-target");
    let other = root_dir("roots-move-taken");
    let id = registered_root_id(&pool, &dir).await;
    registered_root_id(&pool, &other).await;
    let (app, cookie) = admin_app(&pool).await;

    let (status, body) = send(
        app,
        roots_request(
            "PUT",
            &format!("{ROOTS_URI}/{id}/path"),
            &cookie,
            Some(&json_path(&canonical_path_as_api_returns_it(&other))),
        ),
    )
    .await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
    assert_eq!(detail_kind(&body), "rootAlreadyRegistered", "{body}");
}

/// 窓は同時に1つだけ。開いている間の2つ目は 409 で、閉じたらまた開ける。
#[sqlx::test]
async fn only_one_root_picker_opens_at_a_time(pool: SqlitePool) {
    let (opened_tx, opened_rx) = std::sync::mpsc::channel::<()>();
    let (close_tx, close_rx) = std::sync::mpsc::channel::<()>();
    let close_rx = std::sync::Mutex::new(close_rx);
    let roots_pick_busy_data = temp_test_dir("roots-pick-busy-data");
    let app = app_with_picker(
        pool.clone(),
        &Config::default(),
        &roots_pick_busy_data,
        FolderPicker::new(move || {
            let _ = opened_tx.send(());
            let _ = close_rx.lock().expect("鍵が毒された").recv();
            Ok(None)
        }),
    )
    .await;
    let cookie = admin_cookie(app.clone(), &pool).await;

    let first = tokio::spawn(send(
        app.clone(),
        roots_request("POST", ROOTS_PICK_URI, &cookie, None),
    ));
    tokio::task::spawn_blocking(move || opened_rx.recv().expect("窓が開かなかった"))
        .await
        .expect("待てなかった");

    let (status, body) = send(
        app.clone(),
        roots_request("POST", ROOTS_PICK_URI, &cookie, None),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    close_tx.send(()).expect("窓を閉じられなかった");
    let (status, body) = first.await.expect("最初の要求が落ちた");
    assert_eq!(status, StatusCode::OK, "{body}");

    close_tx.send(()).expect("窓を閉じられなかった");
    let (status, body) = send(app, roots_request("POST", ROOTS_PICK_URI, &cookie, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// 名前は前後の空白を除いて保存し、同じ名前 (大文字小文字だけの違いも含む) は拒む。
/// 名前がフルパスの代わりに見分ける手掛かりになるため (→ docs/folders.md「共有」)。
#[sqlx::test]
async fn a_root_name_is_trimmed_and_must_be_unique(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let base = temp_root_dir("roots-names");
    let first = base.join("a");
    let second = base.join("b");
    std::fs::create_dir_all(&first).expect("フォルダーを作れなかった");
    std::fs::create_dir_all(&second).expect("フォルダーを作れなかった");
    let request_body = |dir: &std::path::Path, name: &str| {
        json_path_and_name(
            &canonical_path_as_api_returns_it(
                &std::fs::canonicalize(dir).expect("canonicalize できなかった"),
            ),
            name,
        )
    };

    let (status, body) = send(
        app.clone(),
        roots_request(
            "POST",
            ROOTS_URI,
            &cookie,
            Some(&request_body(&first, "  Materials ")),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(body.contains(r#""name":"Materials""#), "{body}");

    let (status, body) = send(
        app.clone(),
        roots_request(
            "POST",
            ROOTS_URI,
            &cookie,
            Some(&request_body(&second, "materials")),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains(r#""kind":"rootNameTaken""#), "{body}");

    // 空の名前はフォルダー名になる。
    let (status, body) = send(
        app,
        roots_request(
            "POST",
            ROOTS_URI,
            &cookie,
            Some(&request_body(&second, " ")),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(body.contains(r#""name":"b""#), "{body}");
}

/// 管理画面のコンテンツ一覧から、`id` の行を取り出す。
async fn admin_content_by_id(app: Router, cookie: &str, id: i64) -> serde_json::Value {
    let (status, body) = send_empty(app, "GET", "/api/v1/contents/manage", cookie).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = parse_json(&body);
    body.as_array()
        .expect("配列でない")
        .iter()
        .find(|content| content["id"] == id)
        .expect("作ったアーカイブが無い")
        .clone()
}

/// 管理画面のコンテンツ一覧は、起点のフルパスの代わりに出す名前と、そこから先のパスを返す。
#[sqlx::test]
async fn admin_contents_locate_a_path_by_its_root_name(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let parent = temp_test_dir("root-location");
    let dir = parent.join("英検");
    std::fs::create_dir_all(&dir).expect("フォルダーを作れなかった");
    let dir = std::fs::canonicalize(&dir).expect("canonicalize できなかった");
    let id = create_archive(app.clone(), &cookie, &dir, None).await;
    // `register_root` は名前をパスと同じにするので、パスを返しても通ってしまう。違う名前にしておく。
    let root = canonical_path_as_api_returns_it(
        &std::fs::canonicalize(content_root()).expect("canonicalize できなかった"),
    );
    sqlx::query("UPDATE roots SET name = '教材' WHERE path = ?")
        .bind(&root)
        .execute(&pool)
        .await
        .expect("名前を変えられなかった");

    let content = admin_content_by_id(app.clone(), &cookie, id).await;
    let thread_dir = dir
        .parent()
        .and_then(|parent| parent.file_name())
        .expect("親フォルダー名があるはず")
        .to_string_lossy()
        .into_owned();
    assert_eq!(content["rootName"], "教材", "{content}");
    assert_eq!(
        content["pathInRoot"],
        format!("{thread_dir}/英検"),
        "{content}"
    );
    assert_eq!(content["rootDeleted"], false, "{content}");

    // 登録を削除しても、どこまでが起点だったかは残り、削除済みとして返す。
    sqlx::query("UPDATE roots SET deleted_at = 'x' WHERE path = ?")
        .bind(&root)
        .execute(&pool)
        .await
        .expect("削除済みにできなかった");
    let content = admin_content_by_id(app.clone(), &cookie, id).await;
    assert_eq!(content["rootDeleted"], true, "{content}");
    assert_eq!(
        content["pathInRoot"],
        format!("{thread_dir}/英検"),
        "{content}"
    );
}

/// 入れ子は登録できる。同じフォルダーの二重登録だけを拒み、登録済みの名前を返す (→ docs/folders.md「共有」)。
#[sqlx::test]
async fn a_root_can_be_nested_but_not_registered_twice(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let parent = root_dir("roots-nested");
    let child = parent.join("child");
    std::fs::create_dir_all(&child).expect("フォルダーを作れなかった");
    let post = |path: &std::path::Path| {
        roots_request(
            "POST",
            ROOTS_URI,
            &cookie,
            Some(&json_path(&canonical_path_as_api_returns_it(path))),
        )
    };

    let (status, body) = send(app.clone(), post(&parent)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, body) = send(app.clone(), post(&child)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let (status, body) = send(app, post(&child)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains(r#""kind":"rootAlreadyRegistered""#), "{body}");
    assert!(body.contains(r#""name":"child""#), "{body}");
}

/// 入れ子では、外側を起点にする。外側から内側へ辿っても、「上へ」で外側へ戻れる (→ docs/folders.md「共有」)。
#[sqlx::test]
async fn browsing_into_a_nested_root_keeps_the_outer_one_as_the_start(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let outer = root_dir("roots-nested-browse");
    let inner = outer.join("inner");
    std::fs::create_dir_all(&inner).expect("フォルダーを作れなかった");
    let outer_path = canonical_path_as_api_returns_it(&outer);
    let inner_path = canonical_path_as_api_returns_it(&inner);
    for path in [&outer_path, &inner_path] {
        let (status, body) = send(
            app.clone(),
            roots_request("POST", ROOTS_URI, &cookie, Some(&json_path(path))),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }

    let uri = fs_dirs_uri(&inner_path);
    let (status, body) = send_empty(app, "GET", &uri, &cookie).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listing = parse_json(&body);
    assert_eq!(
        listing["root"].as_str(),
        Some(outer_path.as_str()),
        "{body}"
    );
    assert_eq!(
        listing["parent"].as_str(),
        Some(outer_path.as_str()),
        "{body}"
    );
}

/// 登録し直すと、中に残っていたコンテンツの件数が戻る。削除でコンテンツの登録は
/// 消していないため (→ docs/folders.md「共有」)。
#[sqlx::test]
async fn re_registering_a_root_reports_the_contents_left_inside(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let dir = root_dir("roots-recount");
    let path = canonical_path_as_api_returns_it(&dir);

    let (status, body) = send(
        app.clone(),
        roots_request("POST", ROOTS_URI, &cookie, Some(&json_path(&path))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(body.contains(r#""contentCount":0"#), "{body}");
    let id = extract_id(&body);

    create_archive(app.clone(), &cookie, &dir, None).await;

    let (status, body) = send(
        app.clone(),
        roots_request("DELETE", &format!("{ROOTS_URI}/{id}"), &cookie, None),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    let (status, body) = send(
        app,
        roots_request("POST", ROOTS_URI, &cookie, Some(&json_path(&path))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(body.contains(r#""contentCount":1"#), "{body}");
}

#[sqlx::test]
async fn a_root_that_does_not_exist_is_rejected(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let missing = temp_root_path("roots-missing");

    let (status, body) = send(
        app,
        roots_request(
            "POST",
            ROOTS_URI,
            &cookie,
            Some(&json_path(&missing.display().to_string())),
        ),
    )
    .await;

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

/// 名前を付けて登録する要求の本文。
fn json_path_and_name(path: &str, name: &str) -> String {
    format!(
        r#"{{"path":{},"name":{}}}"#,
        json_string(path),
        json_string(name)
    )
}

/// 一覧には、行ごとに今読めるかが付く。外れた NAS やディスクのフォルダーは「つながらない」で、
/// 中を開くと見つからない (404) ではなく 503 になる (→ docs/folders.md「NAS と外付けのディスク」)。
/// Windows では `/Volumes/...` が外れたボリュームの形にならないので外す。
#[cfg(not(windows))]
#[sqlx::test]
async fn a_root_on_a_disconnected_volume_is_unreachable(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    // 無いボリュームの下。つなぎ直しも失敗する (ブックマークが無く、gvfs の共有でもない)。
    let disconnected = "/Volumes/weblav-test-disconnected/share";
    sqlx::query("INSERT INTO roots (name, path) VALUES ('nas', ?)")
        .bind(disconnected)
        .execute(&pool)
        .await
        .expect("共有を登録できなかった");
    let folder = insert_folder_by(&pool, "NAS", disconnected, "public", None, None).await;
    // ボリュームはあり、フォルダーだけが消えたもの。
    let removed = root_dir("roots-removed");
    let removed_path = canonical_path_as_api_returns_it(&removed);
    register_root(&pool, &removed).await;
    drop(removed);

    let (status, body) = send(app.clone(), roots_request("GET", ROOTS_URI, &cookie, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let roots = parse_json(&body);
    let status_of = |path: &str| {
        roots
            .as_array()
            .expect("配列のはず")
            .iter()
            .find(|root| root["path"] == path)
            .map(|root| root["status"].clone())
    };
    assert_eq!(
        status_of(disconnected),
        Some("unreachable".into()),
        "{body}"
    );
    assert_eq!(status_of(&removed_path), Some("missing".into()), "{body}");

    let (status, body) = send_empty(
        app,
        "GET",
        &format!("/api/v1/contents/{folder}/browse"),
        &cookie,
    )
    .await;
    assert_error(
        status,
        &body,
        StatusCode::SERVICE_UNAVAILABLE,
        "folder_unreachable",
    );
}

/// 共有の権限を変えると、一覧に既定と例外が出る。例外は送った内容で置き換わる。
#[sqlx::test]
async fn a_root_access_can_be_set_and_listed(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    insert_user(&pool, "taro", "password").await;
    insert_user(&pool, "hanako", "password").await;
    let taro = db_user_id(&pool, "taro").await;
    let hanako = db_user_id(&pool, "hanako").await;
    let dir = root_dir("roots-access");
    let path = canonical_path_as_api_returns_it(&dir);
    let (status, body) = send(
        app.clone(),
        roots_request("POST", ROOTS_URI, &cookie, Some(&json_path(&path))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let created = parse_json(&body);
    // 既定は「見る」で、例外は無い。
    assert_eq!(created["editorAccess"], "read", "{body}");
    assert_eq!(created["userAccess"], serde_json::json!([]), "{body}");
    let id = extract_id(&body);
    let uri = format!("{ROOTS_URI}/{id}/access");

    let (status, body) = send_json(
        app.clone(),
        "PUT",
        &uri,
        &cookie,
        &format!(
            r#"{{"editorAccess":"add","users":[{{"userId":{taro},"access":"none"}},{{"userId":{hanako},"access":"all"}}]}}"#
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send(app.clone(), roots_request("GET", ROOTS_URI, &cookie, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed = parse_json(&body);
    let root = listed
        .as_array()
        .expect("配列が返るはず")
        .iter()
        .find(|root| root["id"] == id)
        .expect("変えた共有が一覧にあるはず");
    assert_eq!(root["editorAccess"], "add");
    // ユーザー名の順。
    assert_eq!(
        root["userAccess"],
        serde_json::json!([
            {"userId": hanako, "username": "hanako", "access": "all"},
            {"userId": taro, "username": "taro", "access": "none"},
        ])
    );

    let (status, body) = send_json(
        app.clone(),
        "PUT",
        &uri,
        &cookie,
        r#"{"editorAccess":"read","users":[]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let updated = parse_json(&body);
    assert_eq!(updated["editorAccess"], "read");
    assert_eq!(updated["userAccess"], serde_json::json!([]));

    // 知らないユーザーは拒み、何も変えない。
    let (status, body) = send_json(
        app.clone(),
        "PUT",
        &uri,
        &cookie,
        r#"{"editorAccess":"all","users":[{"userId":9999,"access":"all"}]}"#,
    )
    .await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
    let editor_access: String = sqlx::query_scalar("SELECT editor_access FROM roots WHERE id = ?")
        .bind(id)
        .fetch_one(&pool)
        .await
        .expect("共有の行を引けなかった");
    assert_eq!(editor_access, "read");

    // 知らない値は JSON の段階で拒む。
    let (status, body) = send_json(
        app.clone(),
        "PUT",
        &uri,
        &cookie,
        r#"{"editorAccess":"owner","users":[]}"#,
    )
    .await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );

    let (status, body) = send_json(
        app,
        "PUT",
        &format!("{ROOTS_URI}/9999/access"),
        &cookie,
        r#"{"editorAccess":"read","users":[]}"#,
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
}

/// 既定はホームに並べる。外しても、共有の一覧の応答には印付きで残る (画面が一覧に出すため)。
#[sqlx::test]
async fn a_root_can_be_taken_off_home_and_put_back(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let id = content_root_id(&pool).await;
    let uri = format!("{ROOTS_URI}/{id}/home");
    let on_home = async |app: Router| {
        let (status, body) = send_empty(app, "GET", "/api/v1/shares", &cookie).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        parse_json(&body)
            .as_array()
            .expect("配列が返るはず")
            .iter()
            .find(|share| share["id"] == id)
            .expect("外した共有も一覧に残るはず")["onHome"]
            .clone()
    };
    assert_eq!(on_home(app.clone()).await, true);

    for value in [false, true] {
        let (status, body) = send_json(
            app.clone(),
            "PUT",
            &uri,
            &cookie,
            &format!(r#"{{"onHome":{value}}}"#),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(parse_json(&body)["onHome"], value, "{body}");
        assert_eq!(on_home(app.clone()).await, value);
    }

    let (status, body) = send_json(
        app,
        "PUT",
        &format!("{ROOTS_URI}/9999/home"),
        &cookie,
        r#"{"onHome":false}"#,
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
}

/// フォルダーを選ぶ窓で読めないフォルダーを開くと、そのフォルダーの名前を添えて断る。
/// 汎用の 422 では、どのフォルダーがなぜ開けないのか利用者に分からないため。
/// 権限で読めなくするので Unix だけ。
#[cfg(unix)]
#[sqlx::test]
async fn browsing_into_an_unreadable_folder_names_it(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let dir = root_dir("roots-browse-unreadable");
    std::fs::create_dir_all(dir.join("locked")).expect("フォルダーを作れなかった");
    let path = canonical_path_as_api_returns_it(&dir);
    let (status, body) = send(
        app.clone(),
        roots_request("POST", ROOTS_URI, &cookie, Some(&json_path(&path))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let locked_path = canonical_path_as_api_returns_it(&dir.join("locked"));
    let locked = test_support::Unreadable::new(dir.join("locked"));
    let uri = fs_dirs_uri(&locked_path);
    let (status, body) = send_empty(app, "GET", &uri, &cookie).await;
    drop(locked);

    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
    assert_eq!(
        parse_json(&body)["error"]["detail"],
        serde_json::json!({"kind": "folderUnreadable", "name": "locked"}),
        "{body}"
    );
}
