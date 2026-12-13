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
    for index in [0, 1] {
        assert_eq!(
            detail["groups"][index]["problems"],
            json!([{"transport":"no_access"}])
        );
    }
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
    let done = s.json(".", &["search", "wait", related]);
    assert_eq!(done["state"], "failed");
    assert_eq!(done["first_problem"], json!({"transport":"no_access"}));
    s.wait_for_exit();
    let detail = s.json("Research/study/main", &["search", "show", search]);
    assert_eq!(detail["first_problem"], json!({"transport":"no_access"}));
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
    let override_detail = show(&override_);
    assert_eq!(
        override_detail["first_problem"],
        json!({"transport":"no_access"})
    );
    assert_eq!(
        override_detail["effective_scope"]["issn"],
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
        &["journal", "--source-id", "S2", "--issn"],
        &["journal", "--issn", "0028-0836", "--source-id", "S2"],
        &["preprint", "--issn"],
        &["journal", "--search", "abc", "--search-exact", "abc"],
        &["journal", "--limit", "0"],
    ] {
        s.expect_exit(".", &[&args[..], wrong].concat(), 2);
    }
    for invalid in [
        &["conference", "--source-id", "S2"][..],
        &["journal", "--source-id", "S2"],
        &["journal", "--source-id", "W2"],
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

#[test]
fn journal_id_guide_and_help_describe_the_same_choice_for_each_works_query() {
    let s = RunSandbox::new();
    let guide = s.json(".", &["search", "guide"]);
    for kind in ["keyword", "count", "group"] {
        let item = guide
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["kind"] == kind && item["provider"] == "openalex")
            .unwrap();
        let help = String::from_utf8(s.cli(".", &["search", kind, "--help"]).stdout).unwrap();
        assert!(help.contains("已关注期刊"), "{help}");
        assert!(item["usage"].as_str().unwrap().contains("--source-id"));
        let scope = item["scope"].as_str().unwrap();
        assert!(
            scope.contains("已关注期刊")
                && scope.contains("--issn")
                && scope.contains("--source-id"),
            "{scope}"
        );
    }
}

