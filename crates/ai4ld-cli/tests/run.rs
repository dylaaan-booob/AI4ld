mod common;
#[path = "common/permissions.rs"]
mod permissions;
#[path = "common/run.rs"]
mod run;

use run::RunSandbox;
use std::fs;

#[test]
fn managed_program_continues_after_caller_leaves_and_can_be_queried_from_outside() {
    let s = RunSandbox::new();
    let dir = "Research/study/main/实验";
    fs::create_dir(s.path(dir)).unwrap();
    let script = r#"
        echo "$$ $PPID" > "$HOME/pids"
        for i in {1..200}; do
            if [ -e resume ]; then pwd -P > proof; exit 0; fi
            /bin/sleep 0.05
        done
        exit 1
    "#;
    let receipt = s.json(
        ".",
        &["-C", dir, "run", "start", "--", "/bin/bash", "-c", script],
    );
    let id = receipt["run_id"].as_str().unwrap();
    assert!(!id.is_empty());
    let status = s.json(".", &["run", "status", id]);
    assert_eq!(status["state"], "running");
    assert_eq!(status["run_id"], id);
    assert!(!s.path(dir).join("proof").exists());
    fs::write(s.path(dir).join("resume"), "").unwrap();

    let result = s.finished(id);
    assert_eq!(result["exit_code"], 0);
    assert_eq!(result["run_id"], id);
    assert_eq!(result["directory"], s.path(dir).to_str().unwrap());
    assert_eq!(result["program"], "/bin/bash");
    assert_eq!(result["args"], serde_json::json!(["-c", script]));
    assert_eq!(result["project"]["name"], "study");
    assert_eq!(
        result["worktree"]["path"],
        s.path("Research/study/main").to_str().unwrap()
    );
    assert_eq!(
        fs::read_to_string(s.path(dir).join("proof"))
            .unwrap()
            .trim(),
        s.path(dir).to_str().unwrap()
    );
    s.wait_for_exit();
    assert_eq!(s.json(".", &["run", "result", id]), result);
}

#[test]
fn git_facts_capture_the_actual_worktree_before_each_program_starts() {
    let s = RunSandbox::new();
    let root = "Research/study/main";
    let head = s.git(root, &["rev-parse", "HEAD"]);
    let note = s.path(root).join("WORKSPACE.md");
    let check =
        |directory: &str, branch: Option<&str>, sha: Option<&str>, dirty: bool, untracked: bool| {
            let started = s.json(directory, &["run", "start", "--", "/usr/bin/true"]);
            let result = s.finished(started["run_id"].as_str().unwrap());
            assert_eq!(result["worktree"]["branch"], serde_json::json!(branch));
            assert_eq!(result["worktree"]["head"], serde_json::json!(sha));
            assert_eq!(result["has_uncommitted_changes"], dirty, "{result}");
            assert_eq!(result["has_untracked_files"], untracked);
            assert_eq!(
                result["git_common_dir"],
                s.path(root).join(".git").to_str().unwrap()
            );
        };
    check(root, Some("trunk"), Some(&head), false, false);
    fs::write(&note, "未暂存").unwrap();
    check(root, Some("trunk"), Some(&head), true, false);
    s.git(root, &["add", "WORKSPACE.md"]);
    check(root, Some("trunk"), Some(&head), true, false);
    s.git(root, &["restore", "--staged", "--worktree", "WORKSPACE.md"]);
    fs::write(s.path(root).join("data"), "untracked").unwrap();
    check(root, Some("trunk"), Some(&head), true, true);
    fs::write(s.path(root).join(".git/info/exclude"), "data\n").unwrap();
    check(root, Some("trunk"), Some(&head), false, false);
    s.git(
        root,
        &[
            "worktree",
            "add",
            "--detach",
            s.path("external").to_str().unwrap(),
        ],
    );
    fs::create_dir(s.path("external/sub")).unwrap();
    check("external/sub", None, Some(&head), false, false);
    s.git(root, &["switch", "--orphan", "empty"]);
    assert!(!note.exists());
    check(root, Some("empty"), None, false, false);
    fs::create_dir(&note).unwrap();
    check(root, Some("empty"), None, false, false);
    s.failure(root, &["context"], "workspace_note_conflict");
}

#[test]
fn failed_launch_preserves_the_attempt_and_reports_its_id() {
    let s = RunSandbox::new();
    let error = s.failure(
        "Research/study/main",
        &["run", "start", "--", "./missing", "confidential"],
        "program_start_failed",
    );
    assert!(!error.to_string().contains("confidential"));
    let result = s.json(".", &["run", "result", error["run_id"].as_str().unwrap()]);
    assert_eq!(result["state"], "start_failed");
    assert_eq!(result["error"]["cause"], error["cause"]);
    assert!(result["started_at_ms"].is_null());
    assert!(result["exit_code"].is_null());
    assert!(result["signal"].is_null());
}

