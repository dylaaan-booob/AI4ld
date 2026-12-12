mod common;
#[path = "common/network.rs"]
mod network;
use network::{child, cool_crossref, service};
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
fn background_receipt_and_reading_a_failed_outcome_succeed_independently() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    fs::write(
        s.path("Library/Application Support/AI4ld/private"),
        "inaccessible",
    )
    .unwrap();
    let receipt = s.json(
        ".",
        &[
            "search",
            "exact",
            id,
            "--provider",
            "crossref",
            "--doi",
            "10.1234/a",
            "--background",
        ],
    );
    let search = receipt["search_id"].as_str().unwrap();
    assert_eq!(receipt["delivery"], "accepted");
    let outcome = s.json("Research/study/main", &["search", "wait", search]);
    assert_eq!(outcome["state"], "failed");
    assert_eq!(outcome["first_problem"], json!({"transport":"no_access"}));
    s.wait_for_exit();
    assert_eq!(s.json(".", &["search", "status", search]), outcome);
    assert_eq!(s.json(".", &["search", "wait", search]), outcome);
    assert!(!s.path(".ai4ld/exec.sock").exists());
    s.failure(".", &["search", "wait", id], "search_not_found");
}

fn cooling(s: &RunSandbox) -> String {
    let session = s.json(".", &["search", "session", "create"]);
    cool_crossref(s);
    session["session_id"].as_str().unwrap().to_owned()
}

fn background(s: &RunSandbox, session: &str) -> String {
    let receipt = s.json(
        ".",
        &[
            "search",
            "exact",
            session,
            "--provider",
            "crossref",
            "--doi",
            "10.1234/a",
            "--background",
        ],
    );
    receipt["search_id"].as_str().unwrap().to_owned()
}

#[test]
fn interrupted_wait_leaves_the_executor_and_other_waiters_until_explicit_cancel() {
    let s = RunSandbox::new();
    // Check the control entry point before submitting work.
    let session = cooling(&s);
    s.failure(".", &["search", "cancel", &session], "search_not_found");
    let id = background(&s, &session);
    let waiter = child(&s, &["search", "wait", &id]);
    let interrupted = child(&s, &["search", "wait", &id]);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let running = s.json(".", &["search", "status", &id]);
    s.cli(
        "Research/study/main",
        &["run", "start", "--wait", "--", "/usr/bin/true"],
    );
    s.command("/bin/kill", ".")
        .args(["-INT", &interrupted.id().to_string()])
        .status()
        .unwrap();
    let interrupted = interrupted.wait_with_output().unwrap();
    let after = s.json(".", &["search", "status", &id]);
    let cancel = s.json("Research/study/main", &["search", "cancel", &id]);
    let outcome = waiter.wait_with_output().unwrap();
    assert_eq!(running["state"], "running");
    assert_eq!(after, running);
    assert_eq!(interrupted.status.code(), Some(1));
    assert!(interrupted.stdout.is_empty());
    let diagnostic: serde_json::Value = serde_json::from_slice(&interrupted.stderr).unwrap();
    assert_eq!(diagnostic["search_id"], id);
    assert_eq!(diagnostic["code"], "search_interrupted");
    assert_eq!(cancel, json!({"search_id":id,"accepted":true}));
    assert!(outcome.status.success());
    let done: serde_json::Value = serde_json::from_slice(&outcome.stdout).unwrap();
    assert_eq!(done["state"], "cancelled");
    assert_eq!(s.json(".", &["search", "cancel", &id])["accepted"], false);
}

#[test]
fn failed_handoff_preserves_the_query_without_claiming_acceptance() {
    use std::os::unix::fs::PermissionsExt;
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    fs::create_dir(s.path(".ai4ld")).unwrap();
    fs::set_permissions(s.path(".ai4ld"), fs::Permissions::from_mode(0o755)).unwrap();
    let err = s.failure(
        ".",
        &[
            "search",
            "exact",
            id,
            "--provider",
            "crossref",
            "--doi",
            "10.1234/a",
            "--background",
        ],
        "runtime_error",
    );
    let search = err["search_id"].as_str().unwrap();
    let detail = s.json(".", &["search", "show", search]);
    assert_eq!(detail["session_id"], id);
    assert_eq!(detail["query"]["doi"], json!(["10.1234/a"]));
    assert_eq!(detail["delivery"], "unconfirmed");
    assert_eq!(detail["state"], "failed");
    assert!(detail["groups"].as_array().unwrap().is_empty());
    assert_eq!(
        s.json(".", &["search", "wait", search])["execution_problem"],
        "handoff_failed"
    );
}

