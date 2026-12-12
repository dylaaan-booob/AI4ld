use super::*;

#[test]
fn offline_rxiv_interval_exact_and_promotion_keep_the_note_and_revision_history() {
    let s = RunSandbox::new();
    let cwd = "Research/study/main";
    let session = s.json(cwd, &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let app = s.path("Library/Application Support/AI4ld");
    block_services(&s);
    let doi = "10.1101/339747";
    let range = [
        "search",
        "interval",
        id,
        "--provider",
        "biorxiv",
        "--from",
        "2018-01-01",
        "--to",
        "2018-01-21",
        "--category",
        "cell_biology",
        "--background",
    ];
    let exact = [
        "search",
        "exact",
        id,
        "--provider",
        "biorxiv",
        "--doi",
        doi,
        "--background",
    ];
    for args in [&range[..], &exact[..]] {
        let submitted = s.json(".", args);
        let done = s.json(
            cwd,
            &["search", "wait", submitted["search_id"].as_str().unwrap()],
        );
        assert_eq!(done["state"], "failed");
        assert_eq!(done["first_problem"], json!({"transport":"service_limit"}));
    }
    let sample = |exact| {
        fs::remove_file(app.join("provider-cooldowns.json")).unwrap();
        let search = ai4ld_core::provider::rxiv_sample(&app, id.parse().unwrap(), exact);
        block_services(&s);
        search
    };
    let interval = sample(false);
    let rows = s.json(cwd, &["search", "results", &interval.to_string()]);
    let first = rows[0]["result_id"].as_str().unwrap();
    let candidate = rows[0]["candidate_id"].as_str().unwrap();
    let selected = s.json(".", &["search", "select", id, candidate]);
    let paper = selected[0]["paper_id"].as_str().unwrap();
    let done = s.json(
        cwd,
        &[
            "completion",
            "wait",
            selected[0]["completion_id"].as_str().unwrap(),
        ],
    );
    assert_eq!(selected[0]["delivery"], "accepted");
    assert_cooled_completion(&done);
    assert!(
        done["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["target"]["provider"] == "biorxiv")
    );
    let base = s.json(".", &["library", "note", "read", paper, "--base"]);
    fs::write(s.path("base.json"), base.to_string()).unwrap();
    fs::write(s.path("note.md"), "Keep this").unwrap();
    s.json(
        ".",
        &[
            "library",
            "note",
            "save",
            paper,
            "--base",
            "base.json",
            "--proposed",
            "note.md",
        ],
    );
    let lookup = sample(true);
    let rows = s.json(".", &["search", "results", &lookup.to_string()]);
    assert_eq!(rows[0]["candidate_id"], candidate);
    assert_eq!(s.json(cwd, &["library", "show", doi])["title"], "Revised");
    let refresh = s.json(
        cwd,
        &["library", "refresh", paper, "--biorxiv", doi, "--wait"],
    );
    assert_cooled_completion(&refresh);

    assert_eq!(refresh["attempts"].as_array().unwrap().len(), 1);
    fs::remove_file(app.join("provider-cooldowns.json")).unwrap();
    ai4ld_core::provider::crossref_sample(&app, id.parse().unwrap());
    block_services(&s);
    s.wait_for_exit();
    let detail = s.json(cwd, &["library", "show", "10.1234/example"]);
    assert_eq!(detail["paper_id"], paper);
    assert_eq!(detail["title"], "Example");
    assert_eq!(
        detail["timeline"]["first_public"],
        json!({"day":[2018,1,21]})
    );
    assert_eq!(detail["preprints"][0]["title"], "Revised");
    assert_eq!(
        detail["preprints"][0]["bibliography"]["discovery"][0]["value"]["locations"][0]["target"],
        json!({"biorxiv":doi})
    );
    assert_eq!(
        s.cli(cwd, &["library", "note", "read", paper]).stdout,
        b"Keep this"
    );
    assert_eq!(
        s.json(".", &["search", "result", first])["evidence"]["title"],
        "Early"
    );
    assert_eq!(
        s.json(cwd, &["search", "select", id, candidate])[0]["paper_id"],
        paper
    );
    s.json(".", &["search", "session", "delete", id]);
    let saved = s.json(cwd, &["library", "show", doi]);
    assert_eq!(saved["paper_id"], paper);
    assert_eq!(saved["title"], "Example");
    assert_eq!(
        s.cli(".", &["library", "note", "read", paper]).stdout,
        b"Keep this"
    );
    let article = &saved["bibliography"]["publication_sources"][0];
    assert_eq!(article["source"]["provider"], "crossref");
    assert_eq!(article["source"]["record_id"], "10.1234/example");
    assert!(article["source"]["observed_at"].as_u64().unwrap() > 0);
    assert_eq!(article["value"]["kind"], "journal");
    assert_eq!(article["value"]["name"], "Nature");
    assert_eq!(
        article["value"]["issns"],
        json!([
            {"value":"0028-0836","role":"print"},
            {"value":"1476-4687","role":"electronic"}
        ])
    );
    let draft = &saved["preprints"][0]["bibliography"]["publication_sources"];
    assert_eq!(draft.as_array().unwrap().len(), 2);
    for (i, version) in ["v1", "v2"].iter().enumerate() {
        assert_eq!(draft[i]["source"]["provider"], "biorxiv");
        assert_eq!(draft[i]["value"]["name"], "bioRxiv");
        assert_eq!(draft[i]["value"]["kind"], "preprint_platform");
        assert_eq!(draft[i]["value"]["version"], *version);
    }
}

#[test]
#[ignore = "requires public bioRxiv details API access for both servers"]
fn online_rxiv_biorxiv_interval_and_medrxiv_exact() {
    let s = RunSandbox::new();
    let cwd = "Research/study/main";
    let session = s.json(cwd, &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let interval = [
        "search",
        "interval",
        id,
        "--provider",
        "biorxiv",
        "--from",
        "2025-03-21",
        "--to",
        "2025-03-28",
        "--category",
        "cell_biology",
        "--limit",
        "2",
        "--background",
    ];
    let exact = [
        "search",
        "exact",
        id,
        "--provider",
        "medrxiv",
        "--doi",
        "10.1101/2020.09.09.20191205",
        "--background",
    ];
    for args in [&interval[..], &exact[..]] {
        let call = s.json(".", args);
        let search = call["search_id"].as_str().unwrap();
        let done = s.json(cwd, &["search", "wait", search]);
        let saved = s.json(".", &["search", "show", search]);
        eprintln!("{saved}");
        assert_eq!(done["state"], "completed", "{saved}");
        let rows = s.json(cwd, &["search", "results", search]);
        let sid = rows[0]["result_id"].as_str().unwrap();
        let first = s.json(".", &["search", "result", sid]);
        let ev = &first["evidence"];
        assert_eq!(ev["source"]["provider"], args[4]);
        if args[1] == "interval" {
            assert!(done["retrieved"].as_u64().unwrap() > 2);
            assert_eq!(done["limited"], true);
            assert_eq!(done["included"], 2);
            assert_eq!(done["valid"], 2);
            assert_eq!(ev["keywords"], json!(["cell biology"]));
        } else {
            assert_eq!(done["distinct_candidates"], 1);
            assert!(done["valid"].as_u64().unwrap() >= 2);
            assert_eq!(ev["doi"], "10.1101/2020.09.09.20191205");
            assert_eq!(ev["published_dois"], json!(["10.1038/s41467-021-21444-5"]));
        }
    }
}
