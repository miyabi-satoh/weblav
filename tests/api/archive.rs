//! フォルダーの一覧の表示 (索引) の設定と再スキャン。

use super::*;

/// 作ったフォルダーは、後から一覧の表示を使う設定にでき、索引する拡張子は均して残す。
#[sqlx::test]
async fn folder_turns_on_the_list_view_later_and_normalizes_patterns(pool: SqlitePool) {
    let dir = temp_test_dir("archive-create");
    let canonical_dir = dir
        .canonicalize()
        .expect("登録先をcanonicalizeできなかった");

    let (app, cookie) = admin_app(&pool).await;

    let path_json = json_string(&dir.display().to_string());
    let (status, body) = send_json(
        app.clone(),
        "POST",
        "/api/v1/contents",
        &cookie,
        &format!(r#"{{"type":"folder","title":"英検 過去問","path":{path_json}}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let created = parse_json(&body);
    assert_eq!(
        created["listView"], false,
        "作った時点では一覧の表示を使わない"
    );
    let id = extract_id(&body);

    let (status, body) = send_json(
        app,
        "PUT",
        &format!("/api/v1/contents/{id}"),
        &cookie,
        &format!(
            r#"{{"title":"英検 過去問","path":{path_json},"listView":true,"includePatterns":" *.mp3 \n\n*.pdf"}}"#
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let updated = parse_json(&body);
    assert_eq!(updated["type"], "folder", "{body}");
    assert_eq!(updated["listView"], true, "{body}");
    assert_eq!(
        updated["path"].as_str().expect("pathが返らなかった"),
        canonical_path_as_api_returns_it(&canonical_dir),
        "{body}"
    );
    assert_eq!(updated["includePatterns"], "*.mp3\n*.pdf", "{body}");
}

#[sqlx::test]
async fn folder_with_list_view_can_be_browsed_as_a_folder(pool: SqlitePool) {
    let dir = temp_test_dir("archive-folder-browse");
    std::fs::write(dir.join("file.txt"), b"content").expect("ファイルを書けなかった");
    let (app, cookie) = admin_app(&pool).await;
    let path = json_string(&dir.display().to_string());
    let (status, body) = send_json(
        app.clone(),
        "POST",
        "/api/v1/contents",
        &cookie,
        &format!(r#"{{"type":"folder","title":"教材","path":{path}}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = extract_id(&body);
    let (status, body) = send_json(
        app.clone(),
        "PUT",
        &format!("/api/v1/contents/{id}"),
        &cookie,
        &format!(r#"{{"title":"教材","path":{path},"listView":true}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["listView"], true);
    let (status, body) = send_empty(
        app,
        "GET",
        &format!("/api/v1/contents/{id}/browse"),
        &cookie,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(entry_names(&body), ["file.txt"]);
}

/// 自動の再スキャンの時刻は、グループの自動の更新と同じ形で保存し、決め方に合わない値は断る。
/// 決め方ごとの場合は `src/api/schedule.rs` の単体テストで見る。
#[sqlx::test]
async fn folder_saves_the_auto_rescan_time_and_rejects_a_bad_one(pool: SqlitePool) {
    let dir = temp_test_dir("archive-auto-rescan");
    let (app, cookie, id) = setup_archive(&pool, &dir, None).await;
    let path_json = json_string(&dir.display().to_string());
    let put = |auto: &str| {
        format!(
            r#"{{"title":"英検 過去問","path":{path_json},"listView":true,"autoRescan":{auto}}}"#
        )
    };

    let (status, body) = send_json(
        app.clone(),
        "PUT",
        &format!("/api/v1/contents/{id}"),
        &cookie,
        &put(r#"{"mode":"daily","hours":6,"time":"3:00"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        parse_json(&body)["autoRescan"],
        serde_json::json!({"mode": "daily", "hours": null, "time": "03:00"}),
        "{body}"
    );

    let (status, body) = send_json(
        app,
        "PUT",
        &format!("/api/v1/contents/{id}"),
        &cookie,
        &put(r#"{"mode":"interval","hours":0}"#),
    )
    .await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
}

/// **roots 封じ込めが唯一の認可障壁**になったので、編集者でも外は 422 になることを確かめる。
/// 作成・更新の両方を見る (種別による admin 判定が無くなり、更新経路の検査が薄くなったため)。
#[sqlx::test]
async fn directory_contents_by_regular_user_are_confined_to_the_shared_folders(pool: SqlitePool) {
    // `temp_test_dir` の外。土台として登録してあるのはその親だけ (→ `register_content_root`)。
    let outside = temp_root_dir("confined-outside");
    let inside = temp_test_dir("confined-inside");

    let (app, cookie) = user_app(&pool, "alice").await;
    let json = |dir: &std::path::Path| json_string(&dir.display().to_string());

    // 作成: 外は 422。
    let (status, body) = send_json(
        app.clone(),
        "POST",
        "/api/v1/contents",
        &cookie,
        &format!(
            r#"{{"type":"folder","title":"教材","path":{}}}"#,
            json(&outside)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // 作成: 中は通る。
    let (status, body) = send_json(
        app.clone(),
        "POST",
        "/api/v1/contents",
        &cookie,
        &format!(
            r#"{{"type":"folder","title":"教材","path":{}}}"#,
            json(&inside)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = extract_id(&body);

    // 更新: 外へ付け替えられない。
    let (status, body) = send_json(
        app.clone(),
        "PUT",
        &format!("/api/v1/contents/{id}"),
        &cookie,
        &format!(
            r#"{{"type":"folder","title":"教材","path":{}}}"#,
            json(&outside)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // ディレクトリ選択APIも、編集者から見て外は同じ 422 になる。
    for uri in [
        format!("/api/v1/fs/dirs?path={}", outside.display()),
        format!("/api/v1/fs/count?path={}", outside.display()),
    ] {
        let (status, _) = send_empty(app.clone(), "GET", &uri, &cookie).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}");
    }
}

/// 存在しないパスとルートの外を、編集者に区別させない (→ docs/folders.md「共有」)。
/// 区別が残ると、任意の絶対パスの存在を確かめる道具になる。
#[sqlx::test]
async fn fs_dirs_does_not_tell_a_regular_user_whether_a_path_outside_exists(pool: SqlitePool) {
    let existing = temp_root_dir("oracle-existing");
    let missing = temp_root_path("oracle-missing");

    let (app, cookie) = user_app(&pool, "alice").await;

    let mut bodies = Vec::new();
    for dir in [existing.path(), missing.as_path()] {
        let response = send_raw(
            app.clone(),
            build_request(
                "GET",
                &format!("/api/v1/fs/dirs?path={}", dir.display()),
                Some(&cookie),
                None,
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        bodies.push(body_string(response).await);
    }
    assert_eq!(bodies[0], bodies[1], "{bodies:?}");
}

/// 表示タイトルのテンプレートは、アーカイブの作成者と `admin` が変えられる
/// (→ docs/access.md「ロールと操作」)。ほかの `user` は、同じ値を送り返す更新も 403。
#[sqlx::test]
async fn title_template_can_be_changed_by_the_creator_and_an_admin(pool: SqlitePool) {
    insert_user(&pool, "bob", "correct-password").await;
    insert_user(&pool, "carol", "correct-password").await;
    let dir = temp_test_dir("title-template-guard");

    let app = test_app(pool.clone()).await;
    let admin_cookie = admin_cookie(app.clone(), &pool).await;
    let bob_cookie = login(app.clone(), "bob", "correct-password").await;
    let id = create_archive(app.clone(), &bob_cookie, &dir, None).await;
    let path_json = json_string(&dir.display().to_string());
    let put = |cookie: String, template: &str| {
        let body = format!(
            r#"{{"title":"英検 過去問","path":{path_json},"listView":true,"titleTemplate":{}}}"#,
            serde_json::to_string(template).expect("テンプレートをJSON文字列にできなかった")
        );
        let app = app.clone();
        async move {
            send_json(
                app,
                "PUT",
                &format!("/api/v1/contents/{id}"),
                &cookie,
                &body,
            )
            .await
        }
    };

    let (status, body) = put(bob_cookie, "リスニング").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = put(admin_cookie, "リーディング").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let carol_cookie = login(app.clone(), "carol", "correct-password").await;
    let (status, body) = put(carol_cookie, "リーディング").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

/// 編集者も、自分のフォルダーの一覧の表示を使う設定にできる (→ docs/access.md「ロールと操作」)。
#[sqlx::test]
async fn regular_user_turns_on_the_list_view_of_their_folder(pool: SqlitePool) {
    let dir = temp_test_dir("archive-by-user");

    let (app, cookie) = user_app(&pool, "bob").await;

    let id = create_archive(app, &cookie, &dir, None).await;
    assert!(id > 0);
}

/// 走査は再帰的にファイルを拾い、ドット始まりを除き、拡張子で絞り込む。
#[sqlx::test]
async fn archive_rescan_indexes_files_recursively(pool: SqlitePool) {
    let dir = temp_test_dir("archive-rescan");
    let sub = dir.join("2024").join("第1回");
    std::fs::create_dir_all(&sub).expect("サブディレクトリを作れなかった");
    std::fs::write(sub.join("listening.mp3"), b"").expect("ファイルを作れなかった");
    std::fs::write(sub.join("script.pdf"), b"").expect("ファイルを作れなかった");
    std::fs::write(dir.join(".DS_Store"), b"").expect("ファイルを作れなかった");
    std::fs::write(dir.join("readme.txt"), b"").expect("ファイルを作れなかった");

    let (app, cookie) = admin_app(&pool).await;
    let id = create_archive(app.clone(), &cookie, &dir, Some("mp3,pdf")).await;

    let (status, body) = rescan(app, &cookie, id).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let result = parse_json(&body);
    assert_eq!(result["added"], 2, "{body}");
    assert_eq!(result["removed"], 0, "{body}");
    assert_eq!(result["total"], 2, "{body}");

    // 索引はパターンによらない。結果の件数は、見えるものだけを数える。
    let rel_paths = sqlx::query_scalar!(
        "SELECT rel_path FROM archive_items WHERE archive_id = ? ORDER BY rel_path",
        id
    )
    .fetch_all(&pool)
    .await
    .expect("索引を読めなかった");
    assert_eq!(
        rel_paths,
        vec![
            "2024/第1回/listening.mp3",
            "2024/第1回/script.pdf",
            "readme.txt"
        ]
    );
}

/// 応答を受け取れなかった画面のために、終わった結果を、要求の番号で進み具合の口からも返す。失敗は応答と同じ形にする。
/// ほかの端末が後から再スキャンしても、前の要求の結果を取り違えない。
#[sqlx::test]
async fn rescan_progress_returns_the_finished_result_of_the_request(pool: SqlitePool) {
    let base = temp_test_dir("archive-rescan-finished");
    let dir = base.join("録音");
    std::fs::create_dir_all(&dir).expect("ディレクトリを作れなかった");
    std::fs::write(dir.join("a.mp3"), b"").expect("ファイルを作れなかった");
    let (app, cookie) = admin_app(&pool).await;
    let id = create_archive(app.clone(), &cookie, &dir, None).await;
    let rescan_uri = format!("/api/v1/contents/{id}/rescan");
    let rescan_with = |request_id: i64| {
        let uri = format!("{rescan_uri}?requestId={request_id}");
        let (app, cookie) = (app.clone(), cookie.clone());
        async move { send_empty(app, "POST", &uri, &cookie).await }
    };
    let finished = |request_id: i64| {
        let uri = format!("{rescan_uri}?requestId={request_id}");
        let (app, cookie) = (app.clone(), cookie.clone());
        async move {
            let (status, body) = send_empty(app, "GET", &uri, &cookie).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            parse_json(&body)["finished"].clone()
        }
    };
    assert_eq!(finished(7).await, serde_json::Value::Null);

    let (status, body) = rescan_with(7).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let first = serde_json::json!({ "result": parse_json(&body), "error": null });
    assert_eq!(finished(7).await, first);

    std::fs::remove_dir_all(&dir).expect("フォルダーを消せなかった");
    let (status, body) = rescan_with(8).await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
    assert_eq!(
        finished(8).await,
        serde_json::json!({ "result": null, "error": parse_json(&body) })
    );
    assert_eq!(finished(7).await, first);
}

/// 別々のアーカイブの再スキャンが同時に重なっても、データベースのロックで失敗しない。
/// 同期は読んでから書くので、書き込みのロックを後から取りに行くと
/// `database is locked` (503) になる (→ `db::begin_write`)。
/// 本番と同じ `db::connect` の設定 (WAL のファイルDB) で確かめる。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_rescans_of_different_archives_do_not_fail_with_database_locked() {
    // 重なる時間を長くするため、1回の同期で書く行を多めにする。
    const ARCHIVES: usize = 6;
    const FILES_PER_ARCHIVE: usize = 200;

    // 途中で assert が落ちても、Drop で DB と登録先を片付ける。
    let temp = test_support::project_temp_dir("api-test", "concurrent-rescan");
    let base = temp.path();
    let pool = weblav::db::connect(&base.join("db").join("weblav.db"))
        .await
        .expect("DBに接続できなかった");
    // 書き込みの順番待ち (`busy_timeout`) だけ、本番の5秒より長くする。混んだマシンでは、ほかの再スキャンの
    // 書き込みを待つだけで5秒を超えることがある。待たずに失敗する経路は、長くしてもすぐ 503 になるので見つかる。
    let options = (*pool.connect_options())
        .clone()
        .busy_timeout(std::time::Duration::from_secs(60));
    pool.close().await;
    let pool = SqlitePool::connect_with(options)
        .await
        .expect("DBに接続し直せなかった");
    weblav::db::migrate(&pool)
        .await
        .expect("マイグレーションを適用できなかった");
    // 登録先をこの実行専用の場所に作るので、そこも「共有」に入れる。
    register_root(&pool, base).await;

    let (app, cookie) = admin_app(&pool).await;

    let mut ids = Vec::with_capacity(ARCHIVES);
    for n in 0..ARCHIVES {
        let dir = base.join(format!("archive-{n}"));
        std::fs::create_dir_all(&dir).expect("登録先を作れなかった");
        for file in 0..FILES_PER_ARCHIVE {
            std::fs::write(dir.join(format!("{file:03}.mp3")), b"")
                .expect("ファイルを作れなかった");
        }
        ids.push(create_archive(app.clone(), &cookie, &dir, Some("mp3")).await);
    }

    let mut rescans = tokio::task::JoinSet::new();
    for id in ids {
        let app = app.clone();
        let cookie = cookie.clone();
        rescans.spawn(async move {
            let started = std::time::Instant::now();
            (rescan(app, &cookie, id).await, started.elapsed())
        });
    }
    while let Some(joined) = rescans.join_next().await {
        let ((status, body), elapsed) = joined.expect("再スキャンのタスクが途中で落ちた");
        // かかった時間は、書き込みの順番を待ち切れなかったのか、待たずに失敗したのかを見分けるため。
        assert_eq!(status, StatusCode::OK, "{elapsed:?}: {body}");
    }

    // Windows は開いているファイルを消せないので、片付けの前に接続を閉じる。
    pool.close().await;
}

/// 再スキャンは消えたアイテムの行を削除する (→ docs/archive.md「スキャン」)。
#[sqlx::test]
async fn archive_rescan_removes_vanished_items(pool: SqlitePool) {
    let dir = temp_test_dir("archive-resync");
    std::fs::write(dir.join("keep.mp3"), b"").expect("ファイルを作れなかった");
    std::fs::write(dir.join("gone.mp3"), b"").expect("ファイルを作れなかった");

    let (app, cookie, id) = setup_archive(&pool, &dir, None).await;

    std::fs::remove_file(dir.join("gone.mp3")).expect("ファイルを消せなかった");
    std::fs::write(dir.join("new.mp3"), b"").expect("ファイルを作れなかった");

    let (status, body) = rescan(app, &cookie, id).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let result = parse_json(&body);
    assert_eq!(result["added"], 1, "{body}");
    assert_eq!(result["removed"], 1, "{body}");
    assert_eq!(result["total"], 2, "{body}");

    assert_eq!(item_count(&pool, id).await, 2);
}

/// 再スキャンの中止は、走っていなければ何もしない。押したときに終わっていることがあるため
/// (→ docs/archive.md「スキャンの中止」)。
#[sqlx::test]
async fn cancelling_a_rescan_that_is_not_running_does_nothing(pool: SqlitePool) {
    let dir = temp_test_dir("archive-cancel-idle");
    std::fs::write(dir.join("a.mp3"), b"").expect("ファイルを作れなかった");
    let (app, cookie, id) = setup_archive(&pool, &dir, None).await;

    let (status, body) = send_empty(
        app.clone(),
        "DELETE",
        &format!("/api/v1/contents/{id}/rescan"),
        &cookie,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    let (status, body) = rescan(app, &cookie, id).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let result = parse_json(&body);
    assert_eq!(result["cancelled"], false, "{body}");
    assert_eq!(result["total"], 1, "{body}");
}

/// 管理画面の一覧は、アーカイブに見せるアイテムの数を添える (→ docs/ui.md「UI 全般」)。
/// 絞り込みで外れる行は、次のスキャンまで索引に残っていても数えない。
#[sqlx::test]
async fn admin_contents_list_counts_the_visible_items_of_an_archive(pool: SqlitePool) {
    let dir = temp_test_dir("archive-counts");
    std::fs::write(dir.join("a.mp3"), b"").expect("ファイルを作れなかった");
    std::fs::write(dir.join("b.mp3"), b"").expect("ファイルを作れなかった");

    let (app, cookie, id) = setup_archive(&pool, &dir, None).await;
    let (status, body) = rescan(app.clone(), &cookie, id).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    sqlx::query!(
        "UPDATE contents SET exclude_patterns = 'b.*' WHERE id = ?",
        id
    )
    .execute(&pool)
    .await
    .expect("パターンを書けなかった");

    let (status, body) = send_empty(app, "GET", "/api/v1/contents/manage", &cookie).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed: Vec<serde_json::Value> =
        serde_json::from_str(&body).expect("一覧をJSONとして読めなかった");
    let archive = listed
        .iter()
        .find(|content| content["id"] == id)
        .expect("一覧にアーカイブが無い");
    assert_eq!(archive["archiveItems"], serde_json::json!({ "total": 1 }));
}

/// 登録先のフォルダーが無くなっていたら、再スキャンは索引を変えずに、そうと分かる内訳で断る
/// (→ docs/archive.md「スキャン」)。
#[sqlx::test]
async fn archive_rescan_reports_a_missing_folder_and_keeps_the_index(pool: SqlitePool) {
    let base = temp_test_dir("archive-rescan-missing");
    let dir = base.join("録音");
    std::fs::create_dir_all(&dir).expect("ディレクトリを作れなかった");
    std::fs::write(dir.join("a.mp3"), b"").expect("ファイルを作れなかった");
    let (app, cookie, id) = setup_archive(&pool, &dir, None).await;

    std::fs::remove_dir_all(&dir).expect("フォルダーを消せなかった");
    let (status, body) = rescan(app, &cookie, id).await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
    assert_eq!(detail_kind(&body), "archiveFolderMissing", "{body}");
    assert_eq!(item_count(&pool, id).await, 1);
}

/// 読めない場所があれば、再スキャンは索引を変えずに、最初に読めなかった場所を添えて断る。
/// 同期すると、読めなかった分が「消えた」と見なされて消えるため (→ docs/archive.md「スキャン」)。
/// 権限で読めなくするので Unix だけ。
#[cfg(unix)]
#[sqlx::test]
async fn archive_rescan_refuses_to_sync_when_a_folder_is_unreadable(pool: SqlitePool) {
    let dir = temp_test_dir("archive-rescan-unreadable");
    std::fs::create_dir_all(dir.join("locked")).expect("ディレクトリを作れなかった");
    std::fs::write(dir.join("locked/a.mp3"), b"").expect("ファイルを作れなかった");
    let (app, cookie, id) = setup_archive(&pool, &dir, None).await;

    let locked = test_support::Unreadable::new(dir.join("locked"));
    let (status, body) = rescan(app, &cookie, id).await;
    drop(locked);

    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_request_body",
    );
    let parsed = parse_json(&body);
    assert_eq!(
        parsed["error"]["detail"],
        serde_json::json!({"kind": "archiveFolderUnreadable", "path": "locked"}),
        "{body}"
    );
    assert_eq!(item_count(&pool, id).await, 1);
}

async fn item_count(pool: &SqlitePool, id: i64) -> i64 {
    sqlx::query_scalar!(
        "SELECT COUNT(*) FROM archive_items WHERE archive_id = ?",
        id
    )
    .fetch_one(pool)
    .await
    .expect("索引を数えられなかった")
}

/// 外れたファイルは次の走査でも索引に残す。対象外のタブに並べるため (→ docs/archive.md「スキャン」)。
#[sqlx::test]
async fn archive_patterns_change_keeps_rows_left_out_at_the_next_scan(pool: SqlitePool) {
    let dir = temp_test_dir("archive-ext-change");
    std::fs::write(dir.join("a.mp3"), b"").expect("ファイルを作れなかった");
    std::fs::write(dir.join("b.pdf"), b"").expect("ファイルを作れなかった");

    let (app, cookie, id) = setup_archive(&pool, &dir, None).await;

    let path_json = json_string(&dir.display().to_string());
    let (status, body) = send_json(
        app.clone(),
        "PUT",
        &format!("/api/v1/contents/{id}"),
        &cookie,
        &format!(r#"{{"title":"英検 過去問","path":{path_json},"includePatterns":"*.mp3"}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = rescan(app, &cookie, id).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let result = parse_json(&body);
    assert_eq!(result["added"], 0, "{body}");
    assert_eq!(result["removed"], 0, "{body}");
    assert_eq!(result["total"], 1, "{body}");

    let rel_paths = sqlx::query_scalar!(
        "SELECT rel_path FROM archive_items WHERE archive_id = ? ORDER BY rel_path",
        id
    )
    .fetch_all(&pool)
    .await
    .expect("索引を読めなかった");
    assert_eq!(rel_paths, vec!["a.mp3", "b.pdf"]);
}

/// 登録先を変えたら索引を全削除する。`rel_path` の起点が変わるため (→ docs/archive.md「スキャン」)。
#[sqlx::test]
async fn archive_path_change_clears_indexed_items(pool: SqlitePool) {
    let old_dir = temp_test_dir("archive-path-old");
    let new_dir = temp_test_dir("archive-path-new");
    std::fs::create_dir_all(&old_dir).expect("登録先を作れなかった");
    std::fs::create_dir_all(&new_dir).expect("登録先を作れなかった");
    std::fs::write(old_dir.join("a.mp3"), b"").expect("ファイルを作れなかった");

    let (app, cookie) = admin_app(&pool).await;
    let id = create_archive(app.clone(), &cookie, &old_dir, None).await;
    let (status, body) = rescan(app.clone(), &cookie, id).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let path_json = json_string(&new_dir.display().to_string());
    let (status, body) = send_json(
        app,
        "PUT",
        &format!("/api/v1/contents/{id}"),
        &cookie,
        &format!(r#"{{"title":"英検 過去問","path":{path_json}}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    assert_eq!(item_count(&pool, id).await, 0);
}

/// 走査はシンボリックリンクを索引しない。`follow_links(false)` はリンク先へ再帰
/// しないだけで、リンク自体をエントリとして拾わない意味ではない (→ docs/archive.md「スキャン」)。
#[cfg(unix)]
#[sqlx::test]
async fn archive_rescan_excludes_symlinks(pool: SqlitePool) {
    let dir = temp_test_dir("archive-symlink");
    let outside = temp_test_dir("archive-symlink-outside");
    std::fs::create_dir_all(&dir).expect("登録先を作れなかった");
    std::fs::create_dir_all(&outside).expect("外部ディレクトリを作れなかった");
    std::fs::write(dir.join("real.mp3"), b"").expect("ファイルを作れなかった");
    std::fs::write(outside.join("secret.mp3"), b"").expect("ファイルを作れなかった");
    std::os::unix::fs::symlink(outside.join("secret.mp3"), dir.join("link.mp3"))
        .expect("シンボリックリンクを作れなかった");

    let (app, cookie) = admin_app(&pool).await;
    let id = create_archive(app.clone(), &cookie, &dir, None).await;

    let (status, body) = rescan(app, &cookie, id).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let rows = sqlx::query_scalar!(
        "SELECT rel_path FROM archive_items WHERE archive_id = ?",
        id
    )
    .fetch_all(&pool)
    .await
    .expect("索引を読めなかった");
    assert_eq!(rows, vec!["real.mp3".to_string()]);
}

/// アーカイブ以外のidを指した再スキャンは404。存在しないidと区別しない。
#[sqlx::test]
async fn archive_rescan_on_non_archive_content_is_not_found(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;

    let (status, body) = send_json(
        app.clone(),
        "POST",
        "/api/v1/contents",
        &cookie,
        r#"{"type":"link","title":"外部","url":"https://example.com"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = extract_id(&body);

    let (status, body) = rescan(app, &cookie, id).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}
