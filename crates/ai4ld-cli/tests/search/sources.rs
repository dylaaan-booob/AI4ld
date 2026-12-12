use super::*;
use ai4ld_core::{
    library::sources::{SourceLookup, SourceTarget},
    provider::source_sample,
};

#[test]
fn offline_source_lookup_reopens_history_and_excludes_late_responses() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let app = s.path("Library/Application Support/AI4ld");
    let project = "Research/study/main";
    let nature = json!({"id":"https://openalex.org/S137773608","display_name":"Nature","type":"journal","issn_l":"0028-0836","issn":["0028-0836","1476-4687"],"host_organization_name":"Nature Portfolio"});
    for target in [
        SourceTarget::Name("Nature".into()),
        SourceTarget::Id("S137773608".into()),
        SourceTarget::Issn("14764687".into()),
    ] {
        let body = if matches!(target, SourceTarget::Id(_)) {
            nature.clone()
        } else {
            json!({"meta":{"count":1},"results":[nature]})
        };
        let done = source_sample(
            &app,
            id.parse().unwrap(),
            SourceLookup { target, limit: 25 },
            body.to_string().as_bytes(),
            || {},
        )
        .unwrap();
        let search = done.search_id.to_string();
        let detail = s.json(project, &["search", "show", &search]);
        assert_eq!(detail["state"], "completed");
        assert_eq!(detail["kind"], "source_lookup");
        assert_eq!(
            detail["source_lookup"]["status"],
            if detail["query"]["target"]["name"] == "Nature" {
                "discovery"
            } else {
                "confirmed"
            }
        );
        let items = s.json(project, &["search", "sources", &search]);
        assert_eq!(items[0]["name"], "Nature");
        assert_eq!(items[0]["observation"]["provider"], "openalex");
        assert_eq!(items[0]["issns"], json!(["0028-0836", "1476-4687"]));
        assert_eq!(s.json(".", &["search", "results", &search]), json!([]));
    }
    assert_eq!(
        s.json(project, &["search", "history", id])
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(s.json(".", &["search", "candidates", id]), json!([]));
    let late=source_sample(&app,id.parse().unwrap(),SourceLookup{target:SourceTarget::Id("S123".into()),limit:25},br#"{"id":"https://openalex.org/S123","display_name":"Late","type":"journal","issn":null,"issn_l":null}"#,||{
        s.json(project,&["search","session","delete",id]);
    });
    assert!(late.is_err());
    assert_eq!(s.json(".", &["search", "session", "list"]), json!([]));
    assert_eq!(
        s.json(project, &["source", "known", "--source-id", "S123"]),
        json!([])
    );
    let known = s.json(".", &["source", "known", "--issn", "00280836"]);
    assert_eq!(known[0]["id"], "S137773608");
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn source_lookup_validates_locally_and_cancels_its_scheduled_search() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let guide = s.json(".", &["search", "guide"]);
    assert!(
        guide
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["provider"] == "openalex" && e["kind"] == "source_lookup")
    );
    s.expect_exit(
        ".",
        &["source", "lookup", "--name", "Nature", "--source-id", "S1"],
        2,
    );
    s.expect_exit(
        ".",
        &["source", "lookup", "--name", "Nature", "--background"],
        2,
    );
    for (flag, value) in [
        ("--name", " "),
        ("--issn", "1476-4680"),
        ("--issn", "0000-0000"),
        ("--source-id", "W1"),
    ] {
        s.failure(
            ".",
            &["source", "lookup", flag, value, "--session", id],
            "invalid_query",
        );
    }
    assert!(!s.path(".ai4ld/exec.sock").exists());
    assert_eq!(s.json(".", &["search", "history", id]), json!([]));
    hold_for_cancel(&s);
    let queued = s.json(
        ".",
        &[
            "source",
            "lookup",
            "--issn",
            "1476-4687",
            "--session",
            id,
            "--background",
        ],
    );
    let search = queued["search_id"].as_str().unwrap();
    assert_eq!(queued["state"], "running");
    s.json(".", &["search", "cancel", search]);
    assert_eq!(
        s.json(".", &["search", "wait", search])["state"],
        "cancelled"
    );
    assert_eq!(s.json(".", &["search", "sources", search]), json!([]));
    assert_eq!(
        s.json(".", &["source", "known", "--name", "Nature"]),
        json!([])
    );
    let detail = s.json(".", &["search", "show", search]);
    assert_eq!(
        detail["source_lookup"]["problems"],
        json!([{"transport":"cancelled"}])
    );
    assert_eq!(detail["query"]["target"]["issn"], "1476-4687");
}

#[test]
fn standalone_source_failures_use_the_openalex_cooldown_without_new_history() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    s.failure(
        ".",
        &["source", "lookup", "--source-id", "W123"],
        "invalid_query",
    );
    assert!(!s.path(".ai4ld/exec.sock").exists());
    network::cool_services(&s, std::time::Duration::from_secs(3600));
    for (flag, value) in [
        ("--source-id", "S137773608"),
        ("--issn", "0028-0836"),
        ("--name", "Nature"),
    ] {
        let failed = s.failure(".", &["source", "lookup", flag, value], "search_failed");
        assert!(failed["cause"].as_str().unwrap().contains("service_limit"));
        assert!(failed.get("search_id").is_none());
    }
    assert_eq!(s.json(".", &["search", "history", id]), json!([]));
    let failed = s.failure(
        ".",
        &[
            "source",
            "lookup",
            "--session",
            id,
            "--source-id",
            "S137773608",
        ],
        "search_failed",
    );
    let search = failed["search_id"].as_str().unwrap();
    let detail = s.json(".", &["search", "show", search]);
    assert_eq!(detail["state"], "failed");
    assert_eq!(
        detail["source_lookup"]["problems"],
        json!([{"transport":"service_limit"}])
    );
    assert_eq!(
        s.json(".", &["search", "history", id])
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
#[ignore = "anonymous OpenAlex Sources API, one request at a time"]
fn online_openalex_source_nature_and_shared_issn() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let exact = s.json(".", &["source", "lookup", "--source-id", "S137773608"]);
    assert_eq!(exact["status"], "confirmed");
    assert_eq!(exact["sources"][0]["name"], "Nature");
    let numbers = exact["sources"][0]["issns"].as_array().unwrap();
    for n in ["1476-4687", "0028-0836"] {
        assert!(numbers.contains(&json!(n)));
    }
    let by_name = s.json(
        ".",
        &["source", "lookup", "--name", "Nature", "--limit", "5"],
    );
    assert_eq!(by_name["status"], "discovery");
    assert!(
        by_name["sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == "S137773608")
    );
    assert_eq!(s.json(".", &["search", "history", id]), json!([]));
    let saved = s.json(
        ".",
        &["source", "lookup", "--session", id, "--issn", "1476-4687"],
    );
    assert_eq!(saved["state"], "completed");
    let search = saved["search_id"].as_str().unwrap();
    let sources = s.json("Research/study/main", &["search", "sources", search]);
    assert!(
        sources
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == "S137773608")
    );
    let shared = s.json(".", &["source", "lookup", "--issn", "2698-6752"]);
    let matches = shared["sources"].as_array().unwrap();
    assert!(!matches.is_empty());
    for item in matches {
        assert!(
            item["issns"]
                .as_array()
                .unwrap()
                .contains(&json!("2698-6752"))
        );
    }
    eprintln!("OpenAlex 2698-6752: {shared}");
    assert_eq!(
        s.json(".", &["search", "history", id])
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(s.json(".", &["search", "candidates", id]), json!([]));
}
