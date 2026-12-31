//! 共有の中でできること (→ `api::shares`)

use super::*;

const SHARES_URI: &str = "/api/v1/shares";

/// 一覧の、名前ごとのできること。
fn accesses(body: &str) -> Vec<(String, String)> {
    parse_json(body)
        .as_array()
        .expect("配列が返るはず")
        .iter()
        .map(|share| {
            (
                share["name"].as_str().expect("名前").to_string(),
                share["access"].as_str().expect("できること").to_string(),
            )
        })
        .collect()
}

/// 見えない共有は一覧に出さない。入れ子の決め方 (含む共有のうち一番強いもの) は `AccessMap::at_share` の単体テストで確かめる。
#[sqlx::test]
async fn shares_list_the_strongest_access_and_leave_out_hidden_ones(pool: SqlitePool) {
    let (app, admin) = admin_app(&pool).await;
    insert_user(&pool, "taro", "password").await;
    let outer = root_dir("shares-nested");
    let inner = outer.join("inner");
    std::fs::create_dir_all(&inner).expect("フォルダーを作れなかった");
    let outer_path = canonical_path_as_api_returns_it(&outer);
    let inner_path = canonical_path_as_api_returns_it(&inner);
    register_root(&pool, &outer).await;
    register_root(&pool, &inner).await;
    let outer_id = root_id_of(&pool, &outer_path).await;
    let inner_id = root_id_of(&pool, &inner_path).await;
    let content_root = content_root_id(&pool).await;
    set_access(
        app.clone(),
        &admin,
        content_root,
        r#"{"editorAccess":"none","users":[]}"#,
    )
    .await;
    set_access(
        app.clone(),
        &admin,
        outer_id,
        r#"{"editorAccess":"none","users":[]}"#,
    )
    .await;
    set_access(
        app.clone(),
        &admin,
        inner_id,
        r#"{"editorAccess":"add","users":[]}"#,
    )
    .await;
    let taro = login(app.clone(), "taro", "password").await;

    let (status, body) = send_empty(app.clone(), "GET", SHARES_URI, &taro).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        accesses(&body),
        vec![(inner_path.clone(), "add".to_string())]
    );

    // 管理者は、設定に関わらずすべての共有ですべての操作ができる。
    let (status, body) = send_empty(app, "GET", SHARES_URI, &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let admin_accesses = accesses(&body);
    assert_eq!(admin_accesses.len(), 3, "{body}");
    assert!(
        admin_accesses.iter().all(|(_, access)| access == "all"),
        "{body}"
    );
}

/// 見えない共有の中は、登録先を選ぶ口でも外と同じに扱う。管理者は選べる。
#[sqlx::test]
async fn a_hidden_share_cannot_be_chosen_as_a_folder_location(pool: SqlitePool) {
    let (app, admin) = admin_app(&pool).await;
    insert_user(&pool, "taro", "password").await;
    let dir = temp_test_dir("shares-hidden-pick");
    let path = canonical_path_as_api_returns_it(
        &std::fs::canonicalize(&dir).expect("canonicalize できなかった"),
    );
    let root = canonical_path_as_api_returns_it(
        &std::fs::canonicalize(content_root()).expect("canonicalize できなかった"),
    );
    let root_id = content_root_id(&pool).await;
    set_access(
        app.clone(),
        &admin,
        root_id,
        r#"{"editorAccess":"none","users":[]}"#,
    )
    .await;
    let taro = login(app.clone(), "taro", "password").await;
    let encoded = utf8_percent_encode(&path, NON_ALPHANUMERIC).to_string();

    let (status, body) = send_empty(app.clone(), "GET", "/api/v1/fs/dirs?path=", &taro).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.contains(&json_string(&root)), "{body}");
    for uri in [
        format!("/api/v1/fs/dirs?path={encoded}"),
        format!("/api/v1/fs/count?path={encoded}"),
    ] {
        let (status, body) = send_empty(app.clone(), "GET", &uri, &taro).await;
        assert_error_case(
            status,
            &body,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_request_body",
            &uri,
        );
    }
    let create = format!(
        r#"{{"type":"folder","title":"教材","path":{}}}"#,
        json_string(&path)
    );
    let (status, body) = send_json(app.clone(), "POST", "/api/v1/contents", &taro, &create).await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );

    let (status, body) = send_json(app, "POST", "/api/v1/contents", &admin, &create).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

