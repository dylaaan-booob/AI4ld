use super::*;

#[test]
#[ignore = "requires public Europe PMC REST access"]
fn online_europe_pmc_med_core() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let summary = s.json(
        ".",
        &[
            "search",
            "exact",
            session,
            "--provider",
            "europe-pmc",
            "--key",
            "MED:31452104",
        ],
    );
    assert_eq!(summary["confirmed"], 1, "{summary}");
    let rows = s.json(
        ".",
        &["search", "results", summary["search_id"].as_str().unwrap()],
    );
    let result = s.json(
        ".",
        &["search", "result", rows[0]["result_id"].as_str().unwrap()],
    );
    assert_eq!(result["evidence"]["discovery"]["pmid"], "31452104");
    assert_eq!(result["evidence"]["source"]["record_id"], "MED:31452104");
}

#[test]
fn offline_europe_pmc_doi_keeps_disputed_records_after_select() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let app = s.path("Library/Application Support/AI4ld");
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    ai4ld_core::provider::europe_pmc_disputed_sample(&app, session.parse().unwrap());
    let history = s.json(project, &["search", "history", session]);
    let id = history[0]["search_id"].as_str().unwrap();
    let summary = s.json(".", &["search", "show", id]);
    assert_eq!(summary["state"], "partial");
    assert_eq!(summary["groups"][0]["targets"][0]["status"], "partial");
    assert_eq!(summary["groups"][0]["targets"][0]["doi"], "10.1234/x");
    assert_eq!(summary["groups"][0]["problems"][0], "ambiguous_doi");
    let before = s.json(".", &["search", "results", id]);
    let candidates = s.json(project, &["search", "candidates", session]);
    assert_eq!(candidates.as_array().unwrap().len(), 2);
    fs::write(app.join("private"), "blocked").unwrap();
    block_services(&s);
    let mut papers = vec![];
    for (index, key) in ["PPR:PPR9", "MED:12"].into_iter().enumerate() {
        let candidate = &candidates[index];
        assert_eq!(candidate["problems"][0], "ambiguous_doi");
        assert!(candidate["doi"].is_null());
        let cid = candidate["candidate_id"].as_str().unwrap();
        let receipt = s.json(".", &["search", "select", session, cid]);
        let paper = s.json(project, &["library", "show", key]);
        assert_eq!(receipt[0]["paper_id"], paper["paper_id"]);
        assert!(
            paper["direct_identifiers"]
                .as_array()
                .unwrap()
                .iter()
                .all(|id| id["doi"].is_null())
        );
        let current = s.json(".", &["search", "candidate", cid]);
        assert_eq!(current["decision"], "selected");
        papers.push(paper["paper_id"].as_str().unwrap().to_owned());
    }
    assert_ne!(papers[0], papers[1]);
    assert_eq!(before, s.json(project, &["search", "results", id]));
    let detail = s.json(
        project,
        &["search", "result", before[0]["result_id"].as_str().unwrap()],
    );
    assert_eq!(
        detail["evidence"]["discovery"]["europe_pmc"]["raw_doi"],
        "10.1234/X"
    );
    assert!(detail["evidence"]["doi"].is_null());
}

#[test]
#[ignore = "requires public Europe PMC REST access"]
fn online_europe_pmc_doi_verifies_ppr() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let doi = "10.26434/chemrxiv.5901226.v3";
    let summary = s.json(
        ".",
        &[
            "search",
            "exact",
            session,
            "--provider",
            "europe-pmc",
            "--doi",
            doi,
        ],
    );
    let id = summary["search_id"].as_str().unwrap();
    let history = s.json("Research/study/main", &["search", "show", id]);
    assert_eq!(
        history["groups"][0]["targets"][0]["status"], "matched",
        "{history}"
    );
    let rows = s.json(".", &["search", "results", id]);
    let detail = s.json(
        ".",
        &["search", "result", rows[0]["result_id"].as_str().unwrap()],
    );
    assert_eq!(detail["evidence"]["source"]["record_id"], "PPR:PPR97325");
    assert_eq!(detail["evidence"]["doi"], doi);
}