#[test]
fn count_guide_and_empty_journals_distinguish_no_request_from_zero_works() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let help = String::from_utf8(s.cli(".", &["search", "count", "--help"]).stdout).unwrap();
    assert!(
        help.contains("--primary-topic-id")
            && help.contains("--search-exact")
            && !help.contains("--limit")
    );
    let guide = s.json(".", &["search", "guide"]);
    let count = guide
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["provider"] == "openalex" && e["kind"] == "count")
        .unwrap();
    assert!(
        count["limitations"]
            .as_str()
            .unwrap()
            .contains("work_count")
    );
    let base = [
        "search",
        "count",
        id,
        "--provider",
        "openalex",
        "--scope",
        "journal",
    ];
    for extra in [
        &["--sort", "publication_date"][..],
        &["--limit", "1"],
        &["--search", "x", "--search-exact", "x"],
        &["--issn", "--source-id", "S1"],
    ] {
        s.expect_exit(".", &[base.as_slice(), extra].concat(), 2);
    }
    for extra in [
        ["--from", "2024-02-30"],
        ["--search", "machin*"],
        ["--topic-id", "S1"],
    ] {
        s.failure(".", &[base.as_slice(), &extra].concat(), "invalid_query");
    }
    assert_eq!(s.json(".", &["search", "history", id]), json!([]));
    assert!(!s.path(".ai4ld/exec.sock").exists());
    network::cool_services(&s, std::time::Duration::from_secs(3600));
    for args in [base.to_vec(), [base.as_slice(), &["--issn"]].concat()] {
        let result = s.json(".", &args);
        assert_eq!(result["state"], "completed");
        assert_eq!(result["empty_scope"], true);
        assert_eq!(result["aggregate"]["planned"], 0);
        assert!(result["aggregate"]["work_count"].is_null());
        let search = result["search_id"].as_str().unwrap();
        assert_eq!(s.json(".", &["search", "counts", search]), json!([]));
        assert_eq!(
            s.json(".", &["search", "show", search])["effective_scope"]["issn"],
            json!([])
        );
        s.json(".", &["config", "sources", "set", "--issn", "0028-0836"]);
    }
    let limited = s.failure(".", &base, "search_failed");
    let search = limited["search_id"].as_str().unwrap();
    let rows = s.json(".", &["search", "counts", search]);
    assert_eq!(rows[0]["problem"], json!({"transport":"service_limit"}));
    assert_eq!(
        s.json(".", &["search", "history", id])
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn offline_count_reopens_native_requests_and_rejects_late_results_after_deletion() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let app = s.path("Library/Application Support/AI4ld");
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let topics = (1..=101).map(|i| format!("t{i}")).collect::<Vec<_>>();
    let raw = json!({"scope":"journal","search_exact":"machin* AND learning","primary_topic_id":topics,"from":"2024-01-01"});
    use ai4ld_core::provider::openalex_count_sample;
    let conditions = || serde_json::from_value(raw.clone()).unwrap();
    s.json(".", &["config", "sources", "set", "--issn", "14764687"]);
    let completed = openalex_count_sample(&app, id.parse().unwrap(), conditions(), || {}).unwrap();
    let search = completed.search_id.to_string();
    s.json(".", &["config", "sources", "set", "--issn", "0028-0836"]);
    let detail = s.json(project, &["search", "show", &search]);
    assert_eq!(detail["query"]["kind"], "openalex_count");
    assert!(detail["query"]["issn"].is_null());
    assert_eq!(detail["query"]["primary_topic_id"][0], "t1");
    assert_eq!(detail["effective_scope"]["issn"], json!(["1476-4687"]));
    assert_eq!(detail["state"], "completed");
    assert_eq!(detail["aggregate"]["work_count"], 42);
    assert!(
        detail["finished_at_ms"].as_u64().unwrap() >= detail["started_at_ms"].as_u64().unwrap()
    );
    let history = s.json(".", &["search", "history", id]);
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(history[0]["aggregate"], detail["aggregate"]);
    assert_eq!(s.json(project, &["search", "results", &search]), json!([]));
    assert_eq!(s.json(".", &["search", "candidates", id]), json!([]));
    s.failure(project, &["search", "sources", &search], "invalid_query");
    for (offset, total) in [("0", 42), ("1", 0)] {
        let parts = s.json(
            project,
            &[
                "search", "counts", &search, "--offset", offset, "--limit", "1",
            ],
        );
        assert_eq!(parts.as_array().unwrap().len(), 1);
        assert_eq!(parts[0]["work_count"], total);
        let params = &parts[0]["params"];
        assert_eq!(params["search.exact"], raw["search_exact"]);
        assert_eq!(params["corpus"], "core");
        assert_eq!(params["select"], "id");
        assert!(
            params["filter"]
                .as_str()
                .unwrap()
                .contains("primary_location.source.issn:1476-4687")
        );
        assert!(
            params["filter"]
                .as_str()
                .unwrap()
                .contains("from_publication_date:2024-01-01")
        );
    }
    let late = openalex_count_sample(&app, id.parse().unwrap(), conditions(), || {
        s.json(project, &["search", "session", "delete", id]);
    });
    assert_deleted_search(&s, late, "counts", &search);
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn count_background_cancellation_keeps_the_submitted_scope_and_plan() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    s.json(".", &["config", "sources", "set", "--issn", "0028-0836"]);
    hold_for_cancel(&s);
    let queued = s.json(
        ".",
        &[
            "search",
            "count",
            id,
            "--provider",
            "openalex",
            "--scope",
            "journal",
            "--issn",
            "14764687",
            "--search",
            "climate",
            "--background",
        ],
    );
    let search = queued["search_id"].as_str().unwrap();
    s.json(".", &["search", "cancel", search]);
    let done = s.json(".", &["search", "wait", search]);
    assert_eq!(queued["state"], "running");
    assert_eq!(queued["aggregate"]["planned"], 1);
    assert_eq!(done["state"], "cancelled");
    assert_eq!(done["first_problem"], json!({"transport":"cancelled"}));
    assert!(done["aggregate"]["work_count"].is_null());
    s.wait_for_exit();
    let detail = s.json("Research/study/main", &["search", "show", search]);
    assert_eq!(detail["query"]["issn"], json!(["14764687"]));
    assert_eq!(detail["effective_scope"]["issn"], json!(["1476-4687"]));
    assert_eq!(
        s.json(".", &["search", "counts", search])[0]["params"]["search"],
        "climate"
    );
    assert_eq!(s.json(".", &["search", "candidates", id]), json!([]));
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
#[ignore = "anonymous live OpenAlex Works request"]
fn online_openalex_count_nature_works() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let done = s.json(
        ".",
        &[
            "search",
            "count",
            id,
            "--provider",
            "openalex",
            "--scope",
            "journal",
            "--issn",
            "0028-0836",
            "1476-4687",
            "--from",
            "2024-01-01",
            "--to",
            "2024-12-31",
        ],
    );
    let search = done["search_id"].as_str().unwrap();
    assert_eq!(done["state"], "completed");
    assert!(done["aggregate"]["work_count"].as_u64().unwrap() > 0);
    let parts = s.json("Research/study/main", &["search", "counts", search]);
    assert_eq!(parts.as_array().unwrap().len(), 1);
    assert_eq!(parts[0]["work_count"], done["aggregate"]["work_count"]);
    assert_eq!(s.json(".", &["search", "candidates", id]), json!([]));
}

