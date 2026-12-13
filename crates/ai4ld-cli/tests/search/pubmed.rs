use super::*;

#[test]
fn pubmed_exact_guide_and_validation_are_local() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let guide = s.json(".", &["search", "guide"]);
    assert!(
        guide
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["provider"] == "pubmed"
                && g["kind"] == "exact"
                && g["usage"].as_str().unwrap().contains("--pmid")
                && g["limitations"].as_str().unwrap().contains("EFetch"))
    );
    let help = s.cli(".", &["search", "exact", "--help"]);
    assert!(String::from_utf8(help.stdout).unwrap().contains("PubMed"));
    for (provider, flag, key) in [
        ("crossref", "--pmid", "123"),
        ("pubmed", "--work-id", "W1"),
        ("pubmed", "--id", "1706.03762"),
    ] {
        s.expect_exit(
            ".",
            &[
                "search",
                "exact",
                session,
                "--provider",
                provider,
                flag,
                key,
            ],
            2,
        );
    }
    for (flag, bad) in [
        ("--pmid", "PMC123"),
        ("--pmid", "0"),
        ("--doi", "10.1234/\"x"),
    ] {
        s.failure(
            ".",
            &[
                "search",
                "exact",
                session,
                "--provider",
                "pubmed",
                "--pmid",
                "123",
                flag,
                bad,
            ],
            "invalid_query",
        );
    }
    assert_eq!(s.json(".", &["search", "history", session]), json!([]));
    assert!(!s.path(".ai4ld").exists());
}

