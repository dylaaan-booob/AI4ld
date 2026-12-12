mod common;
#[path = "common/run.rs"]
mod run;
use run::RunSandbox;
use serde_json::json;
use std::fs;

#[test]
fn failed_search_runs_alongside_a_run_and_history_survives_restart() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let args = [
        "search",
        "exact",
        id,
        "--provider",
        "crossref",
        "--doi",
        "10.1234/a",
    ];
    // Deny access locally, before transport. This test must never require the network.
    let private = s.path("Library/Application Support/AI4ld/private");
    fs::write(&private, "not a private directory").unwrap();
    let script = r#"for i in {1..200}; do
        [ -f "$HOME/release" ] && exit 0
        /bin/sleep 0.05
    done
    exit 1"#;
    let run = s.json(project, &["run", "start", "--", "/bin/bash", "-c", script]);
    let failed = s.failure(".", &args, "search_failed");
    fs::write(s.path("release"), "").unwrap();
    assert_eq!(s.finished(run["run_id"].as_str().unwrap())["exit_code"], 0);
    let search = failed["search_id"].as_str().unwrap();
    s.wait_for_exit();
    let detail = s.json(project, &["search", "show", search]);
    assert_eq!(detail["state"], "failed");
    assert_eq!(detail["session_id"], id);
    assert_eq!(
        detail["groups"][0]["problems"],
        json!([{"transport":"no_access"}])
    );
    assert_eq!(detail["query"]["doi"], json!(["10.1234/a"]));
    assert_eq!(
        s.json(project, &["search", "history", id])[0]["search_id"],
        search
    );
    assert_eq!(s.json(".", &["search", "results", search]), json!([]));
    assert_eq!(s.json(".", &["search", "candidates", id]), json!([]));
    assert!(!s.path(".ai4ld/exec.sock").exists());
    let second = s.failure(project, &args, "search_failed");
    assert_ne!(second["search_id"], search);
    assert_eq!(
        s.json(
            ".",
            &["search", "history", id, "--offset", "1", "--limit", "1"]
        )[0]["search_id"],
        second["search_id"]
    );
}

#[test]
#[ignore = "requires public Crossref API access"]
fn online_crossref_single_then_batch_discovery_and_cleanup() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let a = "10.1038/nature12373";
    let b = "10.1038/nature14539";
    let first = s.json(
        ".",
        &["search", "exact", id, "--provider", "crossref", "--doi", a],
    );
    assert_eq!(first["state"], "completed");
    assert_eq!(first["new_candidates"], 1);
    s.wait_for_exit();
    let second = s.json(
        project,
        &[
            "search",
            "exact",
            id,
            "--provider",
            "crossref",
            "--doi",
            a,
            b,
        ],
    );
    assert_eq!(second["state"], "completed");
    assert_eq!(second["retrieved"], 2);
    assert_eq!(second["new_candidates"], 1);
    let search = second["search_id"].as_str().unwrap();
    let results = s.json(".", &["search", "results", search]);
    assert_eq!(results.as_array().unwrap().len(), 2);
    let new = s.json(".", &["search", "results", search, "--first"]);
    assert_eq!(new[0]["doi"], b);
    assert_eq!(new.as_array().unwrap().len(), 1);
    let candidates = s.json(project, &["search", "candidates", id]);
    assert_eq!(candidates.as_array().unwrap().len(), 2);
    assert_eq!(candidates[0]["doi"], a);
    assert_eq!(candidates[0]["decision"], "pending");
    let candidate = candidates[0]["candidate_id"].as_str().unwrap();
    let detail = s.json(".", &["search", "candidate", candidate]);
    assert_eq!(detail["candidate_id"], candidate);
    assert!(detail["evidence"]["abstract_text"].is_null());
    let result = new[0]["result_id"].as_str().unwrap();
    let row = s.json(project, &["search", "result", result, "--abstract"]);
    assert_eq!(row["evidence"]["doi"], b);
    assert_eq!(s.json(".", &["library", "list"]), json!([]));
    s.json(".", &["search", "session", "delete", id]);
    s.failure(".", &["search", "candidate", candidate], "search_not_found");
    s.failure(".", &["search", "show", search], "search_not_found");
    s.failure(".", &["search", "result", result], "search_not_found");
}

#[test]
fn query_guide_and_invalid_queries_are_local() {
    let s = common::Sandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let guide = s.json(".", &["search", "guide"]);
    assert_eq!(guide[0]["provider"], "crossref");
    assert_eq!(guide[0]["kind"], "exact");
    assert_eq!(guide[0]["required"], json!(["doi"]));
    s.expect_exit(".", &["search", "exact", id, "--doi", "10.1234/a"], 2);
    s.failure(
        ".",
        &[
            "search",
            "exact",
            id,
            "--provider",
            "crossref",
            "--doi",
            "10.1234/a",
            "invalid",
        ],
        "invalid_query",
    );
    assert_eq!(s.json(".", &["search", "history", id]), json!([]));
    assert!(!s.path(".ai4ld").exists());
}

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
