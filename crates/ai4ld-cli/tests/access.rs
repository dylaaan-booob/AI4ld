mod common;
use common::Sandbox;
use serde_json::json;

const XMU: &str = "https://idp.xmu.edu.cn/idp/shibboleth";

#[test]
fn institutions_are_searchable_offline_in_both_languages() {
    let s = Sandbox::new();
    let all = s.json(".", &["access", "institutions"]);
    assert_eq!(all.as_array().unwrap().len(), 1028);
    let xmu = json!({"name":"厦门大学", "name_en":"Xiamen University", "idp_entity_id":XMU});
    for query in ["厦门大学", "xiamen university"] {
        let matches = s.json(".", &["access", "institutions", query]);
        assert!(matches.as_array().unwrap().contains(&xmu), "{matches}");
        assert!(matches.as_array().unwrap().len() < 10);
    }
}

#[test]
fn fixed_products_keep_complete_names_and_only_runtime_evidence() {
    let s = Sandbox::new();
    let all = s.json(".", &["access", "products"]);
    let rows = all.as_array().unwrap();
    assert_eq!(rows.len(), 362);
    let keys = [
        "production",
        "product_name",
        "url",
        "wayfless_url_template",
        "unavailable_reason",
    ];
    assert!(rows.iter().all(|row| {
        let name = row["product_name"].as_str().unwrap();
        row.as_object().unwrap().len() == 5
            && keys.iter().all(|k| row.get(k).is_some())
            && !name.is_empty()
            && !["无", "ASCE E", "VIP"].contains(&name)
            && !name.contains("://")
    }));
    assert_eq!(
        rows.iter()
            .filter(|r| r["wayfless_url_template"].is_string())
            .count(),
        180
    );
    assert_eq!(
        rows.iter()
            .filter(|r| r["wayfless_url_template"].is_null() && r["unavailable_reason"].is_null())
            .count(),
        181
    );
    let row = |name| rows.iter().find(|r| r["production"] == name).unwrap();
    assert!(
        row("中国科学院文献情报中心期刊分区表")["unavailable_reason"]
            .as_str()
            .unwrap()
            .contains("停止")
    );
    assert_eq!(row("Web of Science")["url"], "www.webofscience.com");
    for (production, name) in [
        ("ASCE电子书", "ASCE E-books"),
        ("维普中文期刊服务平台", "VIP-CSTJ"),
        ("Oxford Law Pro", "Oxford Law Pro"),
        ("读秀", "读秀"),
        ("相干光量子计算云平台", "qbosn"),
    ] {
        assert_eq!(row(production)["product_name"], name);
        assert_eq!(
            s.json(".", &["access", "products", name])[0],
            *row(production)
        );
    }
}

const SHOW: &[&str] = &["access", "show"];

#[test]
fn direct_service_edits_are_shared_across_worktrees_and_keep_identity() {
    let s = Sandbox::new();
    s.git(".", &["init", "main"]);
    s.git("main", &["commit", "--allow-empty", "-m", "init"]);
    s.git("main", &["worktree", "add", "--detach", "../linked"]);
    let saved = s.json(
        ".",
        &["access", "add", "--direct", "https://library.example/books"],
    );
    let first = &saved["services"][0];
    let id = first["id"].as_str().unwrap();
    uuid::Uuid::parse_str(id).unwrap();
    assert_eq!(
        first["entry"],
        json!({"kind":"direct","url":"https://library.example/books"})
    );
    assert_eq!(s.json("main", SHOW), saved);
    let old = first["revision"].as_str().unwrap();
    let changed = s.json(
        "linked",
        &[
            "access",
            "update",
            id,
            "--revision",
            old,
            "--direct",
            "http://library.example/papers",
        ],
    );
    assert_eq!(changed["services"][0]["id"], id);
    assert_eq!(
        changed["services"][0]["entry"]["url"],
        "http://library.example/papers"
    );
    s.failure(
        ".",
        &["access", "remove", id, "--revision", old],
        "access_conflict",
    );
    assert_eq!(s.json(".", SHOW), changed);
    let rev = changed["services"][0]["revision"].as_str().unwrap();
    s.cli("main", &["access", "remove", id, "--revision", rev]);
    assert_eq!(s.json("linked", SHOW)["services"], json!([]));
    assert!(!s.path(".ai4ld/browser.sock").exists());
}

