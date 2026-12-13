use super::*;

#[test]
fn concept_guide_namespace_validation_and_background_cancellation() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let base = [
        "search",
        "concept",
        id,
        "--provider",
        "openalex",
        "--vocabulary",
    ];
    let guide = s.json(".", &["search", "guide"]);
    for vocab in ["keyword", "topic"] {
        assert!(
            guide
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["kind"] == "concept"
                    && e["provider"] == "openalex"
                    && e["vocabulary"] == vocab
                    && e["execution"].as_str().unwrap().contains("search terms"))
        );
    }
    for args in [
        &["concept", "--id", "C11"][..],
        &["keyword", "--prefix", "energy", "--id", "biology"],
        &["topic", "--prefix", "energy", "--limit", "0"],
        &["topic", "--id", "T10017", "--limit", "1"],
        &["keyword"],
    ] {
        s.expect_exit(".", &[base.as_slice(), args].concat(), 2);
    }
    for args in [
        ["keyword", "--id", "https://openalex.org/T10181"],
        ["keyword", "--id", "T10181"],
        ["keyword", "--id", "W1234"],
        ["keyword", "--id", "https://example.org/keywords/biology"],
        ["keyword", "--id", "keywords/.."],
        ["keyword", "--id", "/machine-learning"],
        ["keyword", "--prefix", " "],
        ["topic", "--id", "T012"],
        [
            "topic",
            "--id",
            "https://openalex.org/https://openalex.org/T10181",
        ],
        ["topic", "--id", "https://openalex.org/keywords/biology"],
        ["topic", "--id", "https://id.nlm.nih.gov/mesh/D000001"],
        ["topic", "--id", "T10181?key=abc"],
    ] {
        s.failure(".", &[base.as_slice(), &args].concat(), "invalid_query");
    }
    assert!(!s.path(".ai4ld/exec.sock").exists());
    assert_eq!(s.json(".", &["search", "history", id]), json!([]));
    hold_for_cancel(&s);
    let queued = s.json(
        ".",
        &[
            base.as_slice(),
            &["topic", "--prefix", "natural language", "--background"],
        ]
        .concat(),
    );
    let search = queued["search_id"].as_str().unwrap();
    assert_eq!(queued["state"], "running");
    s.json(".", &["search", "cancel", search]);
    let done = s.json(".", &["search", "wait", search]);
    assert_eq!(done["state"], "cancelled");
    assert_eq!(
        done["concept"]["problems"],
        json!([{"transport":"cancelled"}])
    );
    assert_eq!(s.json(".", &["search", "terms", search]), json!([]));
    assert_eq!(
        s.json(".", &["search", "history", id])
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn offline_concept_terms_and_work_evidence_survive_reopen_but_not_session_deletion() {
    use ai4ld_core::provider::delayed_sample;
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let session = session["session_id"].as_str().unwrap();
    let app = s.path("Library/Application Support/AI4ld");
    let project = "Research/study/main";
    let topic = json!({"id":"https://openalex.org/T10181","display_name":"Natural Language Processing Techniques","entity_type":"topic"});
    let lookup = json!({"kind":"concept","vocabulary":"topic","target":{"prefix":"natural lang"}});
    let suggestions = json!({"meta":{"count":2,"page":1,"per_page":10},"results":[topic,{"id":"https://openalex.org/T10028","display_name":"Topic Modeling","entity_type":"topic"}]});
    let terms = delayed_sample(
        &app,
        session.parse().unwrap(),
        serde_json::from_value(lookup.clone()).unwrap(),
        suggestions.to_string().as_bytes(),
        || {},
    )
    .unwrap();
    let id = terms.search_id.to_string();
    let first = s.json(project, &["search", "terms", &id, "--limit", "1"]);
    assert_eq!(first[0]["id"], "T10181");
    let next = s.json(".", &["search", "terms", &id, "--offset", "1"]);
    assert_eq!(next[0]["id"], "T10028");
    assert_eq!(s.json(".", &["search", "results", &id]), json!([]));
    assert_eq!(s.json(".", &["search", "candidates", session]), json!([]));
    s.failure(".", &["search", "sources", &id], "invalid_query");

    let mut subject = topic.clone();
    subject["score"] = json!(0.893);
    subject["display_name"] = json!("Label on the Work");
    let query = json!({"kind":"openalex_keyword","scope":"preprint","topic_id":[first[0]["id"]]});
    let body = json!({"meta":{"count":1},"results":[{
        "id":"https://openalex.org/W1","type":"preprint","title":"A study","doi":"10.1234/example",
        "primary_topic":subject,"topics":[subject],
        "keywords":[{"id":"https://openalex.org/keywords/machine-translation","display_name":"machine translation","score":0.8}]
    }]});
    let works = delayed_sample(
        &app,
        session.parse().unwrap(),
        serde_json::from_value(query).unwrap(),
        body.to_string().as_bytes(),
        || {},
    )
    .unwrap();
    let work = works.search_id.to_string();
    s.failure(".", &["search", "terms", &work], "invalid_query");
    let history = s.json(project, &["search", "history", session]);
    assert_eq!(history.as_array().unwrap().len(), 2);
    assert_eq!(history[0]["kind"], "concept");
    assert_eq!(history[0]["provider"], "openalex");
    assert!(
        history[0]["started_at_ms"].as_u64().unwrap()
            <= history[0]["finished_at_ms"].as_u64().unwrap()
    );
    assert_eq!(history[1]["kind"], "keyword");
    let detail = s.json(project, &["search", "show", &work]);
    assert!(
        detail["groups"][0]["filter"]
            .as_str()
            .unwrap()
            .contains("topics.id:T10181")
    );
    let results = s.json(project, &["search", "results", &work]);
    let result = s.json(
        ".",
        &[
            "search",
            "result",
            results[0]["result_id"].as_str().unwrap(),
        ],
    );
    let evidence = &result["evidence"]["discovery"]["openalex"];
    assert_eq!(evidence["topics"][0]["label"], "Label on the Work");
    assert_eq!(evidence["primary_topic"]["score"], 0.893);
    assert_eq!(
        evidence["keywords"][0]["id"],
        "https://openalex.org/keywords/machine-translation"
    );
    assert_eq!(
        s.json(".", &["search", "terms", &id])[0]["label"],
        topic["display_name"]
    );
    let late = delayed_sample(
        &app,
        session.parse().unwrap(),
        serde_json::from_value(lookup).unwrap(),
        suggestions.to_string().as_bytes(),
        || {
            s.json(project, &["search", "session", "delete", session]);
        },
    );
    assert!(late.is_err());
    assert_eq!(s.json(".", &["search", "session", "list"]), json!([]));
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn concept_synchronous_failures_share_the_openalex_cooldown_and_keep_history() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    network::cool_services(&s, std::time::Duration::from_secs(3600));
    for (vocabulary, flag, target) in [
        ("keyword", "--id", "keywords/machine-translation"),
        ("topic", "--prefix", "machine translation"),
    ] {
        let failure = s.failure(
            ".",
            &[
                "search",
                "concept",
                id,
                "--provider",
                "openalex",
                "--vocabulary",
                vocabulary,
                flag,
                target,
            ],
            "search_failed",
        );
        let search = failure["search_id"].as_str().unwrap();
        let detail = s.json("Research/study/main", &["search", "show", search]);
        assert_eq!(detail["state"], "failed");
        assert_eq!(
            detail["concept"]["problems"],
            json!([{"transport":"service_limit"}])
        );
        assert_eq!(detail["query"]["vocabulary"], vocabulary);
        assert_eq!(detail["query"]["target"][&flag[2..]], target);
        assert_eq!(s.json(".", &["search", "terms", search]), json!([]));
    }
    assert_eq!(
        s.json(".", &["search", "history", id])
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
#[ignore = "anonymous OpenAlex autocomplete and detail APIs"]
fn online_openalex_concept_keywords_and_topics() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    for (vocabulary, prefix, expected) in [
        ("keyword", "machine translat", "machine-translation"),
        ("topic", "natural lang", "T10181"),
    ] {
        let base = [
            "search",
            "concept",
            id,
            "--provider",
            "openalex",
            "--vocabulary",
            vocabulary,
        ];
        let queued = s.json(
            ".",
            &[base.as_slice(), &["--prefix", prefix, "--background"]].concat(),
        );
        let search = queued["search_id"].as_str().unwrap();
        let done = s.json(".", &["search", "wait", search]);
        assert_eq!(done["state"], "completed", "{done}");
        let suggestions = s.json(".", &["search", "terms", search]);
        let chosen = suggestions
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == expected)
            .unwrap_or_else(|| panic!("No {expected} in {suggestions}"));
        let detail = s.json(
            ".",
            &[base.as_slice(), &["--id", chosen["uri"].as_str().unwrap()]].concat(),
        );
        assert_eq!(detail["state"], "completed", "{detail}");
        let terms = s.json(
            "Research/study/main",
            &["search", "terms", detail["search_id"].as_str().unwrap()],
        );
        let item = &terms[0];
        assert_eq!(item["uri"], chosen["uri"]);
        assert_eq!(item["label"], chosen["label"]);
        assert!(item["description"].is_string());
        if vocabulary == "keyword" {
            assert!(item["aliases"].as_array().unwrap().contains(&json!("MT")));
            assert!(
                item["topics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["id"] == "https://openalex.org/T10181")
            );
        } else {
            assert_eq!(
                item["subfield"]["id"],
                "https://openalex.org/subfields/1702"
            );
            assert!(
                item["keywords"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|k| k["id"] == "https://openalex.org/keywords/machine-translation")
            );
        }
    }
    assert_eq!(
        s.json(".", &["search", "history", id])
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(s.json(".", &["search", "candidates", id]), json!([]));
}