#[test]
fn lost_runtime_is_detected_even_when_another_runtime_has_started() {
    let s = RunSandbox::new();
    let session = cooling(&s);
    let mut runtime = service(&s);
    let search = background(&s, &session);
    let wait = child(&s, &["search", "wait", &search]);
    runtime.kill().unwrap();
    runtime.wait().unwrap();
    let mut successor = service(&s);
    let output = wait.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let done: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(done["state"], "failed");
    assert_eq!(done["delivery"], "accepted");
    assert_eq!(done["execution_problem"], "executor_lost");
    assert!(done["finished_at_ms"].is_null());
    assert_eq!(s.json(".", &["search", "history", &session])[0], done);
    assert!(successor.wait().unwrap().success());
    assert_eq!(s.json(".", &["search", "status", &search]), done);
}

#[test]
fn interrupting_synchronous_search_withdraws_only_its_own_request() {
    let s = RunSandbox::new();
    let session = cooling(&s);
    let sibling_session = s.json(".", &["search", "session", "create"]);
    let sibling = background(&s, sibling_session["session_id"].as_str().unwrap());
    let sync = child(
        &s,
        &[
            "search",
            "exact",
            &session,
            "--provider",
            "crossref",
            "--doi",
            "10.1234/a",
        ],
    );
    run::until(|| s.json(".", &["search", "history", &session])[0]["state"] == "running");
    assert!(
        s.command("/bin/kill", ".")
            .args(["-INT", &sync.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    let output = sync.wait_with_output().unwrap();
    let status = s.json(".", &["search", "status", &sibling]);
    s.cli(
        ".",
        &[
            "search",
            "session",
            "delete",
            sibling_session["session_id"].as_str().unwrap(),
        ],
    );
    assert_eq!(status["state"], "running");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty());
    let diagnostic: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    let id = diagnostic["search_id"].as_str().unwrap();
    assert_eq!(s.json(".", &["search", "wait", id])["state"], "cancelled");
    s.wait_for_exit();
    s.failure(".", &["search", "status", &sibling], "search_not_found");
}

#[test]
fn lost_background_receipt_is_recovered_from_the_record_even_if_execution_failed() {
    use std::io::{Read, Write};
    use std::os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    };
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    fs::write(
        s.path("Library/Application Support/AI4ld/private"),
        "inaccessible",
    )
    .unwrap();
    let mut runtime = service(&s);
    // Forward the real handshake and submission, then drop the reply before
    // it reaches the CLI. Keep the service socket ready for normal cleanup.
    let socket = s.path(".ai4ld/exec.sock");
    let real = s.path(".ai4ld/real.sock");
    fs::rename(&socket, &real).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let client = child(
        &s,
        &[
            "search",
            "exact",
            id,
            "--provider",
            "crossref",
            "--doi",
            "10.1234/a",
            "--background",
        ],
    );
    let (mut incoming, _) = listener.accept().unwrap();
    fs::rename(&real, &socket).unwrap();
    let mut upstream = UnixStream::connect(&socket).unwrap();
    let mut version = [0];
    upstream.read_exact(&mut version).unwrap();
    let pending = s.json(".", &["search", "history", id]);
    assert_eq!(pending[0]["delivery"], "recorded");
    assert_eq!(pending[0]["state"], "recorded");
    incoming.write_all(&version).unwrap();
    let mut forward = upstream.try_clone().unwrap();
    let mut from_client = incoming.try_clone().unwrap();
    let relay = std::thread::spawn(move || std::io::copy(&mut from_client, &mut forward));
    upstream.read_exact(&mut [0]).unwrap();
    run::until(|| s.json(".", &["search", "history", id])[0]["state"] == "failed");
    incoming.shutdown(std::net::Shutdown::Both).unwrap();
    relay.join().unwrap().unwrap();
    let output = client.wait_with_output().unwrap();
    assert!(runtime.wait().unwrap().success());
    assert!(output.status.success(), "{output:?}");
    let receipt: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["delivery"], "accepted");
    let history = s.json(".", &["search", "history", id]);
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(receipt["search_id"], pending[0]["search_id"]);
    assert_eq!(receipt["search_id"], history[0]["search_id"]);
}

#[test]
fn background_submission_near_idle_exit_is_delivered_once() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    fs::write(
        s.path("Library/Application Support/AI4ld/private"),
        "inaccessible",
    )
    .unwrap();
    for delay in [0, 980, 1000, 1020] {
        std::thread::sleep(std::time::Duration::from_millis(delay));
        let search = background(&s, id);
        assert_eq!(s.json(".", &["search", "wait", &search])["state"], "failed");
    }
    assert_eq!(
        s.json(".", &["search", "history", id])
            .as_array()
            .unwrap()
            .len(),
        4
    );
}