#[test]
fn direct_entries_reject_private_and_transient_addresses_without_echoing_secrets() {
    let s = Sandbox::new();
    for url in [
        "https://user:canary@example.com/",
        "https://example.com/?%74oken=canary",
        "https://example.com/?code=canary",
        "https://example.com/#canary",
        "https://example.com/?redirect=https%3A%2F%2Fx.example%2F%3Fticket%3Dcanary",
        "https://example.com/path;jsessionid=canary",
        "https://example.com/?SAMLResponse=canary",
        "https://example.com/?X-Amz-Signature=canary",
        "http://0x7f000001/",
        "https://１２７。０。０。１/",
        "http://[::ffff:127.0.0.1]/",
        "http://169.254.169.254",
        "https://localhost./",
        "http://10.0.0.1/",
        "http://[::1]/",
        "https://a..b/",
        "https://example.com:/",
        "https:/example.com",
        "http:///example.com",
        "file:///canary",
        "www.webofscience.com",
        "javascript:alert(1)",
    ] {
        let e = s.failure(".", &["access", "add", "--direct", url], "config_error");
        assert!(!e.to_string().contains("canary"));
    }
    assert_eq!(s.json(".", SHOW)["services"], json!([]));
    s.cli(
        ".",
        &[
            "access",
            "add",
            "--direct",
            "https://library.example/catalog?lang=zh",
        ],
    );
}

#[test]
fn changing_institution_keeps_services_and_drops_only_school_parameters() {
    let s = Sandbox::new();
    let pku = "https://idp.pku.edu.cn/idp/shibboleth";
    let selected = s.json(".", &["access", "institution", XMU]);
    assert_eq!(selected["idp_entity_id"], XMU);
    let old = selected["institution_revision"].as_str().unwrap();
    let direct = s.json(
        ".",
        &["access", "add", "--direct", "https://library.example/"],
    );
    let gale = [
        "access",
        "add",
        "--carsi",
        "GALE数据库",
        "--gale-location-id",
        "old-school",
        "--institution-revision",
        old,
    ];
    let added = s.json(".", &gale);
    let saved = &added["services"][1];
    assert_eq!(saved["entry"]["gale_location_id"], "old-school");
    let profile = s.path("Library/Application Support/AI4ld/Chromium/Literature");
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(profile.join("example"), b"keep").unwrap();
    let switched = s.json(".", &["access", "institution", pku, "--revision", old]);
    assert_eq!(switched["idp_entity_id"], pku);
    assert_eq!(switched["services"][0], direct["services"][0]);
    assert_eq!(switched["services"][1]["id"], saved["id"]);
    assert_eq!(switched["services"][1]["entry"]["production"], "GALE数据库");
    assert!(switched["services"][1]["entry"]["gale_location_id"].is_null());
    s.failure(".", &gale, "access_conflict");
    s.failure(
        ".",
        &["access", "institution", XMU, "--revision", old],
        "access_conflict",
    );
    assert_eq!(s.json(".", SHOW), switched);
    assert_eq!(std::fs::read(profile.join("example")).unwrap(), b"keep");
}

#[test]
fn only_applicable_public_parameters_can_be_saved_for_a_catalog_product() {
    let s = Sandbox::new();
    s.failure(
        ".",
        &["access", "institution", "https://unlisted.example/"],
        "config_error",
    );
    let config = s.json(".", &["access", "institution", XMU]);
    let revision = config["institution_revision"].as_str().unwrap();
    let carsi = |product, key, value| {
        s.command(env!("CARGO_BIN_EXE_ai4ld"), ".")
            .args([
                "access",
                "add",
                "--carsi",
                product,
                key,
                value,
                "--institution-revision",
                revision,
            ])
            .output()
            .unwrap()
    };
    for (p, k, v) in [
        ("GALE数据库", "--product-tenant-id", "abc"),
        ("Web of Science", "--gale-location-id", "abc"),
        (
            "龙源电子阅览室",
            "--institution-resource-url",
            "https://library.example/?ticket=canary",
        ),
        ("GALE数据库", "--gale-location-id", "token=canary"),
        ("Unknown", "--gale-location-id", "abc"),
    ] {
        let e = Sandbox::failure_output(carsi(p, k, v), "config_error");
        assert!(!e.to_string().contains("canary"));
    }
    assert_eq!(s.json(".", SHOW), config);
    s.cli(".", &["access", "add", "--carsi", "GALE数据库"]);
    assert!(
        carsi("智通达纸电全链一体化平台", "--product-tenant-id", "abc/123")
            .status
            .success()
    );
    assert!(
        carsi(
            "龙源电子阅览室",
            "--institution-resource-url",
            "https://library.example/x?lang=en"
        )
        .status
        .success()
    );
    let latest = s.json(".", SHOW);
    assert_eq!(
        latest["services"][1]["entry"]["product_tenant_id"],
        "abc/123"
    );
    assert_eq!(
        latest["services"][2]["entry"]["institution_resource_url"],
        "https://library.example/x?lang=en"
    );
    let cleared = s.json(
        ".",
        &["access", "institution", "--clear", "--revision", revision],
    );
    assert!(cleared["services"][1]["entry"]["product_tenant_id"].is_null());
    assert!(cleared["services"][2]["entry"]["institution_resource_url"].is_null());
    assert!(cleared["idp_entity_id"].is_null());
}

