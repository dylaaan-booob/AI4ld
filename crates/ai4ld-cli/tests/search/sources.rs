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
    let nature = json!({"id":"https://openalex.org/S137773608","display_name":"Nature","type":"journal","issn_l":"0028-0836","issn":["0028-0836","1476-4687"],"host_organization":"https://openalex.org/P4310319908","host_organization_name":"Nature Portfolio"});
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
    let history = s.json(project, &["search", "history", id]);
    assert_eq!(history.as_array().unwrap().len(), 3);
    assert_eq!(s.json(".", &["search", "candidates", id]), json!([]));
    let search = history[2]["search_id"].as_str().unwrap();
    let late=source_sample(&app,id.parse().unwrap(),SourceLookup{target:SourceTarget::Id("S123".into()),limit:25},br#"{"id":"https://openalex.org/S123","display_name":"Late","type":"journal","issn":null,"issn_l":null}"#,||{
        s.json(project,&["search","session","delete",id]);
    });
    assert_deleted_search(&s, late, "sources", search);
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

const NATURE_ID: &str = "S137773608";
const SHOW: &[&str] = &["config", "sources", "show"];
const PROJECT: &str = "Research/study/main";

fn observe_source(s: &RunSandbox, session: &str, row: serde_json::Value) {
    source_sample(
        &s.path("Library/Application Support/AI4ld"),
        session.parse().unwrap(),
        SourceLookup {
            target: SourceTarget::Id(row["id"].as_str().unwrap().into()),
            limit: 25,
        },
        row.to_string().as_bytes(),
        || {},
    )
    .unwrap();
}

fn nature(s: &RunSandbox, session: &str) {
    observe_source(
        s,
        session,
        json!({"id":"https://openalex.org/S137773608","display_name":"Nature","type":"journal","issn_l":"0028-0836","issn":["0028-0836","1476-4687"]}),
    );
}

#[test]
fn follow_selects_only_the_requested_numbers_of_a_verified_journal() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    nature(&s, session["session_id"].as_str().unwrap());
    let selected = s.json(
        ".",
        &[
            "config",
            "sources",
            "follow",
            "--source-id",
            "https://openalex.org/s137773608",
            "--issn",
            "14764687",
            "1476-4687",
        ],
    );
    assert_eq!(selected["issn"], json!(["1476-4687"]));
    assert_eq!(
        selected["journals"],
        json!([{"source_id":NATURE_ID,"name":"Nature","issn":["1476-4687"]}])
    );
    assert_eq!(s.json(PROJECT, SHOW), selected);
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn follow_requires_matching_journal_evidence_and_allows_an_id_only_when_numbers_are_absent() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    nature(&s, id);
    observe_source(
        &s,
        id,
        json!({"id":"https://openalex.org/S2","type":"conference","display_name":"Nature","issn":["0036-8075"]}),
    );
    observe_source(
        &s,
        id,
        json!({"id":"https://openalex.org/S3","type":"journal","display_name":"Nature","issn":null,"issn_l":null}),
    );
    let follow = ["config", "sources", "follow", "--source-id"];
    for bad in [
        &[NATURE_ID][..],
        &[NATURE_ID, "--issn", "14764687", "0036-8075"],
        &["S2", "--issn", "0036-8075"],
        &["S2"],
        &["S3", "--issn", "0028-0836"],
        &["S4"],
        &["W1"],
    ] {
        s.failure(".", &[&follow[..], bad].concat(), "config_error");
    }
    let selected = s.json(".", &[&follow[..], &["s3"]].concat());
    assert_eq!(selected["issn"], json!([]));
    assert_eq!(
        selected["journals"],
        json!([{"source_id":"S3","name":"Nature","issn":[]}])
    );
    assert_eq!(s.json(PROJECT, SHOW), selected);
}

#[test]
fn changing_or_removing_a_journals_last_number_preserves_independent_preferences_and_evidence() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    nature(&s, id);
    let follow = [
        "config",
        "sources",
        "follow",
        "--source-id",
        NATURE_ID,
        "--issn",
    ];
    let set = ["config", "sources", "set", "--issn"];
    let original = s.json(
        ".",
        &[
            &set[..],
            &["0036-8075", "--conference", "s12", "--arxiv", "cs.CL"],
        ]
        .concat(),
    );
    s.json(PROJECT, &[&follow[..], &["0028-0836"]].concat());
    let changed = s.json(".", &[&follow[..], &["1476-4687"]].concat());
    assert_eq!(changed["issn"], json!(["0036-8075", "1476-4687"]));
    assert_eq!(
        changed["journals"],
        json!([{"source_id":NATURE_ID,"name":"Nature","issn":["1476-4687"]}])
    );
    let both = s.json(".", &[&follow[..], &["14764687", "00280836"]].concat());
    assert_eq!(both["issn"], json!(["0036-8075", "1476-4687", "0028-0836"]));
    let reduced = s.json(".", &[&set[..], &["00368075", "14764687"]].concat());
    assert_eq!(reduced, changed);
    let removed = s.json(PROJECT, &[&set[..], &["00368075"]].concat());
    assert_eq!(removed, original);
    s.json(".", &["search", "session", "delete", id]);
    let known = s.json(".", &["source", "known", "--source-id", NATURE_ID]);
    assert_eq!(known[0]["issns"], json!(["0028-0836", "1476-4687"]));
}

#[test]
fn shared_number_keeps_each_selected_identity_after_a_concurrent_update_or_cancellation() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    // OpenAlex Sources CC0 2026-10-14, Allfold 336f47f2.
    observe_source(
        &s,
        id,
        json!({"id":"https://openalex.org/S7407053284","display_name":"ZGD","type":"journal","issn_l":"2698-6752","issn":["2698-6752"]}),
    );
    let follow = |id| {
        s.json(
            PROJECT,
            &[
                "config",
                "sources",
                "follow",
                "--source-id",
                id,
                "--issn",
                "26986752",
            ],
        )
    };
    let unfollow = |id| s.json(".", &["config", "sources", "unfollow", "--source-id", id]);
    let first = follow("S7407053284");
    assert!(first.get("shared_issn").is_none());
    observe_source(
        &s,
        id,
        json!({"id":"https://openalex.org/S7407061930","display_name":"Zeitschrift für Geographiedidaktik","type":"journal","issn_l":"2198-4298","issn":["2198-4298","2698-6752"]}),
    );
    let warned = s.json(".", SHOW);
    assert_eq!(
        warned["shared_issn"],
        json!([{"issn":"2698-6752","source_ids":["S7407053284","S7407061930"]}])
    );
    assert_eq!(warned["journals"], first["journals"]);
    std::thread::scope(|threads| {
        threads.spawn(|| follow("S7407061930"));
        threads.spawn(|| follow("S7407053284"));
        threads.spawn(|| {
            s.json(
                ".",
                &["config", "sources", "set", "--biorxiv", "cell_biology"],
            )
        });
    });
    let both = s.json(".", SHOW);
    assert_eq!(both["issn"], json!(["2698-6752"]));
    assert_eq!(both["journals"].as_array().unwrap().len(), 2);
    assert_eq!(both["biorxiv"], json!(["cell biology"]));
    let remaining = unfollow("S7407053284");
    assert_eq!(remaining["issn"], both["issn"]);
    assert_eq!(remaining["journals"][0]["source_id"], "S7407061930");
    assert_eq!(remaining["shared_issn"], warned["shared_issn"]);
    assert_eq!(
        unfollow("s7407061930"),
        json!({"issn":[],"conference":[],"biorxiv":["cell biology"]})
    );
    assert_eq!(
        s.json(PROJECT, &["source", "known", "--issn", "26986752"])
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn an_offline_number_survives_removing_a_later_selection_of_the_same_journal() {
    let s = RunSandbox::new();
    let original = s.json(".", &["config", "sources", "set", "--issn", "14764687"]);
    assert_eq!(original, json!({"issn":["1476-4687"],"conference":[]}));
    let session = s.json(".", &["search", "session", "create"]);
    nature(&s, session["session_id"].as_str().unwrap());
    assert_eq!(s.json(PROJECT, SHOW), original);
    let follow = [
        "config",
        "sources",
        "follow",
        "--source-id",
        NATURE_ID,
        "--issn",
        "14764687",
        "00280836",
    ];
    let selected = s.json(".", &follow);
    assert_eq!(selected["issn"], json!(["1476-4687", "0028-0836"]));
    let unfollow = ["config", "sources", "unfollow", "--source-id", NATURE_ID];
    assert_eq!(s.json(PROJECT, &unfollow), original);
    s.json(".", &follow);
    assert_eq!(
        s.json(".", &["config", "sources", "set", "--issn"]),
        json!({"issn":[],"conference":[]})
    );
    assert_eq!(
        s.json(PROJECT, &follow)["issn"],
        json!(["1476-4687", "0028-0836"])
    );
    assert_eq!(s.json(".", &unfollow)["issn"], json!([]));
}

#[test]
fn keyword_providers_use_the_selected_number_at_submission_and_accept_only_usable_overrides() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    nature(&s, id);
    s.json(
        ".",
        &[
            "config",
            "sources",
            "follow",
            "--source-id",
            NATURE_ID,
            "--issn",
            "00280836",
        ],
    );
    s.failure(
        ".",
        &["config", "sources", "set", "--issn", "00000000"],
        "config_error",
    );
    check_keyword_scopes(&s, id, json!(["0028-0836"]));
}

fn check_keyword_scopes(s: &RunSandbox, id: &str, defaults: serde_json::Value) {
    network::cool_services(s, std::time::Duration::from_secs(3600));
    let mut history = vec![];
    for provider in ["openalex", "europe-pmc", "pubmed"] {
        let base = [
            "search",
            "keyword",
            id,
            "--provider",
            provider,
            "--scope",
            "journal",
            "--search",
            "cancer",
        ];
        s.failure(
            ".",
            &[&base[..], &["--issn", "0000-0000"]].concat(),
            "invalid_query",
        );
        for (extra, expected) in [
            (&[][..], defaults.clone()),
            (&["--issn", "14764687"], json!(["1476-4687"])),
            (&["--issn"], json!([])),
        ] {
            let args = [&base[..], extra].concat();
            let outcome = if extra.len() == 1 {
                let empty = s.json(".", &args);
                assert_eq!(empty["empty_scope"], true);
                empty
            } else {
                s.failure(".", &args, "search_failed")
            };
            history.push((outcome, expected, extra.is_empty()));
        }
    }
    s.json(
        PROJECT,
        &["config", "sources", "unfollow", "--source-id", NATURE_ID],
    );
    for (outcome, expected, omitted) in history {
        let detail = s.json(
            PROJECT,
            &["search", "show", outcome["search_id"].as_str().unwrap()],
        );
        assert_eq!(detail["query"]["issn"].is_null(), omitted);
        assert_eq!(detail["effective_scope"]["issn"], expected);
        if expected == json!([]) {
            assert_eq!(detail["groups"], json!([]));
        } else {
            assert_eq!(
                detail["first_problem"],
                json!({"transport":"service_limit"})
            );
        }
    }
}

