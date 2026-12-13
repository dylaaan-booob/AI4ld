use super::*;

#[test]
fn offline_arxiv_revision_select_refresh_and_history_across_processes() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let session = s.json(project, &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let app = s.path("Library/Application Support/AI4ld");
    ai4ld_core::provider::arxiv_sample(&app, id.parse().unwrap());
    let search = s.json(".", &["search", "history", id]);
    let sid = search[0]["search_id"].as_str().unwrap();
    let results = s.json(project, &["search", "results", sid]);
    let result = results[0]["result_id"].as_str().unwrap();
    let candidate = results[0]["candidate_id"].as_str().unwrap();
    let detail = s.json(".", &["search", "result", result]);
    assert_eq!(detail["evidence"]["source"]["record_id"], "1706.03762v1");
    block_services(&s);
    let receipt = s.json(project, &["search", "select", id, candidate]);
    let paper = receipt[0]["paper_id"].as_str().unwrap();
    assert_eq!(receipt[0]["delivery"], "accepted");
    let auto = s.json(
        ".",
        &[
            "completion",
            "wait",
            receipt[0]["completion_id"].as_str().unwrap(),
        ],
    );
    assert_cooled_completion(&auto);
    assert_eq!(
        auto["web"]["target"]["address"],
        "https://arxiv.org/abs/1706.03762v1"
    );
    assert_eq!(auto["web"]["problem"], "host_unavailable");

    assert_eq!(auto["attempts"][0]["target"]["purpose"], "exact");
    let refresh = s.json(
        project,
        &[
            "library",
            "refresh",
            paper,
            "--arxiv",
            "1706.03762v1",
            "--wait",
        ],
    );
    assert_cooled_completion(&refresh);
    assert!(refresh.get("web").is_none());
    assert_eq!(refresh["attempts"][0]["target"]["purpose"], "exact:v1");
    assert_eq!(
        refresh["attempts"][0]["problem"],
        json!({"provider":{"transport":"service_limit"}})
    );
    s.wait_for_exit();
    assert_eq!(
        s.json(".", &["library", "show", "arXiv:1706.03762"])["paper_id"],
        paper
    );
    assert_eq!(s.json(project, &["search", "result", result]), detail);
    assert_eq!(s.json(project, &["search", "history", id]), search);
    assert_eq!(
        s.json(".", &["completion", "history", paper])
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
#[ignore = "requires public arXiv Atom API access"]
fn online_arxiv_latest_select_then_verify_v1() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let exact = |key| {
        s.json(
            project,
            &["search", "exact", id, "--provider", "arxiv", "--id", key],
        )
    };
    let latest = exact("1706.03762");
    assert_eq!(latest["confirmed"], 1, "{latest}");
    let rows = s.json(
        ".",
        &["search", "results", latest["search_id"].as_str().unwrap()],
    );
    let candidate = rows[0]["candidate_id"].as_str().unwrap();
    let selected = s.json(project, &["search", "select", id, candidate]);
    let paper = s.json(".", &["library", "show", "1706.03762"]);
    assert_eq!(paper["paper_id"], selected[0]["paper_id"]);
    assert_eq!(paper["title"], "Attention Is All You Need");
    assert_eq!(
        paper["preprints"][0]["bibliography_revision"]["record"],
        json!({"arxiv":"1706.03762"})
    );
    let first = exact("1706.03762v1");
    let rows = s.json(
        ".",
        &["search", "results", first["search_id"].as_str().unwrap()],
    );
    assert_eq!(rows[0]["candidate_id"], candidate);
    let detail = s.json(
        project,
        &["search", "result", rows[0]["result_id"].as_str().unwrap()],
    );
    assert_eq!(detail["evidence"]["source"]["record_id"], "1706.03762v1");
    assert_eq!(
        s.json(".", &["library", "show", "1706.03762v1"])["preprints"][0]["bibliography_revision"],
        paper["preprints"][0]["bibliography_revision"]
    );
}

#[test]
fn arxiv_keyword_interrupt_preserves_the_background_query_until_session_deletion() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    s.json(
        ".",
        &["config", "sources", "set", "--arxiv", "cs.LG", "cs.CL"],
    );
    hold_for_cancel(&s);
    let base = ["search", "keyword", id, "--provider", "arxiv"];
    let result = s.json(
        project,
        &[
            &base[..],
            &[
                "--category",
                "cs.LG",
                "--sort-by",
                "lastUpdatedDate",
                "--sort-order",
                "ascending",
                "--background",
            ],
        ]
        .concat(),
    );
    let background = result["search_id"].as_str().unwrap();
    assert_eq!(result["delivery"], "accepted");
    s.json(".", &["config", "sources", "set", "--arxiv", "math.AG"]);
    let sync = child(
        &s,
        &[&base[..], &["--from", "2024-01-01", "--to", "2024-01-31"]].concat(),
    );
    run::until(|| s.json(project, &["search", "history", id])[1]["state"] == "running");
    assert!(
        s.command("/bin/kill", ".")
            .args(["-INT", &sync.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    let output = sync.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let diagnostic: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    let cancelled = diagnostic["search_id"].as_str().unwrap();
    assert_eq!(
        s.json(project, &["search", "wait", cancelled])["state"],
        "cancelled"
    );
    let saved = s.json(".", &["search", "show", cancelled]);
    assert_eq!(
        saved["groups"][0]["filter"],
        "submittedDate:[202401010000 TO 202401312359]"
    );
    let other = s.json(".", &["search", "show", background]);
    assert_eq!(other["state"], "running");
    assert_eq!(other["query"]["category"], "cs.LG");
    assert_eq!(other["query"]["sort_by"], "lastUpdatedDate");
    s.json(project, &["search", "session", "delete", id]);
    s.wait_for_exit();
    s.failure(".", &["search", "status", background], "search_not_found");
}

#[test]
fn offline_arxiv_keyword_reloads_occurrences_and_blocks_a_late_page_after_cli_deletion() {
    use ai4ld_core::provider::{arxiv_keyword_sample, arxiv_sample};
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let session = s.json(project, &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let app = s.path("Library/Application Support/AI4ld");
    let first = arxiv_keyword_sample(&app, id.parse().unwrap(), || {}).unwrap();
    let search = first.search_id.to_string();
    let rows = s.json(".", &["search", "results", &search, "--limit", "1"]);
    assert_eq!(rows[0]["first"], true);
    let candidate = rows[0]["candidate_id"].as_str().unwrap();
    arxiv_sample(&app, id.parse().unwrap());
    let history = s.json(project, &["search", "history", id]);
    assert_eq!(history[0]["kind"], "keyword");
    assert_eq!(history[1]["new_candidates"], 0);
    let exact = s.json(
        ".",
        &[
            "search",
            "results",
            history[1]["search_id"].as_str().unwrap(),
        ],
    );
    assert_eq!(exact[0]["candidate_id"], candidate);
    let late = arxiv_keyword_sample(&app, id.parse().unwrap(), || {
        block_services(&s);
        let selected = s.json(project, &["search", "select", id, candidate]);
        assert_eq!(selected[0]["delivery"], "accepted");
        let done = s.json(
            ".",
            &[
                "completion",
                "wait",
                selected[0]["completion_id"].as_str().unwrap(),
            ],
        );
        assert_cooled_completion(&done);

        s.json(project, &["search", "session", "delete", id]);
    });
    assert_eq!(
        late.unwrap_err().kind,
        ai4ld_core::ErrorKind::SearchSessionNotFound
    );
    s.failure(".", &["search", "show", &search], "search_not_found");
    assert_eq!(
        s.json(".", &["library", "show", "1706.03762"])["title"],
        "Updated sample"
    );
}

#[test]
#[ignore = "requires public arXiv Atom API access"]
fn online_arxiv_keyword_category_keeps_native_order_and_raw_limit() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let call = s.json(
        project,
        &[
            "search",
            "keyword",
            id,
            "--provider",
            "arxiv",
            "--category",
            "cs.LG",
            "--limit",
            "2",
            "--background",
        ],
    );
    let search = call["search_id"].as_str().unwrap();
    let done = s.json(".", &["search", "wait", search]);
    s.wait_for_exit();
    let saved = s.json(project, &["search", "show", search]);
    assert_eq!(done["state"], "completed", "{saved}");
    assert_eq!(done["retrieved"], 2);
    assert_eq!(done["valid"], 2);
    assert_eq!(done["limited"], true);
    assert!(saved["groups"][0]["total"].as_u64().unwrap() > 2);
    assert_eq!(saved["groups"][0]["filter"], "cat:cs.LG");
    let rows = s.json(".", &["search", "results", search]);
    assert_eq!(rows.as_array().unwrap().len(), 2);
    for i in 0..2 {
        assert_eq!(rows[i]["index"], i);
        let detail = s.json(
            project,
            &["search", "result", rows[i]["result_id"].as_str().unwrap()],
        );
        let ev = &detail["evidence"];
        assert!(
            ev["discovery"]["arxiv"]["categories"]
                .as_array()
                .unwrap()
                .contains(&json!("cs.LG"))
        );
        assert!(
            ev["source"]["record_id"]
                .as_str()
                .unwrap()
                .ends_with(ev["discovery"]["version"].as_str().unwrap())
        );
    }
}
