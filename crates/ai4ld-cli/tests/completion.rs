mod common;
#[path = "common/network.rs"]
mod network;
#[allow(dead_code)]
#[path = "common/providers.rs"]
mod providers;
use network::{child, hold_for_cancel, service};
#[path = "common/run.rs"]
mod run;

use ai4ld_core::library::{Admission, Library, Publication};
use run::RunSandbox;
use serde_json::json;
use std::fs;

const APP: &str = "Library/Application Support/AI4ld";
const DOI: &str = "10.1038/nature12373";
fn seed(s: &RunSandbox) -> String {
    let lib = Library::in_app_dir(&s.path(APP));
    let Admission::Created(p) = lib
        .admit(Publication {
            title: Some("A"),
            doi: Some(DOI),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    p.paper_id.to_string()
}

#[test]
fn background_execution_reports_failed_attempts_and_keeps_its_identity_after_restart() {
    let s = RunSandbox::new();
    let paper = seed(&s);
    fs::write(s.path(APP).join("private"), "no access").unwrap();
    providers::block_services(&s);
    let receipt = s.json(".", &["library", "complete", &paper]);
    assert_eq!(receipt["delivery"], "accepted");
    let id = receipt["completion_id"].as_str().unwrap();
    let result = s.json("Research/study/main", &["completion", "wait", id]);
    assert_eq!(result["paper_id"], paper);
    providers::assert_private_blocked_completion(&result);
    assert_eq!(
        result["attempts"][0]["problem"],
        json!({"provider":{"transport":"no_access"}})
    );
    s.wait_for_exit();
    assert_eq!(s.json(".", &["completion", "status", id]), result);
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn only_bound_dois_can_be_refreshed_and_waited_for() {
    let s = RunSandbox::new();
    let paper = seed(&s);
    fs::write(s.path(APP).join("private"), "no access").unwrap();
    providers::block_services(&s);
    for target in ["bad", "10.1234/unrelated"] {
        s.failure(
            ".",
            &["library", "refresh", &paper, "--doi", target],
            "invalid_query",
        );
    }
    assert!(!s.path(".ai4ld").exists());
    let result = s.json(
        ".",
        &[
            "library",
            "refresh",
            &paper,
            "--doi",
            "https://doi.org/10.1038/NATURE12373",
            "--wait",
        ],
    );
    providers::assert_private_blocked_completion(&result);
    assert_eq!(result["attempts"].as_array().unwrap().len(), 1);
    assert_eq!(result["attempts"][0]["target"]["provider"], "crossref");
    assert_eq!(
        result["attempts"][0]["target"]["key"],
        json!({"direct":{"doi":DOI}})
    );
    assert_eq!(
        s.json(".", &["completion", "history", &paper]),
        json!([result])
    );
    s.failure(".", &["completion", "wait", &paper], "completion_not_found");
}

fn cooling(s: &RunSandbox) -> String {
    let paper = seed(s);
    hold_for_cancel(s);
    paper
}

#[test]
fn interrupting_a_wait_preserves_the_owner_until_explicit_cancellation() {
    let s = RunSandbox::new();
    let paper = cooling(&s);
    s.failure(
        ".",
        &["completion", "cancel", &paper],
        "completion_not_found",
    );
    let start = s.json(".", &["library", "complete", &paper]);
    let id = start["completion_id"].as_str().unwrap();
    let waiter = child(&s, &["completion", "wait", id]);
    let run = s.json(
        "Research/study/main",
        &["run", "start", "--", "/usr/bin/true"],
    );
    assert_eq!(s.finished(run["run_id"].as_str().unwrap())["exit_code"], 0);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    s.command("/bin/kill", ".")
        .args(["-INT", &waiter.id().to_string()])
        .status()
        .unwrap();
    let output = waiter.wait_with_output().unwrap();
    let running = s.json(".", &["completion", "status", id]);
    let cancel = s.json(".", &["completion", "cancel", id]);
    let done = s.json(".", &["completion", "wait", id]);
    let error: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(error["completion_id"], id);
    assert_eq!(error["code"], "completion_interrupted");
    assert_eq!(running["state"], "running");
    assert_eq!(cancel, json!({"completion_id":id,"accepted":true}));
    assert_eq!(done["state"], "cancelled");
    assert_eq!(
        s.json(".", &["completion", "cancel", id])["accepted"],
        false
    );
}

#[test]
fn a_new_runtime_cannot_claim_a_lost_completion() {
    let s = RunSandbox::new();
    let paper = cooling(&s);
    let mut original = service(&s);
    let receipt = s.json(".", &["library", "complete", &paper]);
    let id = receipt["completion_id"].as_str().unwrap();
    original.kill().unwrap();
    original.wait().unwrap();
    let mut successor = service(&s);
    let status = s.json(".", &["completion", "status", id]);
    assert!(successor.wait().unwrap().success());
    assert_eq!(status["state"], "failed");
    assert_eq!(status["delivery"], "accepted");
    assert_eq!(status["execution_problem"], "executor_lost");
    assert_eq!(status["current"]["key"], json!({"direct":{"doi":DOI}}));
    assert_eq!(s.json(".", &["completion", "wait", id]), status);
}

#[test]
fn blocked_delivery_keeps_the_original_responsibility_and_explicit_complete_retries() {
    use std::os::unix::fs::PermissionsExt;
    let s = RunSandbox::new();
    let paper = seed(&s);
    fs::write(s.path(APP).join("private"), "no access").unwrap();
    fs::create_dir(s.path(".ai4ld")).unwrap();
    fs::set_permissions(s.path(".ai4ld"), fs::Permissions::from_mode(0o755)).unwrap();
    let failure = s.failure(".", &["library", "complete", &paper], "runtime_error");
    let id = failure["completion_id"].as_str().unwrap();
    let blocked = s.json(".", &["completion", "status", id]);
    assert_eq!(blocked["delivery"], "blocked");
    assert_eq!(blocked["state"], "failed");
    assert!(blocked["delivery_cause"].as_str().unwrap().contains("私有"));
    fs::set_permissions(s.path(".ai4ld"), fs::Permissions::from_mode(0o700)).unwrap();
    let retry = s.json(".", &["library", "complete", &paper, "--wait"]);
    providers::assert_private_blocked_completion(&retry);
    assert_eq!(retry["attempts"].as_array().unwrap().len(), 2);
    assert_eq!(
        s.json(".", &["completion", "history", &paper]),
        json!([blocked, retry])
    );
}

#[test]
fn lost_receipt_uses_the_committed_owner_instead_of_replaying_the_submission() {
    let s = RunSandbox::new();
    let paper = seed(&s);
    fs::write(s.path(APP).join("private"), "no access").unwrap();
    let mut runtime = service(&s);
    let mut pending = serde_json::Value::Null;
    let (client, incoming) = network::intercept(&s, &["library", "complete", &paper], || {
        pending = s.json(".", &["completion", "history", &paper]);
        assert_eq!(pending[0]["delivery"], "recorded");
    });
    drop(incoming);
    let output = client.wait_with_output().unwrap();
    assert!(runtime.wait().unwrap().success());
    assert!(output.status.success(), "{output:?}");
    let receipt: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["delivery"], "accepted");
    assert_eq!(receipt["completion_id"], pending[0]["completion_id"]);
    let history = s.json(".", &["completion", "history", &paper]);
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(history[0]["completion_id"], receipt["completion_id"]);
    providers::assert_private_blocked_completion(&history[0]);
}

#[test]
#[ignore = "requires public Crossref API access"]
fn online_complete_then_force_a_specific_doi_refresh() {
    let s = RunSandbox::new();
    let paper = seed(&s);
    let first = s.json(".", &["library", "complete", &paper]);
    let id = first["completion_id"].as_str().unwrap();
    let done = s.json("Research/study/main", &["completion", "wait", id]);
    assert_eq!(done["state"], "completed", "{done}");
    assert_eq!(done["attempts"][0]["status"], "matched");
    let next = s.json(".", &["library", "complete", &paper, "--wait"]);
    assert_eq!(next["attempts"], json!([]));
    let refresh = s.json(".", &["library", "refresh", &paper, "--doi", DOI, "--wait"]);
    assert_eq!(refresh["attempts"][0]["status"], "matched");
    let detail = s.json(".", &["library", "show", &paper]);
    assert_eq!(
        detail["bibliography"]["coverage"][0]["source"]["provider"],
        "crossref"
    );
}

#[test]
fn refresh_selects_provider_and_purpose_on_the_same_doi() {
    use ai4ld_core::library::{Metadata, PublicationType};
    let s = RunSandbox::new();
    let lib = Library::in_app_dir(&s.path(APP));
    let Admission::Created(p) = lib
        .admit(Publication {
            doi: Some(DOI),
            title: Some("Article"),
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
    let paper = p.paper_id.to_string();
    fs::write(s.path(APP).join("private"), "no access").unwrap();
    providers::block_services(&s);
    for (flag, provider, purpose) in [
        ("--doi", "crossref", "exact"),
        ("--reverse", "crossref", "reverse"),
        ("--openalex-doi", "openalex", "exact"),
    ] {
        let result = s.json(".", &["library", "refresh", &paper, flag, DOI, "--wait"]);
        providers::assert_private_blocked_completion(&result);
        assert_eq!(result["attempts"].as_array().unwrap().len(), 1);
        assert_eq!(result["attempts"][0]["target"]["provider"], provider);
        assert_eq!(result["attempts"][0]["target"]["purpose"], purpose);
    }
    s.failure(
        ".",
        &["library", "refresh", &paper, "--work-id", "W123"],
        "invalid_query",
    );
}

#[test]
fn explicit_web_completion_keeps_its_target_and_reports_unavailable_host() {
    let s = RunSandbox::new();
    let paper = seed(&s);
    // An unusable local endpoint also prevents launching any installed bundle.
    fs::create_dir_all(s.path(APP).join("browser.lock")).unwrap();
    let receipt = s.json(".", &["library", "web-complete", &paper]);
    let id = receipt["completion_id"].as_str().unwrap();
    let result = s.json("Research/study/main", &["completion", "wait", id]);
    assert_eq!(result["delivery"], "accepted");
    assert_eq!(result["state"], "failed");
    assert_eq!(result["mode"], "web");
    assert_eq!(result["web"]["target"]["version"]["doi"], DOI);
    assert_eq!(result["web"]["problem"], "host_unavailable");
    for action in ["present", "review"] {
        s.failure(".", &["completion", action, id, id, id], "access_conflict");
    }
    assert_eq!(result["attempts"], json!([]));
    assert_eq!(s.json(".", &["completion", "status", id]), result);
    assert_eq!(
        s.json(".", &["completion", "history", &paper]),
        json!([result])
    );
}

#[test]
fn web_completion_pins_the_native_revision_even_with_an_abstract() {
    use ai4ld_core::library::{Metadata, NativePreprint};
    let s = RunSandbox::new();
    let lib = Library::in_app_dir(&s.path(APP));
    let Admission::Created(paper) = lib
        .admit(Publication {
            title: Some("Version two"),
            preprint: Some(NativePreprint::Arxiv("2401.12345v2")),
            metadata: Metadata {
                abstract_text: Some("Already known"),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    fs::create_dir_all(s.path(APP).join("browser.lock")).unwrap();
    let report = s.json(
        ".",
        &[
            "library",
            "web-complete",
            &paper.paper_id.to_string(),
            "--wait",
        ],
    );
    assert_eq!(
        report["web"]["target"]["address"],
        "https://arxiv.org/abs/2401.12345v2"
    );
    assert_eq!(report["web"]["target"]["revision"]["version"], "v2");
    assert_eq!(report["web"]["problem"], "host_unavailable");
}

#[test]
fn lost_web_executor_settles_without_reopening_the_target() {
    let s = RunSandbox::with_browser_endpoint();
    let paper = seed(&s);
    let lock = fs::File::create(s.path(APP).join("browser-start.lock")).unwrap();
    lock.lock().unwrap();
    let mut executor = service(&s);
    let receipt = s.json(".", &["library", "web-complete", &paper]);
    assert_eq!(receipt["state"], "running");
    let id = receipt["completion_id"].as_str().unwrap();
    executor.kill().unwrap();
    executor.wait().unwrap();
    let mut successor = service(&s);
    let status = s.json(".", &["completion", "wait", id]);
    assert_eq!(status["state"], "failed");
    assert_eq!(status["execution_problem"], "executor_lost");
    // Actual finish time is unknown after loss of the executing process.
    assert!(status["finished_at_ms"].is_null());
    assert_eq!(s.json(".", &["completion", "status", id]), status);
    assert!(successor.wait().unwrap().success());
    assert!(!s.path(APP).join("browser.lock").exists());
}

#[path = "completion/automatic.rs"]
mod automatic;