#[test]
fn journal_id_scope_uses_only_followed_journals_and_survives_unfollow() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    nature(&s, id);
    observe_source(
        &s,
        id,
        json!({"id":"https://openalex.org/S100000117","type":"journal",
        "display_name":"Progress in Psychobiology and Physiological Psychology","issn":null,"issn_l":null}),
    );
    s.json(
        ".",
        &[
            "config",
            "sources",
            "set",
            "--conference",
            "S104011845",
            "--issn",
            "0036-8075",
        ],
    );
    let follow = ["config", "sources", "follow", "--source-id"];
    s.json(".", &[&follow[..], &["S100000117"]].concat());
    let base = [
        "search",
        "keyword",
        id,
        "--provider",
        "openalex",
        "--scope",
        "journal",
        "--source-id",
    ];
    for invalid in [NATURE_ID, "S104011845", "S0001"] {
        s.failure(
            ".",
            &[&base[..], &["S100000117", invalid]].concat(),
            "invalid_query",
        );
    }
    assert_eq!(
        s.json(".", &["search", "history", id])
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(!s.path(".ai4ld/exec.sock").exists());
    s.json(
        ".",
        &[&follow[..], &[NATURE_ID, "--issn", "00280836"]].concat(),
    );
    network::cool_services(&s, std::time::Duration::from_secs(3600));
    let raw = ["https://openalex.org/s100000117", NATURE_ID, "S100000117"];
    let query = [&base[..], &raw].concat();
    let result = s.failure(".", &query, "search_failed");
    s.json(
        PROJECT,
        &["config", "sources", "unfollow", "--source-id", NATURE_ID],
    );
    s.failure(PROJECT, &query, "invalid_query");
    let saved = s.json(
        PROJECT,
        &["search", "show", result["search_id"].as_str().unwrap()],
    );
    assert_eq!(saved["first_problem"], json!({"transport":"service_limit"}));
    assert_eq!(saved["query"]["source_id"], json!(raw));
    assert_eq!(
        saved["effective_scope"],
        json!({"scope":"journal","source_id":["S100000117",NATURE_ID]})
    );
    assert_eq!(
        saved["groups"][0]["filter"],
        "primary_location.source.id:S100000117|S137773608,primary_location.source.type:journal,primary_location.version:!submittedVersion,type:!preprint|paratext"
    );
}