#[test]
fn offline_pubmed_selection_reload_and_targeted_refresh_via_ipc() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let app = s.path("Library/Application Support/AI4ld");
    let created = s.json(project, &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    ai4ld_core::provider::pubmed_sample(&app, session.parse().unwrap());
    let history = s.json(".", &["search", "history", session]);
    let rows = s.json(
        ".",
        &[
            "search",
            "results",
            history[0]["search_id"].as_str().unwrap(),
        ],
    );
    let id = rows[0]["candidate_id"].as_str().unwrap();
    block_services(&s);
    let receipt = s.json(project, &["search", "select", session, id]);
    let paper = receipt[0]["paper_id"].as_str().unwrap();
    assert_eq!(receipt[0]["delivery"], "accepted");
    let done = s.json(
        ".",
        &[
            "completion",
            "wait",
            receipt[0]["completion_id"].as_str().unwrap(),
        ],
    );
    assert_cooled_completion(&done);

    assert!(
        done["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["target"]["provider"] != "pubmed")
    );
    let reverse = done["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["target"]["provider"] == "europe_pmc" && a["target"]["purpose"] == "reverse")
        .unwrap();
    assert_eq!(
        reverse["problem"],
        json!({"provider":{"transport":"service_limit"}})
    );
    for (flag, purpose) in [("--pubmed-pmid", "efetch"), ("--pubmed-summary", "summary")] {
        let refreshed = s.json(
            project,
            &["library", "refresh", paper, flag, "123", "--wait"],
        );
        assert_cooled_completion(&refreshed);
        assert_eq!(refreshed["attempts"].as_array().unwrap().len(), 1);
        assert_eq!(refreshed["attempts"][0]["target"]["purpose"], purpose);
        assert_eq!(
            refreshed["attempts"][0]["problem"],
            json!({"provider":{"transport":"service_limit"}})
        );
    }
    s.wait_for_exit();
    let detail = s.json(".", &["library", "show", "pmid:123", "--abstract"]);
    assert_eq!(detail["paper_id"], paper);
    assert_eq!(
        detail["bibliography"]["abstract_text"]["value"],
        "Results: A & B"
    );
    assert_eq!(
        s.json(project, &["library", "show", "PMC567"])["paper_id"],
        paper
    );
    assert_eq!(s.json(".", &["search", "history", session]), history);
}

#[test]
#[ignore = "requires public NCBI E-utilities access"]
fn online_pubmed_pmid_and_doi_reach_one_candidate() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let result = s.json(
        "Research/study/main",
        &[
            "search",
            "exact",
            session,
            "--provider",
            "pubmed",
            "--pmid",
            "31452104",
            "--doi",
            "10.1007/978-1-4939-9752-7_10",
        ],
    );
    let id = result["search_id"].as_str().unwrap();
    let detail = s.json(".", &["search", "show", id]);
    assert_eq!(result["state"], "completed", "{detail}");
    assert_eq!(result["confirmed"], 2, "{detail}");
    assert_eq!(result["distinct_candidates"], 1);
    let rows = s.json(".", &["search", "results", id]);
    assert_two_occurrences_of_one_candidate(&rows);
    for row in rows.as_array().unwrap() {
        let record = s.json(
            ".",
            &["search", "result", row["result_id"].as_str().unwrap()],
        );
        assert_eq!(record["evidence"]["source"]["record_id"], "31452104");
        assert_eq!(record["evidence"]["doi"], "10.1007/978-1-4939-9752-7_10");
    }
}

#[test]
fn pubmed_keyword_guide_validation_and_empty_scopes_are_local() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let args = [
        "search",
        "keyword",
        id,
        "--provider",
        "pubmed",
        "--search",
        "cancer[ti]",
    ];
    let guide = s.json(".", &["search", "guide"]);
    let q = guide
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["provider"] == "pubmed" && q["kind"] == "keyword")
        .unwrap();
    let help = String::from_utf8(s.cli(".", &["search", "keyword", "--help"]).stdout).unwrap();
    for term in ["PubMed", "MeSH", "[dp]", "9999"] {
        assert!(q.to_string().contains(term) && help.contains(term));
    }
    for arg in [
        &["--scope", "preprint"][..],
        &["--topic-id", "T1"],
        &["--category", "cs.LG"],
        &["--sort", "relevance"],
    ] {
        s.expect_exit(".", &[&args[..], arg].concat(), 2);
    }
    for extra in [
        &["--search", "a) OR (b"][..],
        &["--search", "abc AND"],
        &["--search", "x[ti"],
        &["--search", " "],
        &["--search", "x", "--from", "2025-02-29"],
        &[
            "--search",
            "x",
            "--to",
            "2024-01-01",
            "--from",
            "2025-01-01",
        ],
        &["--search", "x", "--issn", "bad"],
    ] {
        s.failure(".", &[&args[..5], extra].concat(), "invalid_query");
    }
    assert_eq!(s.json(".", &["search", "history", id]), json!([]));
    let empty = s.json(".", &args);
    s.json(".", &["config", "sources", "set", "--issn", "1476-4687"]);
    let explicit = s.json(".", &[&args[..], &["--issn"]].concat());
    for summary in [empty, explicit] {
        assert_eq!(summary["empty_scope"], true);
        let detail = s.json(
            "Research/study/main",
            &["search", "show", summary["search_id"].as_str().unwrap()],
        );
        assert_eq!(
            detail["effective_scope"],
            json!({"scope":"journal","issn":[]})
        );
        assert_eq!(detail["groups"], json!([]));
    }
}