#[test]
#[ignore = "requires public Crossref API access"]
fn online_background_crossref_can_be_read_in_another_directory() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let receipt = s.json(
        ".",
        &[
            "search",
            "exact",
            id,
            "--provider",
            "crossref",
            "--doi",
            "10.1038/nature12373",
            "--background",
        ],
    );
    let search = receipt["search_id"].as_str().unwrap();
    let done = s.json("Research/study/main", &["search", "wait", search]);
    assert_eq!(done["state"], "completed", "{done}");
    assert_eq!(done["valid"], 1);
    assert_eq!(
        s.json(".", &["search", "results", search])[0]["doi"],
        "10.1038/nature12373"
    );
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
    assert_eq!(s.json(".", &["search", "wait", related])["state"], "failed");
    s.wait_for_exit();
    let detail = s.json("Research/study/main", &["search", "show", search]);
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
    assert_eq!(
        show(&override_)["effective_scope"]["issn"],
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
        &["journal", "--source-id", "S2"],
        &["preprint", "--issn"],
        &["journal", "--search", "abc", "--search-exact", "abc"],
        &["journal", "--limit", "0"],
    ] {
        s.expect_exit(".", &[&args[..], wrong].concat(), 2);
    }
    for invalid in [
        &["conference", "--source-id", "S2"][..],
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
#[ignore = "requires public Crossref API access"]
fn online_concurrent_selections_and_reselection_share_only_live_paper_notes() {
    let s = RunSandbox::new();
    let doi = "10.3390/su16177745";
    let session = s.json(".", &["search", "session", "create"]);
    let session = session["session_id"].as_str().unwrap();
    s.json(
        ".",
        &[
            "search",
            "exact",
            session,
            "--provider",
            "crossref",
            "--doi",
            doi,
        ],
    );
    check_concurrent_selection(&s, session, doi);
}

#[test]
fn offline_select_shares_uuid_and_completion_across_processes() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let session = session["session_id"].as_str().unwrap();
    ai4ld_core::provider::crossref_sample(
        &s.path("Library/Application Support/AI4ld"),
        session.parse().unwrap(),
    );
    check_concurrent_selection(&s, session, "10.1234/example");
}