#[test]
fn independent_log_files_and_real_exit_outcomes_are_separate_from_cli_results() {
    let s = RunSandbox::new();
    for (command, code, signal) in [
        ("exit 2", Some(2), None),
        ("exit 4", Some(4), None),
        ("kill -TERM $$", None, Some(15)),
    ] {
        let script = format!("read line && exit 1; printf 'output'; printf 'err' >&2; {command}");
        let receipt = s.json(
            "Research/study/main",
            &["run", "start", "--", "/bin/sh", "-c", &script],
        );
        let result = s.finished(receipt["run_id"].as_str().unwrap());
        assert_eq!(result["exit_code"], serde_json::json!(code));
        assert_eq!(result["signal"], serde_json::json!(signal));
        for (key, expected) in [("stdout", "output"), ("stderr", "err")] {
            let path = std::path::Path::new(result[key].as_str().expect("缺少日志路径"));
            assert!(path.starts_with(s.path("Library/Application Support/AI4ld/runs")));
            assert_eq!(fs::read_to_string(path).unwrap(), expected);
        }
    }
}

#[test]
fn git_status_uses_the_callers_ignore_rules_on_a_reused_service() {
    let s = RunSandbox::new();
    let root = "Research/study/main";
    fs::write(s.path(root).join("input"), "").unwrap();
    fs::write(s.path("ignore"), "input\n").unwrap();
    for ignored in [false, true] {
        let mut cmd = s.command(env!("CARGO_BIN_EXE_ai4ld"), root);
        if ignored {
            cmd.env("GIT_CONFIG_COUNT", "1")
                .env("GIT_CONFIG_KEY_0", "core.excludesFile")
                .env("GIT_CONFIG_VALUE_0", s.path("ignore"));
        }
        let out = cmd
            .args(["run", "start", "--", "/usr/bin/true"])
            .output()
            .unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        let receipt: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            s.finished(receipt["run_id"].as_str().unwrap())["has_untracked_files"],
            !ignored
        );
    }
}

#[test]
fn invalid_workspace_or_git_prevents_program_side_effects() {
    let s = RunSandbox::new();
    let root = "Research/study/main";
    let reject = |directory, code| {
        let err = s.failure(
            ".",
            &[
                "-C",
                directory,
                "run",
                "start",
                "--",
                "/bin/sh",
                "-c",
                "touch \"$HOME/wrong\"",
            ],
            code,
        );
        assert!(err["run_id"].is_string());
        assert!(!s.path("wrong").exists());
    };
    s.git(".", &["init", "unregistered"]);
    reject("missing", "invalid_directory");
    reject("Research/study", "not_a_repository");
    reject("unregistered", "project_not_registered");
    s.git(
        root,
        &[
            "worktree",
            "add",
            "--detach",
            s.path("external").to_str().unwrap(),
        ],
    );
    fs::create_dir(s.path("copy")).unwrap();
    fs::copy(s.path("external/.git"), s.path("copy/.git")).unwrap();
    reject("copy", "unsupported_repository_layout");
    fs::write(s.path(root).join(".git/index"), "damaged").unwrap();
    reject(root, "git_error");
}

#[test]
fn unavailable_run_store_prevents_program_side_effects() {
    let s = RunSandbox::new();
    fs::write(s.path("Library/Application Support/AI4ld/runs"), "occupied").unwrap();
    let error = s.failure(
        "Research/study/main",
        &[
            "run",
            "start",
            "--",
            "/bin/sh",
            "-c",
            "touch \"$HOME/wrong\"",
        ],
        "run_store_error",
    );
    assert!(error["run_id"].is_string());
    assert!(!s.path("wrong").exists());
}

#[test]
fn index_warning_does_not_block_launch_or_change_the_program_result() {
    let s = RunSandbox::new();
    fs::write(
        s.path("Library/Application Support/AI4ld/projects.json"),
        "invalid",
    )
    .unwrap();
    let out = s.cli(
        "Research/study/main",
        &["run", "start", "--", "/usr/bin/true"],
    );
    let warning: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(warning["level"], "warning");
    assert_eq!(warning["code"], "index_update_failed");
    let receipt: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        s.finished(receipt["run_id"].as_str().unwrap())["exit_code"],
        0
    );
}

