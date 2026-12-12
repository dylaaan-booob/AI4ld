use super::*;

#[test]
fn openalex_exact_preserves_requested_and_normalized_targets_by_namespace() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    fs::write(
        s.path("Library/Application Support/AI4ld/private"),
        "unavailable",
    )
    .unwrap();
    let failed = s.failure(
        ".",
        &[
            "search",
            "exact",
            id,
            "--provider",
            "openalex",
            "--work-id",
            "https://openalex.org/W123",
            "w123",
            "W456",
            "--doi",
            "doi:10.1234/A",
            "10.1234/a",
        ],
        "search_failed",
    );
    let detail = s.json(
        ".",
        &["search", "show", failed["search_id"].as_str().unwrap()],
    );
    assert_eq!(detail["provider"], "openalex");
    assert_eq!(detail["query"]["work_id"][1], "w123");
    assert_eq!(
        detail["groups"][0]["targets"],
        json!([{"work_id":"W123","status":"failed"},{"work_id":"W456","status":"failed"}])
    );
    assert_eq!(
        detail["groups"][1]["targets"],
        json!([{"doi":"10.1234/a","status":"failed"}])
    );
    let guide = s.json(".", &["search", "guide"]);
    assert!(
        guide
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["provider"] == "openalex" && g["kind"] == "exact")
    );
    s.failure(
        ".",
        &[
            "search",
            "exact",
            id,
            "--provider",
            "openalex",
            "--work-id",
            "S123",
        ],
        "invalid_query",
    );
    s.expect_exit(
        ".",
        &[
            "search",
            "exact",
            id,
            "--provider",
            "crossref",
            "--work-id",
            "W123",
        ],
        2,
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
fn relation_queries_validate_one_seed_and_share_lifecycle_and_local_history() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    fs::write(
        s.path("Library/Application Support/AI4ld/private"),
        "unavailable",
    )
    .unwrap();
    s.expect_exit(".", &["search", "related", id, "--work-id", "W1"], 2);
    s.expect_exit(
        ".",
        &[
            "search",
            "related",
            id,
            "--provider",
            "openalex",
            "--work-id",
            "W1",
            "--doi",
            "10.1234/x",
        ],
        2,
    );
    s.expect_exit(
        ".",
        &[
            "search",
            "citation",
            id,
            "--provider",
            "openalex",
            "--direction",
            "cites",
        ],
        2,
    );
    s.failure(
        ".",
        &[
            "search",
            "related",
            id,
            "--provider",
            "openalex",
            "--work-id",
            "S1",
        ],
        "invalid_query",
    );
    let failed = s.failure(
        ".",
        &[
            "search",
            "citation",
            id,
            "--provider",
            "openalex",
            "--direction",
            "raw-references",
            "--doi",
            "10.1234/a",
        ],
        "search_failed",
    );
    let search = failed["search_id"].as_str().unwrap();
    let receipt = s.json(
        ".",
        &[
            "search",
            "related",
            id,
            "--provider",
            "openalex",
            "--work-id",
            "W1",
            "--background",
            "--limit",
            "2",
        ],
    );
    let related = receipt["search_id"].as_str().unwrap();
    assert_eq!(s.json(".", &["search", "wait", related])["state"], "failed");
    s.wait_for_exit();
    let detail = s.json("Research/study/main", &["search", "show", search]);
    assert_eq!(detail["query"]["seed"]["doi"], "10.1234/a");
    assert_eq!(detail["query"]["direction"], "raw_references");
    assert_eq!(
        s.json(".", &["search", "show", related])["query"]["limit"],
        2
    );
    assert_eq!(s.json(".", &["search", "relations", search]), json!([]));
    assert_eq!(
        s.json(".", &["search", "history", id])
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let guide = s.json(".", &["search", "guide"]);
    for kind in ["citation", "related"] {
        assert!(
            guide
                .as_array()
                .unwrap()
                .iter()
                .any(|g| g["provider"] == "openalex" && g["kind"] == kind)
        );
    }
    s.json(".", &["search", "session", "delete", id]);
    s.failure(".", &["search", "relations", search], "search_not_found");
}

#[test]
fn keyword_distinguishes_empty_scope_from_failed_transport_and_freezes_scope_at_submission() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let args = [
        "search",
        "keyword",
        id,
        "--provider",
        "openalex",
        "--scope",
        "journal",
    ];
    fs::write(
        s.path("Library/Application Support/AI4ld/private"),
        "unavailable",
    )
    .unwrap();
    let empty = s.json(".", &args);
    assert_eq!(empty["empty_scope"], true);
    assert_eq!(empty["state"], "completed");
    assert_eq!(empty["kind"], "keyword");
    s.json(".", &["config", "sources", "set", "--issn", "1476-4687"]);
    let explicit = s.json(".", &[&args[..], &["--issn"]].concat());
    assert_eq!(explicit["empty_scope"], true);
    let failure = s.failure(".", &args, "search_failed");
    let override_ = s.failure(
        ".",
        &[&args[..], &["--issn", "00280836"]].concat(),
        "search_failed",
    );
    s.json(".", &["config", "sources", "set", "--issn"]);
    let show =
        |r: &serde_json::Value| s.json(".", &["search", "show", r["search_id"].as_str().unwrap()]);
    assert_eq!(show(&empty)["groups"], json!([]));
    assert_eq!(show(&explicit)["query"]["issn"], json!([]));
    let detail = show(&failure);
    assert!(detail["query"]["issn"].is_null());
    assert_eq!(
        detail["effective_scope"],
        json!({"scope":"journal","issn":["1476-4687"]})
    );
    assert_eq!(
        show(&override_)["effective_scope"]["issn"],
        json!(["0028-0836"])
    );
    assert_eq!(
        detail["groups"][0]["problems"],
        json!([{"transport":"no_access"}])
    );
}

