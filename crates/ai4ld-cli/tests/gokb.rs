mod common;
#[allow(dead_code)]
#[path = "common/providers.rs"]
mod providers;
#[allow(dead_code)]
#[path = "common/run.rs"]
mod run;
use run::RunSandbox;
use serde_json::json;
use std::{
    fs,
    time::{Duration, SystemTime},
};

const DISCOVER: &[&str] = &["access", "discover", "--issn", "0028-0836"];

#[test]
fn discovery_uses_public_runtime_even_without_provider_credentials_and_obeys_cooldown() {
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    fs::write(app.join("private"), "blocked").unwrap();
    providers::block_services(&s);
    s.failure(
        ".",
        &["access", "discover", "--issn", "0028-0830"],
        "config_error",
    );
    assert!(!s.path(".ai4ld/exec.sock").exists());
    let failure = s.failure(".", DISCOVER, "search_failed");
    assert!(
        failure["cause"].as_str().unwrap().contains("service_limit"),
        "{failure}"
    );
    assert!(!s.path(".ai4ld/browser.sock").exists());
}

use run::process::Process;
use serde_json::Value;

#[test]
#[ignore = "controlled execution service started by discovery samples"]
fn gokb_worker() {
    assert!(std::path::Path::new("response-0.json").is_file());
    ai4ld_core::provider::serve_gokb_sample().unwrap();
}

fn controlled(s: &RunSandbox, pages: Vec<Value>) -> Process {
    for (i, page) in pages.into_iter().enumerate() {
        fs::write(s.path(format!("response-{i}.json")), page.to_string()).unwrap();
    }
    let worker = Process::spawn(
        s.command(std::env::current_exe().unwrap().to_str().unwrap(), ".")
            .args(["--ignored", "--exact", "gokb_worker"]),
    );
    run::until(|| s.path(".ai4ld/exec.sock").exists());
    worker
}
fn page(rows: Vec<Value>) -> Value {
    json!({"result":"OK","count":rows.len(),"max":100,"offset":0,"records":rows})
}
fn request(s: &RunSandbox, index: usize) -> Value {
    serde_json::from_slice(&fs::read(s.path(format!("query-{index}.json"))).unwrap()).unwrap()
}

#[test]
fn discovery_for_a_shared_number_does_not_traverse_competing_identities() {
    use ai4ld_core::library::sources::{SourceLookup, SourceTarget};
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    for (id, other) in [("S85", "1476-4687"), ("S86", "0036-8075")] {
        ai4ld_core::provider::source_sample(
            &s.path("Library/Application Support/AI4ld"),
            session["session_id"].as_str().unwrap().parse().unwrap(),
            SourceLookup {
                target: SourceTarget::Id(id.into()),
                limit: 25,
            },
            json!({"id":id,"display_name":"Journal","type":"journal","issn":["0028-0836",other]})
                .to_string()
                .as_bytes(),
            || {},
        )
        .unwrap();
    }
    let worker = controlled(&s, vec![page(vec![])]);
    let result = s.json(".", DISCOVER);
    assert_eq!(result["issns"], json!(["0028-0836"]));
    assert_eq!(request(&s, 0)["identifier"], "0028-0836");
    assert!(worker.wait_with_output().unwrap().status.success());
}