#[test]
fn europe_pmc_citation_guide_validation_and_ipc_cancellation() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let guide = s.json(".", &["search", "guide"]);
    assert!(
        guide
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["provider"] == "europe_pmc"
                && e["kind"] == "citation"
                && e["one_of"] == json!(["key", "pmid"]))
    );
    let help = s.cli(".", &["search", "citation", "--help"]);
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("Europe PMC")
    );
    let args = |provider, direction, flag, key| {
        [
            "search",
            "citation",
            session,
            "--provider",
            provider,
            "--direction",
            direction,
            flag,
            key,
            "--background",
        ]
    };
    for (provider, direction, flag, value) in [
        ("openalex", "referenced-works", "--key", "MED:1"),
        ("opencitations", "references", "--key", "MED:1"),
        ("europe-pmc", "cites", "--pmid", "1"),
        ("europe-pmc", "citations", "--doi", "10.1234/x"),
        ("europe-pmc", "references", "--work-id", "W1"),
        ("europe-pmc", "references", "--omid", "br/1"),
    ] {
        s.expect_exit(".", &args(provider, direction, flag, value), 2);
    }
    for (flag, value) in [("--key", "MED:x"), ("--pmid", "PMC2"), ("--key", "PPR:9")] {
        s.failure(
            ".",
            &args("europe-pmc", "references", flag, value),
            "invalid_query",
        );
    }
    assert_eq!(s.json(".", &["search", "history", session]), json!([]));
    hold_for_cancel(&s);
    let start = s.json(".", &args("europe-pmc", "citations", "--key", "med:1"));
    let id = start["search_id"].as_str().unwrap();
    assert_eq!(
        s.json("Research/study/main", &["search", "cancel", id])["accepted"],
        true
    );
    assert_eq!(s.json(".", &["search", "wait", id])["state"], "cancelled");
    assert_eq!(
        s.json(".", &["search", "show", id])["query"]["seed"]["europe_pmc"],
        "med:1"
    );
}

#[test]
fn offline_europe_pmc_citation_disputed_candidates_and_late_response_after_deletion() {
    use ai4ld_core::provider::europe_pmc_citation_sample;
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let project = "Research/study/main";
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let stored = europe_pmc_citation_sample(&app, session.parse().unwrap(), || {}).unwrap();
    let search = stored.search_id.to_string();
    assert_eq!(s.json(".", &["library", "list"]), json!([]));
    assert_eq!(
        s.json(project, &["search", "history", session])
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let facts = s.json(project, &["search", "relations", &search]);
    assert_eq!(facts[0]["problem"], "missing_endpoint");
    assert_eq!(facts[1]["problem"], "ambiguous_doi");
    assert_eq!(facts[1]["raw"]["doi"], "10.1234/X");
    assert!(facts[1]["result_id"].is_null());
    let rows = s.json(".", &["search", "results", &search]);
    assert_eq!(rows.as_array().unwrap().len(), 2);
    for i in 0..2 {
        assert_eq!(facts[1]["verification_results"][i], rows[i]["result_id"]);
        let cid = rows[i]["candidate_id"].as_str().unwrap();
        let candidate = s.json(project, &["search", "candidate", cid]);
        assert_eq!(candidate["problems"], json!(["ambiguous_doi"]));
        assert!(candidate["doi"].is_null());
    }
    let one = rows[0]["candidate_id"].as_str().unwrap();
    s.json(project, &["search", "exclude", session, one]);
    assert_eq!(
        s.json(".", &["search", "candidate", one])["decision"],
        "excluded"
    );
    assert_eq!(
        s.json(
            ".",
            &[
                "search",
                "candidate",
                rows[1]["candidate_id"].as_str().unwrap()
            ]
        )["decision"],
        "pending"
    );
    assert_eq!(facts, s.json(".", &["search", "relations", &search]));
    let late = europe_pmc_citation_sample(&app, session.parse().unwrap(), || {
        let active = s.json(project, &["search", "history", session]);
        assert_eq!(active[0]["relations"], 2);
        s.json(project, &["search", "session", "delete", session]);
    });
    assert_eq!(
        late.unwrap_err().kind,
        ai4ld_core::ErrorKind::SearchSessionNotFound
    );
    s.failure(".", &["search", "relations", &search], "search_not_found");
    assert_eq!(s.json(".", &["library", "list"]), json!([]));
}

#[test]
#[ignore = "requires public Europe PMC REST access"]
fn online_europe_pmc_citation_checks_both_directions_and_core_records() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    for (flag, seed, direction) in [
        ("--pmid", "31452104", "references"),
        ("--key", "MED:31452104", "citations"),
    ] {
        let summary = s.json(
            ".",
            &[
                "search",
                "citation",
                session,
                "--provider",
                "europe-pmc",
                flag,
                seed,
                "--direction",
                direction,
                "--limit",
                "2",
            ],
        );
        let id = summary["search_id"].as_str().unwrap();
        let facts = s.json("Research/study/main", &["search", "relations", id]);
        assert_eq!(facts.as_array().unwrap().len(), 2, "{summary}");
        let rows = s.json(".", &["search", "results", id]);
        for (i, fact) in facts.as_array().unwrap().iter().enumerate() {
            assert_eq!(fact["seed"], "MED:31452104");
            assert_eq!(fact["basis"], direction);
            assert_eq!(fact["result_id"], rows[i]["result_id"], "{summary}");
            let result = s.json(
                ".",
                &["search", "result", fact["result_id"].as_str().unwrap()],
            );
            assert_eq!(result["relation"]["index"], i);
            assert_eq!(
                result["evidence"]["source"]["record_id"],
                fact["target"]["europe_pmc"]
            );
        }
    }
    assert_eq!(s.json(".", &["library", "list"]), json!([]));
}