fn check_concurrent_selection(s: &RunSandbox, session: &str, doi: &str) {
    use ai4ld_core::library::Library;
    use std::thread;
    let project = "Research/study/main";
    let research = s.path(project).join("WORKSPACE.md");
    let original = fs::read(&research).unwrap();
    let candidates = s.json(".", &["search", "candidates", session]);
    assert_eq!(candidates[0]["decision"], "pending");
    let id = candidates[0]["candidate_id"].as_str().unwrap();
    s.wait_for_exit();
    // Block subsequent network access so completion cannot race the deletion preview.
    fs::write(
        s.path("Library/Application Support/AI4ld/private"),
        "blocked",
    )
    .unwrap();
    let select = |dir: &str| s.json(dir, &["search", "select", session, id, session, id]);
    let (a, b) = thread::scope(|scope| {
        let first = scope.spawn(|| select(project));
        (select("."), first.join().unwrap())
    });
    assert_eq!(a.as_array().unwrap().len(), 2);
    assert_eq!(a[1]["outcome"], "not_found");
    assert_eq!(a[0]["paper_id"], b[0]["paper_id"]);
    assert_eq!(
        s.json(project, &["search", "candidate", id])["decision"],
        "selected"
    );
    assert_ne!(a[0]["outcome"] == "created", b[0]["outcome"] == "created");
    let lib = Library::in_app_dir(&s.path("Library/Application Support/AI4ld"));
    let paper = lib.get(doi).unwrap().paper_id;
    let created = if a[0]["outcome"] == "created" {
        &a[0]
    } else {
        &b[0]
    };
    assert_eq!(created["delivery"], "accepted");
    let task = s.json(
        project,
        &[
            "completion",
            "wait",
            created["completion_id"].as_str().unwrap(),
        ],
    );
    assert_eq!(task["state"], "failed");
    let attempts = task["attempts"].as_array().unwrap();
    assert!(
        attempts
            .iter()
            .any(|a| a["target"]["provider"] == "openalex" && a["target"]["purpose"] == "exact")
    );
    assert!(
        attempts
            .iter()
            .any(|a| a["target"]["provider"] == "crossref" && a["target"]["purpose"] == "reverse")
    );
    assert_eq!(
        s.json(".", &["completion", "history", &paper.to_string()])
            .as_array()
            .unwrap()
            .len(),
        1
    );
    lib.save_note(paper, &lib.read_note(paper).unwrap(), "Keep")
        .unwrap();
    assert_eq!(select(project)[0]["paper_id"], paper.to_string());
    assert_eq!(lib.read_note(paper).unwrap().markdown, "Keep");
    s.wait_for_exit();
    lib.delete(paper, lib.delete_preview(paper).unwrap().revision)
        .unwrap();
    let detail = s.json(project, &["search", "candidate", id]);
    assert_eq!(detail["decisions"][0]["paper_id"], paper.to_string());
    assert_eq!(detail["decisions"][0]["paper_exists"], false);
    assert!(detail["paper_id"].is_null());
    assert_ne!(select(".")[0]["paper_id"], paper.to_string());
    assert!(
        lib.read_note(lib.get(doi).unwrap().paper_id)
            .unwrap()
            .markdown
            .is_empty()
    );
    s.json(".", &["search", "session", "delete", session]);
    assert_eq!(
        s.json(project, &["library", "list"])
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(fs::read(research).unwrap(), original);
}

#[test]
#[ignore = "requires OpenAlex and Crossref API access"]
fn online_openalex_preprint_select_and_crossref_completion() {
    let s = RunSandbox::new();
    let pre = "10.48550/arxiv.1102.1523";
    let journal = "10.1109/mcse.2011.37";
    let session = s.json(".", &["search", "session", "create"]);
    let session = session["session_id"].as_str().unwrap();
    let found = s.json(
        ".",
        &[
            "search",
            "exact",
            session,
            "--provider",
            "openalex",
            "--doi",
            pre,
        ],
    );
    let detail = s.json(
        ".",
        &["search", "show", found["search_id"].as_str().unwrap()],
    );
    let target = &detail["groups"][0]["targets"][0];
    assert_eq!(target["status"], "matched", "{detail}");
    assert_eq!(target["location_matches"][0]["work_id"], "W2146292423");
    let candidates = s.json(".", &["search", "candidates", session]);
    assert_eq!(candidates.as_array().unwrap().len(), 1);
    assert_eq!(candidates[0]["doi"], journal);
    assert_eq!(s.json(".", &["library", "list"]), json!([]));
    let selected = s.json(
        ".",
        &[
            "search",
            "select",
            session,
            candidates[0]["candidate_id"].as_str().unwrap(),
        ],
    );
    let paper_id = selected[0]["paper_id"].as_str().unwrap();
    let job = selected[0]["completion_id"].as_str().unwrap();
    s.json(".", &["search", "session", "delete", session]);
    let done = s.json("Research/study/main", &["completion", "wait", job]);
    assert_eq!(done["state"], "completed", "{done}");
    assert!(
        done["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["target"]["provider"] == "crossref" && a["status"] == "matched")
    );
    let paper = s.json(".", &["library", "show", pre]);
    assert_eq!(paper["paper_id"], paper_id);
    assert_eq!(paper["primary_identity"], json!({"doi":journal}));
    assert_eq!(
        paper,
        s.json("Research/study/main", &["library", "show", journal])
    );
    let next = s.json(".", &["library", "complete", paper_id, "--wait"]);
    assert_eq!(next["attempts"], json!([]));
}

#[test]
#[ignore = "requires Crossref and OpenAlex API access"]
fn online_crossref_reverse_finds_optica_preprints_with_uppercase_relation_object() {
    use ai4ld_core::library::{Admission, Library, Metadata, Publication, PublicationType};
    let s = RunSandbox::new();
    let lib = Library::in_app_dir(&s.path("Library/Application Support/AI4ld"));
    let doi = "10.1364/oe.572415";
    let Admission::Created(paper) = lib
        .admit(Publication {
            title: Some("Optics Express article"),
            doi: Some(doi),
            metadata: Metadata {
                publication_type: Some(PublicationType::Journal),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let done = s.json(
        ".",
        &[
            "library",
            "refresh",
            &paper.paper_id.to_string(),
            "--reverse",
            doi,
            "--wait",
        ],
    );
    let reverse = done["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["target"]["purpose"] == "reverse")
        .collect::<Vec<_>>();
    assert_eq!(reverse.len(), 1);
    assert_eq!(reverse[0]["status"], "matched", "{done}");
    for draft in [
        "10.1364/opticaopen.29459153",
        "10.1364/opticaopen.29459153.v1",
    ] {
        assert_eq!(lib.get(draft).unwrap().paper_id, paper.paper_id);
    }
}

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
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(50);
    fs::write(
        s.path("Library/Application Support/AI4ld/provider-cooldowns.json"),
        json!({"opencitations-service":deadline}).to_string(),
    )
    .unwrap();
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

#[test]
#[ignore = "requires public OpenCitations Index and Crossref API access"]
fn online_opencitations_native_seeds_and_explicit_crossref_followup() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let mut followup = None;
    for (flag, value) in [
        ("--doi", "10.7717/peerj-cs.421"),
        ("--pmid", "33817056"),
        ("--omid", "br/06101801781"),
    ] {
        for (direction, side) in [("references", "citing"), ("citations", "cited")] {
            let result = s.json(
                ".",
                &[
                    "search",
                    "citation",
                    id,
                    "--provider",
                    "opencitations",
                    "--direction",
                    direction,
                    flag,
                    value,
                    "--limit",
                    "3",
                ],
            );
            let search = result["search_id"].as_str().unwrap();
            assert_eq!(result["state"], "completed", "{result}");
            assert_eq!(result["relations"], 3);
            assert_eq!(result["new_candidates"], 0);
            let rows = s.json("Research/study/main", &["search", "relations", search]);
            for row in rows.as_array().unwrap() {
                assert!(
                    row[side]["identifiers"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|pid| pid["value"] == value),
                    "{row}"
                );
                assert!(row["oci"].is_string());
                if side == "citing"
                    && row["cited"]["identifiers"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|pid| pid["value"] == "10.7717/peerj-cs.163")
                {
                    followup = Some((search.to_owned(), rows.clone()));
                }
            }
        }
    }
    s.wait_for_exit();
    assert_eq!(s.json(".", &["search", "candidates", id]), json!([]));
    let (search, rows) = followup.expect("expected a reference to 10.7717/peerj-cs.163");
    let exact = s.json(
        ".",
        &[
            "search",
            "exact",
            id,
            "--provider",
            "crossref",
            "--doi",
            "10.7717/peerj-cs.163",
        ],
    );
    assert_eq!(exact["new_candidates"], 1, "{exact}");
    assert_eq!(s.json(".", &["search", "relations", &search]), rows);
    assert_eq!(
        s.json(".", &["search", "history", id])
            .as_array()
            .unwrap()
            .len(),
        7
    );
    assert_eq!(s.json(".", &["library", "list"]), json!([]));
}

#[test]
fn offline_pmlr_select_shares_uuid_and_completion_across_processes() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    ai4ld_core::provider::pmlr_sample(
        &s.path("Library/Application Support/AI4ld"),
        session.parse().unwrap(),
    );
    check_concurrent_selection(&s, session, "pmlr-v300-example26a");
}

#[test]
#[ignore = "requires public PMLR pages and OpenAlex API access"]
fn online_pmlr_openalex_select_then_exact_and_refresh() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let key = "pmlr-v300-hirose26a";
    let url = "https://proceedings.mlr.press/v300/hirose26a.html";
    let found = s.cli(
        ".",
        &[
            "search",
            "exact",
            session,
            "--provider",
            "openalex",
            "--work-id",
            "W7152366616",
        ],
    );
    let search: serde_json::Value = serde_json::from_slice(&found.stdout).unwrap();
    let rows = s.json(
        ".",
        &["search", "results", search["search_id"].as_str().unwrap()],
    );
    let candidate = rows[0]["candidate_id"].as_str().unwrap();
    let selected = s.json(project, &["search", "select", session, candidate]);
    let id = selected[0]["paper_id"]
        .as_str()
        .unwrap_or_else(|| panic!("{selected}"));
    assert!(selected[0]["completion_id"].is_null());
    let paper = s.json(".", &["library", "show", key, "--abstract"]);
    assert_eq!(paper["paper_id"], id);
    assert_eq!(paper["primary_identity"], json!({"pmlr":key}));
    assert_eq!(
        paper["title"],
        "Mixture Proportion Estimation and Weakly-supervised Kernel Test for Conditional Independence"
    );
    assert_eq!(
        paper["timeline"]["publication_date"],
        json!({"day":[2026,8,30]})
    );
    assert_eq!(paper["bibliography"]["pages"]["value"], "694-702");
    assert_eq!(
        s.json(".", &["search", "history", session])
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let original = s.json(
        project,
        &["search", "result", rows[0]["result_id"].as_str().unwrap()],
    );
    assert_eq!(original["evidence"]["source"]["provider"], "openalex");
    s.wait_for_exit();
    let exact = s.json(
        ".",
        &[
            "search",
            "exact",
            session,
            "--provider",
            "pmlr",
            "--article",
            url,
            key,
            "pmlr-v80-chen18h",
        ],
    );
    assert_eq!(exact["state"], "completed");
    assert_eq!(exact["retrieved"], 2);
    assert_eq!(exact["matched_papers"], 1);
    let complete = s.json(project, &["library", "complete", id, "--wait"]);
    assert_eq!(complete["attempts"], json!([]));
    let refresh = s.json(".", &["library", "refresh", id, "--pmlr", url, "--wait"]);
    assert_eq!(refresh["state"], "completed", "{refresh}");
    assert_eq!(
        refresh["attempts"][0]["target"]["key"],
        json!({"direct":{"pmlr":key}})
    );
}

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
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
    fs::write(
        app.join("provider-cooldowns.json"),
        json!({"arxiv-service":deadline}).to_string(),
    )
    .unwrap();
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
    assert_eq!(auto["state"], "failed");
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
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(50);
    fs::write(
        s.path("Library/Application Support/AI4ld/provider-cooldowns.json"),
        json!({"arxiv-service":deadline}).to_string(),
    )
    .unwrap();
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
        let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
        fs::write(
            app.join("provider-cooldowns.json"),
            json!({"arxiv-service":deadline}).to_string(),
        )
        .unwrap();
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
        assert_eq!(done["state"], "failed");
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

#[test]
fn offline_pmlr_arxiv_selection_rechecks_owners_and_preserves_history() {
    for verified in [false, true] {
        let s = RunSandbox::new();
        let project = "Research/study/main";
        let session = s.json(project, &["search", "session", "create"]);
        let id = session["session_id"].as_str().unwrap();
        let app = s.path("Library/Application Support/AI4ld");
        ai4ld_core::provider::conference_sample(&app, id.parse().unwrap(), verified);
        let history = s.json(".", &["search", "history", id]);
        let candidates = s.json(".", &["search", "candidates", id]);
        let a = candidates[0]["candidate_id"].as_str().unwrap();
        let b = candidates[1]["candidate_id"].as_str().unwrap();
        let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
        fs::write(
            app.join("provider-cooldowns.json"),
            json!({"pmlr-service":deadline,"arxiv-service":deadline}).to_string(),
        )
        .unwrap();
        let selected = s.json(project, &["search", "select", id, a, b]);
        let conference = &selected[0]["conference"];
        if verified {
            assert_eq!(conference["status"], "verified", "{selected}");
            assert_eq!(selected.as_array().unwrap().len(), 1);
        } else {
            assert_eq!(conference["reason"], "volume_unavailable", "{selected}");
            assert_eq!(conference["problem"], json!({"transport":"service_limit"}));
            assert_eq!(conference["uuid_conflict_possible"], true);
            s.wait_for_exit();
        }
        let paper = s.json(".", &["library", "show", "pmlr-v300-hirose26a"]);
        let draft = s.json(project, &["library", "show", "2604.07191"]);
        assert_eq!(paper["paper_id"] == draft["paper_id"], verified);
        if verified {
            assert_eq!(paper["bibliography"]["conference_match"]["revision"], "v1");
            assert_eq!(
                s.json(".", &["search", "candidate", a])["candidate_id"],
                s.json(project, &["search", "candidate", b])["candidate_id"]
            );
        }
        assert_eq!(s.json(project, &["search", "history", id]), history);
    }
}

#[test]
#[ignore = "requires public arXiv Atom and PMLR article and proceedings access"]
fn online_pmlr_arxiv_hirose_exact_pair_and_proof() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let article = "pmlr-v300-hirose26a";
    let draft = "2604.07191";
    let candidate = |provider: &str, option: &str, key: &str| {
        let search = s.json(
            ".",
            &["search", "exact", id, "--provider", provider, option, key],
        );
        let rows = s.json(
            project,
            &["search", "results", search["search_id"].as_str().unwrap()],
        );
        rows[0]["candidate_id"]
            .as_str()
            .unwrap_or_else(|| panic!("{rows}"))
            .to_owned()
    };
    let a = candidate("pmlr", "--article", article);
    let b = candidate("arxiv", "--id", draft);
    let receipt = s.json(project, &["search", "select", id, &a, &b]);
    assert_eq!(receipt[0]["conference"]["status"], "verified", "{receipt}");
    assert_eq!(receipt.as_array().unwrap().len(), 1);
    let paper = s.json(".", &["library", "show", draft]);
    assert_eq!(paper["primary_identity"], json!({"pmlr":article}));
    assert_eq!(paper["paper_id"], receipt[0]["paper_id"]);
    assert_eq!(paper["bibliography"]["conference_match"]["year"], 2026);
    assert_eq!(paper["timeline"]["first_public"], json!({"day":[2026,4,8]}));
}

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
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
    fs::write(
        app.join("provider-cooldowns.json"),
        json!({"ncbi-service":deadline,"crossref-service":deadline,"openalex-service":deadline})
            .to_string(),
    )
    .unwrap();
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
    assert_eq!(done["state"], "failed");
    assert!(
        done["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["target"]["provider"] != "pubmed")
    );
    for (flag, purpose) in [("--pubmed-pmid", "efetch"), ("--pubmed-summary", "summary")] {
        let refreshed = s.json(
            project,
            &["library", "refresh", paper, flag, "123", "--wait"],
        );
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
fn offline_europe_pmc_select_reopen_and_crossref_reuse() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let app = s.path("Library/Application Support/AI4ld");
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    ai4ld_core::provider::europe_pmc_sample(&app, session.parse().unwrap());
    let next = s.json(project, &["search", "session", "create"]);
    let other = next["session_id"].as_str().unwrap();
    ai4ld_core::provider::crossref_sample(&app, other.parse().unwrap());
    fs::write(app.join("private"), "blocked").unwrap();
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
    std::fs::write(
        app.join("provider-cooldowns.json"),
        json!({"europe-pmc-service":deadline}).to_string(),
    )
    .unwrap();
    let candidates = s.json(project, &["search", "candidates", session]);
    let receipt = s.json(
        ".",
        &[
            "search",
            "select",
            session,
            candidates[0]["candidate_id"].as_str().unwrap(),
        ],
    );
    let id = receipt[0]["paper_id"].as_str().unwrap();
    let completion = receipt[0]["completion_id"].as_str().unwrap();
    assert_eq!(
        s.json(project, &["completion", "wait", completion])["state"],
        "failed"
    );
    s.wait_for_exit();
    for key in ["MED:12", "pmid:12", "10.1234/example"] {
        assert_eq!(s.json(project, &["library", "show", key])["paper_id"], id);
    }
    let candidates = s.json(".", &["search", "candidates", other]);
    let reused = s.json(
        project,
        &[
            "search",
            "select",
            other,
            candidates[0]["candidate_id"].as_str().unwrap(),
        ],
    );
    assert_eq!(reused[0]["paper_id"], id);
    let refreshed = s.json(
        ".",
        &["library", "refresh", id, "--europe-pmc", "med:12", "--wait"],
    );
    assert_eq!(refreshed["attempts"].as_array().unwrap().len(), 1);
    assert_eq!(refreshed["attempts"][0]["target"]["purpose"], "core");
    assert_eq!(
        refreshed["attempts"][0]["problem"],
        json!({"provider":{"transport":"service_limit"}})
    );
    let history = s.json(project, &["search", "history", session]);
    let search = s.json(
        ".",
        &["search", "show", history[0]["search_id"].as_str().unwrap()],
    );
    assert_eq!(search["groups"][0]["targets"][0]["europe_pmc"], "MED:12");
}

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
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
    fs::write(
        app.join("provider-cooldowns.json"),
        json!({"europe-pmc-service":deadline}).to_string(),
    )
    .unwrap();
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
fn offline_rxiv_interval_exact_and_promotion_keep_the_note_and_revision_history() {
    let s = RunSandbox::new();
    let cwd = "Research/study/main";
    let session = s.json(cwd, &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let app = s.path("Library/Application Support/AI4ld");
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
    let block = || {
        fs::write(app.join("provider-cooldowns.json"),json!({"rxiv-service":deadline,"ncbi-service":deadline,"openalex-service":deadline,"crossref-service":deadline}).to_string()).unwrap()
    };
    block();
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
        block();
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
    assert_eq!(done["state"], "failed");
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
    assert_eq!(refresh["state"], "failed");
    assert_eq!(refresh["attempts"].as_array().unwrap().len(), 1);
    fs::remove_file(app.join("provider-cooldowns.json")).unwrap();
    ai4ld_core::provider::crossref_sample(&app, id.parse().unwrap());
    block();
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
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
    let cooldowns = json!({
        "ncbi-service": deadline,
        "crossref-service": deadline,
        "openalex-service": deadline,
        "europe-pmc-service": deadline,
    });
    fs::write(app.join("provider-cooldowns.json"), cooldowns.to_string()).unwrap();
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
fn offline_publication_pair_select_pending_and_reverse_refresh() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let app = s.path("Library/Application Support/AI4ld");
    ai4ld_core::provider::publication_sample(&app, session.parse().unwrap());
    let candidates = s.json(project, &["search", "candidates", session]);
    let a = candidates[0]["candidate_id"].as_str().unwrap();
    let b = candidates[1]["candidate_id"].as_str().unwrap();
    fs::write(app.join("private"), "blocked").unwrap();
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
    fs::write(
        app.join("provider-cooldowns.json"),
        json!({"europe-pmc-service":deadline,"ncbi-service":deadline}).to_string(),
    )
    .unwrap();
    let receipt = s.json(".", &["search", "select", session, a, b]);
    assert_eq!(receipt[0]["publication"]["status"], "verified");
    assert_eq!(receipt[0]["requested_ids"], json!([a, b]));
    let id = receipt[0]["paper_id"].as_str().unwrap();
    let completion = receipt[0]["completion_id"].as_str().unwrap();
    assert_eq!(
        s.json(project, &["completion", "wait", completion])["state"],
        "failed"
    );
    s.wait_for_exit();
    for key in ["PPR:PPR1", "PPR:PPR2", "pmid:123", "10.1234/example"] {
        let p = s.json(project, &["library", "show", key]);
        assert_eq!(p["paper_id"], id);
        assert_eq!(p["preprints"].as_array().unwrap().len(), 2);
    }
    s.json(".", &["search", "pending", session, b]);
    assert_eq!(
        s.json(project, &["search", "candidates", session])[0]["decision"],
        "pending"
    );
    assert_eq!(
        s.json(".", &["search", "history", session])
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let attempts = s.json(
        project,
        &[
            "library",
            "refresh",
            id,
            "--europe-pmc-reverse",
            "123",
            "--wait",
        ],
    );
    assert_eq!(attempts["attempts"].as_array().unwrap().len(), 1);
    assert_eq!(attempts["attempts"][0]["target"]["purpose"], "reverse");
    assert_eq!(
        attempts["attempts"][0]["problem"],
        json!({"provider":{"transport":"service_limit"}})
    );
}

#[test]
#[ignore = "uses public Europe PMC REST"]
fn online_europe_pmc_chemrxiv_revision_dois_and_article() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let h = s.json(
        ".",
        &[
            "search",
            "exact",
            session,
            "--provider",
            "europe-pmc",
            "--key",
            "PPR:PPR36064",
            "PPR:PPR97325",
            "MED:31012313",
        ],
    );
    assert_eq!(h["confirmed"], 3, "{h}");
    let candidates = s.json(".", &["search", "candidates", session]);
    assert_eq!(candidates.as_array().unwrap().len(), 1, "{candidates}");
    s.wait_for_exit();
    let app = s.path("Library/Application Support/AI4ld");
    fs::write(app.join("private"), "blocked").unwrap();
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
    fs::write(
        app.join("provider-cooldowns.json"),
        json!({"europe-pmc-service":deadline,"ncbi-service":deadline}).to_string(),
    )
    .unwrap();
    let receipt = s.json(
        ".",
        &[
            "search",
            "select",
            session,
            candidates[0]["candidate_id"].as_str().unwrap(),
        ],
    );
    let id = receipt[0]["paper_id"].as_str().unwrap();
    for key in [
        "10.26434/chemrxiv.5901226.v1",
        "10.26434/chemrxiv.5901226.v3",
        "10.1021/acsinfecdis.9b00099",
    ] {
        let p = s.json(".", &["library", "show", key]);
        assert_eq!(p["paper_id"], id);
        assert_eq!(p["preprints"].as_array().unwrap().len(), 1);
        assert_eq!(p["preprints"][0]["bibliography_revision"]["version"], "v3");
    }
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
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(50);
    fs::write(
        s.path("Library/Application Support/AI4ld/provider-cooldowns.json"),
        json!({"europe-pmc-service":deadline}).to_string(),
    )
    .unwrap();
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
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
    fs::write(
        app.join("provider-cooldowns.json"),
        json!({"ncbi-service":deadline,"europe-pmc-service":deadline}).to_string(),
    )
    .unwrap();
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
    assert_eq!(done["state"], "failed");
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
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(50);
    fs::write(
        s.path("Library/Application Support/AI4ld/provider-cooldowns.json"),
        json!({"europe-pmc-service":deadline}).to_string(),
    )
    .unwrap();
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
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(50);
    fs::write(
        s.path("Library/Application Support/AI4ld/provider-cooldowns.json"),
        json!({"ncbi-service":deadline}).to_string(),
    )
    .unwrap();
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

#[test]
fn offline_pubmed_elink_mixed_history_selection_and_late_efetch() {
    use ai4ld_core::provider::{opencitations_sample, pubmed_elink_sample};
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let app = s.path("Library/Application Support/AI4ld");
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let uid = session.parse().unwrap();
    let oc = opencitations_sample(&app, uid, || {})
        .unwrap()
        .search_id
        .to_string();
    let other = s.json(".", &["search", "relations", &oc]);
    let saved = pubmed_elink_sample(&app, uid, || {}).unwrap();
    let id = saved.search_id.to_string();
    let history = s.json(project, &["search", "show", &id]);
    assert_eq!(history["query"]["direction"], "references");
    assert_eq!(history["relations"], 3);
    assert_eq!(history["valid"], 2);
    assert_eq!(history["distinct_candidates"], 1);
    let facts = s.json(project, &["search", "relations", &id]);
    assert_eq!(facts[1]["pmid"], "999");
    assert_eq!(facts[1]["problem"], "missing_pmid");
    let rows = s.json(".", &["search", "results", &id]);
    assert_eq!(rows[1]["relation"]["index"], 2);
    assert_eq!(rows[1]["result_id"], facts[2]["result_id"]);
    assert_eq!(rows[0]["candidate_id"], rows[1]["candidate_id"]);
    assert_eq!(s.json(".", &["library", "list"]), json!([]));
    assert_eq!(other, s.json(project, &["search", "relations", &oc]));
    let late = pubmed_elink_sample(&app, uid, || {
        let h = s.json(project, &["search", "history", session]);
        assert_eq!(h.as_array().unwrap().len(), 3);
        assert_eq!(h[2]["unresolved_relations"], 3);
        s.json(project, &["search", "session", "delete", session]);
    });
    assert_eq!(
        late.unwrap_err().kind,
        ai4ld_core::ErrorKind::SearchSessionNotFound
    );
    s.failure(".", &["search", "relations", &id], "search_not_found");
    let created = s.json(project, &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let id = pubmed_elink_sample(&app, session.parse().unwrap(), || {})
        .unwrap()
        .search_id
        .to_string();
    let candidates = s.json(".", &["search", "candidates", session]);
    assert_eq!(candidates.as_array().unwrap().len(), 1);
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
    fs::write(app.join("provider-cooldowns.json"),json!({"ncbi-service":deadline,"openalex-service":deadline,"crossref-service":deadline,"europe-pmc-service":deadline}).to_string()).unwrap();
    let candidate = candidates[0]["candidate_id"].as_str().unwrap();
    let selected = s.json(project, &["search", "select", session, candidate]);
    let done = s.json(
        ".",
        &[
            "completion",
            "wait",
            selected[0]["completion_id"].as_str().unwrap(),
        ],
    );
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
        selected[0]["paper_id"]
    );
    assert_eq!(
        s.json(project, &["search", "relations", &id])[1]["problem"],
        "missing_pmid"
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
