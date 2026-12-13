mod common;
#[path = "common/network.rs"]
mod network;
use network::{child, hold_for_cancel, service};
#[path = "common/providers.rs"]
mod providers;
use providers::{assert_cooled_completion, assert_private_blocked_completion, block_services};
#[path = "common/run.rs"]
mod run;
use run::RunSandbox;
use serde_json::json;
use std::fs;

#[path = "search/arxiv.rs"]
mod arxiv;
#[path = "search/europe_pmc.rs"]
mod europe_pmc;
#[path = "search/openalex.rs"]
mod openalex;
#[path = "search/opencitations.rs"]
mod opencitations;
#[path = "search/pmlr.rs"]
mod pmlr;
#[path = "search/pubmed.rs"]
mod pubmed;
#[path = "search/rxiv.rs"]
mod rxiv;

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

fn assert_deleted_search(
    s: &RunSandbox,
    late: ai4ld_core::Result<ai4ld_core::library::search::Summary>,
    command: &str,
    search: &str,
) {
    use ai4ld_core::ErrorKind::{SearchNotFound, SearchSessionNotFound};
    // Deletion may be observed by the session poll or the page transaction.
    let error = late.unwrap_err();
    assert!(
        matches!(error.kind, SearchSessionNotFound | SearchNotFound),
        "{error:?}"
    );
    s.failure(".", &["search", command, search], "search_not_found");
    assert_eq!(s.json(".", &["search", "session", "list"]), json!([]));
}

fn cooling(s: &RunSandbox) -> String {
    let session = s.json(".", &["search", "session", "create"]);
    hold_for_cancel(s);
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
fn panic_before_cancellation_releases_the_background_service() {
    let mut sample = None;
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let s = RunSandbox::new();
        let session = cooling(&s);
        let id = background(&s, &session);
        run::until(|| s.json(".", &["search", "status", &id])["state"] == "running");
        let lock =
            fs::File::open(s.path("Library/Application Support/AI4ld/execution.lock")).unwrap();
        assert!(matches!(
            lock.try_lock_shared(),
            Err(fs::TryLockError::WouldBlock)
        ));
        sample = Some((s.path(""), lock));
        panic!("before cancel");
    }))
    .unwrap_err();
    assert_eq!(failure.downcast_ref::<&str>(), Some(&"before cancel"));
    let (home, lock) = sample.unwrap();
    lock.try_lock_shared().unwrap();
    assert!(!home.exists());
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
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    fs::write(
        s.path("Library/Application Support/AI4ld/private"),
        "inaccessible",
    )
    .unwrap();
    let mut runtime = service(&s);
    let mut pending = serde_json::Value::Null;
    let (client, incoming) = network::intercept(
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
        || {
            pending = s.json(".", &["search", "history", id]);
            assert_eq!(pending[0]["delivery"], "recorded");
            assert_eq!(pending[0]["state"], "recorded");
        },
    );
    run::until(|| s.json(".", &["search", "history", id])[0]["state"] == "failed");
    drop(incoming);
    let output = client.wait_with_output().unwrap();
    assert!(runtime.wait().unwrap().success());
    assert!(output.status.success(), "{output:?}");
    let receipt: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["delivery"], "accepted");
    let history = s.json(".", &["search", "history", id]);
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(receipt["search_id"], pending[0]["search_id"]);
    assert_eq!(receipt["search_id"], history[0]["search_id"]);
    assert_eq!(
        history[0]["first_problem"],
        json!({"transport":"no_access"})
    );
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
        let done = s.json(".", &["search", "wait", &search]);
        assert_eq!(done["state"], "failed");
        assert_eq!(done["first_problem"], json!({"transport":"no_access"}));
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
    assert_private_blocked_completion(&task);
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
            assert_eq!(rows.as_array().unwrap().len(), 3, "{direction} {value}");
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
        block_services(&s);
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
    block_services(&s);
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
    assert_eq!(receipt[0]["delivery"], "accepted");
    let done = s.json(project, &["completion", "wait", completion]);
    assert_private_blocked_completion(&done);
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
    block_services(&s);
    let receipt = s.json(".", &["search", "select", session, a, b]);
    assert_eq!(receipt[0]["publication"]["status"], "verified");
    assert_eq!(receipt[0]["requested_ids"], json!([a, b]));
    let id = receipt[0]["paper_id"].as_str().unwrap();
    let completion = receipt[0]["completion_id"].as_str().unwrap();
    assert_eq!(receipt[0]["delivery"], "accepted");
    let done = s.json(project, &["completion", "wait", completion]);
    assert_private_blocked_completion(&done);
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
    assert_private_blocked_completion(&attempts);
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
    block_services(&s);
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