#[test]
fn europe_pmc_keyword_guide_validation_and_empty_journals_stay_local() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let base = ["search", "keyword", session, "--provider", "europe-pmc"];
    let guide = s.json(".", &["search", "guide"]);
    let q = guide
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["provider"] == "europe_pmc" && q["kind"] == "keyword")
        .unwrap();
    let help = String::from_utf8(s.cli(".", &["search", "keyword", "--help"]).stdout).unwrap();
    for term in ["Europe PMC", "FIRST_PDATE", "SRC:PPR", "--issn"] {
        assert!(
            q.to_string().contains(term) && help.contains(term),
            "{term}"
        );
    }
    for args in [
        &[][..],
        &["--scope", "conference", "--source-id", "S1"],
        &["--scope", "preprint", "--issn"],
        &["--scope", "journal", "--category", "cs.LG"],
        &["--scope", "journal", "--search-exact", "foo"],
        &["--scope", "journal", "--sort", "title"],
        &["--scope", "journal", "--topic-id", "T1"],
        &["--scope", "preprint", "--limit", "0"],
    ] {
        s.expect_exit(".", &[&base[..], args].concat(), 2);
    }
    let journal = [&base[..], &["--scope", "journal"]].concat();
    for args in [
        &["--issn", "foo"][..],
        &["--search", " "],
        &["--search", "a) OR (b"],
        &["--search", "x AND"],
        &["--search", "TITLE:\"x"],
        &["--from", "2025-02-29"],
        &["--from", "2025-03-01", "--to", "2024-12-31"],
    ] {
        s.failure(".", &[&journal[..], args].concat(), "invalid_query");
    }
    assert_eq!(s.json(".", &["search", "history", session]), json!([]));
    let empty = s.json(".", &journal);
    s.json(".", &["config", "sources", "set", "--issn", "0028-0836"]);
    let explicit = s.json(".", &[&journal[..], &["--issn"]].concat());
    for done in [empty, explicit] {
        assert_eq!(done["empty_scope"], true);
        let detail = s.json(
            "Research/study/main",
            &["search", "show", done["search_id"].as_str().unwrap()],
        );
        assert_eq!(
            detail["effective_scope"],
            json!({"scope":"journal","issn":[]})
        );
        assert_eq!(detail["groups"], json!([]));
    }
}