#[test]
fn offline_pubmed_keyword_scope_pages_and_selection_survive_reopen() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let app = s.path("Library/Application Support/AI4ld");
    let created = s.json(project, &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    s.json(
        ".",
        &[
            "config",
            "sources",
            "set",
            "--issn",
            "1064-3745",
            "1940-6029",
        ],
    );
    let uid = session.parse().unwrap();
    let search = ai4ld_core::provider::pubmed_keyword_sample(&app, uid).to_string();
    s.json(".", &["config", "sources", "set", "--issn", "1476-4687"]);
    let detail = s.json(project, &["search", "show", &search]);
    assert_eq!(detail["state"], "partial");
    assert!(detail["query"]["issn"].is_null());
    assert_eq!(
        detail["effective_scope"]["issn"],
        json!(["1064-3745", "1940-6029"])
    );
    assert_eq!(detail["groups"][0]["problems"], json!(["missing_pmid"]));
    assert_eq!(detail["retrieved"], 2);
    let rows = s.json(".", &["search", "results", &search]);
    assert_eq!(rows[0]["problem"], "missing_pmid");
    let id = rows[1]["candidate_id"].as_str().unwrap();
    block_services(&s);
    let job = s.json(
        project,
        &[
            "search",
            "keyword",
            session,
            "--provider",
            "pubmed",
            "--search",
            "markers[ti]",
            "--issn",
            "00280836",
            "--background",
        ],
    );
    let sid = job["search_id"].as_str().unwrap();
    assert_eq!(s.json(".", &["search", "wait", sid])["state"], "failed");
    let failed = s.json(".", &["search", "show", sid]);
    assert_eq!(failed["effective_scope"]["issn"], json!(["0028-0836"]));
    assert_eq!(
        failed["first_problem"],
        json!({"transport":"service_limit"})
    );
    let receipt = s.json(project, &["search", "select", session, id]);
    let paper = &receipt[0]["paper_id"];
    assert!(paper.is_string());
    let done = s.json(
        ".",
        &[
            "completion",
            "wait",
            receipt[0]["completion_id"].as_str().unwrap(),
        ],
    );
    assert_cooled_completion(&done);
    assert!(
        done["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["target"]["provider"] != "pubmed")
    );
    s.wait_for_exit();
    assert_eq!(
        s.json(".", &["library", "show", "pmid:123"])["paper_id"],
        *paper
    );
    let another = s.json(".", &["search", "session", "create"]);
    let another = another["session_id"].as_str().unwrap();
    fs::remove_file(app.join("provider-cooldowns.json")).unwrap();
    ai4ld_core::provider::pubmed_sample(&app, another.parse().unwrap());
    let candidates = s.json(project, &["search", "candidates", another]);
    assert_eq!(candidates[0]["paper_id"], *paper);
    assert_eq!(s.json(".", &["search", "show", &search]), detail);
}

#[test]
#[ignore = "requires public NCBI E-utilities access"]
fn online_pubmed_keyword_nature_title_and_publication_date() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    s.json(".", &["config", "sources", "set", "--issn", "0028-0836"]);
    let start = s.json(
        "Research/study/main",
        &[
            "search",
            "keyword",
            session,
            "--provider",
            "pubmed",
            "--search",
            "cancer[ti]",
            "--from",
            "2024-01-01",
            "--to",
            "2024-12-31",
            "--limit",
            "2",
            "--background",
        ],
    );
    let id = start["search_id"].as_str().unwrap();
    let result = s.json(".", &["search", "wait", id]);
    let detail = s.json(".", &["search", "show", id]);
    assert_eq!(result["state"], "completed", "{detail}");
    assert_eq!(result["valid"], 2, "{detail}");
    assert_eq!(result["limited"], true);
    assert!(detail["groups"][0]["total"].as_u64().unwrap() > 2);
    let rows = s.json(".", &["search", "results", id]);
    assert_eq!(rows.as_array().unwrap().len(), 2, "{detail}");
    for (index, row) in rows.as_array().unwrap().iter().enumerate() {
        let record = s.json(
            ".",
            &["search", "result", row["result_id"].as_str().unwrap()],
        );
        let evidence = &record["evidence"];
        assert_eq!(
            evidence["source"]["record_id"],
            detail["groups"][0]["targets"][index]["pmid"]
        );
        assert!(
            evidence["issns"]
                .as_array()
                .unwrap()
                .contains(&json!("0028-0836"))
        );
    }
}