#[test]
fn keyword_rejects_incompatible_scopes_and_invalid_native_parameters_before_recording() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let args = ["search", "keyword", id, "--provider", "openalex", "--scope"];
    for wrong in [
        &["conference"][..],
        &["journal", "--source-id", "S2"],
        &["preprint", "--issn"],
        &["journal", "--search", "abc", "--search-exact", "abc"],
        &["journal", "--limit", "0"],
    ] {
        s.expect_exit(".", &[&args[..], wrong].concat(), 2);
    }
    for invalid in [
        &["conference", "--source-id", "S2"][..],
        &["journal", "--issn", "Nature"],
        &["journal", "--sort", "relevance_score:desc"],
        &["journal", "--sort", "nonsense"],
        &["journal", "--sort", "publication_date:latest"],
        &["journal", "--search", "machin*"],
        &["journal", "--search-exact", "covid-19*"],
        &["journal", "--search", "  "],
        &["journal", "--topic-id", "K123"],
        &["journal", "--keyword-id", "a,b"],
        &["journal", "--primary-topic-id", "T1|T2"],
        &["journal", "--from", "2023-02-29"],
        &["journal", "--from", "2021-03-02", "--to", "2021-03-01"],
    ] {
        s.failure(".", &[&args[..], invalid].concat(), "invalid_query");
    }
    assert_eq!(s.json(".", &["search", "history", id]), json!([]));
}

#[test]
fn keyword_guide_describes_the_independent_channel_filters_and_acquisition_limit() {
    let s = RunSandbox::new();
    let guide = s.json(".", &["search", "guide"]);
    let entry = guide
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "keyword" && item["provider"] == "openalex")
        .unwrap();
    let text = entry.to_string();
    for option in [
        "journal",
        "conference",
        "preprint",
        "--source-id",
        "--issn",
        "--search-exact",
        "--keyword-id",
        "--topic-id",
        "--primary-topic-id",
        "--sort",
        "--limit",
        "--background",
    ] {
        assert!(text.contains(option), "{option}");
    }
}