#[test]
fn offline_europe_pmc_keyword_reloads_increment_and_blocks_late_page_after_deletion() {
    use ai4ld_core::provider::europe_pmc_keyword_sample;
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let project = "Research/study/main";
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let uid = session.parse().unwrap();
    s.json(
        ".",
        &[
            "config",
            "sources",
            "set",
            "--issn",
            "1095-9203",
            "0036-8075",
        ],
    );
    let first = europe_pmc_keyword_sample(&app, uid, false, || {}).unwrap();
    let search = first.search_id.to_string();
    s.json(".", &["config", "sources", "set", "--issn", "0028-0836"]);
    let detail = s.json(project, &["search", "show", &search]);
    assert!(detail["query"]["issn"].is_null());
    assert_eq!(
        detail["effective_scope"]["issn"],
        json!(["1095-9203", "0036-8075"])
    );
    let rows = s.json(".", &["search", "results", &search]);
    let result = rows[0]["result_id"].as_str().unwrap();
    let original = s.json(project, &["search", "result", result, "--abstract"]);
    assert!(original["paper_id"].is_null());
    assert!(original["evidence"]["abstract_text"].is_null());
    let candidate = rows[0]["candidate_id"].as_str().unwrap();
    block_services(&s);
    let selected = s.json(project, &["search", "select", session, candidate]);
    let paper = selected[0]["paper_id"].as_str().unwrap();
    let done = s.json(
        ".",
        &[
            "completion",
            "wait",
            selected[0]["completion_id"].as_str().unwrap(),
        ],
    );
    assert_cooled_completion(&done);

    s.wait_for_exit();
    fs::remove_file(app.join("provider-cooldowns.json")).unwrap();
    let next = europe_pmc_keyword_sample(&app, uid, true, || {}).unwrap();
    assert_eq!(next.matched_papers, 1);
    let candidate_now = s.json(project, &["search", "candidates", session]);
    assert_eq!(candidate_now[0]["paper_id"], paper);
    assert_eq!(candidate_now[0]["decision"], "selected");
    assert_eq!(
        s.json(".", &["search", "result", result, "--abstract"]),
        original
    );
    let late = europe_pmc_keyword_sample(&app, uid, true, || {
        s.json(project, &["search", "session", "delete", session]);
    });
    assert_eq!(
        late.unwrap_err().kind,
        ai4ld_core::ErrorKind::SearchSessionNotFound
    );
    s.failure(".", &["search", "show", &search], "search_not_found");
    let updated = s.json(project, &["library", "show", "MED:12", "--abstract"]);
    assert_eq!(updated["paper_id"], paper);
    assert_eq!(
        updated["bibliography"]["abstract_text"]["value"],
        "New abstract"
    );
}

#[test]
fn europe_pmc_keyword_background_cancellation_keeps_scope_until_session_deletion() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    hold_for_cancel(&s);
    s.json(".", &["config", "sources", "set", "--issn", "0028-0836"]);
    let base = [
        "search",
        "keyword",
        session,
        "--provider",
        "europe-pmc",
        "--search",
        "TITLE:brain AND NOT ABSTRACT:mouse",
        "--background",
        "--scope",
    ];
    let job = s.json(
        project,
        &[
            &base[..],
            &["journal", "--issn", "10959203", "--from", "2024-01-01"],
        ]
        .concat(),
    );
    let search = job["search_id"].as_str().unwrap();
    assert_eq!(job["delivery"], "accepted");
    assert_eq!(s.json(".", &["search", "cancel", search])["accepted"], true);
    assert_eq!(
        s.json(project, &["search", "wait", search])["state"],
        "cancelled"
    );
    let cancelled = s.json(".", &["search", "show", search]);
    assert_eq!(cancelled["effective_scope"]["issn"], json!(["1095-9203"]));
    assert_eq!(
        cancelled["groups"][0]["filter"],
        r#"NOT SRC:PPR AND (ISSN:"1095-9203") AND (TITLE:brain AND NOT ABSTRACT:mouse) AND FIRST_PDATE:[2024-01-01 TO *]"#
    );
    let job = s.json(".", &[&base[..], &["preprint"]].concat());
    let pending = job["search_id"].as_str().unwrap();
    assert_eq!(
        s.json(project, &["search", "show", pending])["effective_scope"],
        json!({"scope":"preprint"})
    );
    s.json(project, &["search", "session", "delete", session]);
    s.wait_for_exit();
    s.failure(".", &["search", "show", pending], "search_not_found");
}

