mod common;
#[path = "common/run.rs"]
mod run;
#[path = "common/run_file.rs"]
mod run_file;

use run::RunSandbox;
use std::fs;

const ROOT: &str = "Research/study/main";

#[test]
fn history_keeps_the_original_project_after_the_repository_is_replaced() {
    let s = RunSandbox::new();
    assert_eq!(s.json(".", &["run", "list"]), serde_json::json!([]));
    let head = s.git(ROOT, &["rev-parse", "HEAD"]);
    fs::create_dir(s.path(ROOT).join("sub")).unwrap();
    let run = s.json(
        ROOT,
        &[
            "-C",
            "sub",
            "run",
            "start",
            "--wait",
            "--",
            "/bin/sh",
            "-c",
            "printf original; exit 7",
        ],
    );
    let id = run["run_id"].as_str().unwrap();
    let failure = s.failure(
        ".",
        &["run", "start", "--", "/usr/bin/true"],
        "not_a_repository",
    );
    s.wait_for_exit();
    s.json(ROOT, &["project", "unregister"]);
    fs::rename(s.path(ROOT), s.path("old")).unwrap();
    fs::remove_dir_all(s.path("old")).unwrap();
    fs::create_dir(s.path(ROOT)).unwrap();
    s.json(".", &["project", "register", ROOT, "--name", "replacement"]);
    fs::remove_file(s.path(ROOT).join("WORKSPACE.md")).unwrap();
    fs::write(
        s.path("Library/Application Support/AI4ld/projects.json"),
        "broken",
    )
    .unwrap();

    let list = s.json(ROOT, &["run", "list"]);
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(list[0]["run_id"], failure["run_id"]);
    assert_eq!(list[0]["state"], "start_failed");
    assert!(list[0].get("project").is_none());
    assert_eq!(
        s.cli(ROOT, &["run", "log", id, "stdout"]).stdout,
        b"original"
    );
    let result = s.json(".", &["run", "result", id]);
    for record in [&list[1], &result] {
        assert_eq!(record["run_id"], id);
        assert_eq!(record["project"]["name"], "study");
        assert_eq!(
            record["directory"],
            s.path(ROOT).join("sub").to_str().unwrap()
        );
        assert_eq!(record["worktree"]["path"], s.path(ROOT).to_str().unwrap());
        assert_eq!(record["worktree"]["head"], head);
        assert_eq!(record["program"], "/bin/sh");
        assert_eq!(record["state"], "finished");
        assert_eq!(record["exit_code"], 7);
        assert_eq!(record["started_at_ms"], run["started_at_ms"]);
    }
    assert!(!s.path(ROOT).join("WORKSPACE.md").exists());
    assert!(!s.path(".ai4ld/exec.sock").exists());
    s.failure(".", &["-C", "missing", "run", "list"], "invalid_directory");
}

#[test]
fn raw_logs_redirect_large_binary_output_without_mixing_diagnostics_or_control_json() {
    let s = RunSandbox::new();
    let script = r#"printf '\377\000' >&2; /bin/dd if=/dev/zero bs=1048576 count=8 2>/dev/null; printf 'end'"#;
    let run = s.json(ROOT, &["run", "start", "--", "/bin/sh", "-c", script]);
    let id = run["run_id"].as_str().unwrap();
    let result = s.finished(id);
    assert_eq!(result["exit_code"], 0);
    assert!(result.to_string().len() < 8192);
    s.wait_for_exit();
    let target = s.path("output.bin");
    let output = s
        .command(env!("CARGO_BIN_EXE_ai4ld"), ".")
        .args(["run", "log", id, "stdout"])
        .stdout(fs::File::create(&target).unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    let bytes = fs::read(target).unwrap();
    assert_eq!(bytes.len(), 8 * 1024 * 1024 + 3);
    assert!(bytes[..bytes.len() - 3].iter().all(|&c| c == 0));
    assert!(bytes.ends_with(b"end"));
    let stderr = s.cli(".", &["run", "log", id, "stderr"]);
    assert!(stderr.stderr.is_empty());
    assert_eq!(stderr.stdout, [255, 0]);
    assert!(!s.path(".ai4ld/exec.sock").exists());
    s.failure(".", &["run", "log", "missing", "stderr"], "run_not_found");
    s.failure(
        ".",
        &["-C", "missing", "run", "log", id, "stdout"],
        "invalid_directory",
    );
}

#[path = "common/permissions.rs"]
mod permissions;

#[test]
fn result_distinguishes_empty_missing_and_unreadable_logs_without_losing_exit_facts() {
    let s = RunSandbox::new();
    let run = s.json(ROOT, &["run", "start", "--wait", "--", "/usr/bin/true"]);
    let id = run["run_id"].as_str().unwrap();
    let result = s.json(".", &["run", "result", id]);
    let empty = s.cli(".", &["run", "log", id, "stdout"]);
    assert!(empty.stdout.is_empty() && empty.stderr.is_empty());
    assert_eq!(
        result["logs"]["stdout"],
        serde_json::json!({"state": "readable", "size": 0})
    );
    let logs = format!(
        "Library/Application Support/AI4ld/runs/{}",
        uuid::Uuid::parse_str(id).unwrap()
    );
    let [stdout, stderr] = ["stdout", "stderr"]
        .map(|name| run_file::sample(&s, format!("{logs}/{name}"), &result[name]));
    fs::remove_file(stdout).unwrap();
    permissions::with_mode(&stderr, 0, || {
        let current = s.json(".", &["run", "result", id]);
        assert_eq!(current["logs"]["stdout"]["state"], "missing");
        assert_eq!(current["logs"]["stderr"]["state"], "unreadable");
        assert_eq!(current["exit_code"], 0);
        for (stream, code) in [
            ("stdout", "run_log_missing"),
            ("stderr", "run_log_unreadable"),
        ] {
            let error = s.failure(".", &["run", "log", id, stream], code);
            assert_eq!(error["run_id"], id);
            assert_eq!(error["path"], result[stream]);
        }
    });
    assert!(s.cli(".", &["run", "log", id, "stderr"]).stdout.is_empty());
}