#[test]
fn settlement_does_not_wait_for_descendant_to_close_log_files() {
    let s = RunSandbox::new();
    let script = r#"
        (
            for i in {1..100}; do
                if [ -e "$HOME/release" ]; then echo later; exit; fi
                /bin/sleep 0.05
            done
            touch "$HOME/timeout"
        ) &
        echo "$! $$ $PPID" > "$HOME/pids"
        exit 7
    "#;
    let receipt = s.json(
        "Research/study/main",
        &["run", "start", "--", "/bin/bash", "-c", script],
    );
    let id = receipt["run_id"].as_str().unwrap();
    assert_eq!(s.json(".", &["run", "wait", id])["exit_code"], 7);
    let result = s.json(".", &["run", "result", id]);
    assert_eq!(result["exit_code"], 7);
    assert_eq!(result["logs"]["stdout"]["size"], 0);
    assert!(s.cli(".", &["run", "log", id, "stdout"]).stdout.is_empty());
    fs::write(s.path("release"), "").unwrap();
    s.wait_for_exit();
    assert!(!s.path("timeout").exists());
    assert_eq!(s.cli(".", &["run", "log", id, "stdout"]).stdout, b"later\n");
    assert_eq!(
        s.json(".", &["run", "result", id])["logs"]["stdout"]["size"],
        6
    );
    assert_eq!(
        fs::read_to_string(result["stdout"].as_str().unwrap()).unwrap(),
        "later\n"
    );
}

#[test]
fn ordinary_commands_and_history_do_not_boot_the_service() {
    let s = RunSandbox::new();
    for args in [
        &["--version"][..],
        &["--help"],
        &["run", "--help"],
        &["project", "list"],
    ] {
        let output = s.cli(".", args);
        assert!(
            !String::from_utf8(output.stdout)
                .unwrap()
                .contains("--execution-runtime")
        );
    }
    s.failure(".", &["run", "status", "missing"], "run_not_found");
    s.failure(
        ".",
        &["-C", "missing", "run", "result", "id"],
        "invalid_directory",
    );
    s.expect_exit(".", &["run", "start", "/usr/bin/true"], 2);
    assert!(!s.path(".ai4ld").exists());
}

#[test]
fn incomplete_git_status_never_counts_as_clean() {
    let s = RunSandbox::new();
    let root = "Research/study/main";
    let dir = s.path(root).join("private");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("untracked"), "data").unwrap();
    permissions::with_mode(&dir, 0, || {
        let status = s
            .command("git", root)
            .env("LC_ALL", "C")
            .args([
                "--no-optional-locks",
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=normal",
                "--no-renames",
            ])
            .output()
            .unwrap();
        assert!(status.status.success(), "{status:?}");
        assert!(
            String::from_utf8_lossy(&status.stderr)
                .contains("warning: could not open directory 'private/'"),
            "{status:?}"
        );
        s.failure(
            root,
            &["run", "start", "--wait", "--", "/usr/bin/touch", "ran"],
            "git_error",
        );
    });
    assert_eq!(fs::read(dir.join("untracked")).unwrap(), b"data");
    assert!(!s.path(root).join("ran").exists());
}

#[test]
fn git_filter_output_stays_out_of_diagnostics_and_run_records() {
    let s = RunSandbox::new();
    let root = "Research/study/main";
    fs::write(
        s.path(root).join(".gitattributes"),
        "WORKSPACE.md filter=observe\n",
    )
    .unwrap();
    fs::write(s.path(root).join("WORKSPACE.md"), "changed").unwrap();
    s.git(root, &["config", "filter.observe.required", "true"]);
    s.git(
        root,
        &[
            "config",
            "filter.observe.clean",
            r#"touch "$HOME/filter-ran"; echo "$TOKEN" >&2; exit 1"#,
        ],
    );
    let out = s
        .command(env!("CARGO_BIN_EXE_ai4ld"), root)
        .env("TOKEN", "synthetic-test-only")
        .args(["run", "start", "--", "/usr/bin/touch", "ran"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(s.path("filter-ran").exists());
    assert!(!s.path(root).join("ran").exists());
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["code"], "git_error");
    let result = s.json(".", &["run", "result", err["run_id"].as_str().unwrap()]);
    for diagnostic in [err, result] {
        assert!(!diagnostic.to_string().contains("synthetic-test-only"));
        assert!(!diagnostic.to_string().contains("TOKEN"));
    }
    s.git(
        root,
        &[
            "config",
            "filter.observe.clean",
            "echo 'warning: optional filter notice' >&2; cat",
        ],
    );
    s.json(root, &["run", "start", "--wait", "--", "/usr/bin/true"]);
}