#[test]
#[ignore = "requires public Europe PMC REST access"]
fn online_europe_pmc_keyword_nature_and_preprints() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    s.json(".", &["config", "sources", "set", "--issn", "0028-0836"]);
    for scope in ["journal", "preprint"] {
        let job = s.json(
            ".",
            &[
                "search",
                "keyword",
                session,
                "--provider",
                "europe-pmc",
                "--scope",
                scope,
                "--search",
                "TITLE:cancer",
                "--from",
                "2024-01-01",
                "--to",
                "2024-12-31",
                "--limit",
                "2",
                "--background",
            ],
        );
        let search = job["search_id"].as_str().unwrap();
        let result = s.json("Research/study/main", &["search", "wait", search]);
        let detail = s.json(".", &["search", "show", search]);
        assert_eq!(result["state"], "completed", "{detail}");
        assert_eq!(result["valid"], 2, "{detail}");
        assert_eq!(result["limited"], true);
        let rows = s.json(".", &["search", "results", search]);
        assert_eq!(rows.as_array().unwrap().len(), 2, "{scope}: {detail}");
        for row in rows.as_array().unwrap() {
            let record = s.json(
                ".",
                &["search", "result", row["result_id"].as_str().unwrap()],
            );
            let e = &record["evidence"];
            if scope == "journal" {
                assert!(e["issns"].as_array().unwrap().contains(&json!("0028-0836")));
            } else {
                assert!(
                    e["source"]["record_id"]
                        .as_str()
                        .unwrap()
                        .starts_with("PPR:PPR")
                );
            }
        }
    }
}

#[test]
fn offline_medical_declarations_reopen_automatic_complete_and_targeted_refresh() {
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let project = "Research/study/main";
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    ai4ld_core::provider::medical_declarations_sample(&app, session.parse().unwrap());
    let history = s.json(".", &["search", "history", session]);
    let search = history[0]["search_id"].as_str().unwrap();
    let rows = s.json(project, &["search", "results", search]);
    let result = rows[0]["result_id"].as_str().unwrap();
    let original = s.json(".", &["search", "result", result]);
    let candidate = rows[0]["candidate_id"].as_str().unwrap();
    block_services(&s);
    let receipt = s.json(".", &["search", "select", session, candidate]);
    let paper = receipt[0]["paper_id"].as_str().unwrap();
    assert_eq!(receipt[0]["delivery"], "accepted");
    let automatic = s.json(
        project,
        &[
            "completion",
            "wait",
            receipt[0]["completion_id"].as_str().unwrap(),
        ],
    );
    let complete = s.json(".", &["library", "complete", paper, "--wait"]);
    let keys = [
        (
            "--pubmed-pmid",
            "123",
            "pubmed",
            "efetch",
            json!({"pmid":"123"}),
        ),
        (
            "--europe-pmc",
            "PMC:PMC456",
            "europe_pmc",
            "core",
            json!({"europe_pmc":"PMC:PMC456"}),
        ),
    ];
    for done in [&automatic, &complete] {
        assert_cooled_completion(done);
        let attempts = done["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 3);
        for (_, _, provider, purpose, key) in &keys {
            assert!(
                attempts.iter().any(|a| {
                    let t = &a["target"];
                    t["provider"] == *provider
                        && t["purpose"] == *purpose
                        && t["version"]["europe_pmc"] == "PPR:PPR3"
                        && t["key"]["direct"] == *key
                }),
                "{done}"
            );
        }
    }
    let mut expected = vec![automatic, complete];
    for (flag, value, _, _, key) in keys {
        let done = s.json(
            project,
            &["library", "refresh", paper, flag, value, "--wait"],
        );
        assert_cooled_completion(&done);
        assert_eq!(done["attempts"].as_array().unwrap().len(), 1);
        assert_eq!(done["attempts"][0]["target"]["key"]["direct"], key);
        expected.push(done);
    }
    s.wait_for_exit();
    assert_eq!(
        s.json(".", &["completion", "history", paper]),
        json!(expected)
    );
    for (flag, value) in [
        ("--pubmed-summary", "123"),
        ("--pubmed-pmid", "77"),
        ("--europe-pmc-reverse", "123"),
    ] {
        s.failure(
            ".",
            &["library", "refresh", paper, flag, value],
            "invalid_query",
        );
    }
    for key in ["pmid:123", "PMC456"] {
        s.failure(project, &["library", "show", key], "paper_not_found");
    }
    assert_eq!(s.json(project, &["search", "history", session]), history);
    assert_eq!(s.json(project, &["search", "result", result]), original);
    assert_eq!(
        s.json(".", &["search", "select", session, candidate])[0]["completion_id"],
        serde_json::Value::Null
    );
}
