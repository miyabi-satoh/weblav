//! バックアップとリストア (→ docs/access.md「バックアップとリストア」)

use weblav::config::TrayLanguage;

use super::*;

const BACKUP_URI: &str = "/api/v1/admin/backup";
const BACKUP_TICKET_URI: &str = "/api/v1/admin/backup/ticket";
const BACKUP_STAGE_URI: &str = "/api/v1/admin/backup/restore/stage";
const BACKUP_RESTORE_URI: &str = "/api/v1/admin/backup/restore";

/// 引換券を受け取る。
async fn issue_ticket(app: Router, cookie: &str) -> String {
    let (status, body) = send_empty(app, "POST", BACKUP_TICKET_URI, cookie).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    parse_json(&body)["ticket"]
        .as_str()
        .expect("券があるはず")
        .to_string()
}

/// 引換券を受け取ってバックアップを落とし、zip の中身を返す。
async fn download_backup(app: Router, cookie: &str) -> Vec<u8> {
    let ticket = issue_ticket(app.clone(), cookie).await;
    let uri = format!("{BACKUP_URI}?ticket={ticket}");
    let response = send_raw(app, build_request("GET", &uri, Some(cookie), None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/zip",
        "zip として返す"
    );
    to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("バックアップを読み取れなかった")
        .to_vec()
}

/// バックアップを受け取らせ、`(ステータス, 本文)` を返す。
async fn stage_backup(app: Router, cookie: &str, zip: &[u8]) -> (StatusCode, String) {
    send(
        app,
        multipart_request(
            "POST",
            BACKUP_STAGE_URI,
            cookie,
            &[],
            &[("file", "backup.zip", zip)],
        ),
    )
    .await
}

fn staged_id(body: &str) -> String {
    parse_json(body)["id"]
        .as_str()
        .expect("idが返らなかった")
        .to_string()
}

/// 受け取らせたバックアップ `id` で戻し、`(ステータス, 本文)` を返す。
async fn restore_backup(app: Router, cookie: &str, id: &str) -> (StatusCode, String) {
    send_json(
        app,
        "POST",
        BACKUP_RESTORE_URI,
        cookie,
        &format!(r#"{{"id":"{id}"}}"#),
    )
    .await
}

/// 目録と DB だけの zip を作る。バックアップとして読めない形を試すのに使う。
fn handmade_backup(manifest: &str, db: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("manifest.json", options)
        .expect("目録を書けなかった");
    zip.write_all(manifest.as_bytes())
        .expect("目録を書けなかった");
    zip.start_file("weblav.db", options)
        .expect("DB を書けなかった");
    zip.write_all(db).expect("DB を書けなかった");
    zip.finish().expect("zip を閉じられなかった").into_inner()
}

async fn content_titles(pool: &SqlitePool) -> Vec<String> {
    sqlx::query_scalar("SELECT title FROM contents ORDER BY title")
        .fetch_all(pool)
        .await
        .expect("コンテンツを読めなかった")
}

#[sqlx::test]
async fn backup_contains_the_database_but_not_shared_files(pool: SqlitePool) {
    let dir = root_dir("backup-share");
    std::fs::write(dir.join("shared.txt"), b"shared content")
        .expect("共有のファイルを書けなかった");
    let (app, cookie) = admin_app(&pool).await;
    register_root(&pool, &dir).await;
    let bytes = download_backup(app, &cookie).await;
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip を開けなかった");
    let mut names: Vec<String> = (0..archive.len())
        .map(|index| {
            archive
                .by_index(index)
                .expect("zip の項目を読めなかった")
                .name()
                .expect("zip の項目名を読めなかった")
                .to_string()
        })
        .collect();
    names.sort();
    assert_eq!(names, ["manifest.json", "weblav.db"]);
}

/// 設定とデータの置き場を `dir` にして `config` を書いた、実際に待ち受けられるアプリと、管理者の Cookie。
async fn app_with_config(
    pool: &SqlitePool,
    dir: &std::path::Path,
    config: &str,
) -> (Router, String, ListenPort) {
    std::fs::write(dir.join("config.toml"), config).expect("config.toml を作れなかった");
    let (listen, _added) = ListenPort::new(([127, 0, 0, 1], 8370).into(), None);
    let app = AppParts {
        listen: listen.clone(),
        ..AppParts::in_dir(dir)
    }
    .build(pool.clone())
    .await;
    let cookie = admin_cookie(app.clone(), pool).await;
    (app, cookie, listen)
}

fn read_config(dir: &std::path::Path) -> (String, Config) {
    let text = std::fs::read_to_string(dir.join("config.toml")).expect("config.toml を読めるはず");
    let config = toml::from_str(&text).expect("config.toml が正しい形のはず");
    (text, config)
}

/// 画面で変えられる設定だけを入れる。手で書いたもの、特にセッションの署名の鍵は、どこにも入らない。
#[sqlx::test]
async fn backup_contains_only_the_settings_changeable_on_screen(pool: SqlitePool) {
    use std::io::Read;

    const SECRET: &str = "hand-written-secret-hand-written-secret-hand-written-secret-0123";
    let dir = temp_test_dir("backup-settings");
    let config = format!(
        "[server]\nbind = \"127.0.0.1\"\nport = 3100\n\n[session]\nsecret = \"{SECRET}\"\nexpiry_days = 30\n"
    );
    let (app, cookie, _) = app_with_config(&pool, &dir, &config).await;

    let bytes = download_backup(app, &cookie).await;
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip を開けなかった");
    for index in 0..archive.len() {
        let mut content = Vec::new();
        archive
            .by_index(index)
            .expect("zip の項目を読めなかった")
            .read_to_end(&mut content)
            .expect("zip の項目を展開できなかった");
        assert!(
            !content
                .windows(SECRET.len())
                .any(|part| part == SECRET.as_bytes()),
            "署名の鍵が {index} 番目の項目に入っている"
        );
    }
    let mut manifest = String::new();
    archive
        .by_name("manifest.json")
        .expect("目録があるはず")
        .read_to_string(&mut manifest)
        .expect("目録を読めるはず");
    assert_eq!(
        parse_json(&manifest)["settings"],
        serde_json::json!({
            "port": 3100,
            "uploadMaxSizeMb": null,
            "sessionExpiryDays": 30,
            "menuLanguage": "system"
        })
    );
}

/// 設定も戻し、手で書いたほかの項目は残す。ポートが変わることは、戻す前に返す。
/// ポートを今は使えなくても設定には書き、今のポートで動き続けて、ずらして起動したときと同じように知らせる。
#[sqlx::test]
async fn restoring_a_backup_brings_back_the_settings(pool: SqlitePool) {
    let source = temp_test_dir("restore-settings-source");
    let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("ふさぐポートを取れるはず");
    let port = taken.local_addr().expect("アドレスを読めるはず").port();
    let config = format!(
        "[server]\nport = {port}\n\n[upload]\nmax_size_mb = 500\n\n[session]\nexpiry_days = 30\n\n[tray]\nlanguage = \"en\"\n"
    );
    let (app, cookie, _) = app_with_config(&pool, &source, &config).await;
    let link_id = insert_link_by(&pool, "資料", "public", None, None).await;
    let zip = download_backup(app, &cookie).await;
    sqlx::query("DELETE FROM contents WHERE id = ?")
        .bind(link_id)
        .execute(&pool)
        .await
        .expect("リンクを消せなかった");

    let dir = temp_test_dir("restore-settings");
    std::fs::write(
        dir.join("config.toml"),
        "# 手で書いた\n[log]\nfilter = \"debug\"\n",
    )
    .expect("config.toml を作れなかった");
    // 待ち受けを受け取る側を残しておく。
    let (listen, _added) = ListenPort::new(([127, 0, 0, 1], 8370).into(), None);
    let app = AppParts {
        listen: listen.clone(),
        ..AppParts::in_dir(&dir)
    }
    .build(pool.clone())
    .await;

    // バックアップのポートは、ほかのアプリが使っている。
    let cookie = login(app.clone(), "admin-alice", "correct-password").await;
    let (status, body) = stage_backup(app.clone(), &cookie, &zip).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse_json(&body)["newPort"], port);
    let (status, body) = restore_backup(app.clone(), &cookie, &staged_id(&body)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        parse_json(&body),
        serde_json::json!({ "unusablePort": null, "settingsFailed": false })
    );
    assert_eq!(content_titles(&pool).await, ["資料"]);
    assert_eq!(listen.port(), 8370);
    assert_eq!(listen.moved_from(), Some(port));
    let (text, config) = read_config(&dir);
    assert!(text.contains("# 手で書いた"), "{text}");
    assert!(text.contains("filter = \"debug\""), "{text}");
    assert_eq!(config.server.port, port);
    assert_eq!(config.upload.max_size_mb, Some(500));
    assert_eq!(config.session.expiry_days, 30);
    assert_eq!(config.tray.language, TrayLanguage::En);

    // 動いているポートを保存すると、知らせは消える。
    let cookie = login(app.clone(), "admin-alice", "correct-password").await;
    let (status, body) = send_json(
        app.clone(),
        "PUT",
        "/api/v1/admin/server-settings",
        &cookie,
        r#"{"port":8370,"uploadMaxSizeMb":500,"sessionExpiryDays":30}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(listen.moved_from(), None);

    // ポートが空けば、そのポートに切り替わる。前のポートも、次に起動するまで使える。
    drop(taken);
    let (_, body) = stage_backup(app.clone(), &cookie, &zip).await;
    let (status, body) = restore_backup(app, &cookie, &staged_id(&body)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(listen.port(), port);
    assert_eq!(listen.previous(), [8370]);
    assert_eq!(read_config(&dir).1.server.port, port);
}

/// サイト設定で保存できないポートは書かず、その番号を返す。
#[sqlx::test]
async fn a_port_that_browsers_refuse_is_reported_and_not_restored(pool: SqlitePool) {
    let source = temp_test_dir("restore-refused-port-source");
    let (app, cookie, _) = app_with_config(&pool, &source, "[server]\nport = 6000\n").await;
    let zip = download_backup(app, &cookie).await;

    let dir = temp_test_dir("restore-refused-port");
    std::fs::write(dir.join("config.toml"), "[server]\nport = 8370\n")
        .expect("config.toml を作れなかった");
    let (listen, _added) = ListenPort::new(([127, 0, 0, 1], 8370).into(), None);
    let app = AppParts {
        listen: listen.clone(),
        ..AppParts::in_dir(&dir)
    }
    .build(pool)
    .await;
    let cookie = login(app.clone(), "admin-alice", "correct-password").await;
    let (status, body) = stage_backup(app.clone(), &cookie, &zip).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = restore_backup(app, &cookie, &staged_id(&body)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        parse_json(&body),
        serde_json::json!({ "unusablePort": 6000, "settingsFailed": false })
    );
    assert_eq!(read_config(&dir).1.server.port, 8370);
    assert_eq!(listen.moved_from(), None);
}

/// 設定ファイルが壊れていても、データは戻し、設定を戻せなかったことを返す。設定の無いバックアップなら、設定に触れない。
#[sqlx::test]
async fn data_is_restored_even_if_the_config_file_is_broken(pool: SqlitePool) {
    let dir = temp_test_dir("restore-broken-config");
    let (app, cookie, _) = app_with_config(&pool, &dir, "").await;
    let with_settings = download_backup(app.clone(), &cookie).await;
    std::fs::write(dir.join("config.toml"), "[server\n").expect("config.toml を書けなかった");
    // 読めない間に取ったものには、設定が入らない。
    let without_settings = download_backup(app.clone(), &cookie).await;

    let mut cookie = cookie;
    for (zip, failed) in [(with_settings, true), (without_settings, false)] {
        insert_link_by(&pool, "後で足したリンク", "public", None, None).await;
        let (_, body) = stage_backup(app.clone(), &cookie, &zip).await;
        let (status, body) = restore_backup(app.clone(), &cookie, &staged_id(&body)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(parse_json(&body)["settingsFailed"], failed);
        assert!(content_titles(&pool).await.is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.join("config.toml")).expect("config.toml を読めるはず"),
            "[server\n"
        );
        cookie = login(app.clone(), "admin-alice", "correct-password").await;
    }
}

#[sqlx::test]
async fn restoring_a_backup_from_before_the_owner_makes_its_only_admin_the_owner(pool: SqlitePool) {
    let plain = test_app(pool.clone()).await;
    let admin = admin_cookie(plain.clone(), &pool).await;
    let zip = download_backup(plain, &admin).await;
    let (app, keys) = owner_app(pool.clone(), "os-owner").await;
    let (window, _) = window_login(app.clone(), &keys, None).await;
    let (status, body) = stage_backup(app.clone(), &window, &zip).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = staged_id(&body);
    let (status, body) = restore_backup(app, &window, &id).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let owner: (String, bool) =
        sqlx::query_as("SELECT username, password_hash <> '' FROM users WHERE is_owner = 1")
            .fetch_one(&pool)
            .await
            .expect("戻した管理者が本人になるはず");
    assert_eq!(owner, ("admin-alice".to_string(), true));
}

/// 作ったバックアップで戻すと、作った時点の DB に戻る。
/// セッションは全部消えるので、戻した人もログインし直す。
#[sqlx::test]
async fn restoring_a_backup_brings_back_the_data(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    insert_user(&pool, "taro", "password").await;
    let other_cookie = login(app.clone(), "taro", "password").await;

    let link_id = insert_link_by(&pool, "資料", "public", None, None).await;

    let zip = download_backup(app.clone(), &cookie).await;

    // バックアップの後の変更。
    let (status, _) = send_empty(
        app.clone(),
        "DELETE",
        &format!("/api/v1/contents/{link_id}"),
        &cookie,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    insert_link_by(&pool, "後で足したリンク", "public", None, None).await;

    let (status, body) = stage_backup(app.clone(), &cookie, &zip).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.contains(&format!(r#""appVersion":"{}""#, env!("CARGO_PKG_VERSION"))),
        "{body}"
    );
    // 受け取っただけでは、まだ置き換えない。
    assert_eq!(content_titles(&pool).await, ["後で足したリンク"]);

    let (status, body) = restore_backup(app.clone(), &cookie, &staged_id(&body)).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    assert_eq!(content_titles(&pool).await, ["資料"]);
    for cookie in [&cookie, &other_cookie] {
        let (status, _) = send_empty(app.clone(), "GET", "/api/v1/auth/me", cookie).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "戻したらログインし直す");
    }

    let cookie = login(app.clone(), "admin-alice", "correct-password").await;
    let (status, body) = send_empty(app, "GET", "/api/v1/contents", &cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains(r#""title":"資料""#), "{body}");
}

/// ライブラリの項目と分類のあるバックアップも戻せる。
/// 項目と分類を写すと、版を数えるトリガーが `archive_versions` に行を作るので、その表を写すときに行が重ならないことを確かめる。
#[sqlx::test]
async fn restoring_a_backup_with_library_items_and_axes_succeeds(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let dir = temp_test_dir("restore-archive");
    let archive_id = insert_folder_by(&pool, "教材", &dir, "public", None, None).await;
    let axis_id = insert_word_axis(&pool, archive_id).await;
    sqlx::query(
        "INSERT INTO archive_axis_values (axis_id, raw_value, position) VALUES (?, '国語', 0)",
    )
    .bind(axis_id)
    .execute(&pool)
    .await
    .expect("分類の値を入れられなかった");
    sqlx::query("INSERT INTO archive_items (archive_id, rel_path) VALUES (?, 'a.pdf')")
        .bind(archive_id)
        .execute(&pool)
        .await
        .expect("項目を入れられなかった");

    let zip = download_backup(app.clone(), &cookie).await;
    let (status, body) = stage_backup(app.clone(), &cookie, &zip).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = restore_backup(app, &cookie, &staged_id(&body)).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let items: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM archive_items WHERE archive_id = ?")
        .bind(archive_id)
        .fetch_one(&pool)
        .await
        .expect("項目を数えられなかった");
    assert_eq!(items, 1);
}

/// 戻した後で消えたユーザーの id を、新しいユーザーに使い回さない (AUTOINCREMENT の続きも戻す)。
#[sqlx::test]
async fn restoring_keeps_ids_of_deleted_users_retired(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    insert_user(&pool, "taro", "password").await;
    sqlx::query("DELETE FROM users WHERE username = 'taro'")
        .execute(&pool)
        .await
        .expect("ユーザーを消せなかった");
    let retired: i64 = sqlx::query_scalar("SELECT seq FROM sqlite_sequence WHERE name = 'users'")
        .fetch_one(&pool)
        .await
        .expect("続きの番号を読めなかった");

    let zip = download_backup(app.clone(), &cookie).await;
    let (_, body) = stage_backup(app.clone(), &cookie, &zip).await;
    sqlx::query("DELETE FROM sqlite_sequence WHERE name = 'users'")
        .execute(&pool)
        .await
        .expect("続きの番号を消せなかった");
    let (status, _) = restore_backup(app, &cookie, &staged_id(&body)).await;
    assert_eq!(status, StatusCode::OK);

    let restored: i64 = sqlx::query_scalar("SELECT seq FROM sqlite_sequence WHERE name = 'users'")
        .fetch_one(&pool)
        .await
        .expect("続きの番号を読めなかった");
    assert_eq!(restored, retired);
}

/// フォルダーへの読む許可のブックマークはこの PC の状態なので、戻しても今のものを残す。
#[sqlx::test]
async fn restoring_keeps_the_folder_bookmarks_of_this_pc(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;
    let zip = download_backup(app.clone(), &cookie).await;
    let (_, body) = stage_backup(app.clone(), &cookie, &zip).await;
    sqlx::query("INSERT INTO folder_bookmarks (path, bookmark) VALUES ('/picked', x'00')")
        .execute(&pool)
        .await
        .expect("ブックマークを入れられなかった");

    let (status, _) = restore_backup(app, &cookie, &staged_id(&body)).await;
    assert_eq!(status, StatusCode::OK);

    let paths: Vec<String> = sqlx::query_scalar("SELECT path FROM folder_bookmarks")
        .fetch_all(&pool)
        .await
        .expect("ブックマークを読めなかった");
    assert_eq!(paths, ["/picked"]);
}

#[sqlx::test]
async fn staging_a_file_that_is_not_a_backup_is_rejected(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;

    for content in [
        b"not a zip".to_vec(),
        handmade_backup("{}", b""),
        handmade_backup(
            r#"{"format":1,"appVersion":"0.1.0","createdAt":0,"schemaVersion":0}"#,
            b"not a database",
        ),
    ] {
        let (status, body) = stage_backup(app.clone(), &cookie, &content).await;
        if status == StatusCode::OK {
            // 目録は読めても、DB が壊れていれば戻すときに断る。
            let (status, body) = restore_backup(app.clone(), &cookie, &staged_id(&body)).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
            assert!(body.contains(r#""kind":"backupInvalid""#), "{body}");
        } else {
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
            assert!(body.contains(r#""kind":"backupInvalid""#), "{body}");
        }
    }
    // 今のデータは変わらない。
    let (status, _) = send_empty(app, "GET", "/api/v1/auth/me", &cookie).await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test]
async fn staging_a_backup_from_a_newer_version_is_rejected(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;

    let zip = handmade_backup(
        r#"{"format":1,"appVersion":"99.0.0","createdAt":0,"schemaVersion":99999999999999}"#,
        b"",
    );
    let (status, body) = stage_backup(app, &cookie, &zip).await;

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body.contains(r#""kind":"backupTooNew","appVersion":"99.0.0""#),
        "{body}"
    );
}

#[sqlx::test]
async fn restoring_an_unknown_id_is_not_found(pool: SqlitePool) {
    let (app, cookie) = admin_app(&pool).await;

    let (status, _) = restore_backup(app, &cookie, "x").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
/// `ticket` を付けたダウンロードが 404 になることを確かめる。
async fn assert_ticket_refused(app: Router, cookie: &str, ticket: &str) {
    let uri = format!("{BACKUP_URI}?ticket={ticket}");
    let (status, body) = send_empty(app, "GET", &uri, cookie).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
}

/// 引換券は一度だけ使え、違う券や券の無い要求には落とさせない。
#[sqlx::test]
async fn backup_download_needs_its_ticket_and_the_ticket_works_once(pool: SqlitePool) {
    insert_admin(&pool, "admin", "admin-password").await;
    let app = test_app(pool).await;
    let cookie = login(app.clone(), "admin", "admin-password").await;

    // 券を付けない要求も、受け取った券を使い済みにする。
    let ticket = issue_ticket(app.clone(), &cookie).await;
    let (status, body) = send_empty(app.clone(), "GET", BACKUP_URI, &cookie).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    assert_ticket_refused(app.clone(), &cookie, &ticket).await;

    let ticket = issue_ticket(app.clone(), &cookie).await;
    assert_ticket_refused(app.clone(), &cookie, "wrong").await;
    // 違う券で問い合わせた時点で、受け取った券も使い済みになる。
    assert_ticket_refused(app.clone(), &cookie, &ticket).await;

    let ticket = issue_ticket(app.clone(), &cookie).await;
    let uri = format!("{BACKUP_URI}?ticket={ticket}");
    let response = send_raw(app.clone(), build_request("GET", &uri, Some(&cookie), None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    // 付けないと、Mac の Safari が zip を自動で展開する。
    assert_eq!(
        response.headers()[axum::http::header::CONTENT_DISPOSITION],
        "attachment"
    );
    let (status, body) = send_empty(app, "GET", &uri, &cookie).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
}

/// 1.0.0 の DB を今の版で開くと、更新の前のデータが残り、サイト設定の「バックアップから復元」でそのファイルから戻せる。
#[tokio::test]
async fn copy_kept_before_an_update_can_be_restored_from_the_settings_page() {
    /// 1.0.0 (Windows) が持つ最後のマイグレーション。
    const V1_0_0_SCHEMA: i64 = 20261118120000;

    let temp = test_support::project_temp_dir("api-test", "keep-before-update");
    let dirs = app_dirs(temp.path());
    let pool = weblav::db::connect(&dirs.db_path())
        .await
        .expect("DBに接続できなかった");
    weblav::db::MIGRATOR
        .run_to(V1_0_0_SCHEMA, &pool)
        .await
        .expect("1.0.0 の形の DB を作れなかった");
    insert_admin(&pool, "admin-alice", "correct-password").await;
    insert_link_by(&pool, "資料", "public", None, None).await;

    weblav::db::update(&pool, &dirs)
        .await
        .expect("更新できなかった");

    let zip = std::fs::read(dirs.pre_update_backup_path()).expect("更新の前の写しがあるはず");
    sqlx::query("UPDATE contents SET title = '更新で変わった題'")
        .execute(&pool)
        .await
        .expect("題を変えられなかった");

    let app = test_app(pool.clone()).await;
    let cookie = login(app.clone(), "admin-alice", "correct-password").await;
    let (status, body) = stage_backup(app.clone(), &cookie, &zip).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = restore_backup(app.clone(), &cookie, &staged_id(&body)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(content_titles(&pool).await, ["資料"]);
    login(app.clone(), "admin-alice", "correct-password").await;

    // 次の起動ではマイグレーションが残っていないので、写しはそのまま残る。
    weblav::db::update(&pool, &dirs)
        .await
        .expect("更新済みの DB を開けなかった");
    assert_eq!(
        std::fs::read(dirs.pre_update_backup_path()).expect("写しが残るはず"),
        zip
    );

    drop(app);
    // Windows では、DB を開いたままだと一時ディレクトリを消せない。
    pool.close().await;
}