#[test]
fn concurrent_writers_merge_independent_changes_and_reject_stale_edits() {
    let s = Sandbox::new();
    let initial = s.json(
        ".",
        &["access", "add", "--direct", "https://example.org/initial"],
    );
    let old = &initial["services"][0];
    let update = |url: &str| {
        s.command(env!("CARGO_BIN_EXE_ai4ld"), ".")
            .args([
                "access",
                "update",
                old["id"].as_str().unwrap(),
                "--revision",
                old["revision"].as_str().unwrap(),
                "--direct",
                url,
            ])
            .output()
            .unwrap()
    };
    let (a, b) = std::thread::scope(|scope| {
        let a = scope.spawn(|| update("https://example.org/one"));
        let b = scope.spawn(|| update("https://example.org/two"));
        scope.spawn(|| s.cli(".", &["access", "add", "--carsi", "Web of Science"]));
        scope.spawn(|| s.cli(".", &["config", "sources", "set", "--conference", "S123"]));
        (a.join().unwrap(), b.join().unwrap())
    });
    let (ok, err) = if a.status.success() { (a, b) } else { (b, a) };
    Sandbox::failure_output(err, "access_conflict");
    assert!(ok.status.success());
    let winner: serde_json::Value = serde_json::from_slice(&ok.stdout).unwrap();
    let saved = s.json(".", SHOW);
    assert_eq!(saved["services"][0], winner["services"][0]);
    assert_eq!(
        saved["services"][1]["entry"]["production"],
        "Web of Science"
    );
    assert_eq!(
        s.json(".", &["config", "sources", "show"])["conference"],
        json!(["S123"])
    );
}

#[path = "common/permissions.rs"]
mod permissions;

#[test]
fn failed_publication_preserves_the_original_configuration() {
    let s = Sandbox::new();
    let before = s.json(".", &["access", "add", "--carsi", "Web of Science"]);
    let app = s.path("Library/Application Support/AI4ld");
    let on_disk = std::fs::read(app.join("config.toml")).unwrap();
    permissions::with_mode(&app, 0o500, || {
        let err = s.failure(".", &["access", "institution", XMU], "config_error");
        assert!(err["message"].as_str().unwrap().contains("保存"));
    });
    assert_eq!(std::fs::read(app.join("config.toml")).unwrap(), on_disk);
    assert_eq!(s.json(".", SHOW), before);
}

#[test]
fn public_search_terms_are_distinct_from_authorization_parameters() {
    let s = Sandbox::new();
    s.cli(
        ".",
        &[
            "access",
            "add",
            "--direct",
            "https://catalog.example/author/list?author=Smith&keyword=climate",
        ],
    );
    for url in [
        "https://catalog.example/?access_token=canary",
        "https://catalog.example/?apiKey=canary",
        "https://catalog.example/?t%256Fken=canary",
        "https://catalog.example/?redirect=https%3A%2F%2Fx.example%2F%23access_token%3Dcanary",
        "https://catalog.example/?authorization=canary",
        "https://catalog.example/?username=canary",
    ] {
        let err = s.failure(".", &["access", "add", "--direct", url], "config_error");
        assert!(!err.to_string().contains("canary"));
    }
}

#[test]
fn malformed_access_settings_do_not_echo_form_values_or_get_overwritten() {
    let s = Sandbox::new();
    let path = s.path("Library/Application Support/AI4ld/config.toml");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let broken = "[access]\ninstitution_revision = 'canary'\nservices = []\n";
    std::fs::write(&path, broken).unwrap();
    for args in [SHOW, &["access", "institution", XMU]] {
        let err = s.failure(".", args, "config_error");
        assert!(!err.to_string().contains("canary"), "{err}");
    }
    assert_eq!(std::fs::read_to_string(path).unwrap(), broken);
}

#[test]
fn direct_and_carsi_inputs_cannot_be_mixed() {
    let s = Sandbox::new();
    for arg in [
        "--carsi",
        "--product-tenant-id",
        "--gale-location-id",
        "--institution-resource-url",
    ] {
        s.expect_exit(
            ".",
            &[
                "access",
                "add",
                "--direct",
                "https://example.org/",
                arg,
                "GALE数据库",
            ],
            2,
        );
    }
    assert_eq!(s.json(".", SHOW)["services"], json!([]));
}

#[test]
fn preparing_an_unknown_service_fails_before_starting_a_browser() {
    let s = Sandbox::new();
    for action in ["open", "prepare", "status"] {
        s.failure(
            ".",
            &["access", action, "00000000-0000-0000-0000-000000000001"],
            "access_conflict",
        );
    }
    assert!(
        !s.home()
            .join("Library/Application Support/AI4ld/browser-start.lock")
            .exists()
    );
}