#[test]
fn pubmed_elink_guide_validation_and_ipc_cancellation() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let session = session["session_id"].as_str().unwrap();
    let guide = s.json(".", &["search", "guide"]);
    for kind in ["citation", "related"] {
        let help = s.cli(".", &["search", kind, "--help"]);
        let help = String::from_utf8(help.stdout).unwrap();
        assert!(help.contains("PubMed") && help.contains("--pmid"));
        assert!(
            guide
                .as_array()
                .unwrap()
                .iter()
                .any(|q| q["provider"] == "pubmed"
                    && q["kind"] == kind
                    && q["usage"].as_str().unwrap().contains("--pmid"))
        );
    }
    let base = [
        "search",
        "citation",
        session,
        "--provider",
        "pubmed",
        "--direction",
        "references",
    ];
    for flag in ["--key", "--doi", "--work-id", "--omid"] {
        s.expect_exit(".", &[&base[..], &[flag, "1"]].concat(), 2);
    }
    s.expect_exit(
        ".",
        &[&base[..5], &["--direction", "cites", "--pmid", "1"]].concat(),
        2,
    );
    for (provider, flag) in [
        ("pubmed", "--doi"),
        ("pubmed", "--work-id"),
        ("openalex", "--pmid"),
    ] {
        s.expect_exit(
            ".",
            &[
                "search",
                "related",
                session,
                "--provider",
                provider,
                flag,
                "1",
            ],
            2,
        );
    }
    s.failure(
        ".",
        &[&base[..], &["--pmid", "0"]].concat(),
        "invalid_query",
    );
    let similar = [
        "search",
        "related",
        session,
        "--provider",
        "pubmed",
        "--pmid",
    ];
    s.failure(".", &[&similar[..], &["PMC1"]].concat(), "invalid_query");
    assert_eq!(s.json(".", &["search", "history", session]), json!([]));
    hold_for_cancel(&s);
    let job = s.json(
        ".",
        &[&similar[..], &["pmid:35361970", "--background"]].concat(),
    );
    let id = job["search_id"].as_str().unwrap();
    assert_eq!(
        s.json("Research/study/main", &["search", "cancel", id])["accepted"],
        true
    );
    assert_eq!(s.json(".", &["search", "wait", id])["state"], "cancelled");
    assert_eq!(
        s.json(".", &["search", "show", id])["query"]["pmid"],
        "pmid:35361970"
    );
}

fn online_elink(seed: &str, direction: Option<&str>, name: &str, expected: &str) {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let session = session["session_id"].as_str().unwrap();
    let kind = if direction.is_some() {
        "citation"
    } else {
        "related"
    };
    let mut args = vec![
        "search",
        kind,
        session,
        "--provider",
        "pubmed",
        "--pmid",
        seed,
        "--limit",
        "2",
    ];
    if let Some(direction) = direction {
        args.extend(["--direction", direction]);
    }
    let summary = s.json(".", &args);
    let id = summary["search_id"].as_str().unwrap();
    let facts = s.json("Research/study/main", &["search", "relations", id]);
    assert_eq!(facts.as_array().unwrap().len(), 2, "{summary}");
    let rows = s.json(".", &["search", "results", id]);
    assert_eq!(rows.as_array().unwrap().len(), 2, "{summary}");
    for (i, fact) in facts.as_array().unwrap().iter().enumerate() {
        assert_eq!(fact["seed"], seed);
        assert_ne!(fact["pmid"], seed);
        assert_eq!(fact["basis"], name);
        assert_eq!(fact["direction"], expected);
        assert_eq!(fact["result_id"], rows[i]["result_id"]);
        let row = s.json(
            ".",
            &["search", "result", fact["result_id"].as_str().unwrap()],
        );
        assert_eq!(row["evidence"]["source"]["record_id"], fact["pmid"]);
    }
    assert_eq!(s.json(".", &["library", "list"]), json!([]));
}

#[test]
#[ignore = "requires public NCBI E-utilities access"]
fn online_pubmed_elink_references() {
    online_elink(
        "35361970",
        Some("references"),
        "pubmed_pubmed_refs",
        "outgoing",
    );
}

#[test]
#[ignore = "requires public NCBI E-utilities access"]
fn online_pubmed_elink_citations() {
    online_elink(
        "35361970",
        Some("citations"),
        "pubmed_pubmed_citedin",
        "incoming",
    );
}

#[test]
#[ignore = "requires public NCBI E-utilities access"]
fn online_pubmed_elink_similar() {
    online_elink("35361970", None, "pubmed_pubmed", "similar");
}