#[test]
fn journal_id_scope_rechecks_conflicting_source_types_before_recording() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    nature(&s, id);
    s.json(
        ".",
        &[
            "config",
            "sources",
            "follow",
            "--source-id",
            NATURE_ID,
            "--issn",
            "00280836",
        ],
    );
    observe_source(
        &s,
        id,
        json!({"id":NATURE_ID,"type":"conference","display_name":"Conflict","issn":null}),
    );
    nature(&s, id);
    let before = s.json(".", &["search", "history", id]);
    network::cool_services(&s, std::time::Duration::from_secs(3600));
    for command in ["keyword", "count", "group"] {
        let mut args = vec![
            "search",
            command,
            id,
            "--provider",
            "openalex",
            "--scope",
            "journal",
            "--source-id",
            NATURE_ID,
        ];
        if command == "group" {
            args.extend(["--group-by", "publication_year"]);
        }
        s.expect_exit(".", &[&args[..], &["--issn"]].concat(), 2);
        s.failure(".", &args, "invalid_query");
    }
    assert_eq!(s.json(PROJECT, &["search", "history", id]), before);
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn offline_journal_discovery_continues_through_terms_aggregates_and_selection() {
    use ai4ld_core::provider::{delayed_sample, registry_sample};
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let execute = |query, body: serde_json::Value| {
        delayed_sample(
            &app,
            id.parse().unwrap(),
            serde_json::from_value(query).unwrap(),
            body.to_string().as_bytes(),
            || {},
        )
        .unwrap()
        .search_id
        .to_string()
    };
    let unnumbered = json!({"id":"https://openalex.org/S100000117","type":"journal",
        "display_name":"Progress in Psychobiology and Physiological Psychology","issn":null,"issn_l":null});
    let nature = json!({"id":"https://openalex.org/S137773608","type":"journal",
        "display_name":"Nature","issn_l":"0028-0836","issn":["0028-0836","1476-4687"]});
    let lookup = |source: &serde_json::Value| {
        execute(
            json!({"kind":"source_lookup","target":{"id":source["id"]},"limit":25}),
            source.clone(),
        )
    };
    let first = lookup(&unnumbered);
    let second = lookup(&nature);
    let sources = |search: &str| s.json(PROJECT, &["search", "sources", search]);
    let source = sources(&first);
    let sid = source[0]["id"].as_str().unwrap();
    assert_eq!(sid, "S100000117");
    assert_eq!(source[0]["issns"], json!([]));
    s.json(".", &["config", "sources", "follow", "--source-id", sid]);
    s.json(
        ".",
        &[
            "config",
            "sources",
            "follow",
            "--source-id",
            NATURE_ID,
            "--issn",
            "0028-0836",
        ],
    );
    let term = execute(
        json!({"kind":"concept","vocabulary":"keyword","target":{"prefix":"machine lear"}}),
        json!({"meta":{"count":1,"page":1,"per_page":10},"results":[
            {"id":"https://openalex.org/keywords/machine-learning","display_name":"machine learning","entity_type":"keyword"}
        ]}),
    );
    let terms = s.json(PROJECT, &["search", "terms", &term]);
    let mut query = json!({"scope":"journal","source_id":[sid,NATURE_ID],
        "keyword_id":[terms[0]["id"]],"search_exact":"learn*","from":"2015-01-01","to":"2015-12-31"});
    query["kind"] = json!("openalex_count");
    let count = execute(
        query.clone(),
        json!({"meta":{"count":2,"per_page":1},"results":[{"id":"https://openalex.org/W1"}]}),
    );
    query["kind"] = json!("openalex_group");
    let mut grouped = query.clone();
    grouped["group_by"] = json!(["publication_year"]);
    let group = execute(
        grouped,
        json!({"meta":{"count":2,"groups_count":1,"per_page":25},
        "group_by":[{"key":"2015","key_display_name":"2015","count":2}]}),
    );
    assert_eq!(s.json(".", &["search", "candidates", id]), json!([]));
    // The Nature bibliography follows PMID 26017442. Work IDs and the
    // unnumbered journal article are controlled examples.
    let article = |work_id: &str, doi: &str, title: &str, source: serde_json::Value| {
        let location = json!({"id":format!("doi:{doi}"),"doi":doi,"version":"publishedVersion","source":source});
        json!({"id":work_id,"title":title,"doi":doi,"type":"article","publication_date":"2015-05-28",
            "primary_location":location,"locations":[location],"locations_count":1,
            "keywords":[{"id":"https://openalex.org/keywords/machine-learning","display_name":"machine learning","score":0.95}]})
    };
    let synthetic = article("W1", "10.1234/learning", "Learning", unnumbered);
    let paper = article("W2", "10.1038/nature14539", "Deep learning", nature);
    query["kind"] = json!("openalex_keyword");
    query["sort"] = json!("publication_date:desc");
    let keyword = execute(
        query,
        json!({"meta":{"count":2},"results":[synthetic,paper]}),
    );
    let hits = s.json(".", &["search", "results", &keyword]);
    assert_eq!(hits[0]["doi"], "10.1234/learning");
    assert_eq!(hits[1]["doi"], "10.1038/nature14539");
    let a = hits[0]["candidate_id"].as_str().unwrap();
    let b = hits[1]["candidate_id"].as_str().unwrap();
    registry_sample(&app, None);
    assert_eq!(
        s.json(".", &["source", "lookup", "--source-id", "S11"])["status"],
        "confirmed"
    );
    block_services(&s);
    let selected = s.json(PROJECT, &["search", "select", id, a, b]);
    assert_eq!(selected.as_array().unwrap().len(), 2);
    for item in selected.as_array().unwrap() {
        assert_eq!(item["delivery"], "accepted");
        let cid = item["completion_id"].as_str().unwrap();
        assert_cooled_completion(&s.json(".", &["completion", "wait", cid]));
    }
    for source in [sid, NATURE_ID] {
        s.json(
            ".",
            &["config", "sources", "unfollow", "--source-id", source],
        );
    }
    s.wait_for_exit();
    let history = s.json(PROJECT, &["search", "history", id]);
    let searches = history.as_array().unwrap();
    assert_eq!(
        searches
            .iter()
            .map(|item| item["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "source_lookup",
            "source_lookup",
            "concept",
            "count",
            "group",
            "keyword"
        ]
    );
    assert_eq!(sources(&first), source);
    assert_eq!(sources(&second)[0]["name"], "Nature");
    assert_eq!(s.json(PROJECT, &["search", "terms", &term]), terms);
    let filter = "primary_location.source.id:S100000117|S137773608,primary_location.source.type:journal,primary_location.version:!submittedVersion,type:!preprint|paratext,from_publication_date:2015-01-01,to_publication_date:2015-12-31,keywords.id:machine-learning";
    for (command, search) in [
        ("counts", &count),
        ("group-pages", &group),
        ("results", &keyword),
    ] {
        let saved = s.json(PROJECT, &["search", "show", search]);
        assert_eq!(saved["state"], "completed");
        assert_eq!(
            saved["effective_scope"],
            json!({"scope":"journal","source_id":[sid,NATURE_ID]})
        );
        assert_eq!(saved["query"]["search_exact"], "learn*");
        if command == "results" {
            assert_eq!(saved["groups"][0]["filter"], filter);
            assert_eq!(saved["query"]["sort"], "publication_date:desc");
        } else {
            let part = &s.json(PROJECT, &["search", command, search])[0];
            assert_eq!(part["work_count"], 2);
            assert_eq!(part["params"]["filter"], filter);
            assert_eq!(part["params"]["search.exact"], "learn*");
        }
    }
    let groups = s.json(PROJECT, &["search", "groups", &group]);
    assert_eq!(groups[0]["key"], "2015");
    assert_eq!(groups[0]["count"], 2);
    for (index, source) in [sid, NATURE_ID].into_iter().enumerate() {
        let hit = &hits[index];
        let result = s.json(
            PROJECT,
            &["search", "result", hit["result_id"].as_str().unwrap()],
        );
        assert_eq!(
            result["evidence"]["discovery"]["openalex"]["keywords"][0]["score"],
            0.95
        );
        let stored = s.json(".", &["library", "show", hit["doi"].as_str().unwrap()]);
        assert_eq!(stored["paper_id"], selected[index]["paper_id"]);
        assert_eq!(
            stored["bibliography"]["source_attribution"]["source_id"],
            source
        );
    }
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn offline_follow_uses_verified_numbers_even_when_a_later_observation_omits_them() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let science = "S3880285";
    observe_source(
        &s,
        id,
        json!({"id":"https://openalex.org/S3880285","type":"journal","display_name":"Science","issn_l":"0036-8075","issn":["0036-8075","0193-4511","1095-9203"]}),
    );
    observe_source(
        &s,
        id,
        json!({"id":"https://openalex.org/S3880285","type":"journal","display_name":"Science","issn_l":null,"issn":null}),
    );
    let follow = ["config", "sources", "follow", "--source-id", science];
    s.failure(".", &follow, "config_error");
    s.json(PROJECT, &[&follow[..], &["--issn", "10959203"]].concat());
    let done = ai4ld_core::provider::europe_pmc_keyword_sample(
        &s.path("Library/Application Support/AI4ld"),
        id.parse().unwrap(),
        false,
        || {
            s.json(
                ".",
                &["config", "sources", "unfollow", "--source-id", science],
            );
        },
    )
    .unwrap();
    assert_eq!(done.valid, 1);
    let search = done.search_id.to_string();
    let detail = s.json(".", &["search", "show", &search]);
    assert_eq!(detail["effective_scope"]["issn"], json!(["1095-9203"]));
    assert_eq!(s.json(PROJECT, SHOW)["issn"], json!([]));
    let rows = s.json(PROJECT, &["search", "results", &search]);
    assert!(rows[0]["candidate_id"].is_string());
}

#[test]
fn source_preferences_are_discoverable_without_a_session_or_network() {
    let s = RunSandbox::new();
    let help = String::from_utf8(
        s.cli(".", &["config", "sources", "follow", "--help"])
            .stdout,
    )
    .unwrap();
    assert!(
        help.contains("--source-id")
            && help.contains("--paper")
            && help.contains("--issn")
            && help.contains("缺号")
            && help.contains("首次")
    );
    for (command, term) in [
        ("list", "unresolved"),
        ("sources", "当前书目"),
        ("show", "关注"),
    ] {
        let help = s.cli(PROJECT, &["library", command, "--help"]);
        assert!(
            String::from_utf8(help.stdout).unwrap().contains(term),
            "{command}"
        );
    }
    let guide = s.json(".", &["search", "guide"]);
    let lookup = guide
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "source_lookup")
        .unwrap()
        .to_string();
    for term in [
        "config sources follow",
        "--paper",
        "library sources",
        "library list --source",
        "config sources unfollow",
        "shared_issn",
        "首次",
    ] {
        assert!(lookup.contains(term), "{term}");
    }
    s.expect_exit(
        ".",
        &[
            "config",
            "sources",
            "follow",
            "--source-id",
            NATURE_ID,
            "--issn",
        ],
        2,
    );
    assert_eq!(s.json(".", &["search", "session", "list"]), json!([]));
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn source_registry_local_status_and_removal_need_no_service() {
    let s = RunSandbox::new();
    for action in ["status", "remove"] {
        let result = s.json("Research/study/main", &["source", "registry", action]);
        assert_eq!(result["state"], "not_installed");
    }
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn source_registry_transfer_uses_its_own_cooldown_without_search_history() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    network::cool_services(&s, std::time::Duration::from_secs(3600));
    for action in ["check", "install", "update"] {
        let error = s.failure(".", &["source", "registry", action], "registry_access");
        assert!(error["cause"].as_str().unwrap().contains("service_limit"));
    }
    assert_eq!(
        s.json(".", &["source", "registry", "status"])["state"],
        "not_installed"
    );
    assert_eq!(s.json(".", &["search", "history", id]), json!([]));
}

#[test]
fn interrupting_a_registry_update_reports_cancellation_and_preserves_the_installation() {
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    ai4ld_core::provider::registry_sample(&app, None);
    hold_for_cancel(&s);
    let update = child(&s, &["source", "registry", "update"]);
    run::until(|| s.path(".ai4ld/exec.sock").exists());
    assert!(
        s.command("/bin/kill", ".")
            .args(["-INT", &update.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    let result = update.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(1), "{result:?}");
    assert!(result.stdout.is_empty());
    let error: serde_json::Value = serde_json::from_slice(&result.stderr).unwrap();
    assert_eq!(error["code"], "registry_access");
    assert!(error["cause"].as_str().unwrap().contains("cancelled"));
    assert_eq!(
        s.json(".", &["source", "registry", "status"])["release"],
        "2026-10-14"
    );
}

#[test]
fn source_registry_hits_keep_competing_ids_and_release_after_removal() {
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    ai4ld_core::provider::registry_sample(&app, None);
    let project = "Research/study/main";
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let edition = "2026-10-14";
    assert_eq!(
        s.json(".", &["source", "registry", "status"])["release"],
        edition
    );
    network::cool_services(&s, std::time::Duration::from_secs(3600));
    for (flag, value, status, total) in [
        ("--name", " Former   Name ", "discovery", 1),
        ("--name", "Ｅxample STRASSE", "discovery", 2),
        ("--name", "E. S.", "discovery", 1),
        ("--source-id", "S10", "confirmed", 1),
        ("--issn", "26986752", "ambiguous", 2),
    ] {
        let result = s.json(project, &["source", "lookup", flag, value, "--limit", "1"]);
        assert_eq!(result["route"], "registry");
        assert_eq!(result["registry_release"], edition);
        assert_eq!(result["sources"][0]["registry_release"], edition);
        assert_eq!(result["status"], status);
        assert_eq!(result["total"], total);
        assert_eq!(result["limited"], total > 1);
        if flag == "--issn" {
            assert_eq!(
                result["competing_ids"],
                json!(["S7407053284", "S7407061930"])
            );
        }
    }
    assert!(!s.path(".ai4ld/exec.sock").exists());
    let saved = s.json(
        ".",
        &[
            "source",
            "lookup",
            "--issn",
            "2698-6752",
            "--limit",
            "1",
            "--session",
            id,
        ],
    );
    let search = saved["search_id"].as_str().unwrap();
    s.wait_for_exit();
    assert_eq!(
        s.json(".", &["source", "registry", "remove"])["state"],
        "removed"
    );
    let detail = s.json(project, &["search", "show", search]);
    assert_eq!(detail["source_lookup"]["status"], "ambiguous");
    assert_eq!(detail["source_lookup"]["registry_release"], edition);
    let items = s.json(project, &["search", "sources", search]);
    assert_eq!(items[1]["registry_release"], edition);
    assert_eq!(items[1]["id"], "S7407061930");
    let known = s.json(".", &["source", "known", "--issn", "26986752"]);
    assert_eq!(known[0]["registry_release"], edition);
    assert_eq!(known.as_array().unwrap().len(), 2);
    assert!(!s.path(".ai4ld/exec.sock").exists());
    let error = s.failure(
        project,
        &["source", "lookup", "--source-id", "S10"],
        "search_failed",
    );
    assert!(error["cause"].as_str().unwrap().contains("service_limit"));
}

#[test]
fn invalid_registry_is_a_local_failure_and_keeps_previous_evidence_available() {
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    ai4ld_core::provider::registry_sample(&app, None);
    let args = ["source", "lookup", "--source-id", "S10"];
    s.json(".", &args);
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    fs::write(app.join("openalex-sources.sqlite"), b"truncated").unwrap();
    s.failure(".", &["source", "registry", "status"], "invalid_registry");
    s.failure(".", &args, "invalid_registry");
    let known = s.json(".", &["source", "known", "--source-id", "S10"]);
    assert_eq!(known[0]["registry_release"], "2026-10-14");
    assert!(!s.path(".ai4ld/exec.sock").exists());
    network::cool_services(&s, std::time::Duration::from_secs(3600));
    let error = s.failure(
        ".",
        &[&args[..], &["--session", id]].concat(),
        "search_failed",
    );
    let detail = s.json(
        ".",
        &["search", "show", error["search_id"].as_str().unwrap()],
    );
    assert_eq!(detail["state"], "failed");
    assert_eq!(detail["source_lookup"]["route"], "registry");
    assert_eq!(
        detail["source_lookup"]["problems"],
        json!(["invalid_registry"])
    );
    s.json(".", &["source", "registry", "remove"]);
}

#[test]
#[ignore = "requires a rebuilt CC0 2026-10-14 database in OPENALEX_REGISTRY"]
fn rebuilt_source_registry_cli_uses_real_aliases_numbers_and_the_recorded_snapshot() {
    let s = RunSandbox::new();
    let path = std::path::PathBuf::from(std::env::var_os("OPENALEX_REGISTRY").unwrap());
    let app = s.path("Library/Application Support/AI4ld");
    ai4ld_core::provider::registry_sample(&app, Some(&path));
    network::cool_services(&s, std::time::Duration::from_secs(3600));
    let project = "Research/study/main";
    let guide = s.json(project, &["search", "guide"]);
    let source = guide
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["kind"] == "source_lookup")
        .unwrap();
    assert!(
        source["execution"]
            .as_str()
            .unwrap()
            .contains("source registry")
    );
    assert_eq!(
        s.json(".", &["source", "registry", "status"])["release"],
        "2026-10-14"
    );
    for (flag, value, expected) in [
        ("--name", "干旱区研究", "S229566"),
        ("--issn", "1476-4687", "S137773608"),
        ("--source-id", "S100000117", "S100000117"),
        ("--source-id", "S104011845", "S104011845"),
    ] {
        let result = s.json(project, &["source", "lookup", flag, value]);
        assert_eq!(result["route"], "registry");
        assert!(
            result["sources"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["id"] == expected)
        );
    }
    assert!(!s.path(".ai4ld/exec.sock").exists());
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let saved = s.json(
        ".",
        &["source", "lookup", "--issn", "2698-6752", "--session", id],
    );
    let search = saved["search_id"].as_str().unwrap();
    let missing = s.failure(
        ".",
        &[
            "source",
            "lookup",
            "--name",
            "no exact match for this source",
            "--session",
            id,
        ],
        "search_failed",
    );
    assert!(missing["cause"].as_str().unwrap().contains("service_limit"));
    s.wait_for_exit();
    s.json(".", &["source", "registry", "remove"]);
    let fallback = s.json(
        project,
        &["search", "show", missing["search_id"].as_str().unwrap()],
    );
    assert_eq!(fallback["source_lookup"]["route"], "online");
    assert_eq!(fallback["source_lookup"]["registry_release"], "2026-10-14");
    let items = s.json(project, &["search", "sources", search]);
    assert_eq!(items[0]["id"], "S7407053284");
    assert_eq!(items[1]["id"], "S7407061930");
    assert_eq!(items[1]["registry_release"], "2026-10-14");
    assert_eq!(
        s.json(".", &["source", "known", "--issn", "00280836"])[0]["name"],
        "Nature"
    );
}

#[test]
fn source_completion_reopens_known_proofs_and_refreshes_only_the_selected_number() {
    check_source_completion(None)
}

#[test]
#[ignore = "requires the rebuilt CC0 2026-10-14 database in OPENALEX_REGISTRY"]
fn rebuilt_registry_completes_both_nature_numbers_via_ipc() {
    let path = std::path::PathBuf::from(std::env::var_os("OPENALEX_REGISTRY").unwrap());
    check_source_completion(Some(&path))
}

fn check_source_completion(rebuilt: Option<&std::path::Path>) {
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let project = "Research/study/main";
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let uid = id.parse().unwrap();
    let route = if rebuilt.is_some() {
        ai4ld_core::provider::registry_sample(&app, rebuilt);
        "registry"
    } else {
        for number in ["0028-0836", "1476-4687"] {
            source_sample(&app,uid,SourceLookup {target:SourceTarget::Issn(number.into()),limit:1},
                br#"{"meta":{"count":1},"results":[{"id":"S137773608","display_name":"Nature","type":"journal","issn":["0028-0836","1476-4687"]}]}"#,
                ||{}).unwrap();
        }
        "known"
    };
    ai4ld_core::provider::crossref_sample(&app, uid);
    network::cool_services(&s, std::time::Duration::from_secs(3600));
    let before = s.json(".", &["search", "history", id]);
    let candidates = s.json(project, &["search", "candidates", id]);
    let candidate = candidates[0]["candidate_id"].as_str().unwrap();
    let selected = s.json(project, &["search", "select", id, candidate]);
    let paper = selected[0]["paper_id"].as_str().unwrap();
    assert_eq!(selected[0]["delivery"], "accepted");
    let cid = selected[0]["completion_id"].as_str().unwrap();
    let done = s.json(".", &["completion", "wait", cid]);
    assert_eq!(done["state"], "partial", "{done}");
    let mut verified = vec![];
    for a in done["attempts"].as_array().unwrap() {
        if a["target"]["purpose"] == "source" {
            assert_eq!(a["status"], "matched");
            assert_eq!(a["target"]["provider"], "openalex");
            assert_eq!(a["source_lookup"]["route"], route);
            assert_eq!(a["source_lookup"]["sources"][0]["id"], "S137773608");
            if rebuilt.is_some() {
                assert_eq!(a["source_lookup"]["registry_release"], "2026-10-14");
            }
            verified.push(a["target"]["key"]["issn"].as_str().unwrap());
        } else {
            assert_eq!(
                a["problem"],
                json!({"provider":{"transport":"service_limit"}})
            );
        }
    }
    verified.sort();
    assert_eq!(verified, ["0028-0836", "1476-4687"]);
    assert_eq!(s.json(project, &["search", "history", id]), before);
    assert!(s.json(".", &["search", "select", id, candidate])[0]["completion_id"].is_null());
    s.json(project, &["search", "session", "delete", id]);
    s.json(".", &["source", "registry", "remove"]);
    s.wait_for_exit();
    let book = &s.json(project, &["library", "show", paper])["bibliography"];
    assert_eq!(book["source_attribution"]["source_id"], "S137773608");
    assert_eq!(s.json(".", &["completion", "status", cid]), done);
    assert!(!s.path(".ai4ld/exec.sock").exists());
    let next = s.json(project, &["library", "complete", paper, "--wait"]);
    assert_cooled_completion(&next);
    assert!(
        next["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["target"]["purpose"] != "source")
    );
    for invalid in ["bogus", "2698-6752"] {
        s.failure(
            ".",
            &["library", "refresh", paper, "--source-issn", invalid],
            "invalid_query",
        );
    }
    let refresh = s.json(
        ".",
        &[
            "library",
            "refresh",
            paper,
            "--source-issn",
            "14764687",
            "--wait",
        ],
    );
    assert_cooled_completion(&refresh);
    assert_eq!(refresh["attempts"].as_array().unwrap().len(), 1);
    assert_eq!(
        refresh["attempts"][0]["target"]["key"],
        json!({"issn":"1476-4687"})
    );
    assert_eq!(
        s.json(project, &["library", "show", paper])["bibliography"],
        *book
    );
    assert!(
        s.json(project, &["search", "guide"])
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["kind"] == "source_lookup"
                && r["completion"].as_str().unwrap().contains("--source-issn"))
    );
    assert!(
        String::from_utf8_lossy(&s.cli(".", &["library", "refresh", "--help"]).stdout)
            .contains("--source-issn")
    );
}

fn follow_without_numbers(s: &RunSandbox, session: &str, id: &str, name: &str) {
    observe_source(
        s,
        session,
        json!({"id":format!("https://openalex.org/{id}"),"type":"journal","display_name":name,"issn":null,"issn_l":null}),
    );
    s.json(".", &["config", "sources", "follow", "--source-id", id]);
}

#[test]
fn id_only_follow_accepts_the_first_uncontested_numbers_and_preserves_direct_selections() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let original = s.json(
        ".",
        &[
            "config", "sources", "set", "--issn", "00368075", "14764687", "--arxiv", "cs.LG",
        ],
    );
    follow_without_numbers(&s, id, NATURE_ID, "Nature");
    nature(&s, id);
    let selected = s.json(PROJECT, SHOW);
    assert_eq!(
        selected["issn"],
        json!(["0036-8075", "1476-4687", "0028-0836"])
    );
    assert_eq!(
        selected["journals"][0]["issn"],
        json!(["0028-0836", "1476-4687"])
    );
    assert_eq!(selected["also_by_number"], json!(["1476-4687"]));
    assert_eq!(
        s.json(
            ".",
            &["config", "sources", "unfollow", "--source-id", NATURE_ID]
        ),
        original
    );
}

#[test]
fn id_only_follow_rejects_shared_incomplete_or_conflicting_evidence_and_stops_after_first_selection()
 {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let app = s.path("Library/Application Support/AI4ld");
    let zfg = "S7407061930";
    follow_without_numbers(&s, id, zfg, "Zeitschrift für Geographiedidaktik");
    follow_without_numbers(&s, id, "S11", "Another");
    let original = s.json(".", SHOW);
    let source = |numbers: &[&str]| json!({"id":"https://openalex.org/S7407061930","type":"journal","display_name":"Zeitschrift für Geographiedidaktik","issn":numbers});
    let lookup = |n: &str, count: usize, rows: serde_json::Value| {
        source_sample(
            &app,
            id.parse().unwrap(),
            SourceLookup {
                target: SourceTarget::Issn(n.into()),
                limit: 1,
            },
            json!({"meta":{"count":count},"results":rows})
                .to_string()
                .as_bytes(),
            || {},
        )
        .unwrap()
    };
    observe_source(&s, id, source(&["0000-0000"]));
    assert_eq!(s.json(PROJECT, SHOW), original);
    let shared = source(&["2698-6752"]);
    let zgd = json!({"id":"https://openalex.org/S7407053284","type":"journal","display_name":"ZGD","issn":["2698-6752"]});
    lookup("2698-6752", 2, json!([shared, zgd]));
    lookup("2698-6752", 1, json!([shared]));
    observe_source(&s, id, shared);
    assert_eq!(s.json(PROJECT, SHOW), original);
    observe_source(
        &s,
        id,
        json!({"id":"https://openalex.org/S11","type":"conference","display_name":"Another","issn":["0036-8075"]}),
    );
    observe_source(
        &s,
        id,
        json!({"id":"https://openalex.org/S11","type":"journal","display_name":"Another","issn":["0036-8075"]}),
    );
    assert_eq!(s.json(PROJECT, SHOW), original);
    let numbered = source(&["2198-4298", "2698-6752"]);
    lookup("2198-4298", 2, json!([numbered]));
    assert_eq!(s.json(PROJECT, SHOW), original);
    observe_source(&s, id, numbered.clone());
    assert_eq!(
        s.json(PROJECT, SHOW),
        original,
        "the missing ISSN result could still be a competitor"
    );
    lookup("2198-4298", 1, json!([numbered]));
    let selected = s.json(".", SHOW);
    assert_eq!(selected["journals"][0]["issn"], json!(["2198-4298"]));
    assert_eq!(selected["issn"], json!(["2198-4298"]));
    observe_source(&s, id, source(&["2198-4298", "2698-6752", "0028-0836"]));
    assert_eq!(s.json(PROJECT, SHOW), selected);
}

#[test]
fn registry_adds_only_uncontested_numbers_of_id_only_journals_and_keeps_their_provenance() {
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    follow_without_numbers(&s, id, "S7407053284", "ZGD");
    follow_without_numbers(&s, id, "S7407061930", "Zeitschrift für Geographiedidaktik");
    follow_without_numbers(&s, id, "S10", "Example Straße");
    let history = s.json(".", &["search", "history", id]);
    ai4ld_core::provider::registry_sample(&app, None);
    s.json(".", &["source", "registry", "remove"]);
    let selected = s.json(PROJECT, SHOW);
    assert_eq!(selected["issn"], json!(["2198-4298"]));
    assert_eq!(selected["journals"][0]["issn"], json!([]));
    assert_eq!(selected["journals"][1]["issn"], json!(["2198-4298"]));
    assert_eq!(selected["journals"][2]["issn"], json!([]));
    let known = s.json(".", &["source", "known", "--issn", "2198-4298"]);
    assert_eq!(known[0]["registry_release"], "2026-10-14");
    assert_eq!(known[0]["id"], "S7407061930");
    assert_eq!(s.json(".", &["search", "history", id]), history);
    observe_source(
        &s,
        id,
        json!({"id":"S10","type":"journal","display_name":"Example Straße","issn":["0036-8075"]}),
    );
    assert_eq!(s.json(PROJECT, SHOW), selected);
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn an_accepted_openalex_publication_position_supplies_the_journals_first_numbers() {
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    follow_without_numbers(&s, id, NATURE_ID, "Nature");
    nature_article(&app, id);
    network::cool_services(&s, std::time::Duration::from_secs(3600));
    let candidates = s.json(".", &["search", "candidates", id]);
    let selected = s.json(
        PROJECT,
        &[
            "search",
            "select",
            id,
            candidates[0]["candidate_id"].as_str().unwrap(),
        ],
    );
    assert!(selected[0]["paper_id"].is_string(), "{selected}");
    s.json(
        ".",
        &[
            "completion",
            "wait",
            selected[0]["completion_id"].as_str().unwrap(),
        ],
    );
    s.json(".", &["search", "session", "delete", id]);
    let source = s.json(PROJECT, &["source", "known", "--issn", "14764687"]);
    assert_eq!(source[0]["observation"]["record_id"], "W1");
    assert_eq!(
        s.json(PROJECT, SHOW)["issn"],
        json!(["0028-0836", "1476-4687"])
    );
}

fn nature_article(app: &std::path::Path, id: &str) {
    journal_article(
        app,
        id,
        "W1",
        "10.1234/a",
        json!({"type":"journal","id":"https://openalex.org/S137773608","display_name":"Nature","issn":["0028-0836","1476-4687"],"issn_l":"0028-0836"}),
    );
}

fn journal_article(
    app: &std::path::Path,
    id: &str,
    work_id: &str,
    doi: &str,
    source: serde_json::Value,
) {
    let venue =
        json!({"id":format!("doi:{doi}"),"doi":doi,"version":"publishedVersion","source":source});
    let work = json!({"id":format!("https://openalex.org/{work_id}"),"title":"Article","doi":format!("https://doi.org/{doi}"),"type":"article",
        "primary_location":venue,"locations_count":1,"locations":[venue]});
    let done = ai4ld_core::provider::delayed_sample(
        app,
        id.parse().unwrap(),
        ai4ld_core::library::search::Query::OpenAlexExact {
            work_id: vec![],
            doi: vec![doi.into()],
        },
        json!({"meta":{"count":1},"results":[work]})
            .to_string()
            .as_bytes(),
        || {},
    )
    .unwrap();
    assert_eq!(done.valid, 1);
}

#[test]
fn newly_verified_position_on_an_existing_paper_sets_the_default_without_another_select() {
    use ai4ld_core::library::{Library, Publication};
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    follow_without_numbers(&s, id, NATURE_ID, "Nature");
    Library::in_app_dir(&app)
        .admit(Publication {
            title: Some("Article"),
            doi: Some("10.1234/a"),
            ..Default::default()
        })
        .unwrap();
    nature_article(&app, id);
    assert_eq!(
        s.json(PROJECT, SHOW)["issn"],
        json!(["0028-0836", "1476-4687"])
    );
}

#[test]
fn standalone_lookup_checks_the_installed_registry_for_competing_issns() {
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    ai4ld_core::provider::registry_sample(&app, None);
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let zfg = "S7407061930";
    source_sample(&app,id.parse().unwrap(),
        SourceLookup{target:SourceTarget::Name("Zeitschrift".into()),limit:25},
        br#"{"meta":{"count":1},"results":[{"id":"S7407061930","type":"journal","display_name":"ZFG","issn":null}]}"#,||{}).unwrap();
    s.json(".", &["config", "sources", "follow", "--source-id", zfg]);
    let result = s.json(".", &["source", "lookup", "--source-id", zfg]);
    assert_eq!(result["route"], "registry");
    assert_eq!(s.json(PROJECT, SHOW)["issn"], json!(["2198-4298"]));
    assert_eq!(
        s.json(PROJECT, &["search", "history", id])
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_late_source_result_respects_unfollow_and_explicit_selection_from_another_process() {
    for change in ["unfollow", "select", "unchanged"] {
        let s = RunSandbox::new();
        let app = s.path("Library/Application Support/AI4ld");
        let session = s.json(".", &["search", "session", "create"]);
        let id = session["session_id"].as_str().unwrap();
        follow_without_numbers(&s, id, NATURE_ID, "Nature");
        observe_source(
            &s,
            id,
            json!({"id":"S123","type":"journal","display_name":"Nature","issn":["0028-0836"]}),
        );
        observe_source(
            &s,
            id,
            json!({"id":NATURE_ID,"type":"journal","display_name":"Nature","issn":["0028-0836"]}),
        );
        assert_eq!(s.json(".", SHOW)["issn"], json!([]));
        let results = json!({"meta":{"count":2},"results":[
            {"id":"S123","type":"journal","display_name":"Nature","issn":["0028-0836"]},
            {"id":NATURE_ID,"type":"journal","display_name":"Nature","issn":["0028-0836","1476-4687"]}]});
        source_sample(
            &app,
            id.parse().unwrap(),
            SourceLookup {
                target: SourceTarget::Name("Nature".into()),
                limit: 25,
            },
            results.to_string().as_bytes(),
            || {
                s.json(
                    PROJECT,
                    &[
                        "config",
                        "sources",
                        "set",
                        "--conference",
                        "S42",
                        "--arxiv",
                        "cs.CL",
                        "--biorxiv",
                        "cell_biology",
                        "--issn",
                        "0036-8075",
                    ],
                );
                match change {
                    "unfollow" => {
                        s.json(
                            ".",
                            &["config", "sources", "unfollow", "--source-id", NATURE_ID],
                        );
                    }
                    "select" => {
                        s.json(
                            ".",
                            &[
                                "config",
                                "sources",
                                "follow",
                                "--source-id",
                                NATURE_ID,
                                "--issn",
                                "0028-0836",
                            ],
                        );
                    }
                    _ => (),
                }
            },
        )
        .unwrap();
        let saved = s.json(PROJECT, SHOW);
        assert_eq!(saved["conference"], json!(["S42"]));
        assert_eq!(saved["arxiv"], json!(["cs.CL"]));
        assert_eq!(saved["biorxiv"], json!(["cell biology"]));
        match change {
            "unfollow" => {
                assert!(saved.get("journals").is_none());
                assert_eq!(saved["issn"], json!(["0036-8075"]));
            }
            "select" => assert_eq!(saved["issn"], json!(["0036-8075", "0028-0836"])),
            _ => assert_eq!(saved["issn"], json!(["0036-8075", "1476-4687"])),
        }
    }
}

#[test]
#[ignore = "requires a rebuilt CC0 2026-10-14 database in OPENALEX_REGISTRY"]
fn rebuilt_registry_update_supplies_three_providers_without_rewriting_earlier_searches() {
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let path = std::path::PathBuf::from(std::env::var_os("OPENALEX_REGISTRY").unwrap());
    ai4ld_core::provider::previous_registry_sample(&app);
    assert_eq!(
        s.json(PROJECT, &["source", "registry", "status"])["release"],
        "2026-10-13"
    );
    follow_without_numbers(&s, id, NATURE_ID, "Nature");
    s.json(".", &["config", "sources", "set", "--issn", "1095-9203"]);
    let old =
        ai4ld_core::provider::europe_pmc_keyword_sample(&app, id.parse().unwrap(), false, || {})
            .unwrap();
    let search = old.search_id.to_string();
    let before = s.json(".", &["search", "show", &search]);
    let rows = s.json(".", &["search", "results", &search]);
    assert!(before["query"]["issn"].is_null());
    assert_eq!(before["effective_scope"]["issn"], json!(["1095-9203"]));
    assert!(rows[0]["candidate_id"].is_string());
    s.json(".", &["config", "sources", "set", "--issn"]);
    assert_eq!(s.json(PROJECT, SHOW)["issn"], json!([]));
    ai4ld_core::provider::registry_sample(&app, Some(&path));
    let defaults = json!(["0028-0836", "1476-4687"]);
    assert_eq!(s.json(PROJECT, SHOW)["issn"], defaults);
    assert_eq!(
        s.json(PROJECT, &["source", "known", "--issn", "0028-0836"])[0]["registry_release"],
        "2026-10-14"
    );
    check_keyword_scopes(&s, id, defaults);
    s.wait_for_exit();
    assert_eq!(s.json(PROJECT, &["search", "show", &search]), before);
    assert_eq!(s.json(PROJECT, &["search", "results", &search]), rows);
}

#[test]
fn core_admission_and_targeted_supplement_apply_verified_journal_positions() {
    use ai4ld_core::library::{Admission, Library, Publication};
    for mode in ["admit", "complete", "admit_with_completion"] {
        let s = RunSandbox::new();
        let app = s.path("Library/Application Support/AI4ld");
        let session = s.json(".", &["search", "session", "create"]);
        let id = session["session_id"].as_str().unwrap();
        follow_without_numbers(&s, id, NATURE_ID, "Nature");
        nature_article(&app, id);
        let lib = Library::in_app_dir(&app);
        let candidate = lib
            .candidates(id.parse().unwrap(), Default::default())
            .unwrap()
            .remove(0);
        let evidence = lib
            .search_result(candidate.latest_result)
            .unwrap()
            .evidence
            .unwrap();
        evidence.with_publication(|record| match mode {
            "admit" => {
                lib.admit(record).unwrap();
            }
            "complete" => {
                let Admission::Created(paper) = lib
                    .admit(Publication {
                        title: Some("Article"),
                        doi: Some("10.1234/a"),
                        ..Default::default()
                    })
                    .unwrap()
                else {
                    panic!("missing Paper")
                };
                lib.complete(paper.paper_id, record).unwrap();
            }
            _ => {
                lib.admit_with_completion(record).unwrap();
            }
        });
        assert_eq!(
            s.json(PROJECT, SHOW)["issn"],
            json!(["0028-0836", "1476-4687"]),
            "{mode}"
        );
    }
}

#[test]
fn library_counts_a_multi_number_journal_once_per_current_paper() {
    use ai4ld_core::library::{Library, Publication};
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let lib = Library::in_app_dir(&app);
    assert_eq!(s.json(".", &["library", "sources"]), json!([]));
    let session = lib.create_session(None).unwrap().session_id.to_string();
    lib.admit(Publication {
        title: Some("Article"),
        doi: Some("10.1234/a"),
        ..Default::default()
    })
    .unwrap();
    nature_article(&app, &session);
    lib.admit(Publication {
        title: Some("Online"),
        doi: Some("10.1234/online"),
        ..Default::default()
    })
    .unwrap();
    journal_article(
        &app,
        &session,
        "W2",
        "10.1234/online",
        json!({
            "id":NATURE_ID, "type":"journal", "display_name":"Nature", "issn":["1476-4687"]
        }),
    );
    let counts = s.json(PROJECT, &["library", "sources"]);
    assert_eq!(
        counts,
        json!([{"source":NATURE_ID,"name":"Nature","count":2}])
    );
    assert_eq!(
        s.json(".", &["library", "list", "--source", NATURE_ID]),
        s.json(PROJECT, &["library", "list"])
    );
    assert_eq!(s.json(".", SHOW)["issn"], json!([]));
    let show = ["library", "show", "10.1234/a"];
    s.json(
        ".",
        &["config", "sources", "set", "--conference", NATURE_ID],
    );
    let original = s.json(".", &show);
    assert_eq!(original["source_scopes"][0]["followed"], false);
    let history = s.json(".", &["search", "history", &session]);
    s.json(
        PROJECT,
        &[
            "config",
            "sources",
            "follow",
            "--source-id",
            NATURE_ID,
            "--issn",
            "0028-0836",
        ],
    );
    let detail = s.json(".", &show);
    let online = s.json(PROJECT, &["library", "show", "10.1234/online"]);
    assert_eq!(online["source_scopes"][0]["followed"], true);
    assert_eq!(
        online["source_scopes"][0]["observed_issn"],
        json!(["1476-4687"])
    );
    assert_eq!(
        online["source_scopes"][0]["selected_issn"],
        json!(["0028-0836"])
    );
    assert_eq!(online["source_scopes"][0]["default_issn"], json!([]));
    assert_eq!(
        detail["source_scopes"],
        json!([{
            "version":{"doi":"10.1234/a"}, "source":NATURE_ID, "followed":true,
            "observed_issn":["0028-0836","1476-4687"], "selected_issn":["0028-0836"], "default_issn":["0028-0836"]
        }])
    );
    s.json(
        ".",
        &["config", "sources", "unfollow", "--source-id", NATURE_ID],
    );
    assert_eq!(s.json(PROJECT, &show), original);
    assert_eq!(s.json(".", &["library", "sources"]), counts);
    assert_eq!(s.json(PROJECT, &["search", "history", &session]), history);
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn library_lists_shared_number_owners_separately_and_leaves_the_number_alone_unresolved() {
    use ai4ld_core::library::{Library, Metadata, Observation, Publication, PublicationType};
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let lib = Library::in_app_dir(&app);
    let session = lib.create_session(None).unwrap().session_id;
    for (work, doi, source, title) in [
        ("W1", "10.1234/a", "S7407053284", "ZGD"),
        (
            "W2",
            "10.1234/b",
            "S7407061930",
            "Zeitschrift für Geographiedidaktik",
        ),
    ] {
        lib.admit(Publication {
            title: Some(title),
            doi: Some(doi),
            ..Default::default()
        })
        .unwrap();
        journal_article(
            &app,
            &session.to_string(),
            work,
            doi,
            json!({
                "type":"journal","id":source,"display_name":title,"issn":["2698-6752"]
            }),
        );
    }
    lib.admit(Publication {
        title: Some("Only the number"),
        doi: Some("10.1234/c"),
        source: Some(&Observation {
            provider: "crossref".into(),
            record_id: "10.1234/c".into(),
            observed_at: 1,
        }),
        metadata: Metadata {
            publication_type: Some(PublicationType::Journal),
            issns: &["2698-6752"],
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    lib.delete_session(session).unwrap();
    let counts = s.json(PROJECT, &["library", "sources"]);
    assert_eq!(
        counts,
        json!([
            {"source":"S7407053284","count":1,"name":"ZGD"},
            {"source":"S7407061930","count":1,"name":"Zeitschrift für Geographiedidaktik"},
            {"source":"unresolved","count":1,"name":null}
        ])
    );
    for (key, doi) in [
        ("S7407053284", "10.1234/a"),
        ("s7407061930", "10.1234/b"),
        ("unresolved", "10.1234/c"),
    ] {
        let papers = s.json(".", &["-C", PROJECT, "library", "list", "--source", key]);
        assert_eq!(papers.as_array().unwrap().len(), 1);
        assert_eq!(papers[0]["primary_identity"]["doi"], doi);
    }
    assert_eq!(
        s.json(".", &["library", "list", "--source", "S137773608"]),
        json!([])
    );
    s.failure(
        ".",
        &["library", "list", "--source", "2698-6752"],
        "invalid_query",
    );
    let follow = ["config", "sources", "follow", "--paper"];
    for bad in [
        &["10.1234/c", "--issn", "2698-6752"][..],
        &["10.1234/a", "--issn", "0028-0836"],
        &["10.1234/a"],
    ] {
        s.failure(".", &[&follow[..], bad].concat(), "config_error");
    }
    s.failure(
        ".",
        &[&follow[..], &["10.1234/missing"]].concat(),
        "paper_not_found",
    );
    s.expect_exit(
        ".",
        &[&follow[..], &["10.1234/a", "--source-id", "S7407053284"]].concat(),
        2,
    );
    let selected = s.json(
        PROJECT,
        &[&follow[..], &["10.1234/a", "--issn", "26986752"]].concat(),
    );
    assert_eq!(
        selected["shared_issn"][0]["source_ids"],
        json!(["S7407053284", "S7407061930"])
    );
    for (doi, is_owner) in [
        ("10.1234/a", true),
        ("10.1234/b", false),
        ("10.1234/c", false),
    ] {
        let detail = s.json(".", &["library", "show", doi]);
        let scope = &detail["source_scopes"][0];
        assert_eq!(scope["followed"], is_owner);
        assert_eq!(scope["default_issn"], json!(["2698-6752"]));
        assert_eq!(
            scope["selected_issn"],
            if is_owner {
                json!(["2698-6752"])
            } else {
                json!([])
            }
        );
    }
    assert_eq!(s.json(".", &["library", "sources"]), counts);
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn following_after_id_lookup_reports_registry_competitors_even_after_removal() {
    let s = RunSandbox::new();
    ai4ld_core::provider::registry_sample(&s.path("Library/Application Support/AI4ld"), None);
    let id = "S7407053284";
    let by_id = s.json(".", &["source", "lookup", "--source-id", id]);
    assert_eq!(by_id["sources"].as_array().unwrap().len(), 1);
    let selected = s.json(
        ".",
        &[
            "config",
            "sources",
            "follow",
            "--source-id",
            id,
            "--issn",
            "2698-6752",
        ],
    );
    assert_eq!(
        selected["shared_issn"][0]["source_ids"],
        json!([id, "S7407061930"])
    );
    s.json(".", &["source", "registry", "remove"]);
    assert_eq!(s.json(PROJECT, SHOW), selected);
}

#[test]
fn local_source_receipt_survives_broken_preferences_with_a_warning() {
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    ai4ld_core::provider::registry_sample(&app, None);
    std::fs::write(app.join("config.toml"), "[broken\n").unwrap();
    let output = s.expect_exit(".", &["source", "lookup", "--source-id", "S7407053284"], 0);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let diagnostic: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(report["status"], "confirmed");
    assert_eq!(report["sources"][0]["id"], "S7407053284");
    assert_eq!(diagnostic["level"], "warning");
    assert_eq!(diagnostic["code"], "config_error");
    assert_eq!(
        s.json(PROJECT, &["source", "known", "--source-id", "S7407053284"])[0]["name"],
        "ZGD"
    );
}

#[test]
fn a_recorded_source_lookup_keeps_its_warning_across_ipc_and_reopen() {
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    ai4ld_core::provider::registry_sample(&app, None);
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    std::fs::write(app.join("config.toml"), "[broken\n").unwrap();
    let output = s.cli(
        ".",
        &[
            "source",
            "lookup",
            "--source-id",
            "S7407053284",
            "--session",
            id,
        ],
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let diagnostic: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(report["state"], "completed");
    assert_eq!(diagnostic["level"], "warning");
    assert_eq!(diagnostic["code"], "config_error");
    let search = report["search_id"].as_str().unwrap();
    let saved = s.json(PROJECT, &["search", "show", search]);
    assert_eq!(saved["preference_warning"]["kind"], "config");
    let waited = s.cli(PROJECT, &["search", "wait", search]);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&waited.stderr).unwrap(),
        diagnostic
    );
    assert!(!saved.to_string().contains("[broken"));
    assert_eq!(
        s.json(PROJECT, &["search", "sources", search])[0]["name"],
        "ZGD"
    );
}

fn source_check_paper(s: &RunSandbox) -> (ai4ld_core::library::Library, String) {
    use ai4ld_core::library::{Library, Metadata, Observation, Publication, PublicationType};
    let app = s.path("Library/Application Support/AI4ld");
    ai4ld_core::provider::registry_sample(&app, None);
    let lib = Library::in_app_dir(&app);
    lib.admit(Publication {
        title: Some("Article"),
        wos: Some("WOS:1"),
        source: Some(&Observation {
            provider: "crossref".into(),
            record_id: "10.1234/a".into(),
            observed_at: 1,
        }),
        metadata: Metadata {
            publication_type: Some(PublicationType::Journal),
            issns: &["2198-4298"],
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    let id = lib.get("WOS:1").unwrap().paper_id.to_string();
    (lib, id)
}

#[test]
fn completed_source_check_reports_preference_failure_without_losing_coverage() {
    let s = RunSandbox::new();
    let (lib, id) = source_check_paper(&s);
    let app = s.path("Library/Application Support/AI4ld");
    std::fs::write(app.join("config.toml"), "[broken").unwrap();
    let output = s.cli(".", &["library", "complete", &id, "--wait"]);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["state"], "completed");
    assert_eq!(report["preference_warning"]["kind"], "config");
    let diagnostic: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(diagnostic["level"], "warning");
    assert_eq!(diagnostic["code"], "config_error");
    assert_eq!(diagnostic["completion_id"], report["completion_id"]);
    assert_eq!(lib.get("WOS:1").unwrap().bibliography.coverage.len(), 1);
}

fn assert_completion_warning(
    s: &RunSandbox,
    output: &std::process::Output,
    first: &serde_json::Value,
) {
    let id = first["completion_id"].as_str().unwrap();
    assert_eq!(first["preference_warning"]["kind"], "config");
    let warning: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(warning["level"], "warning");
    assert_eq!(warning["code"], "config_error");
    assert_eq!(warning["completion_id"], id);
    assert!(!first.to_string().contains("[broken"));
    assert!(!warning.to_string().contains("[broken"));
    let waited = s.cli(PROJECT, &["completion", "wait", id]);
    assert_eq!(waited.stdout, output.stdout);
    assert_eq!(waited.stderr, output.stderr);
    assert_eq!(s.json(PROJECT, &["completion", "status", id]), *first);
}

#[test]
fn failed_completion_settlement_keeps_the_warning_and_committed_source_check() {
    let s = RunSandbox::new();
    let (lib, paper) = source_check_paper(&s);
    let app = s.path("Library/Application Support/AI4ld");
    fs::write(app.join("config.toml"), "[broken").unwrap();
    let trigger = s
        .command("/usr/bin/sqlite3", ".")
        .arg(app.join("library.sqlite"))
        .arg(
            "CREATE TRIGGER reject_settlement BEFORE UPDATE ON completions
             WHEN json_extract(NEW.summary,'$.state') = 'completed'
              AND json_extract(NEW.summary,'$.preference_warning.kind') = 'config'
             BEGIN SELECT RAISE(ABORT, 'injected settlement failure'); END;",
        )
        .output()
        .unwrap();
    assert!(trigger.status.success(), "{trigger:?}");

    let output = s.cli(".", &["library", "complete", &paper, "--wait"]);
    let first: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(first["state"], "partial");
    assert!(
        first["execution_problem"]["local_failure"]
            .as_str()
            .unwrap()
            .contains("injected settlement failure")
    );
    assert_eq!(first["attempts"][0]["status"], "matched");
    assert_eq!(lib.get("WOS:1").unwrap().bibliography.coverage.len(), 1);
    assert_completion_warning(&s, &output, &first);
}

fn lock_journal_preferences(s: &RunSandbox) -> fs::File {
    let config = s.path("Library/Application Support/AI4ld/config.toml");
    fs::write(
        &config,
        "[[sources.journals]]\nsource_id='S7407061930'\nname='ZfG'\nissn=[]\n",
    )
    .unwrap();
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(config.with_added_extension("lock"))
        .unwrap();
    lock.lock().unwrap();
    lock
}

fn committed_source_check(s: &RunSandbox, paper: &str) -> serde_json::Value {
    let history = || s.json(PROJECT, &["completion", "history", paper]);
    run::until(|| history()[0]["attempts"][0]["status"] == "matched");
    history()[0].clone()
}

#[test]
fn complete_wait_includes_the_warning_from_the_last_source_check() {
    let s = RunSandbox::new();
    let (lib, paper) = source_check_paper(&s);
    let lock = lock_journal_preferences(&s);
    let mut client = child(&s, &["library", "complete", &paper, "--wait"]);
    let pending = committed_source_check(&s, &paper);
    let id = pending["completion_id"].as_str().unwrap();
    assert_eq!(pending["state"], "running");
    assert!(pending["finished_at_ms"].is_null());
    assert!(client.try_wait().unwrap().is_none());
    assert_eq!(lib.get("WOS:1").unwrap().bibliography.coverage.len(), 1);
    // An independent writer can commit while the executor waits for config.
    s.json(PROJECT, &["search", "session", "create"]);
    fs::write(
        s.path("Library/Application Support/AI4ld/config.toml"),
        "[broken",
    )
    .unwrap();
    drop(lock);

    let output = client.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let first: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(first["state"], "completed");
    assert_eq!(first["attempts"], pending["attempts"]);
    assert_eq!(first["completion_id"], id);
    assert_completion_warning(&s, &output, &first);
    assert_eq!(lib.get("WOS:1").unwrap().bibliography.coverage.len(), 1);
}

#[test]
fn source_search_publishes_its_result_before_settling_journal_preferences() {
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    ai4ld_core::provider::registry_sample(&app, None);
    let session = s.json(".", &["search", "session", "create"]);
    let lock = lock_journal_preferences(&s);
    let submitted = s.json(
        ".",
        &[
            "source",
            "lookup",
            "--source-id",
            "S7407061930",
            "--session",
            session["session_id"].as_str().unwrap(),
            "--background",
        ],
    );
    let id = submitted["search_id"].as_str().unwrap();
    run::until(|| s.json(PROJECT, &["search", "sources", id])[0]["id"] == "S7407061930");
    let pending = s.json(PROJECT, &["search", "status", id]);
    assert_eq!(pending["state"], "running");
    assert!(pending["finished_at_ms"].is_null());
    fs::write(app.join("config.toml"), "[broken").unwrap();
    drop(lock);
    let output = s.cli(PROJECT, &["search", "wait", id]);
    let saved: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let warning: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(saved["state"], "completed");
    assert_eq!(saved["preference_warning"]["kind"], "config");
    assert_eq!(warning["code"], "config_error");
    assert_eq!(warning["search_id"], id);
    assert_eq!(s.json(".", &["search", "status", id]), saved);
}

#[test]
fn refresh_waits_for_successful_journal_selection_without_a_warning() {
    let s = RunSandbox::new();
    let (_, paper) = source_check_paper(&s);
    let lock = lock_journal_preferences(&s);
    let client = child(
        &s,
        &[
            "library",
            "refresh",
            &paper,
            "--source-issn",
            "2198-4298",
            "--wait",
        ],
    );
    let pending = committed_source_check(&s, &paper);
    assert_eq!(pending["state"], "running");
    drop(lock);
    let output = client.wait_with_output().unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    let first: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(first["state"], "completed");
    assert!(first["preference_warning"].is_null());
    let id = pending["completion_id"].as_str().unwrap();
    assert_eq!(s.json(PROJECT, &["completion", "wait", id]), first);
    assert_eq!(s.json(PROJECT, SHOW)["issn"], json!(["2198-4298"]));
}

#[test]
fn lost_executor_preserves_the_completed_source_check_without_replaying_selection() {
    let s = RunSandbox::new();
    let (lib, paper) = source_check_paper(&s);
    let lock = lock_journal_preferences(&s);
    let mut executor = service(&s);
    let mut client = child(&s, &["library", "complete", &paper, "--wait"]);
    let pending = committed_source_check(&s, &paper);
    let id = pending["completion_id"].as_str().unwrap();
    executor.kill().unwrap();
    executor.wait().unwrap();
    let mut successor = service(&s);
    run::until(|| client.try_wait().unwrap().is_some());
    let output = client.wait_with_output().unwrap();
    drop(lock);
    assert!(successor.wait().unwrap().success());
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    let lost: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(lost["state"], "partial");
    assert_eq!(lost["execution_problem"], "executor_lost");
    assert!(lost["finished_at_ms"].is_null());
    assert_eq!(lost["attempts"], pending["attempts"]);
    assert_eq!(lib.get("WOS:1").unwrap().bibliography.coverage.len(), 1);
    assert_eq!(s.json(PROJECT, &["completion", "wait", id]), lost);
    assert_eq!(
        s.json(PROJECT, &["completion", "history", &paper]),
        json!([lost])
    );
    assert_eq!(s.json(PROJECT, SHOW)["issn"], json!([]));
}

#[test]
fn shared_number_offers_distinct_services_until_the_record_identifies_its_journal() {
    use ai4ld_core::library::{Library, Metadata, Observation, Publication, PublicationType};
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let lib = Library::in_app_dir(&app);
    let session = lib.create_session(None).unwrap().session_id.to_string();
    let doi = "10.1234/shared";
    lib.admit(Publication {
        title: Some("Shared"),
        doi: Some(doi),
        source: Some(&Observation {
            provider: "crossref".into(),
            record_id: doi.into(),
            observed_at: 1,
        }),
        metadata: Metadata {
            publication_type: Some(PublicationType::Journal),
            issns: &["2698-6752"],
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    let resolve = || s.json(PROJECT, &["access", "resolve", doi])[0].clone();
    assert_eq!(resolve()["service_ids"], json!([]));
    let left = "S7407053284";
    let right = "S7407061930";
    for id in [left, right] {
        observe_source(
            &s,
            &session,
            json!({"id":id,"display_name":"ZGD","type":"journal","issn":["2698-6752"]}),
        );
    }
    let paper = lib.get(doi).unwrap();
    let history = s.json(".", &["search", "history", &session]);
    s.cli(".", &["access", "add", "--carsi", "Web of Science"]);
    let services = s.json(
        ".",
        &["access", "add", "--direct", "https://other.example/"],
    );
    let a = services["services"][0]["id"].as_str().unwrap();
    let b = services["services"][1]["id"].as_str().unwrap();
    let by_number = s.json(".", &["access", "map", a, "--issn", "2698-6752"]);
    assert_eq!(
        by_number["mappings"][0]["source"]["issns"],
        json!(["2698-6752"])
    );
    assert!(by_number["mappings"][0]["source"]["source_id"].is_null());
    assert_eq!(resolve()["default_service_id"], a);
    s.cli(
        ".",
        &[
            "access",
            "unmap",
            by_number["mappings"][0]["revision"].as_str().unwrap(),
        ],
    );
    let map = |id, source| {
        s.json(
            ".",
            &[
                "access",
                "map",
                id,
                "--issn",
                "2698-6752",
                "--source-id",
                source,
            ],
        )
    };
    map(a, left);
    let one = resolve();
    assert_eq!(one["default_service_id"], a);
    assert_eq!(one["service_ids"], json!([a]));
    assert!(one["source_id"].is_null());
    let both = map(a, right);
    assert_eq!(resolve()["service_ids"], json!([a]));
    let rev = both["mappings"][1]["revision"].as_str().unwrap();
    s.cli(
        ".",
        &[
            "access",
            "map",
            b,
            "--issn",
            "2698-6752",
            "--source-id",
            right,
            "--revision",
            rev,
        ],
    );
    s.failure(
        ".",
        &["access", "map", a, "--issn", "2698-6752"],
        "access_conflict",
    );
    let choices = resolve();
    assert_eq!(choices["service_ids"], json!([a, b]));
    assert!(choices["default_service_id"].is_null());
    assert_eq!(lib.get(doi).unwrap(), paper);
    assert_eq!(s.json(".", &["search", "history", &session]), history);
    journal_article(
        &app,
        &session,
        "W12",
        doi,
        json!({"id":right,"display_name":"ZGD","type":"journal","issn":["2698-6752"]}),
    );
    let known = resolve();
    assert_eq!(known["source_id"], right);
    assert_eq!(known["default_service_id"], b);
    assert_eq!(known["service_ids"], json!([b]));
    assert!(!s.path(".ai4ld/browser.sock").exists());
}

#[test]
fn a_later_verified_eissn_shares_the_print_mapping_without_expanding_search_scope() {
    use ai4ld_core::library::{Library, Metadata, Observation, Publication, PublicationType};
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let lib = Library::in_app_dir(&app);
    let session = lib.create_session(None).unwrap().session_id.to_string();
    let doi = "10.1234/eonly";
    lib.admit(Publication {
        title: Some("Online only"),
        doi: Some(doi),
        source: Some(&Observation {
            provider: "crossref".into(),
            record_id: doi.into(),
            observed_at: 1,
        }),
        metadata: Metadata {
            publication_type: Some(PublicationType::Journal),
            issns: &["1476-4687"],
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    let resolve = || s.json(PROJECT, &["access", "resolve", doi])[0].clone();
    let added = s.json(
        ".",
        &["access", "add", "--direct", "https://library.example/"],
    );
    let id = added["services"][0]["id"].as_str().unwrap();
    let saved = s.json(".", &["access", "map", id, "--issn", "0028-0836"]);
    let rev = saved["mappings"][0]["revision"].as_str().unwrap();
    observe_source(
        &s,
        &session,
        json!({"id":NATURE_ID,"display_name":"Nature","type":"journal","issn_l":"1476-4687","issn":["0028-0836"]}),
    );
    assert_eq!(resolve()["service_ids"], json!([]));
    nature(&s, &session);
    assert_eq!(resolve()["default_service_id"], id);
    let map = ["access", "map", id, "--issn", "1476-4687"];
    s.failure(".", &map, "access_conflict");
    let changed = s.json(".", &[&map[..], &["--revision", rev]].concat());
    assert_eq!(changed["mappings"].as_array().unwrap().len(), 1);
    s.cli(
        ".",
        &[
            "config",
            "sources",
            "follow",
            "--source-id",
            NATURE_ID,
            "--issn",
            "0028-0836",
        ],
    );
    assert_eq!(s.json(".", SHOW)["issn"], json!(["0028-0836"]));
    s.cli(
        ".",
        &["config", "sources", "unfollow", "--source-id", NATURE_ID],
    );
    assert_eq!(resolve()["default_service_id"], id);
    assert_eq!(s.json(".", SHOW)["issn"], json!([]));
}

#[test]
fn conference_service_applies_only_to_the_published_record_and_requires_compatible_evidence() {
    use ai4ld_core::library::{Library, NativePreprint, Publication};
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let lib = Library::in_app_dir(&app);
    let session = lib.create_session(None).unwrap().session_id.to_string();
    let doi = "10.1234/proceedings";
    lib.admit(Publication {
        title: Some("Draft"),
        preprint: Some(NativePreprint::Arxiv("2401.01001v2")),
        doi: Some("10.48550/arxiv.2401.01001"),
        published_dois: &[doi],
        ..Default::default()
    })
    .unwrap();
    lib.admit(Publication {
        title: Some("Proceedings"),
        doi: Some(doi),
        ..Default::default()
    })
    .unwrap();
    journal_article(
        &app,
        &session,
        "W13",
        doi,
        json!({"id":"S83","display_name":"Event","type":"conference","issn":["0028-0836"]}),
    );
    let before = s.json(".", &["library", "show", doi]);
    assert_eq!(before["source_scopes"][0]["source"], "S83");
    assert_eq!(before["source_scopes"][1]["source"], "arxiv");
    let added = s.json(
        ".",
        &["access", "add", "--direct", "https://library.example/"],
    );
    let id = added["services"][0]["id"].as_str().unwrap();
    s.cli(
        ".",
        &[
            "access",
            "map",
            id,
            "--conference",
            "https://openalex.org/S83",
        ],
    );
    let resolve = || s.json(".", &["access", "resolve", "arxiv:2401.01001"]);
    let records = resolve();
    assert_eq!(records.as_array().unwrap().len(), 2);
    assert_eq!(records[0]["default_service_id"], id);
    assert_eq!(records[1]["service_ids"], json!([]));
    assert_eq!(records[1]["version"], before["source_scopes"][1]["version"]);
    s.failure(
        ".",
        &["access", "map", id, "--issn", "0028-0836"],
        "config_error",
    );
    observe_source(
        &s,
        &session,
        json!({"id":"S83","display_name":"Event","type":"journal","issn":["0028-0836"]}),
    );
    assert_eq!(resolve()[0]["service_ids"], json!([]));
    for (source, kind) in [("S83", "conference"), ("S84", "repository")] {
        observe_source(
            &s,
            &session,
            json!({"id":source,"display_name":"Example","type":kind}),
        );
        s.failure(
            ".",
            &["access", "map", id, "--conference", source],
            "config_error",
        );
    }
    s.failure(
        ".",
        &["access", "map", id, "--conference", "arxiv"],
        "config_error",
    );
    s.expect_exit(
        ".",
        &[
            "access",
            "map",
            id,
            "--conference",
            "S83",
            "--issn",
            "0028-0836",
        ],
        2,
    );
    assert_eq!(s.json(".", &["library", "show", doi]), before);
}

#[test]
fn a_native_print_electronic_pair_applies_without_an_openalex_identity() {
    check_journal_pair(false);
}

#[test]
fn a_later_crossref_pair_extends_a_known_print_source() {
    check_journal_pair(true);
}

fn check_journal_pair(known_first: bool) {
    use ai4ld_core::library::{
        Discovery, IssnRole, Library, Metadata, Observation, Publication, PublicationType,
        SourceNumber,
    };
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let lib = Library::in_app_dir(&app);
    let session = lib.create_session(None).unwrap().session_id.to_string();
    let print_only = || {
        observe_source(
            &s,
            &session,
            json!({
                "id":NATURE_ID,"display_name":"Nature","type":"journal","issn":["0028-0836"]
            }),
        )
    };
    if known_first {
        print_only();
    }
    let add = |doi: &str, print: bool| {
        let mut discovery = Discovery::default();
        discovery.issn_roles.push(SourceNumber {
            value: "1476-4687".into(),
            role: IssnRole::Electronic,
        });
        if print {
            discovery.issn_roles.push(SourceNumber {
                value: "0028-0836".into(),
                role: IssnRole::Print,
            });
        }
        discovery.issn_roles.push(SourceNumber {
            value: "0036-8075".into(),
            role: IssnRole::Linking,
        });
        lib.admit(Publication {
            title: Some("Entry"),
            doi: Some(doi),
            source: Some(&Observation {
                provider: "crossref".into(),
                record_id: doi.into(),
                observed_at: 1,
            }),
            metadata: Metadata {
                publication_type: Some(PublicationType::Journal),
                discovery: Some(&discovery),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    };
    add("10.1234/online", false);
    let resolve = || s.json(PROJECT, &["access", "resolve", "10.1234/online"])[0].clone();
    let added = s.json(
        ".",
        &["access", "add", "--direct", "https://library.example/"],
    );
    let id = added["services"][0]["id"].as_str().unwrap();
    s.cli(".", &["access", "map", id, "--issn", "0028-0836"]);
    assert_eq!(resolve()["service_ids"], json!([]));
    add("10.1234/paired", true);
    assert_eq!(resolve()["issns"], json!(["1476-4687"]));
    assert_eq!(resolve()["default_service_id"], id);
    s.failure(
        ".",
        &["access", "map", id, "--issn", "1476-4687"],
        "access_conflict",
    );
    let second = s.json(
        ".",
        &["access", "add", "--direct", "https://other.example/"],
    );
    s.cli(
        ".",
        &[
            "access",
            "map",
            second["services"][1]["id"].as_str().unwrap(),
            "--issn",
            "0036-8075",
        ],
    );
    assert_eq!(resolve()["service_ids"], json!([id]));
    if !known_first {
        let settings = s.json(".", &["access", "show"]);
        let revision = settings["mappings"][0]["revision"].as_str().unwrap();
        let saved = s.json(
            ".",
            &[
                "access",
                "map",
                id,
                "--issn",
                "0028-0836",
                "--revision",
                revision,
            ],
        );
        assert_eq!(
            saved["mappings"][0]["source"]["issns"],
            json!(["0028-0836", "1476-4687"])
        );
        print_only();
        assert_eq!(resolve()["default_service_id"], id);
        // Removing the paper does not revoke the pair the researcher saved.
        let paired = lib.get("10.1234/paired").unwrap().paper_id.to_string();
        let preview = s.json(".", &["library", "delete-preview", &paired]);
        s.cli(
            ".",
            &[
                "library",
                "delete",
                &paired,
                "--authorized-revision",
                preview["revision"].as_str().unwrap(),
            ],
        );
    }
    assert_eq!(resolve()["default_service_id"], id);
    observe_source(
        &s,
        &session,
        json!({
            "id":"S85","display_name":"Other","type":"journal","issn":["1476-4687"]
        }),
    );
    assert_eq!(resolve()["service_ids"], json!([]));
}

#[test]
fn service_resolution_rejects_a_secondary_hosted_location() {
    use ai4ld_core::library::{Library, Publication};
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let lib = Library::in_app_dir(&app);
    let session = lib.create_session(None).unwrap().session_id;
    let doi = "10.1234/locations";
    lib.admit(Publication {
        title: Some("Article"),
        doi: Some(doi),
        ..Default::default()
    })
    .unwrap();
    let primary = json!({"id":"doi:10.1234/locations","doi":doi,"version":"publishedVersion","source":{"type":"journal","id":NATURE_ID,"issn":["0028-0836"]}});
    let hosted = json!({"id":"pmh:copy","doi":doi,"version":"submittedVersion","source":{"type":"journal","id":"S85","issn":["0036-8075"]}});
    let work = json!({"id":"https://openalex.org/W234","title":"Article","doi":"https://doi.org/10.1234/locations","type":"article","primary_location":primary,"locations_count":2,"locations":[primary,hosted]});
    ai4ld_core::provider::delayed_sample(
        &app,
        session,
        ai4ld_core::library::search::Query::OpenAlexExact {
            work_id: vec![],
            doi: vec![doi.into()],
        },
        json!({"meta":{"count":1},"results":[work]})
            .to_string()
            .as_bytes(),
        || {},
    )
    .unwrap();
    let added = s.json(
        ".",
        &["access", "add", "--direct", "https://library.example/"],
    );
    let id = added["services"][0]["id"].as_str().unwrap();
    s.cli(".", &["access", "map", id, "--issn", "0036-8075"]);
    let result = s.json(".", &["access", "resolve", doi]);
    assert_eq!(result[0]["source_id"], NATURE_ID);
    assert_eq!(result[0]["issns"], json!(["0028-0836"]));
    assert_eq!(result[0]["service_ids"], json!([]));
}