#[test]
fn group_guide_validates_native_combinations_and_empty_scope_locally() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let base = [
        "search",
        "group",
        id,
        "--provider",
        "openalex",
        "--scope",
        "journal",
    ];
    let help = String::from_utf8(s.cli(".", &["search", "group", "--help"]).stdout).unwrap();
    let guide = s.json(".", &["search", "guide"]);
    let entry = guide
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "group" && e["provider"] == "openalex")
        .unwrap();
    for option in [
        "--group-by",
        "--group-limit",
        "--all-groups",
        "--sort",
        "--include-unknown",
        "--primary-topic-id",
    ] {
        assert!(
            help.contains(option) && entry.to_string().contains(option),
            "{option}"
        );
    }
    for extra in [
        &["--group-by", "type", "--limit", "5"][..],
        &["--group-by", "type", "--all-groups", "--group-limit", "3"],
        &["--group-by", "type", "--all-groups", "--sort", "count:desc"],
        &[],
    ] {
        s.expect_exit(".", &[base.as_slice(), extra].concat(), 2);
    }
    for extra in [
        &["--group-by", "publication_year,type,language,topics.id"][..],
        &["--group-by", "publication_year,has_abstract"],
        &["--group-by", "primary_topic.field.id,type"],
        &["--group-by", "type,topics.domain.id"],
        &["--group-by", "type,publication_year", "--all-groups"],
        &["--group-by", "has_doi", "--all-groups"],
        &["--group-by", "nonexistent"],
        &["--group-by", "type,type"],
        &["--group-by", "type", "--group-limit", "0"],
        &["--group-by", "type", "--group-limit", "101"],
        &["--group-by", "type", "--sort", "publication_date:desc"],
        &["--group-by", "type", "--sort", "type.max:asc"],
    ] {
        s.failure(".", &[base.as_slice(), extra].concat(), "invalid_query");
    }
    assert_eq!(s.json(".", &["search", "history", id]), json!([]));
    assert!(!s.path(".ai4ld/exec.sock").exists());
    network::cool_services(&s, std::time::Duration::from_secs(3600));
    let result = s.json(
        ".",
        &[
            base.as_slice(),
            &["--group-by", "publication_year,type,language", "--issn"],
        ]
        .concat(),
    );
    assert_eq!(result["empty_scope"], true);
    assert_eq!(result["state"], "completed");
    assert_eq!(result["aggregate"]["planned"], 0);
    assert!(result["aggregate"]["work_count"].is_null());
    let detail = s.json(
        ".",
        &["search", "show", result["search_id"].as_str().unwrap()],
    );
    assert_eq!(
        detail["query"]["group_by"],
        json!(["publication_year", "type", "language"])
    );
}

