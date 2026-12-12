use super::*;

#[test]
fn opencitations_cli_validates_locally_and_cancels_or_deletes_inflight_searches() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let guide = s.json(".", &["search", "guide"]);
    assert!(
        guide
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["provider"] == "opencitations"
                && entry["kind"] == "citation"
                && entry["one_of"] == json!(["doi", "pmid", "omid"]))
    );
    hold_for_cancel(&s);
    let args = |provider, direction, field, value| {
        [
            "search",
            "citation",
            id,
            "--provider",
            provider,
            "--direction",
            direction,
            field,
            value,
            "--background",
        ]
    };
    for (provider, direction, field, value) in [
        ("opencitations", "cites", "--doi", "10.1234/x"),
        ("opencitations", "references", "--work-id", "W1"),
        ("openalex", "citations", "--work-id", "W1"),
        ("openalex", "cites", "--pmid", "123"),
    ] {
        s.expect_exit(".", &args(provider, direction, field, value), 2);
    }
    for (field, value) in [
        ("--omid", "ra/0123"),
        ("--pmid", "PMC456"),
        ("--doi", "10.1234/"),
    ] {
        s.failure(
            ".",
            &args("opencitations", "citations", field, value),
            "invalid_query",
        );
    }
    assert_eq!(s.json(".", &["search", "history", id]), json!([]));
    assert!(!s.path(".ai4ld").exists());
    let first = s.json(
        ".",
        &args("opencitations", "references", "--omid", "br/06101801781"),
    );
    let search = first["search_id"].as_str().unwrap();
    assert_eq!(first["delivery"], "accepted");
    assert_eq!(
        s.json("Research/study/main", &["search", "cancel", search])["accepted"],
        true
    );
    assert_eq!(
        s.json(".", &["search", "wait", search])["state"],
        "cancelled"
    );
    s.wait_for_exit();
    let saved = s.json("Research/study/main", &["search", "show", search]);
    assert_eq!(saved["query"]["seed"]["omid"], "br/06101801781");
    assert_eq!(saved["relations"], 0);
    assert_eq!(s.json(".", &["search", "candidates", id]), json!([]));
    let second = s.json(
        ".",
        &args("opencitations", "citations", "--pmid", "33817056"),
    );
    let pending = second["search_id"].as_str().unwrap();
    s.json("Research/study/main", &["search", "session", "delete", id]);
    s.wait_for_exit();
    s.failure(".", &["search", "relations", pending], "search_not_found");
    s.failure(".", &["search", "show", search], "search_not_found");
}

#[test]
fn offline_opencitations_reloads_relations_and_rejects_a_late_response_after_cli_deletion() {
    use ai4ld_core::provider::opencitations_sample;
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let result = opencitations_sample(&app, id.parse().unwrap(), || {}).unwrap();
    let search = result.search_id.to_string();
    let project = "Research/study/main";
    let saved = s.json(project, &["search", "relations", &search]);
    assert_eq!(saved[0]["oci"], "06101801781-06101802023");
    assert_eq!(
        saved[0]["cited"]["identifiers"][0]["value"],
        "br/06101802023"
    );
    assert_eq!(s.json(".", &["search", "candidates", id]), json!([]));
    assert_eq!(s.json(".", &["search", "results", &search]), json!([]));
    let late = opencitations_sample(&app, id.parse().unwrap(), || {
        s.json(project, &["search", "session", "delete", id]);
    });
    assert_eq!(
        late.unwrap_err().kind,
        ai4ld_core::ErrorKind::SearchSessionNotFound
    );
    s.failure(".", &["search", "relations", &search], "search_not_found");
    assert_eq!(s.json(".", &["library", "list"]), json!([]));
}