fn assert_two_occurrences_of_one_candidate(rows: &serde_json::Value) {
    assert_eq!(rows.as_array().unwrap().len(), 2, "{rows}");
    assert_ne!(
        rows[0]["result_id"].as_str().unwrap(),
        rows[1]["result_id"].as_str().unwrap()
    );
    assert_eq!(
        rows[0]["candidate_id"].as_str().unwrap(),
        rows[1]["candidate_id"].as_str().unwrap()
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
    assert_two_occurrences_of_one_candidate(&rows);
    assert_eq!(rows[1]["relation"]["index"], 2);
    assert_eq!(rows[1]["result_id"], facts[2]["result_id"]);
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
    block_services(&s);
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
        selected[0]["paper_id"]
    );
    assert_eq!(
        s.json(project, &["search", "relations", &id])[1]["problem"],
        "missing_pmid"
    );
}

#[path = "search/sources.rs"]
mod sources;

#[path = "search/concept.rs"]
mod concept;

#[path = "search/mesh.rs"]
mod mesh;

#[path = "search/lcsh.rs"]
mod lcsh;

#[test]
fn wos_records_native_scope_and_dates_before_requiring_a_service() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let expr = "TS=(deep NEAR/3 learn*) OR TI=(model?)";
    let args = [
        "search",
        "keyword",
        id,
        "--provider",
        "wos",
        "--search",
        expr,
        "--from",
        "2024-02-29",
        "--to",
        "2024-02-29",
    ];
    s.json(".", &["config", "sources", "set", "--issn", "1476-4687"]);
    let empty = s.json(".", &[&args[..], &["--issn"]].concat());
    assert_eq!(empty["empty_scope"], true);
    assert!(empty["wos"]["total"].is_null());
    let failure = s.failure(".", &args, "search_failed");
    assert!(
        failure["message"]
            .as_str()
            .unwrap()
            .contains("Web of Science")
    );
    s.json(".", &["config", "sources", "set", "--issn", "0028-0836"]);
    let show = s.json(
        ".",
        &["search", "show", failure["search_id"].as_str().unwrap()],
    );
    assert_eq!(show["query"]["search"], expr);
    assert_eq!(show["effective_scope"]["issn"], json!(["1476-4687"]));
    assert_eq!(
        show["wos"]["native"],
        "(TS=(deep NEAR/3 learn*) OR TI=(model?)) AND IS=(1476-4687) AND DOP=2024-02-29"
    );
    assert_eq!(show["first_problem"], "wos_service_missing");
    assert_eq!(
        s.json(".", &["search", "history", id])
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn wos_rejects_incomplete_dop_or_unsafe_grouping_without_recording_a_search() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let args = ["search", "keyword", id, "--provider", "wos", "--search"];
    for extra in [
        &["TS=x", "--from", "2024-01-01"][..],
        &["TS=x", "--from", "2025-02-29", "--to", "2025-03-01"],
        &["TS=x", "--from", "2025-04-01", "--to", "2025-03-01"],
        &["x) OR (y"],
        &["x；y"],
        &["TS=\"unclosed"],
        &["  "],
    ] {
        s.failure(".", &[&args[..], extra].concat(), "invalid_query");
    }
    assert_eq!(s.json(".", &["search", "history", id]), json!([]));
}