#[test]
fn offline_group_reopens_partial_pages_and_rejects_late_results_after_deletion() {
    use ai4ld_core::provider::delayed_sample;
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let app = s.path("Library/Application Support/AI4ld");
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let query = || {
        serde_json::from_value(json!({"kind":"openalex_group","scope":"journal","group_by":["publication_year"],"search":"climate","all_groups":true})).unwrap()
    };
    s.json(".", &["config", "sources", "set", "--issn", "14764687"]);
    let page=br#"{"meta":{"count":120,"groups_count":2,"next_cursor":"next"},"group_by":[
        {"key":"1900","key_display_name":"1900","count":2},{"key":"1901","key_display_name":"1901","count":3}]}"#;
    let done = delayed_sample(&app, id.parse().unwrap(), query(), page, || {}).unwrap();
    let search = done.search_id.to_string();
    s.json(".", &["config", "sources", "set", "--issn", "0028-0836"]);
    let detail = s.json(project, &["search", "show", &search]);
    assert_eq!(detail["kind"], "group");
    assert_eq!(detail["query"]["all_groups"], true);
    assert_eq!(detail["effective_scope"]["issn"], json!(["1476-4687"]));
    assert_eq!(detail["state"], "partial");
    assert_eq!(detail["first_problem"], json!({"transport":"no_access"}));
    assert_eq!(detail["aggregate"]["work_count"], 120);
    assert_eq!(
        s.json(project, &["search", "history", id])
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let pages = s.json(project, &["search", "group-pages", &search]);
    assert_eq!(pages[0]["params"]["cursor"], "*");
    assert_eq!(pages[0]["groups_count"], 2);
    assert_eq!(pages[1]["problem"], detail["first_problem"]);
    let rows = s.json(
        project,
        &[
            "search", "groups", &search, "--part", "1", "--offset", "1", "--limit", "1",
        ],
    );
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["key"], "1901");
    assert_eq!(rows[0]["count"], 3);
    s.failure(
        ".",
        &["search", "groups", &search, "--part", "2"],
        "invalid_query",
    );
    assert_eq!(s.json(".", &["search", "candidates", id]), json!([]));
    assert_eq!(s.json(".", &["search", "results", &search]), json!([]));
    let late = delayed_sample(&app, id.parse().unwrap(), query(), page, || {
        s.json(project, &["search", "session", "delete", id]);
    });
    assert_deleted_search(&s, late, "groups", &search);
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn group_background_cancellation_keeps_the_submitted_query_and_native_page() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    hold_for_cancel(&s);
    let queued = s.json(
        ".",
        &[
            "search",
            "group",
            id,
            "--provider",
            "openalex",
            "--scope",
            "preprint",
            "--group-by",
            "publication_year,type",
            "--group-limit",
            "5",
            "--sort",
            "key:desc",
            "--include-unknown",
            "--background",
        ],
    );
    let search = queued["search_id"].as_str().unwrap();
    s.json(".", &["search", "cancel", search]);
    let done = s.json(".", &["search", "wait", search]);
    assert_eq!(done["state"], "cancelled");
    assert_eq!(done["first_problem"], json!({"transport":"cancelled"}));
    s.wait_for_exit();
    let detail = s.json("Research/study/main", &["search", "show", search]);
    assert_eq!(detail["query"]["group_limit"], 5);
    assert_eq!(detail["query"]["group_sort"], "key:desc");
    let pages = s.json(".", &["search", "group-pages", search]);
    assert_eq!(
        pages[0]["params"]["group_by"],
        "publication_year:include_unknown,type:include_unknown"
    );
    assert_eq!(pages[0]["params"]["per_page"], "5");
    assert!(pages[0]["params"]["cursor"].is_null());
    assert_eq!(s.json(".", &["search", "groups", search]), json!([]));
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
#[ignore = "anonymous live OpenAlex Works grouping"]
fn online_openalex_group_nature_year_type_and_full_distribution() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let query = [
        "search",
        "group",
        id,
        "--provider",
        "openalex",
        "--scope",
        "journal",
        "--issn",
        "0028-0836",
        "--from",
        "2024-01-01",
        "--to",
        "2024-12-31",
    ];
    let done = s.json(
        ".",
        &[
            query.as_slice(),
            &["--group-by", "publication_year,type", "--group-limit", "2"],
        ]
        .concat(),
    );
    let search = done["search_id"].as_str().unwrap();
    let groups = s.json("Research/study/main", &["search", "groups", search]);
    assert_eq!(groups[0]["key"], "2024");
    assert_eq!(groups[0]["count"], done["aggregate"]["work_count"]);
    assert_eq!(groups[0]["groups_count"], 2);
    assert_eq!(groups[0]["limited"], true);
    assert_eq!(groups[0]["groups"][0]["field"], "type");
    let full = s.json(
        ".",
        &[query.as_slice(), &["--group-by", "type", "--all-groups"]].concat(),
    );
    let search = full["search_id"].as_str().unwrap();
    assert_eq!(full["state"], "completed");
    let groups = s.json(".", &["search", "groups", search, "--limit", "100"]);
    assert!(groups.as_array().unwrap().len() > 2);
    assert_eq!(
        full["aggregate"]["groups_count"],
        groups.as_array().unwrap().len()
    );
    let pages = s.json(".", &["search", "group-pages", search]);
    assert_eq!(pages.as_array().unwrap().len(), 1);
    assert_eq!(pages[0]["params"]["cursor"], "*");
    assert!(pages[0]["next_cursor"].is_null());
    assert_eq!(s.json(".", &["search", "candidates", id]), json!([]));
}
