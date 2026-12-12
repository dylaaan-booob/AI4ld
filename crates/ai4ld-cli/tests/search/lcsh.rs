use super::*;

fn base(session: &str) -> [&str; 7] {
    [
        "search",
        "concept",
        session,
        "--provider",
        "lcsh",
        "--vocabulary",
        "subject",
    ]
}

#[test]
fn lcsh_guide_validation_and_ipc_cancellation() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let help = String::from_utf8(s.cli(".", &["search", "concept", "--help"]).stdout).unwrap();
    let guide = s.json(".", &["search", "guide"]);
    let entry = guide
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["provider"] == "lcsh" && g["kind"] == "concept" && g["vocabulary"] == "subject")
        .unwrap();
    for word in ["LCSH", "sh85008180", "250", "subject"] {
        assert!(
            help.contains(word) && entry.to_string().contains(word),
            "{word}"
        );
    }
    for (provider, vocabulary) in [
        ("lcsh", "descriptor"),
        ("mesh", "subject"),
        ("openalex", "subject"),
    ] {
        s.expect_exit(
            ".",
            &[
                "search",
                "concept",
                session,
                "--provider",
                provider,
                "--vocabulary",
                vocabulary,
                "--prefix",
                "AI",
            ],
            2,
        );
    }
    for bad in [
        "sj85008180",
        "sh850081800",
        "sh8500818",
        "http://id.loc.gov/authorities/names/sh85008180",
        "https://example.org/authorities/subjects/sh85008180",
        "https://id.loc.gov/authorities/subjects/sh85008180.jsonld",
        "https://id.loc.gov/authorities/subjects/sh85008180?key=test",
    ] {
        s.failure(
            ".",
            &[base(session).as_slice(), &["--id", bad]].concat(),
            "invalid_query",
        );
    }
    s.failure(
        ".",
        &[
            base(session).as_slice(),
            &["--prefix", "AI", "--limit", "251"],
        ]
        .concat(),
        "invalid_query",
    );
    assert_eq!(s.json(".", &["search", "history", session]), json!([]));
    assert!(!s.path(".ai4ld/exec.sock").exists());
    hold_for_cancel(&s);
    let queued = s.json(
        ".",
        &[
            base(session).as_slice(),
            &["--id", "sh2024000791", "--background"],
        ]
        .concat(),
    );
    let id = queued["search_id"].as_str().unwrap();
    s.json(".", &["search", "cancel", id]);
    let done = s.json(".", &["search", "wait", id]);
    assert_eq!(done["state"], "cancelled");
    assert_eq!(done["first_problem"], json!({"transport":"cancelled"}));
    assert_eq!(
        s.json(".", &["search", "show", id])["query"]["target"]["id"],
        "sh2024000791"
    );
    assert_eq!(s.json(".", &["search", "terms", id]), json!([]));
}

#[test]
#[ignore = "anonymous Library of Congress Suggest 2.0 and Linked Data Service"]
fn online_lcsh_artificial_intelligence_heading_and_relations() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let prefix = s.json(
        ".",
        &[
            base(session).as_slice(),
            &["--prefix", "Artificial intelligence", "--limit", "2"],
        ]
        .concat(),
    );
    let id = prefix["search_id"].as_str().unwrap();
    let report = s.json(".", &["search", "show", id]);
    let suggestions = s.json(".", &["search", "terms", id]);
    assert_eq!(report["state"], "completed", "{report}");
    assert_eq!(suggestions.as_array().unwrap().len(), 2);
    assert_eq!(report["limited"], true);
    assert!(report["concept"]["total"].as_u64().unwrap() > 2);
    let chosen = &suggestions[0];
    assert_eq!(chosen["id"], "sh85008180");
    assert_eq!(chosen["label"], "Artificial intelligence");
    assert!(
        chosen["aliases"]
            .as_array()
            .unwrap()
            .contains(&json!("Machine intelligence"))
    );
    let queued = s.json(
        ".",
        &[
            base(session).as_slice(),
            &["--id", chosen["uri"].as_str().unwrap(), "--background"],
        ]
        .concat(),
    );
    let detail_id = queued["search_id"].as_str().unwrap();
    let done = s.json(".", &["search", "wait", detail_id]);
    let terms = s.json("Research/study/main", &["search", "terms", detail_id]);
    let term = &terms[0];
    assert_eq!(
        done["state"], "completed",
        "{done} {:?}",
        term["incomplete_fields"]
    );
    assert_eq!(term["id"], chosen["id"]);
    assert_eq!(term["label"], chosen["label"]);
    assert!(
        term["aliases"]
            .as_array()
            .unwrap()
            .contains(&json!("Machine intelligence"))
    );
    for field in ["related", "broader", "narrower"] {
        assert!(
            term[field][0]
                .as_str()
                .unwrap()
                .starts_with("http://id.loc.gov/authorities/subjects/sh")
        );
    }
    assert_eq!(s.json(".", &["search", "candidates", session]), json!([]));
}

#[test]
fn offline_lcsh_reopens_terms_and_blocks_late_evidence_after_session_deletion() {
    use ai4ld_core::provider::delayed_sample;
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let cwd = "Research/study/main";
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let uid = session.parse().unwrap();
    let uri = "http://id.loc.gov/authorities/subjects/sh85008180";
    let query = || {
        serde_json::from_value(json!({"kind":"concept","vocabulary":"subject","target":{"id":uri}}))
            .unwrap()
    };
    let body = br#"[{"@id":"http://id.loc.gov/authorities/subjects/sh85008180",
        "http://www.loc.gov/mads/rdf/v1#authoritativeLabel":[{"@value":"Artificial intelligence"}],
        "http://www.w3.org/2004/02/skos/core#altLabel":[{"@value":"Machine intelligence"}]}]"#;
    let id = delayed_sample(&app, uid, query(), body, || {})
        .unwrap()
        .search_id
        .to_string();
    let history = s.json(cwd, &["search", "history", session]);
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(history[0]["provider"], "lcsh");
    assert_eq!(
        s.json(cwd, &["search", "show", &id])["query"]["target"]["id"],
        uri
    );
    let terms = s.json(cwd, &["search", "terms", &id]);
    assert_eq!(terms[0]["label"], "Artificial intelligence");
    assert_eq!(terms[0]["aliases"], json!(["Machine intelligence"]));
    assert_eq!(s.json(".", &["search", "candidates", session]), json!([]));
    assert_eq!(s.json(".", &["search", "results", &id]), json!([]));
    let late = delayed_sample(&app, uid, query(), body, || {
        s.json(cwd, &["search", "session", "delete", session]);
    });
    assert!(late.is_err());
    assert_eq!(s.json(".", &["search", "session", "list"]), json!([]));
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn lcsh_synchronous_cooling_reports_service_limit_with_unreadable_credentials() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    fs::write(
        s.path("Library/Application Support/AI4ld/private"),
        "credentials unavailable",
    )
    .unwrap();
    network::cool_services(&s, std::time::Duration::from_secs(3600));
    let failure = s.failure(
        ".",
        &[base(session).as_slice(), &["--prefix", "AI"]].concat(),
        "search_failed",
    );
    let id = failure["search_id"].as_str().unwrap();
    let done = s.json("Research/study/main", &["search", "show", id]);
    assert_eq!(done["first_problem"], json!({"transport":"service_limit"}));
    assert_eq!(done["query"]["target"]["prefix"], "AI");
    assert_eq!(s.json(".", &["search", "terms", id]), json!([]));
}
