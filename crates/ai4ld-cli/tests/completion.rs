mod common;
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
    let receipt = s.json(".", &["library", "complete", &paper]);
    assert_eq!(receipt["delivery"], "accepted");
    let id = receipt["completion_id"].as_str().unwrap();
    let result = s.json("Research/study/main", &["completion", "wait", id]);
    assert_eq!(result["paper_id"], paper);
    assert_eq!(result["state"], "failed");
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
    assert_eq!(result["state"], "failed");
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
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(50);
    fs::write(
        s.path(APP).join("provider-cooldowns.json"),
        json!({"crossref-service":deadline}).to_string(),
    )
    .unwrap();
    paper
}

fn child(s: &RunSandbox, args: &[&str]) -> std::process::Child {
    use std::process::Stdio;
    s.command(env!("CARGO_BIN_EXE_ai4ld"), ".")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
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

fn service(s: &RunSandbox) -> std::process::Child {
    use std::io::Read;
    let mut runtime = child(s, &["--execution-runtime"]);
    runtime.stdout.take().unwrap().read_exact(&mut [0]).unwrap();
    runtime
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
    assert_eq!(retry["delivery"], "accepted");
    assert_eq!(retry["attempts"].as_array().unwrap().len(), 2);
    assert_eq!(
        s.json(".", &["completion", "history", &paper]),
        json!([blocked, retry])
    );
}

#[test]
fn lost_receipt_uses_the_committed_owner_instead_of_replaying_the_submission() {
    use std::io::{Read, Write};
    use std::os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    };
    let s = RunSandbox::new();
    let paper = seed(&s);
    fs::write(s.path(APP).join("private"), "no access").unwrap();
    let mut runtime = service(&s);
    let socket = s.path(".ai4ld/exec.sock");
    let real = s.path(".ai4ld/real.sock");
    fs::rename(&socket, &real).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let client = child(&s, &["library", "complete", &paper]);
    let (mut incoming, _) = listener.accept().unwrap();
    fs::rename(&real, &socket).unwrap();
    let mut upstream = UnixStream::connect(&socket).unwrap();
    let mut version = [0];
    upstream.read_exact(&mut version).unwrap();
    let pending = s.json(".", &["completion", "history", &paper]);
    assert_eq!(pending[0]["delivery"], "recorded");
    incoming.write_all(&version).unwrap();
    let mut forward = upstream.try_clone().unwrap();
    let mut from_client = incoming.try_clone().unwrap();
    let relay = std::thread::spawn(move || std::io::copy(&mut from_client, &mut forward));
    upstream.read_exact(&mut [0]).unwrap();
    incoming.shutdown(std::net::Shutdown::Both).unwrap();
    relay.join().unwrap().unwrap();
    let output = client.wait_with_output().unwrap();
    assert!(runtime.wait().unwrap().success());
    assert!(output.status.success(), "{output:?}");
    let receipt: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["delivery"], "accepted");
    assert_eq!(receipt["completion_id"], pending[0]["completion_id"]);
    assert_eq!(
        s.json(".", &["completion", "history", &paper])
            .as_array()
            .unwrap()
            .len(),
        1
    );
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
    for (flag, provider, purpose) in [
        ("--doi", "crossref", "exact"),
        ("--reverse", "crossref", "reverse"),
        ("--openalex-doi", "openalex", "exact"),
    ] {
        let result = s.json(".", &["library", "refresh", &paper, flag, DOI, "--wait"]);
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