/// 登録先を変えなければ、その共有が見えなくなった後でもほかの項目を直せる。
#[sqlx::test]
async fn a_folder_keeps_its_location_after_the_share_is_hidden(pool: SqlitePool) {
    let (app, admin) = admin_app(&pool).await;
    insert_user(&pool, "taro", "password").await;
    let dir = temp_test_dir("shares-keep-location");
    let path = canonical_path_as_api_returns_it(
        &std::fs::canonicalize(&dir).expect("canonicalize できなかった"),
    );
    let taro = login(app.clone(), "taro", "password").await;
    let (status, body) = send_json(
        app.clone(),
        "POST",
        "/api/v1/contents",
        &taro,
        &format!(
            r#"{{"type":"folder","title":"教材","path":{}}}"#,
            json_string(&path)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = extract_id(&body);
    let root_id = content_root_id(&pool).await;
    set_access(
        app.clone(),
        &admin,
        root_id,
        r#"{"editorAccess":"none","users":[]}"#,
    )
    .await;

    let (status, body) = send_json(
        app,
        "PUT",
        &format!("/api/v1/contents/{id}"),
        &taro,
        &format!(r#"{{"title":"教材 2026","path":{}}}"#, json_string(&path)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// 中を一覧でき、ドット始まりは出さない。共有の既定 (「見る」) のできることが返る。
#[sqlx::test]
async fn a_share_can_be_browsed(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-browse").await;
    std::fs::create_dir_all(share.dir.join("教材")).expect("フォルダーを作れなかった");
    std::fs::create_dir_all(share.dir.join(".secret")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("教材").join("a.pdf"), b"pdf").expect("書けなかった");
    std::fs::write(share.dir.join("memo.txt"), b"memo").expect("書けなかった");
    std::fs::write(share.dir.join(".env"), b"x").expect("書けなかった");

    let (status, body) = send_empty(
        share.app.clone(),
        "GET",
        &browse_uri(share.id, ""),
        &share.taro,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = parse_json(&body);
    assert_eq!(body["access"], "read");
    assert_eq!(body["path"], "");
    assert_eq!(body["share"]["id"], share.id);
    assert_eq!(entry_names_of(&body), vec!["教材", "memo.txt"]);
    assert_eq!(body["canListOnHome"], true);
    // ごみ箱を使えるかは置き場所で決まるので、値ではなく出していることを見る。
    assert!(body["trash"].is_boolean(), "{body}");

    let (status, body) = send_empty(
        share.app.clone(),
        "GET",
        &browse_uri(share.id, "教材"),
        &share.taro,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = parse_json(&body);
    assert_eq!(body["path"], "教材");
    assert_eq!(entry_names_of(&body), vec!["a.pdf"]);

    // 管理者はすべての操作ができる。
    let (status, body) =
        send_empty(share.app, "GET", &browse_uri(share.id, ""), &share.admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["access"], "all");
}

/// リンクは名前の行として出し、先は実際の場所の権限で見せる。開けないものは、理由によらず同じ形にする。
#[cfg(unix)]
#[sqlx::test]
async fn links_in_a_share_open_only_where_the_viewer_can_see(pool: SqlitePool) {
    use std::os::unix::fs::symlink;
    let share = share_fixture(&pool, "shares-links").await;
    let other = root_dir("shares-links-other");
    let outside = root_dir("shares-links-outside");
    register_root(&pool, &other).await;
    let other_name = canonical_path_as_api_returns_it(&other);
    let other_id = root_id_of(&pool, &other_name).await;
    std::fs::create_dir_all(other.join("photos")).expect("フォルダーを作れなかった");
    std::fs::write(other.join("sheet.txt"), b"sheet").expect("書けなかった");
    std::fs::write(outside.join("private.txt"), b"private").expect("書けなかった");
    std::fs::write(share.dir.join("memo.txt"), b"memo").expect("書けなかった");
    for (to, name) in [
        (other.join("photos"), "album"),
        (other.join("sheet.txt"), "sheet"),
        (outside.join("private.txt"), "outside"),
        (outside.join("missing"), "missing"),
        (other.join("photos"), ".hidden-link"),
    ] {
        symlink(to, share.dir.join(name)).expect("リンクを作れなかった");
    }
    let link_of = |body: &str, name: &str| {
        let body = parse_json(body);
        let entries = body["entries"].as_array().expect("entries があるはず");
        entries
            .iter()
            .find(|entry| entry["name"] == name)
            .unwrap_or_else(|| panic!("{name} が並ぶはず: {body}"))
            .clone()
    };
    let uri = browse_uri(share.id, "");

    let (status, body) = send_empty(share.app.clone(), "GET", &uri, &share.taro).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        entry_names_of(&parse_json(&body)),
        vec!["album", "memo.txt", "missing", "outside", "sheet"]
    );
    let album = link_of(&body, "album");
    assert_eq!(
        album["link"]["target"],
        serde_json::json!({"shareId": other_id, "path": "photos"})
    );
    assert_eq!(album["isDir"], true);
    assert_eq!(album["size"], serde_json::Value::Null);
    let sheet = link_of(&body, "sheet");
    assert_eq!(sheet["size"], 5, "先の大きさを出す");
    assert!(sheet["modifiedAt"].is_i64(), "{sheet}");
    assert_eq!(link_of(&body, "memo.txt")["link"], serde_json::Value::Null);
    let assert_closed = |body: &str, name: &str| {
        let entry = link_of(body, name);
        assert_eq!(entry["link"], serde_json::json!({"target": null}), "{name}");
        assert_eq!(entry["isDir"], false, "{name}");
        assert_eq!(entry["size"], serde_json::Value::Null, "{name}");
        assert_eq!(entry["modifiedAt"], serde_json::Value::Null, "{name}");
    };
    assert_closed(&body, "outside");
    assert_closed(&body, "missing");
    assert!(!body.contains("private.txt"), "先のパスは出さない: {body}");

    set_access(
        share.app.clone(),
        &share.admin,
        other_id,
        r#"{"editorAccess":"none","users":[]}"#,
    )
    .await;
    let (status, body) = send_empty(share.app.clone(), "GET", &uri, &share.taro).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // 見られなくなったら、種類・大きさ・日時も伏せる。
    assert_closed(&body, "album");
    assert_closed(&body, "sheet");
    assert!(!body.contains("photos"), "{body}");
}

/// リンクのパスを渡しても、どの操作でも中を出さず、先もリンクも変えない。先が見られる共有の中でも同じ。
#[cfg(unix)]
#[sqlx::test]
async fn no_operation_goes_through_a_link(pool: SqlitePool) {
    use std::os::unix::fs::symlink;
    let share = share_fixture(&pool, "shares-link-ops").await;
    set_editor_access(&share, "all").await;
    let outside = root_dir("shares-link-ops-outside");
    std::fs::create_dir_all(outside.join("dir")).expect("フォルダーを作れなかった");
    std::fs::write(outside.join("dir/x.txt"), b"private").expect("書けなかった");
    std::fs::create_dir_all(share.dir.join("dest")).expect("フォルダーを作れなかった");
    std::fs::create_dir_all(share.dir.join("real")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("real/x.txt"), b"real").expect("書けなかった");
    image::RgbImage::new(4, 4)
        .save(share.dir.join("real/p.png"))
        .expect("画像を書けなかった");
    for (to, name) in [
        (outside.join("dir"), "out-dir"),
        (outside.join("dir/x.txt"), "out-file"),
        (share.dir.join("real"), "in-dir"),
        (share.dir.join("real/x.txt"), "in-file"),
        (share.dir.join("real/p.png"), "in-image.png"),
    ] {
        symlink(to, share.dir.join(name)).expect("リンクを作れなかった");
    }

    for path in [
        "out-dir",
        "out-file",
        "in-dir",
        "in-file",
        "in-image.png",
        "out-dir/x.txt",
        "in-dir/x.txt",
    ] {
        for action in ["browse", "download", "thumbnail", "dirs"] {
            let uri = share_path_uri(share.id, action, path);
            let (status, body) = send_empty(share.app.clone(), "GET", &uri, &share.taro).await;
            assert_error_case(status, &body, StatusCode::NOT_FOUND, "not_found", &uri);
        }
        let paths = serde_json::json!({"paths": ["real", path]}).to_string();
        let transfer = |op| {
            transfer_json(
                op,
                share.id,
                &["real", path],
                share.id,
                "dest",
                Some("rename"),
            )
        };
        for (uri, request) in [
            (json_uri(share.id, "zip"), paths.clone()),
            (json_uri(share.id, "delete/check"), paths.clone()),
            (json_uri(share.id, "delete"), paths),
            (
                json_uri(share.id, "rename"),
                serde_json::json!({"path": path, "name": "renamed"}).to_string(),
            ),
            (
                json_uri(share.id, "list-on-home"),
                serde_json::json!({"path": path, "visibility": "public"}).to_string(),
            ),
            (
                json_uri(share.id, "folders"),
                serde_json::json!({"path": path, "name": "new"}).to_string(),
            ),
            (
                TRANSFER_URI.to_string(),
                transfer_json("copy", share.id, &["real"], share.id, path, Some("rename")),
            ),
            (TRANSFER_CHECK_URI.to_string(), transfer("copy")),
            (TRANSFER_URI.to_string(), transfer("copy")),
            (TRANSFER_CHECK_URI.to_string(), transfer("move")),
            (TRANSFER_URI.to_string(), transfer("move")),
        ] {
            let (status, body) =
                send_json(share.app.clone(), "POST", &uri, &share.taro, &request).await;
            assert_error_case(
                status,
                &body,
                StatusCode::NOT_FOUND,
                "not_found",
                &format!("{uri} {request}"),
            );
        }
    }
    assert!(outside.join("dir/x.txt").is_file());
    assert!(share.dir.join("real/x.txt").is_file());
    for name in ["out-dir", "out-file", "in-dir", "in-file", "in-image.png"] {
        assert!(share.dir.join(name).is_symlink(), "{name} が残るはず");
    }
    assert_eq!(
        std::fs::read_dir(share.dir.join("dest"))
            .expect("読めなかった")
            .count(),
        0
    );
}

#[sqlx::test]
async fn share_browse_sorts_dates_with_directories_first(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-sort").await;
    std::fs::create_dir_all(share.dir.join("folder")).expect("フォルダーを作れなかった");
    for (name, age) in [("old.txt", 120), ("new.txt", 60)] {
        let path = share.dir.join(name);
        std::fs::write(&path, b"data").expect("ファイルを書けなかった");
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .expect("ファイルを開けなかった")
            .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(age))
            .expect("更新日時を変えられなかった");
    }
    for (sort, expected) in [
        ("new", ["folder", "new.txt", "old.txt"]),
        ("old", ["folder", "old.txt", "new.txt"]),
    ] {
        let uri = format!("{}&sort={sort}", browse_uri(share.id, ""));
        let (status, body) = send_empty(share.app.clone(), "GET", &uri, &share.taro).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(entry_names_of(&parse_json(&body)), expected);
    }
}

/// 共有の外へ出る道・一覧に出さないもの・見られない共有・ファイルは、どれも同じ 404。
#[sqlx::test]
async fn escapes_and_hidden_places_in_a_share_are_not_found(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-escapes").await;
    std::fs::create_dir_all(share.dir.join(".secret")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("memo.txt"), b"memo").expect("書けなかった");
    let outside = temp_root_dir("shares-escapes-outside");
    std::fs::create_dir_all(&outside).expect("フォルダーを作れなかった");

    // 無いもの・リンクで外へ出るものは、解決の単体テスト (`shares::paths`) で場合ごとに確かめる。
    // ここでは、`..` (解決の前に弾く)・一覧に出さないもの・ファイルが同じ 404 につながることを見る。
    for path in ["..", "../shares-escapes-outside", ".secret", "memo.txt"] {
        let uri = browse_uri(share.id, path);
        let (status, body) = send_empty(share.app.clone(), "GET", &uri, &share.taro).await;
        assert_error_case(status, &body, StatusCode::NOT_FOUND, "not_found", &uri);
    }
    let (status, body) =
        send_empty(share.app.clone(), "GET", &browse_uri(9999, ""), &share.taro).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    set_editor_access(&share, "none").await;
    for uri in [
        browse_uri(share.id, ""),
        share_path_uri(share.id, "download", "memo.txt"),
        share_path_uri(share.id, "dirs", ""),
    ] {
        let (status, body) = send_empty(share.app.clone(), "GET", &uri, &share.taro).await;
        assert_error_case(status, &body, StatusCode::NOT_FOUND, "not_found", &uri);
    }
}

/// ファイルはダウンロードでき、フォルダーはダウンロードできない。
#[sqlx::test]
async fn a_file_in_a_share_can_be_downloaded(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-download").await;
    std::fs::create_dir_all(share.dir.join("教材")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("教材").join("memo.txt"), b"memo").expect("書けなかった");
    let uri = |path: &str| share_path_uri(share.id, "download", path);

    let (status, body) =
        send_empty(share.app.clone(), "GET", &uri("教材/memo.txt"), &share.taro).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, "memo");
    let (status, body) = send_empty(share.app, "GET", &uri("教材"), &share.taro).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
}

/// 選んだものを預けて受け取った券で、1つの zip にして落とせる。権限は落とすときにも見る。
#[sqlx::test]
async fn chosen_entries_are_downloaded_as_one_zip(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-zip").await;
    std::fs::create_dir_all(share.dir.join("教材").join("英検")).expect("フォルダーを作れなかった");
    for name in ["英検/問題.txt", "memo.txt", "other.txt"] {
        std::fs::write(share.dir.join("教材").join(name), name).expect("書けなかった");
    }
    let uri = json_uri(share.id, "zip");
    let (status, body) = send_json(
        share.app.clone(),
        "POST",
        &uri,
        &share.taro,
        r#"{"paths":["教材/英検","教材/memo.txt"]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ticket = parse_json(&body)["ticket"]
        .as_str()
        .expect("券があるはず")
        .to_string();
    let zip_uri = format!("{uri}?ticket={ticket}");

    let response = send_raw(
        share.app.clone(),
        build_request("GET", &zip_uri, Some(&share.taro), None),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/zip");
    let disposition = response.headers()[header::CONTENT_DISPOSITION]
        .to_str()
        .expect("ASCII のはず")
        .to_string();
    let zip_name = utf8_percent_encode("教材.zip", NON_ALPHANUMERIC).to_string();
    assert!(disposition.starts_with("attachment"), "{disposition}");
    assert!(disposition.ends_with(&zip_name), "{disposition}");
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("zip を読み取れなかった");
    let archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip でなかった");
    let mut names: Vec<String> = archive
        .file_names()
        .map(|name| name.expect("名前があるはず").into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["memo.txt", "英検/", "英検/問題.txt"]);

    let (status, body) = send_json(
        share.app.clone(),
        "POST",
        &uri,
        &share.taro,
        r#"{"paths":["教材/英検","教材/無い.txt"]}"#,
    )
    .await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = send_json(
        share.app.clone(),
        "POST",
        &uri,
        &share.taro,
        r#"{"paths":[]}"#,
    )
    .await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );

    // 件数の多いフォルダーで「すべて選択」しても、既定の上限 (2MB) で断らない。
    // 無いものを指して、読めたうえで中身を見ていることを確かめる。
    let missing = "無い".repeat(100);
    let many = serde_json::json!({ "paths": vec![missing; 5_000] }).to_string();
    assert!(many.len() > 2 * 1024 * 1024);
    let (status, body) = send_json(share.app.clone(), "POST", &uri, &share.taro, &many).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    set_editor_access(&share, "none").await;
    let (status, body) = send_empty(share.app, "GET", &zip_uri, &share.taro).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
}

/// フォルダーの選択には、フォルダーだけが出る。
#[sqlx::test]
async fn share_dirs_list_only_folders(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-dirs").await;
    std::fs::create_dir_all(share.dir.join("b").join("c")).expect("フォルダーを作れなかった");
    std::fs::create_dir_all(share.dir.join("a")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("memo.txt"), b"memo").expect("書けなかった");

    let (status, body) = send_empty(
        share.app.clone(),
        "GET",
        &share_path_uri(share.id, "dirs", ""),
        &share.taro,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = parse_json(&body);
    assert_eq!(body["parent"], serde_json::Value::Null);
    assert_eq!(
        body["entries"],
        serde_json::json!([{"name": "a", "path": "a"}, {"name": "b", "path": "b"}])
    );
    let (status, body) = send_empty(
        share.app,
        "GET",
        &share_path_uri(share.id, "dirs", "b"),
        &share.taro,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = parse_json(&body);
    assert_eq!(body["parent"], "");
    assert_eq!(
        body["entries"],
        serde_json::json!([{"name": "c", "path": "b/c"}])
    );
}

/// フォルダーとして載せている場所には、載せているコンテンツが付く。他人の「作成者のみ」は出さない。
#[sqlx::test]
async fn listed_folders_are_marked_in_a_share(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-listed").await;
    std::fs::create_dir_all(share.dir.join("教材")).expect("フォルダーを作れなかった");
    std::fs::create_dir_all(share.dir.join("私物")).expect("フォルダーを作れなかった");
    let admin_id = db_user_id(&pool, "admin-alice").await;
    let listed = insert_folder_by(
        &pool,
        "英検の教材",
        share.dir.join("教材"),
        "authenticated",
        Some(admin_id),
        None,
    )
    .await;
    insert_folder_by(
        &pool,
        "先生の私物",
        share.dir.join("私物"),
        "private",
        Some(admin_id),
        None,
    )
    .await;

    let (status, body) = send_empty(
        share.app.clone(),
        "GET",
        &browse_uri(share.id, ""),
        &share.taro,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = parse_json(&body);
    let entries = body["entries"].as_array().expect("配列のはず");
    assert_eq!(
        entries[0]["listedAs"],
        serde_json::json!({"contentId": listed, "title": "英検の教材"})
    );
    assert_eq!(entries[1]["listedAs"], serde_json::Value::Null);

    let (status, body) = send_empty(
        share.app.clone(),
        "GET",
        &browse_uri(share.id, "教材"),
        &share.taro,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = parse_json(&body);
    assert_eq!(body["listedAs"]["contentId"], listed);
    assert_eq!(body["canListOnHome"], false);

    // 管理者には、他人の「作成者のみ」も出る。
    let (status, body) = send_empty(
        share.app,
        "GET",
        &browse_uri(share.id, "私物"),
        &share.admin,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["listedAs"]["title"], "先生の私物");
}

/// 「非表示」しか載せていない場所は掲載中にせず、また載せられる。
#[sqlx::test]
async fn a_folder_with_only_a_hidden_content_can_be_listed_again(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-listed-hidden").await;
    std::fs::create_dir_all(share.dir.join("教材")).expect("フォルダーを作れなかった");
    insert_folder_by(
        &pool,
        "隠した教材",
        share.dir.join("教材"),
        "hidden",
        None,
        None,
    )
    .await;

    let (status, body) = send_empty(
        share.app.clone(),
        "GET",
        &browse_uri(share.id, "教材"),
        &share.taro,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = parse_json(&body);
    assert_eq!(body["listedAs"], serde_json::Value::Null);
    assert_eq!(body["canListOnHome"], true);

    let (status, body) = send_json(
        share.app,
        "POST",
        &json_uri(share.id, "list-on-home"),
        &share.taro,
        r#"{"path":"教材"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

/// 自分で戻せる非表示のコンテンツがあるフォルダーを載せると、新しく作らずにそれを戻す。
#[sqlx::test]
async fn listing_a_folder_you_hid_brings_that_content_back(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-list-restores").await;
    std::fs::create_dir_all(share.dir.join("教材")).expect("フォルダーを作れなかった");
    let taro_id = db_user_id(&pool, "taro").await;
    let hidden = insert_folder_by(
        &pool,
        "隠した教材",
        share.dir.join("教材"),
        "hidden",
        Some(taro_id),
        None,
    )
    .await;

    let (status, body) = send_json(
        share.app,
        "POST",
        &json_uri(share.id, "list-on-home"),
        &share.taro,
        r#"{"path":"教材","visibility":"authenticated"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let body = parse_json(&body);
    assert_eq!(body["id"], hidden);
    assert_eq!(body["title"], "隠した教材");
    assert_eq!(body["visibility"], "authenticated");
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM contents")
        .fetch_one(&pool)
        .await
        .expect("数えられなかった");
    assert_eq!(count, 1, "新しく作らない");
}

/// 非表示のグループの中のものは、自分の公開範囲によらず掲載中にしない。載せると、新しく作らずにグループの外へ出す。
/// 載せる前の確かめは、どのコンテンツがどう動くかを返す。
#[sqlx::test]
async fn listing_a_folder_in_a_hidden_group_moves_it_out(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-hidden-group").await;
    std::fs::create_dir_all(share.dir.join("教材")).expect("フォルダーを作れなかった");
    let taro_id = db_user_id(&pool, "taro").await;
    let hidden_group = insert_group_under(&pool, "旅行", "hidden", None).await;
    set_creator(&pool, hidden_group, taro_id).await;
    // 間のグループは見える公開範囲でも、上が非表示ならホームから辿れない。
    let inner = insert_group_under(&pool, "2025年", "public", Some(hidden_group)).await;
    let content = insert_folder_by(
        &pool,
        "教材の写真",
        share.dir.join("教材"),
        "public",
        Some(taro_id),
        Some(inner),
    )
    .await;
    let uri = browse_uri(share.id, "教材");
    let (status, body) = send_empty(share.app.clone(), "GET", &uri, &share.taro).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["listedAs"], serde_json::Value::Null);

    let check = list_check(&share, &share.taro).await;
    let expected = serde_json::json!({
        "title": "教材の写真",
        "place": { "kind": "hiddenGroup", "title": "旅行" }
    });
    assert_eq!(check["restores"], expected);
    assert_eq!(check["restoresAsPrivate"], expected);

    let (status, body) = send_json(
        share.app.clone(),
        "POST",
        &json_uri(share.id, "list-on-home"),
        &share.taro,
        r#"{"path":"教材","visibility":"authenticated"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let body = parse_json(&body);
    assert_eq!(body["id"], content, "新しく作らない");
    assert_eq!(body["parentId"], serde_json::Value::Null);
    assert_eq!(body["visibility"], "authenticated");
    let (_, body) = send_empty(share.app.clone(), "GET", &uri, &share.taro).await;
    assert_eq!(parse_json(&body)["listedAs"]["contentId"], content);
}

/// 見えるグループの中の非表示のものは、そのグループの中のまま戻す。非表示のグループの中のものより先に選ぶ。
#[sqlx::test]
async fn a_hidden_content_in_a_visible_group_comes_back_in_place(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-visible-group").await;
    std::fs::create_dir_all(share.dir.join("教材")).expect("フォルダーを作れなかった");
    let path = share.dir.join("教材");
    let taro = db_user_id(&pool, "taro").await;
    let hidden = insert_group_under(&pool, "しまったもの", "hidden", None).await;
    let visible = insert_group_under(&pool, "授業", "public", None).await;
    insert_folder_by(&pool, "古い", &path, "public", Some(taro), Some(hidden)).await;
    let content =
        insert_folder_by(&pool, "隠した", &path, "hidden", Some(taro), Some(visible)).await;

    let check = list_check(&share, &share.taro).await;
    assert_eq!(
        check["restores"],
        serde_json::json!({
            "title": "隠した",
            "place": { "kind": "group", "title": "授業" }
        })
    );
    let (status, body) = send_json(
        share.app.clone(),
        "POST",
        &json_uri(share.id, "list-on-home"),
        &share.taro,
        r#"{"path":"教材","visibility":"public"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let body = parse_json(&body);
    assert_eq!(body["id"], content);
    assert_eq!(body["parentId"], visible);
    assert_eq!(body["visibility"], "public");
}

/// 載せる前の確かめは、戻せない人には、ほかの人の非表示のものがあることも伝えない。
/// 管理者には伝えるが、「作成者のみ」で載せるときは戻さないので伝えない。
#[sqlx::test]
async fn the_check_before_listing_names_only_what_the_viewer_can_bring_back(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-list-check").await;
    std::fs::create_dir_all(share.dir.join("教材")).expect("フォルダーを作れなかった");
    let path = share.dir.join("教材");
    insert_user(&pool, "hanako", "password").await;
    let hanako = db_user_id(&pool, "hanako").await;
    insert_folder_by(&pool, "花子の教材", &path, "hidden", Some(hanako), None).await;

    let check = list_check(&share, &share.taro).await;
    assert_eq!(check["restores"], serde_json::Value::Null);
    assert_eq!(check["restoresAsPrivate"], serde_json::Value::Null);
    let check = list_check(&share, &share.admin).await;
    assert_eq!(
        check["restores"],
        serde_json::json!({ "title": "花子の教材", "place": { "kind": "home" } })
    );
    assert_eq!(check["restoresAsPrivate"], serde_json::Value::Null);

    // ほかの人の非表示のグループの中にある自分のものは伝えるが、グループの名前は伝えない。
    let taro = db_user_id(&pool, "taro").await;
    let group = insert_group_under(&pool, "花子の旅行", "hidden", None).await;
    set_creator(&pool, group, hanako).await;
    insert_folder_by(
        &pool,
        "太郎の教材",
        &path,
        "public",
        Some(taro),
        Some(group),
    )
    .await;
    let check = list_check(&share, &share.taro).await;
    assert_eq!(
        check["restores"],
        serde_json::json!({
            "title": "太郎の教材",
            "place": { "kind": "hiddenGroup", "title": null }
        })
    );
}

/// 共有の中の「教材」を載せる前の確かめ。
async fn list_check(share: &ShareFixture, cookie: &str) -> serde_json::Value {
    let uri = json_uri(share.id, "list-on-home/check");
    let json = r#"{"path":"教材"}"#;
    let (status, body) = send_json(share.app.clone(), "POST", &uri, cookie, json).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse_json(&body)
}

/// フォルダーのコンテンツの画面には、見られる共有の中の場所が付く。匿名と、見られない人には付かない。
#[sqlx::test]
async fn a_folder_content_points_to_its_share(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-folder-link").await;
    std::fs::create_dir_all(share.dir.join("教材").join("英検")).expect("フォルダーを作れなかった");
    let id = insert_folder_by(&pool, "教材", share.dir.join("教材"), "public", None, None).await;
    let uri = format!(
        "/api/v1/contents/{id}/browse?path={}",
        utf8_percent_encode("英検", NON_ALPHANUMERIC)
    );

    let (status, body) = send_empty(share.app.clone(), "GET", &uri, &share.taro).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut found = parse_json(&body)["share"].clone();
    // ごみ箱を使えるかは置き場所で決まるので、値ではなく出していることを見る。
    let trash = found
        .as_object_mut()
        .expect("share が付くはず")
        .remove("trash");
    assert!(trash.is_some_and(|trash| trash.is_boolean()), "{body}");
    assert_eq!(
        found,
        serde_json::json!({
            "id": share.id,
            "name": canonical_path_as_api_returns_it(&share.dir),
            "path": "教材/英検",
            "access": "read",
            "uploadMaxBytes": null,
        })
    );

    let (status, body) = send_anon(share.app.clone(), "GET", &uri).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["share"], serde_json::Value::Null);

    set_editor_access(&share, "none").await;
    let (status, body) = send_empty(share.app, "GET", &uri, &share.taro).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["share"], serde_json::Value::Null);
}

/// OS の権限で読めないフォルダーを開くと、サーバーの不具合でなく、その名前を添えた 422 になる。
#[cfg(unix)]
#[sqlx::test]
async fn opening_a_folder_without_os_permission_names_it(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-unreadable").await;
    let locked = share.dir.join("教材/鍵");
    std::fs::create_dir_all(&locked).expect("フォルダーを作れなかった");
    let content =
        insert_folder_by(&pool, "教材", share.dir.join("教材"), "public", None, None).await;
    let _locked = test_support::Unreadable::new(locked);

    for uri in [
        browse_uri(share.id, "教材/鍵"),
        share_path_uri(share.id, "dirs", "教材/鍵"),
        format!(
            "/api/v1/contents/{content}/browse?path={}",
            utf8_percent_encode("鍵", NON_ALPHANUMERIC)
        ),
    ] {
        let (status, body) = send_empty(share.app.clone(), "GET", &uri, &share.taro).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}: {body}");
        assert_eq!(
            parse_json(&body)["error"]["detail"],
            serde_json::json!({ "kind": "folderUnreadable", "name": "鍵" }),
            "{uri}"
        );
    }
}

/// `files` を `file` の欄に並べた multipart の要求。
fn upload_request(uri: &str, cookie: &str, files: &[(&str, &[u8])]) -> Request<Body> {
    let fields: Vec<(&str, &str, &[u8])> = files
        .iter()
        .map(|&(name, content)| ("file", name, content))
        .collect();
    multipart_request("POST", uri, cookie, &[], &fields)
}

fn upload_uri(id: i64, path: &str) -> String {
    share_path_uri(id, "upload", path)
}

/// 先頭だけ JPEG の印を持つ中身 (→ `fsops::sniff_image`)。
const JPEG_BYTES: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F'];

/// いくつかのファイルを1回で置ける。同じ名前は番号を付け、中身が JPEG の `.HEIC` は `.jpg` にする。
/// 置いたことを記録に残す。
#[sqlx::test]
async fn files_can_be_uploaded_into_a_share(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-upload").await;
    set_editor_access(&share, "add").await;
    std::fs::create_dir_all(share.dir.join("教材")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("教材").join("memo.txt"), b"old").expect("書けなかった");

    let request = upload_request(
        &upload_uri(share.id, "教材"),
        &share.taro,
        &[
            ("memo.txt", b"new"),
            ("IMG_0001.HEIC", JPEG_BYTES),
            ("a.pdf", b"pdf"),
        ],
    );
    let (status, body) = send(share.app.clone(), request).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(
        parse_json(&body)["files"],
        serde_json::json!([
            {"name": "memo (1).txt", "renamed": true, "extensionFixed": false},
            {"name": "IMG_0001.jpg", "renamed": false, "extensionFixed": true},
            {"name": "a.pdf", "renamed": false, "extensionFixed": false},
        ])
    );
    let dir = share.dir.join("教材");
    assert_eq!(
        std::fs::read(dir.join("memo.txt")).expect("読めなかった"),
        b"old"
    );
    assert_eq!(
        std::fs::read(dir.join("memo (1).txt")).expect("読めなかった"),
        b"new"
    );
    assert!(dir.join("IMG_0001.jpg").is_file());
    let leftovers: Vec<String> = std::fs::read_dir(&dir)
        .expect("読めなかった")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with('.'))
        .collect();
    assert!(
        leftovers.is_empty(),
        "作業用のファイルが残った: {leftovers:?}"
    );

    let logged: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT op, paths, result FROM operations WHERE root_id IS NOT NULL ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .expect("記録を読めなかった");
    assert_eq!(
        logged,
        vec![
            (
                "upload".to_string(),
                r#"["教材/memo (1).txt"]"#.to_string(),
                "succeeded".to_string()
            ),
            (
                "upload".to_string(),
                r#"["教材/IMG_0001.jpg"]"#.to_string(),
                "succeeded".to_string()
            ),
            (
                "upload".to_string(),
                r#"["教材/a.pdf"]"#.to_string(),
                "succeeded".to_string()
            ),
        ]
    );
}

/// 見るだけの人は足せない (403)。見えない場所・一覧に出さない場所は 404。
#[sqlx::test]
async fn uploading_needs_add_access_to_a_visible_folder(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-upload-denied").await;
    std::fs::create_dir_all(share.dir.join(".secret")).expect("フォルダーを作れなかった");

    let request = upload_request(&upload_uri(share.id, ""), &share.taro, &[("a.pdf", b"pdf")]);
    let (status, body) = send(share.app.clone(), request).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");

    set_editor_access(&share, "add").await;
    let request = upload_request(
        &upload_uri(share.id, ".secret"),
        &share.taro,
        &[("a.pdf", b"pdf")],
    );
    let (status, body) = send(share.app.clone(), request).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");

    set_editor_access(&share, "none").await;
    let request = upload_request(&upload_uri(share.id, ""), &share.taro, &[("a.pdf", b"pdf")]);
    let (status, body) = send(share.app.clone(), request).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    assert!(!share.dir.join("a.pdf").exists());
}

/// 1つのファイルの上限を超えたら 413 にし、途中まで受け取ったものは残さない。上限は、起動し直さなくても保存したら効く。
#[sqlx::test]
async fn an_upload_over_the_limit_is_rejected(pool: SqlitePool) {
    // 保存すると config.toml を書くので、置き場を作っておく。
    let data_dir = temp_test_dir("shares-upload-limit-data");
    let app = app_in(pool.clone(), &Config::default(), &data_dir).await;
    let admin = admin_cookie(app.clone(), &pool).await;
    let (status, body) = send_json(
        app.clone(),
        "PUT",
        "/api/v1/admin/server-settings",
        &admin,
        r#"{"port":8370,"uploadMaxSizeMb":1,"sessionExpiryDays":14}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let dir = root_dir("shares-upload-limit");
    register_root(&pool, &dir).await;
    let id = root_id_of(&pool, &canonical_path_as_api_returns_it(&dir)).await;

    let content = vec![b'x'; 1024 * 1024 + 1];
    let request = upload_request(&upload_uri(id, ""), &admin, &[("big.bin", &content)]);
    let (status, body) = send(app.clone(), request).await;

    assert_error(
        status,
        &body,
        StatusCode::PAYLOAD_TOO_LARGE,
        "file_too_large",
    );
    let left: Vec<_> = std::fs::read_dir(&*dir)
        .expect("読めなかった")
        .filter_map(|entry| entry.ok())
        .collect();
    assert!(left.is_empty(), "何も残さないはず: {left:?}");

    // 要求の大きさだけで超えると分かるものは、受け取り始める前に断る。
    let mut request = upload_request(&upload_uri(id, ""), &admin, &[("small.bin", b"x")]);
    request.headers_mut().insert(
        header::CONTENT_LENGTH,
        header::HeaderValue::from(3 * 1024 * 1024),
    );
    let (status, body) = send(app.clone(), request).await;
    assert_error(
        status,
        &body,
        StatusCode::PAYLOAD_TOO_LARGE,
        "file_too_large",
    );
    assert!(!dir.join("small.bin").exists());

    // 大きさを名乗らず、区切りも無いものを、際限なくメモリに溜めない。
    let mut request = upload_request(&upload_uri(id, ""), &admin, &[]);
    *request.body_mut() = Body::from(vec![b'x'; 3 * 1024 * 1024]);
    let (status, body) = send(app, request).await;
    assert_error(
        status,
        &body,
        StatusCode::PAYLOAD_TOO_LARGE,
        "file_too_large",
    );
}

/// 上限なし (既定) なら、axum の既定の要求の大きさの上限 (2MB) を超えるファイルも受け取る。
#[sqlx::test]
async fn an_upload_without_a_limit_accepts_large_files(pool: SqlitePool) {
    let app = app_in(pool.clone(), &Config::default(), &next_app_dir()).await;
    let admin = admin_cookie(app.clone(), &pool).await;
    let dir = root_dir("shares-upload-unlimited");
    register_root(&pool, &dir).await;
    let id = root_id_of(&pool, &canonical_path_as_api_returns_it(&dir)).await;

    let content = vec![b'x'; 3 * 1024 * 1024];
    let request = upload_request(&upload_uri(id, ""), &admin, &[("big.bin", &content)]);
    let (status, body) = send(app, request).await;

    assert_eq!(status, StatusCode::CREATED, "{body}");
    let size = std::fs::metadata(dir.join("big.bin"))
        .expect("置いたファイルが無い")
        .len();
    assert_eq!(size, content.len() as u64);
}

/// 置いたファイルは、次の再スキャンを待たずに一覧の表示の索引に入る。
#[sqlx::test]
async fn an_uploaded_file_enters_the_list_view_index(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-upload-index").await;
    std::fs::write(share.dir.join("a.pdf"), b"pdf").expect("書けなかった");
    let archive_id = create_archive(share.app.clone(), &share.admin, &share.dir, None).await;
    let (status, body) = rescan(share.app.clone(), &share.admin, archive_id).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let request = upload_request(
        &upload_uri(share.id, ""),
        &share.admin,
        &[("b.pdf", b"pdf")],
    );
    let (status, body) = send(share.app.clone(), request).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // 索引は裏で読み直すので、入るまで待つ。
    let mut indexed = Vec::new();
    for _ in 0..100 {
        indexed = sqlx::query_scalar::<_, String>(
            "SELECT rel_path FROM archive_items WHERE archive_id = ? ORDER BY rel_path",
        )
        .bind(archive_id)
        .fetch_all(&pool)
        .await
        .expect("索引を読めなかった");
        if indexed.len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(indexed, vec!["a.pdf", "b.pdf"]);
}

/// 新しいフォルダーを作れる。同じ名前があれば 422 (`entryNameTaken`)、使えない名前は `entryNameInvalid`。
#[sqlx::test]
async fn a_folder_can_be_created_in_a_share(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-mkdir").await;
    let uri = json_uri(share.id, "folders");
    let request = r#"{"path":"","name":"教材"}"#;

    let (status, body) = send_json(share.app.clone(), "POST", &uri, &share.taro, request).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");

    set_editor_access(&share, "add").await;
    let (status, body) = send_json(share.app.clone(), "POST", &uri, &share.taro, request).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(parse_json(&body)["path"], "教材");
    assert!(share.dir.join("教材").is_dir());

    let (status, body) = send_json(share.app.clone(), "POST", &uri, &share.taro, request).await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
    assert_eq!(detail_kind(&body), "entryNameTaken");

    let (status, body) = send_json(
        share.app.clone(),
        "POST",
        &uri,
        &share.taro,
        r#"{"path":"","name":"a/b"}"#,
    )
    .await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
    assert_eq!(detail_kind(&body), "entryNameInvalid");
}

/// 名前の変更は「すべて」の人だけ。変えると、中のものの索引の行が付いていく。
/// 共有そのものは変えられない。
#[sqlx::test]
async fn renaming_needs_full_access_and_carries_the_index_along(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-rename").await;
    std::fs::create_dir_all(share.dir.join("教材")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("教材").join("a.pdf"), b"pdf").expect("書けなかった");
    let folder = insert_folder_by(&pool, "共有", &*share.dir, "public", None, None).await;
    sqlx::query("INSERT INTO archive_items (archive_id, rel_path) VALUES (?, '教材/a.pdf')")
        .bind(folder)
        .execute(&pool)
        .await
        .expect("索引を入れられなかった");
    let uri = json_uri(share.id, "rename");
    let request = r#"{"path":"教材","name":"教材 2026"}"#;

    set_editor_access(&share, "add").await;
    let (status, body) = send_json(share.app.clone(), "POST", &uri, &share.taro, request).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");

    set_editor_access(&share, "all").await;
    let (status, body) = send_json(share.app.clone(), "POST", &uri, &share.taro, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["path"], "教材 2026");
    assert!(share.dir.join("教材 2026").join("a.pdf").is_file());
    let rels: Vec<String> =
        sqlx::query_scalar("SELECT rel_path FROM archive_items WHERE archive_id = ?")
            .bind(folder)
            .fetch_all(&pool)
            .await
            .expect("索引を読めなかった");
    assert_eq!(rels, vec!["教材 2026/a.pdf"]);

    let (status, body) = send_json(
        share.app.clone(),
        "POST",
        &uri,
        &share.taro,
        r#"{"path":"","name":"別の名前"}"#,
    )
    .await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
    assert_eq!(detail_kind(&body), "entryProtected");
}

/// 中に別の共有があるフォルダーは、名前を変えられない。
#[sqlx::test]
async fn a_folder_holding_another_share_cannot_be_renamed(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-rename-nested").await;
    let inner = share.dir.join("教材").join("英検");
    std::fs::create_dir_all(&inner).expect("フォルダーを作れなかった");
    register_root(&pool, &inner).await;

    let (status, body) = send_json(
        share.app.clone(),
        "POST",
        &json_uri(share.id, "rename"),
        &share.admin,
        r#"{"path":"教材","name":"教材 2026"}"#,
    )
    .await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
    assert_eq!(detail_kind(&body), "entryProtected");
    assert!(inner.is_dir());
}

/// 見られる人は、フォルダーをホームに載せられる。載せると共有の一覧に「掲載中」が付く。
#[sqlx::test]
async fn a_share_folder_can_be_listed_on_home(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-list-on-home").await;
    std::fs::create_dir_all(share.dir.join("教材")).expect("フォルダーを作れなかった");

    let (status, body) = send_json(
        share.app.clone(),
        "POST",
        &json_uri(share.id, "list-on-home"),
        &share.taro,
        r#"{"path":"教材","visibility":"authenticated"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let created = parse_json(&body);
    assert_eq!(created["title"], "教材");
    assert_eq!(created["visibility"], "authenticated");

    let (status, body) = send_empty(
        share.app.clone(),
        "GET",
        &browse_uri(share.id, "教材"),
        &share.taro,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = parse_json(&body);
    assert_eq!(body["listedAs"]["contentId"], created["id"]);
    assert_eq!(body["canListOnHome"], false);
}

/// コピーの前に、置き先の同じ名前と大きさが分かる。番号を付けて写すと、元も置き先の前のものも残る。
/// 同じフォルダーの中へのコピーは、同じ名前とみなさずに番号を付けて写す。
#[sqlx::test]
async fn copying_reports_conflicts_and_can_add_a_number(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-copy").await;
    set_editor_access(&share, "add").await;
    std::fs::create_dir_all(share.dir.join("教材").join("英検")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("教材").join("英検").join("a.pdf"), b"12345")
        .expect("書けなかった");
    std::fs::create_dir_all(share.dir.join("控え").join("英検")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("memo.txt"), b"memo").expect("書けなかった");

    let check = transfer_json("copy", share.id, &["教材/英検"], share.id, "控え", None);
    let (status, body) = send_json(
        share.app.clone(),
        "POST",
        TRANSFER_CHECK_URI,
        &share.taro,
        &check,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = parse_json(&body);
    assert_eq!(
        body["conflicts"],
        serde_json::json!([{"name": "英検", "isDir": true}])
    );
    assert_eq!(body["totalBytes"], 5);
    assert!(body["availableBytes"].as_u64().is_some(), "{body}");
    assert!(
        body["trash"].is_boolean(),
        "上書きの確認で、元に戻せるかを出すため: {body}"
    );

    let start = transfer_json(
        "copy",
        share.id,
        &["教材/英検"],
        share.id,
        "控え",
        Some("rename"),
    );
    let job = run_job(share.app.clone(), &share.taro, TRANSFER_URI, &start).await;
    assert_eq!(job["op"], "copy");
    assert_eq!(job["doneBytes"], 5);
    assert!(
        share
            .dir
            .join("控え")
            .join("英検 (1)")
            .join("a.pdf")
            .is_file()
    );
    assert!(share.dir.join("教材").join("英検").join("a.pdf").is_file());

    let (status, body) = send_json(
        share.app.clone(),
        "POST",
        TRANSFER_CHECK_URI,
        &share.taro,
        &transfer_json("copy", share.id, &["memo.txt"], share.id, "", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["conflicts"], serde_json::json!([]));
    run_job(
        share.app.clone(),
        &share.taro,
        TRANSFER_URI,
        &transfer_json("copy", share.id, &["memo.txt"], share.id, "", Some("skip")),
    )
    .await;
    assert!(share.dir.join("memo (1).txt").is_file());

    let logged: Vec<(String, String, Option<i64>)> = sqlx::query_as(
        "SELECT op, result, item_count FROM operations WHERE root_id IS NOT NULL ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .expect("記録を読めなかった");
    assert_eq!(
        logged,
        vec![
            ("copy".to_string(), "succeeded".to_string(), Some(2)),
            ("copy".to_string(), "succeeded".to_string(), Some(1)),
        ]
    );
}

/// 「追加できる」人は、写して入れられるが、動かせず、上書きもできない。
#[sqlx::test]
async fn add_access_allows_copying_in_but_not_moving_or_overwriting(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-add-only").await;
    set_editor_access(&share, "add").await;
    std::fs::create_dir_all(share.dir.join("控え")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("a.pdf"), b"new").expect("書けなかった");
    std::fs::write(share.dir.join("控え").join("a.pdf"), b"old").expect("書けなかった");

    for json in [
        transfer_json(
            "move",
            share.id,
            &["a.pdf"],
            share.id,
            "控え",
            Some("rename"),
        ),
        transfer_json(
            "copy",
            share.id,
            &["a.pdf"],
            share.id,
            "控え",
            Some("overwrite"),
        ),
    ] {
        let (status, body) =
            send_json(share.app.clone(), "POST", TRANSFER_URI, &share.taro, &json).await;
        assert_error_case(status, &body, StatusCode::FORBIDDEN, "forbidden", &json);
    }
    assert_eq!(
        std::fs::read(share.dir.join("控え").join("a.pdf")).expect("読めなかった"),
        b"old"
    );

    // 見るだけでは置けない。
    set_editor_access(&share, "read").await;
    let json = transfer_json(
        "copy",
        share.id,
        &["a.pdf"],
        share.id,
        "控え",
        Some("rename"),
    );
    let (status, body) =
        send_json(share.app.clone(), "POST", TRANSFER_URI, &share.taro, &json).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");
}

/// 別の共有へ動かすと、元の共有を載せたフォルダーの印は外れ、置き先を載せたフォルダーの印は残る。
/// 上書きでは、置き先の前のものはごみ箱へ送る。
#[sqlx::test]
async fn moving_between_shares_overwrites_and_clears_the_index(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-move-from").await;
    let dest_dir = root_dir("shares-move-to");
    register_root(&pool, &dest_dir).await;
    let dest_id = root_id_of(&pool, &canonical_path_as_api_returns_it(&dest_dir)).await;
    std::fs::create_dir_all(share.dir.join("教材")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("教材").join("a.pdf"), b"new").expect("書けなかった");
    std::fs::create_dir_all(dest_dir.join("教材")).expect("フォルダーを作れなかった");
    std::fs::write(dest_dir.join("教材").join("old.pdf"), b"old").expect("書けなかった");
    let from_folder = insert_folder_by(&pool, "元", &*share.dir, "public", None, None).await;
    let to_folder = insert_folder_by(&pool, "先", &*dest_dir, "public", None, None).await;
    for (content, path) in [(from_folder, "教材/a.pdf"), (to_folder, "教材/old.pdf")] {
        sqlx::query("INSERT INTO archive_items (archive_id, rel_path) VALUES (?, ?)")
            .bind(content)
            .bind(path)
            .execute(&pool)
            .await
            .expect("索引を入れられなかった");
    }

    let json = transfer_json("move", share.id, &["教材"], dest_id, "", Some("overwrite"));
    run_job(share.app.clone(), &share.admin, TRANSFER_URI, &json).await;

    assert!(!share.dir.join("教材").exists());
    assert_eq!(
        std::fs::read(dest_dir.join("教材").join("a.pdf")).expect("読めなかった"),
        b"new"
    );
    assert!(!dest_dir.join("教材").join("old.pdf").exists());
    // 動かした元の行はコンテンツの外へ出たので消え、置き先の行は読み直させるので消える。
    let rels: Vec<String> = sqlx::query_scalar("SELECT rel_path FROM archive_items")
        .fetch_all(&pool)
        .await
        .expect("索引を読めなかった");
    assert!(rels.is_empty(), "{rels:?}");
}

/// 上書きは前からあるものにだけ効く。一緒に選んだものどうしが同じ名前になったら、番号を付けて両方残す。
#[sqlx::test]
async fn overwriting_never_replaces_what_the_same_move_placed(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-overwrite-own").await;
    for (path, text) in [
        ("一/a.txt", "1"),
        ("二/a.txt", "2"),
        // 2つめに付く番号の名前とぶつかる。
        ("一/a (1).txt", "3"),
        ("先/a.txt", "old"),
    ] {
        let path = share.dir.join(path);
        std::fs::create_dir_all(path.parent().expect("親があるはず"))
            .expect("フォルダーを作れなかった");
        std::fs::write(path, text).expect("書けなかった");
    }
    let json = transfer_json(
        "move",
        share.id,
        &["一/a.txt", "二/a.txt", "一/a (1).txt"],
        share.id,
        "先",
        Some("overwrite"),
    );
    run_job(share.app.clone(), &share.admin, TRANSFER_URI, &json).await;
    let mut placed: Vec<_> = std::fs::read_dir(share.dir.join("先"))
        .expect("読めるはず")
        .map(|entry| {
            let path = entry.expect("読めるはず").path();
            std::fs::read_to_string(path).expect("読めるはず")
        })
        .collect();
    placed.sort();
    assert_eq!(placed, ["1", "2", "3"]);
}

/// 上書きの前に、響くコンテンツが分かる。上書きすると、そのコンテンツの索引が消え、消したものが削除として記録に残る。
#[sqlx::test]
async fn overwriting_a_listed_folder_warns_clears_the_index_and_records_the_deletion(
    pool: SqlitePool,
) {
    let share = share_fixture(&pool, "shares-overwrite-listed").await;
    std::fs::create_dir_all(share.dir.join("新").join("教材")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("新").join("教材").join("a.pdf"), b"new").expect("書けなかった");
    std::fs::create_dir_all(share.dir.join("教材")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("教材").join("a.pdf"), b"old one").expect("書けなかった");
    let listed =
        insert_folder_by(&pool, "英検", share.dir.join("教材"), "public", None, None).await;
    sqlx::query("INSERT INTO archive_items (archive_id, rel_path) VALUES (?, 'a.pdf')")
        .bind(listed)
        .execute(&pool)
        .await
        .expect("索引を入れられなかった");

    let (status, body) = send_json(
        share.app.clone(),
        "POST",
        TRANSFER_CHECK_URI,
        &share.admin,
        &transfer_json("copy", share.id, &["新/教材"], share.id, "", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        parse_json(&body)["listed"],
        serde_json::json!([{"contentId": listed, "title": "英検"}])
    );

    let json = transfer_json(
        "copy",
        share.id,
        &["新/教材"],
        share.id,
        "",
        Some("overwrite"),
    );
    run_job(share.app.clone(), &share.admin, TRANSFER_URI, &json).await;
    assert_eq!(
        std::fs::read(share.dir.join("教材").join("a.pdf")).expect("読めなかった"),
        b"new"
    );

    let rels: Vec<String> = sqlx::query_scalar("SELECT rel_path FROM archive_items")
        .fetch_all(&pool)
        .await
        .expect("索引を読めなかった");
    assert!(rels.is_empty(), "{rels:?}");
    let logged: Vec<(String, String, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT op, paths, item_count, byte_count FROM operations WHERE root_id IS NOT NULL ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .expect("記録を読めなかった");
    assert_eq!(
        logged,
        vec![
            (
                "copy".to_string(),
                r#"["新/教材"]"#.to_string(),
                Some(2),
                Some(3)
            ),
            (
                "delete".to_string(),
                r#"["教材"]"#.to_string(),
                Some(1),
                Some(7)
            ),
        ]
    );
}

/// 飛ばしたものは、進み具合では全体まで進むが、記録には数えない。
#[sqlx::test]
async fn a_skipped_transfer_reaches_the_total_but_records_nothing_done(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-skip-log").await;
    std::fs::create_dir_all(share.dir.join("控え")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("a.pdf"), b"new").expect("書けなかった");
    std::fs::write(share.dir.join("控え").join("a.pdf"), b"old").expect("書けなかった");

    let json = transfer_json("copy", share.id, &["a.pdf"], share.id, "控え", Some("skip"));
    let (status, body) =
        send_json(share.app.clone(), "POST", TRANSFER_URI, &share.admin, &json).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let job = wait_job(share.app.clone(), &share.admin, &body).await;
    assert_eq!(job["skipped"], 1, "{job}");
    assert_eq!(job["doneItems"], job["totalItems"], "{job}");
    assert_eq!(job["doneBytes"], 3, "{job}");

    let logged: (i64, i64) =
        sqlx::query_as("SELECT item_count, byte_count FROM operations WHERE root_id IS NOT NULL")
            .fetch_one(&pool)
            .await
            .expect("記録を読めなかった");
    assert_eq!(logged, (0, 0));
}

/// フォルダーを、自分の中へは動かせない。
#[sqlx::test]
async fn a_folder_cannot_be_moved_into_itself(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-move-into").await;
    std::fs::create_dir_all(share.dir.join("教材").join("英検")).expect("フォルダーを作れなかった");
    let json = transfer_json(
        "move",
        share.id,
        &["教材"],
        share.id,
        "教材/英検",
        Some("rename"),
    );
    let (status, body) =
        send_json(share.app.clone(), "POST", TRANSFER_URI, &share.admin, &json).await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
    assert_eq!(detail_kind(&body), "transferIntoItself");
}

/// 消す前に、ごみ箱へ送れるかと、消すと開けなくなるコンテンツが分かる。消すとごみ箱へ送る。
#[sqlx::test]
async fn deleting_reports_listed_folders_and_sends_entries_to_the_trash(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-delete").await;
    std::fs::create_dir_all(share.dir.join("教材").join("英検")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("memo.txt"), b"memo").expect("書けなかった");
    std::fs::write(share.dir.join("教材").join("英検").join("a.mp3"), b"audio")
        .expect("書けなかった");
    let listed = insert_folder_by(
        &pool,
        "英検",
        share.dir.join("教材").join("英検"),
        "public",
        None,
        None,
    )
    .await;
    let check_uri = json_uri(share.id, "delete/check");
    let uri = json_uri(share.id, "delete");
    let paths = r#"{"paths":["教材","memo.txt"]}"#;

    let (status, body) = send_json(share.app.clone(), "POST", &check_uri, &share.taro, paths).await;
    assert_error(status, &body, StatusCode::FORBIDDEN, "forbidden");

    set_editor_access(&share, "all").await;
    let (status, body) = send_json(share.app.clone(), "POST", &check_uri, &share.taro, paths).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = parse_json(&body);
    assert_eq!(body["trash"], true);
    assert_eq!(
        body["listed"],
        serde_json::json!([{"contentId": listed, "title": "英検"}])
    );

    let job = run_job(share.app.clone(), &share.taro, &uri, paths).await;
    assert_eq!(job["doneItems"], 2);
    assert!(!share.dir.join("教材").exists());
    assert!(!share.dir.join("memo.txt").exists());
    let logged: (i64, i64) =
        sqlx::query_as("SELECT item_count, byte_count FROM operations WHERE op = 'delete'")
            .fetch_one(&pool)
            .await
            .expect("記録を読めなかった");
    // 選んだものの数と、フォルダーの中も合わせた大きさ。
    assert_eq!(logged, (2, 9));
    // 登録先を消しても、コンテンツは残す (ごみ箱から戻せば開ける)。
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM contents WHERE id = ?")
        .bind(listed)
        .fetch_one(&pool)
        .await
        .expect("数えられなかった");
    assert_eq!(left, 1);

    // 共有そのものは消せない。
    let (status, body) = send_json(
        share.app.clone(),
        "POST",
        &uri,
        &share.taro,
        r#"{"paths":[""]}"#,
    )
    .await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
    assert_eq!(detail_kind(&body), "entryProtected");
}

/// ごみ箱の無い場所では、消す前と上書きの前の確かめがそう伝え、ごみ箱へ送る削除を断り、完全に消す削除だけを受ける。
#[sqlx::test]
async fn without_a_trash_checks_say_so_and_only_a_permanent_delete_is_accepted(pool: SqlitePool) {
    register_content_root(&pool).await;
    let app = AppParts {
        trash: TrashPolicy::Unavailable,
        ..AppParts::in_dir(&next_app_dir())
    }
    .build(pool.clone())
    .await;
    let admin = admin_cookie(app.clone(), &pool).await;
    let dir = root_dir("shares-no-trash");
    register_root(&pool, &dir).await;
    let id = root_id_of(&pool, &canonical_path_as_api_returns_it(&dir)).await;
    std::fs::write(dir.join("a.pdf"), b"pdf").expect("書けなかった");

    let (status, body) = send_json(
        app.clone(),
        "POST",
        &json_uri(id, "delete/check"),
        &admin,
        r#"{"paths":["a.pdf"]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["trash"], false);
    // 上書きの確認も同じ判定を出す。画面はこれで「元に戻せません」と出す。
    std::fs::create_dir_all(dir.join("控え")).expect("フォルダーを作れなかった");
    let check = transfer_json("copy", id, &["a.pdf"], id, "控え", None);
    let (status, body) = send_json(app.clone(), "POST", TRANSFER_CHECK_URI, &admin, &check).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["trash"], false);
    let (status, body) = send_json(
        app.clone(),
        "POST",
        &json_uri(id, "delete"),
        &admin,
        r#"{"paths":["a.pdf"]}"#,
    )
    .await;
    assert_error(status, &body, StatusCode::CONFLICT, "trash_unavailable");
    assert!(dir.join("a.pdf").exists());

    run_job(
        app,
        &admin,
        &json_uri(id, "delete"),
        r#"{"paths":["a.pdf"],"permanent":true}"#,
    )
    .await;
    assert!(!dir.join("a.pdf").exists());
}

/// ごみ箱が断ったら上書きをやめ、今あるものも、動かす元も残す。黙って完全に消さない。
#[sqlx::test]
async fn overwriting_stops_when_the_trash_refuses(pool: SqlitePool) {
    register_content_root(&pool).await;
    let app = AppParts {
        trash: TrashPolicy::Refusing,
        ..AppParts::in_dir(&next_app_dir())
    }
    .build(pool.clone())
    .await;
    let admin = admin_cookie(app.clone(), &pool).await;
    let dir = root_dir("shares-trash-refuses");
    register_root(&pool, &dir).await;
    let id = root_id_of(&pool, &canonical_path_as_api_returns_it(&dir)).await;
    std::fs::create_dir_all(dir.join("控え")).expect("フォルダーを作れなかった");
    std::fs::write(dir.join("a.pdf"), b"new").expect("書けなかった");
    std::fs::write(dir.join("控え").join("a.pdf"), b"old").expect("書けなかった");

    for op in ["copy", "move"] {
        let json = transfer_json(op, id, &["a.pdf"], id, "控え", Some("overwrite"));
        let (status, body) = send_json(app.clone(), "POST", TRANSFER_URI, &admin, &json).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        let job = wait_job(app.clone(), &admin, &body).await;
        assert_eq!(job["state"], "failed", "{op}: {job}");
        assert_eq!(job["error"], "overwrite_not_trashed", "{op}: {job}");
        let read = |path: std::path::PathBuf| std::fs::read(path).expect("読めなかった");
        assert_eq!(read(dir.join("a.pdf")), b"new", "{op}");
        assert_eq!(read(dir.join("控え").join("a.pdf")), b"old", "{op}");
        // 用意した新しいものも残さない。
        let left = std::fs::read_dir(dir.join("控え"))
            .expect("読めなかった")
            .count();
        assert_eq!(left, 1, "{op}");
    }
}

/// 処理は始めた人だけが見られ、中止できる。
#[sqlx::test]
async fn a_job_belongs_to_the_user_who_started_it(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-job-owner").await;
    std::fs::write(share.dir.join("a.pdf"), b"pdf").expect("書けなかった");
    let json = transfer_json("copy", share.id, &["a.pdf"], share.id, "", Some("rename"));
    let (status, body) =
        send_json(share.app.clone(), "POST", TRANSFER_URI, &share.admin, &json).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let id = parse_json(&body)["jobId"]
        .as_str()
        .expect("jobId")
        .to_string();
    let uri = format!("/api/v1/shares/jobs/{id}");

    let (status, body) = send_empty(share.app.clone(), "GET", &uri, &share.taro).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = send_empty(share.app.clone(), "DELETE", &uri, &share.taro).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) =
        send_empty(share.app.clone(), "GET", "/api/v1/shares/jobs", &share.taro).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body), serde_json::json!([]));

    let (status, body) = send_empty(share.app.clone(), "DELETE", &uri, &share.admin).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = send_empty(
        share.app.clone(),
        "GET",
        "/api/v1/shares/jobs",
        &share.admin,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)[0]["id"], id);
}

#[sqlx::test]
async fn overwriting_a_parent_with_its_child_is_rejected(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-overwrite-parent").await;
    std::fs::create_dir_all(share.dir.join("x/x")).expect("フォルダーを作れなかった");
    std::fs::write(share.dir.join("x/x/file"), b"content").expect("書けなかった");
    let json = transfer_json("move", share.id, &["x/x"], share.id, "", Some("overwrite"));
    let (status, body) =
        send_json(share.app.clone(), "POST", TRANSFER_URI, &share.admin, &json).await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
    assert_eq!(detail_kind(&body), "transferIntoItself");
    assert_eq!(
        std::fs::read(share.dir.join("x/x/file")).expect("読めなかった"),
        b"content"
    );
    assert_eq!(
        std::fs::read_dir(share.dir.join("x"))
            .expect("読めなかった")
            .count(),
        1
    );
}

#[sqlx::test]
async fn moving_a_file_into_its_current_folder_does_nothing(pool: SqlitePool) {
    let share = share_fixture(&pool, "shares-move-same").await;
    std::fs::write(share.dir.join("file.txt"), b"content").expect("書けなかった");
    let json = transfer_json(
        "move",
        share.id,
        &["file.txt"],
        share.id,
        "",
        Some("overwrite"),
    );
    run_job(share.app.clone(), &share.admin, TRANSFER_URI, &json).await;
    assert_eq!(
        std::fs::read(share.dir.join("file.txt")).expect("読めなかった"),
        b"content"
    );
    assert_eq!(
        std::fs::read_dir(&share.dir).expect("読めなかった").count(),
        1
    );
    let logged: Vec<(i64, i64)> =
        sqlx::query_as("SELECT item_count, byte_count FROM operations WHERE root_id IS NOT NULL")
            .fetch_all(&pool)
            .await
            .expect("記録を読めなかった");
    assert_eq!(logged, [(0, 0)]);
}