#[test]
fn empty_discovery_checks_both_numbers_even_when_only_one_is_selected_for_search() {
    use ai4ld_core::library::sources::{SourceLookup, SourceTarget};
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    ai4ld_core::provider::source_sample(&s.path("Library/Application Support/AI4ld"),session["session_id"].as_str().unwrap().parse().unwrap(),
        SourceLookup{target:SourceTarget::Id("S137773608".into()),limit:25},
        br#"{"id":"https://openalex.org/S137773608","display_name":"Nature","type":"journal","issn_l":"0028-0836","issn":["0028-0836","1476-4687"]}"#,||{}).unwrap();
    let config = s.json(
        ".",
        &[
            "config",
            "sources",
            "follow",
            "--source-id",
            "S137773608",
            "--issn",
            "1476-4687",
        ],
    );
    assert_eq!(config["issn"], json!(["1476-4687"]));
    let worker = controlled(&s, vec![page(vec![]), page(vec![])]);
    let result = s.json(".", DISCOVER);
    assert_eq!(result["status"], "no_results");
    for (index, number) in ["0028-0836", "1476-4687"].iter().enumerate() {
        assert_eq!(
            request(&s, index),
            json!({"componentType":"JournalInstance","identifier":number,"max":"100","offset":"0","sort":"uuid","order":"asc"})
        );
    }
    assert!(worker.wait_with_output().unwrap().status.success());
    assert_eq!(s.json(".", &["config", "sources", "show"]), config);
}

fn journal(id: &str) -> Value {
    json!({"componentType":"JournalInstance","uuid":id,"name":"Nature","identifiers":[{"namespace":"issn","value":"0028-0836"},{"namespace":"eissn","value":"1476-4687"}]})
}

fn tipp(id: &str, journal: &str, platform: &str, name: &str) -> Value {
    json!({"componentType":"TitleInstancePackagePlatform","status":"Current","uuid":id,"tippTitleUuid":journal,"hostPlatformUuid":platform,"hostPlatformName":name,"tippPackageUuid":"package","tippPackageName":"Journal archive"})
}
fn platform(id: &str, name: &str, url: &str) -> Value {
    page(vec![
        json!({"componentType":"Platform","uuid":id,"name":name,"primaryUrl":url}),
    ])
}

#[test]
fn unique_product_preserves_current_associations_and_verified_route_without_saving() {
    let s = RunSandbox::new();
    let worker = controlled(
        &s,
        vec![
            page(vec![journal("journal")]),
            page(vec![
                tipp("one", "journal", "p", "Nature Portfolio"),
                tipp("two", "journal", "p", "Nature Portfolio"),
            ]),
            platform("p", "Nature Portfolio", "https://WWW.NATURE.COM.:443/"),
        ],
    );
    let result = s.json(".", DISCOVER);
    assert_eq!(result["status"], "unique");
    assert_eq!(result["suggestion"], "NATURE");
    assert_eq!(result["journals"][0]["matched_issns"], json!(["0028-0836"]));
    assert_eq!(result["tipps"][1]["journal_uuid"], "journal");
    assert_eq!(result["tipps"][0]["package_name"], "Journal archive");
    assert_eq!(result["platforms"][0]["host"], "nature.com");
    let candidate = &result["candidates"][0];
    assert_eq!(candidate["evidence"][0]["platform_uuid"], "p");
    assert_eq!(candidate["redirect_target_host"], "nature.com");
    assert_eq!(candidate["product_host"], "wayf.springernature.com");
    assert_eq!(
        request(&s, 1),
        json!({"componentType":"TitleInstancePackagePlatform","linkedTitle":"journal","status":"Current","max":"100","offset":"0","sort":"uuid","order":"asc"})
    );
    assert_eq!(request(&s, 2)["uuid"], "p");
    assert_eq!(s.json(".", &["access", "show"])["services"], json!([]));
    assert!(worker.wait_with_output().unwrap().status.success());
}

#[test]
fn ambiguous_journals_keep_all_products_and_explain_conflicts_books_and_unavailable_entries() {
    let s = RunSandbox::new();
    let worker = controlled(
        &s,
        vec![
            page(vec![journal("a"), journal("b")]),
            page(vec![
                tipp("t1", "a", "p1", "ASCE Library"),
                tipp("t2", "a", "p2", "VIP-CSTJ"),
            ]),
            page(vec![
                tipp("t3", "b", "p3", "Other"),
                tipp("t4", "b", "p4", "Host"),
            ]),
            platform("p1", "ASCE Library", "https://ascelibrary.org"),
            platform("p2", "VIP-CSTJ", "https://other.cqvip.com"),
            platform("p3", "Other", "https://www.fenqubiao.com"),
            platform("p4", "Host", "https://webofscience.com"),
        ],
    );
    let result = s.json(".", DISCOVER);
    assert_eq!(result["status"], "ambiguous");
    assert_eq!(result["journals"].as_array().unwrap().len(), 2);
    assert!(result["suggestion"].is_null());
    let candidates = result["candidates"].as_array().unwrap();
    let find = |name: &str| {
        candidates
            .iter()
            .find(|c| c["product_name"] == name)
            .unwrap()
    };
    assert_eq!(find("ASCE Journals")["reliable"], true);
    assert_eq!(find("ASCE E-books")["reliable"], false);
    assert_eq!(find("ASCE E-books")["ebook"], true);
    assert_eq!(find("VIP-CSTJ")["evidence"][0]["conflicting_hosts"], true);
    assert_eq!(find("VIP-CSTJ")["reliable"], false);
    assert_eq!(find("CAS Journal Ranking System")["reliable"], false);
    assert_eq!(find("Web of Science")["product_host"], "webofscience.com");
    assert!(worker.wait_with_output().unwrap().status.success());
}

#[test]
fn incomplete_pages_never_suggest_even_when_the_first_hundred_tipps_share_one_platform() {
    let s = RunSandbox::new();
    let mut first = page(
        (0..100)
            .map(|i| tipp(&format!("t{i:03}"), "j", "p", "Nature"))
            .collect(),
    );
    first["count"] = json!(101);
    let mut last = page(vec![tipp("t100", "j", "p", "Nature")]);
    last["count"] = json!(101);
    last["offset"] = json!(100);
    let mut pages = vec![];
    for field in [
        "count",
        "offset",
        "max",
        "records",
        "uuid",
        "componentType",
        "status",
        "tippTitleUuid",
        "hostPlatformName",
        "tippPackageName",
    ] {
        let mut changed = last.clone();
        match field {
            "count" => changed["count"] = json!(100),
            "offset" => changed["offset"] = json!(0),
            "max" => changed["max"] = json!(1),
            "records" => changed["records"] = json!([]),
            "uuid" => changed["records"][0]["uuid"] = json!("t000"),
            _ => changed["records"][0][field] = json!("wrong"),
        }
        pages.push((field, changed));
    }
    std::thread::scope(|scope| {
        for (field, changed) in pages {
            let first = first.clone();
            scope.spawn(move || {
                let s = RunSandbox::new();
                let worker = controlled(&s, vec![page(vec![journal("j")]), first, changed]);
                let error = s.failure(".", DISCOVER, "search_failed");
                assert!(
                    error["message"].as_str().unwrap().contains("GOKB"),
                    "{field} {error}"
                );
                assert_eq!(request(&s, 2)["offset"], "100");
                assert!(
                    worker.wait_with_output().unwrap().status.success(),
                    "{field}"
                );
            });
        }
    });
    let worker = controlled(
        &s,
        vec![
            page(vec![journal("j")]),
            first,
            last,
            platform("p", "Nature", "https://nature.com"),
        ],
    );
    let result = s.json(".", DISCOVER);
    assert_eq!(result["tipps"].as_array().unwrap().len(), 101);
    assert_eq!(result["suggestion"], "NATURE");
    assert!(worker.wait_with_output().unwrap().status.success());
}

#[test]
fn rejects_false_identifiers_windows_and_associations_without_overwriting_a_concurrent_mapping() {
    let mut invalid = journal("j");
    invalid["identifiers"][0]["namespace"] = json!("doi");
    let mut excess = page(vec![]);
    excess["count"] = json!(10_001);
    let mut malformed = page(vec![]);
    malformed["errors"] = json!(["failed"]);
    let mut bad_url = platform("p", "Nature", "https://nature.com");
    bad_url["records"][0]["primaryUrl"] = json!(false);
    let t = page(vec![tipp("t", "j", "p", "Nature")]);
    let j = page(vec![journal("j")]);
    let cross = page(vec![journal("j"), journal("k")]);
    std::thread::scope(|scope| {
        for pages in [
            vec![page(vec![invalid])],
            vec![excess],
            vec![malformed],
            vec![j.clone(), t.clone(), bad_url],
            vec![
                j.clone(),
                t.clone(),
                platform("wrong", "Nature", "https://nature.com"),
            ],
            vec![
                cross,
                t.clone(),
                page(vec![tipp("t", "k", "p", "Nature")]),
                platform("p", "Nature", "https://nature.com"),
            ],
        ] {
            scope.spawn(move || {
                let s = RunSandbox::new();
                let init = s.json(".", &["access", "add", "--carsi", "NATURE"]);
                let worker = controlled(&s, pages);
                let caller = Process::cli(&s, ".", DISCOVER);
                run::until(|| s.path("query-0.json").exists());
                let latest = s.json(
                    ".",
                    &[
                        "access",
                        "map",
                        init["services"][0]["id"].as_str().unwrap(),
                        "--issn",
                        "0028-0836",
                    ],
                );
                common::Sandbox::failure_output(
                    caller.wait_with_output().unwrap(),
                    "search_failed",
                );
                assert_eq!(s.json(".", &["access", "show"]), latest);
                assert!(worker.wait_with_output().unwrap().status.success());
            });
        }
    });
}

#[test]
fn explicit_choice_creates_and_maps_a_service_atomically_and_rejects_late_saves() {
    let s = RunSandbox::new();
    let save = ["access", "map", "--issn", "0028-0836", "--carsi"];
    let settings = s.json(".", &[&save[..], &["NATURE"]].concat());
    assert_eq!(settings["services"][0]["entry"]["production"], "NATURE");
    assert_eq!(
        settings["services"][0]["id"],
        settings["mappings"][0]["service_id"]
    );
    s.failure(
        ".",
        &[&save[..], &["Springer Link"]].concat(),
        "access_conflict",
    );
    assert_eq!(s.json(".", &["access", "show"]), settings);
}

#[test]
fn empty_records_from_an_unexpected_media_type_are_not_no_results() {
    let s = RunSandbox::new();
    fs::write(s.path("wrong-type"), "").unwrap();
    let worker = controlled(&s, vec![page(vec![])]);
    let error = s.failure(".", DISCOVER, "search_failed");
    assert!(
        error["cause"]
            .as_str()
            .unwrap()
            .contains("invalid_response")
    );
    assert!(worker.wait_with_output().unwrap().status.success());
}

#[test]
#[ignore = "anonymous public GOKB only, no CARSI or institutional requests"]
fn online_gokb_nature_journal_platforms() {
    let s = RunSandbox::new();
    let result = s.json(".", DISCOVER);
    assert!(result["journals"].as_array().unwrap().iter().any(|j| {
        j["uuid"] == "a4e79a6a-a6fc-413a-971f-13fc598eef7e"
            && j["matched_issns"] == json!(["0028-0836"])
    }));
    assert!(!result["tipps"].as_array().unwrap().is_empty());
    assert!(
        result["platforms"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["host"] == "nature.com")
    );
    assert!(
        result["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["production"] == "NATURE")
    );
    assert!(!s.path(".ai4ld/browser.sock").exists());
}

#[test]
fn interrupting_a_shared_lookup_cancels_only_the_interrupted_cli() {
    let s = RunSandbox::new();
    fs::write(
        s.path("Library/Application Support/AI4ld/provider-cooldowns.json"),
        json!({"gokb-service":SystemTime::now()+Duration::from_secs(3)}).to_string(),
    )
    .unwrap();
    let worker = controlled(&s, vec![page(vec![journal("j")]), page(vec![])]);
    let first = Process::cli(&s, ".", DISCOVER);
    let second = Process::cli(&s, ".", DISCOVER);
    run::until(|| s.path("query-0.json").exists());
    assert!(
        std::process::Command::new("/bin/kill")
            .args(["-INT", &first.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    let err = common::Sandbox::failure_output(first.wait_with_output().unwrap(), "search_failed");
    assert!(err["cause"].as_str().unwrap().contains("cancelled"));
    let remaining = second.wait_with_output().unwrap();
    assert!(remaining.status.success(), "{remaining:?}");
    let result: Value = serde_json::from_slice(&remaining.stdout).unwrap();
    assert_eq!(result["status"], "unresolved");
    assert_eq!(request(&s, 1)["linkedTitle"], "j");
    assert!(worker.wait_with_output().unwrap().status.success());
}

#[test]
fn conference_mapping_rejects_journal_only_parameters() {
    let s = RunSandbox::new();
    s.expect_exit(
        ".",
        &["access", "map", "--carsi", "NATURE", "--conference", "S123"],
        2,
    );
    let saved = s.json(".", &["access", "add", "--carsi", "NATURE"]);
    let id = saved["services"][0]["id"].as_str().unwrap();
    s.expect_exit(
        ".",
        &[
            "access",
            "map",
            id,
            "--source-id",
            "S3",
            "--conference",
            "S123",
        ],
        2,
    );
    assert_eq!(s.json(".", &["access", "show"]), saved);
}
