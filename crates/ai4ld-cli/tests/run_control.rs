mod common;
#[path = "common/run.rs"]
mod run;

use run::RunSandbox;
use std::fs;

const ROOT: &str = "Research/study/main";

#[test]
fn waiting_reports_program_outcomes_only_after_settlement() {
    let s = RunSandbox::new();
    for (command, code, signal) in [
        ("exit 0", Some(0), None),
        ("exit 2", Some(2), None),
        ("exit 4", Some(4), None),
        ("exit 37", Some(37), None),
        ("kill -TERM $$", None, Some(15)),
    ] {
        let script = format!("echo output; echo message >&2; echo saved > result; {command}");
        let status = s.json(
            ROOT,
            &[
                "run", "start", "--wait", "--after", "result", "--", "/bin/sh", "-c", &script,
            ],
        );
        let id = status["run_id"].as_str().unwrap();
        assert_eq!(status["state"], "finished");
        assert_eq!(status["exit_code"], serde_json::json!(code));
        assert_eq!(status["signal"], serde_json::json!(signal));
        let result = s.json(".", &["run", "result", id]);
        assert_eq!(result["files"][0]["size"], 6);
        assert_eq!(
            fs::read_to_string(result["stdout"].as_str().unwrap()).unwrap(),
            "output\n"
        );
        assert_eq!(s.json(".", &["run", "wait", id]), status);
    }
    s.failure(
        ROOT,
        &["run", "start", "--wait", "--", "./missing"],
        "program_start_failed",
    );
    s.failure(".", &["run", "wait", "missing"], "run_not_found");
}

const ID: &str = "8a40bbb7-b023-4311-b8af-bd02b0f5e65e";

fn client(s: &RunSandbox, directory: &str, args: &[&str]) -> std::process::Child {
    use std::process::Stdio;
    s.command(env!("CARGO_BIN_EXE_ai4ld"), directory)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn interrupt(s: &RunSandbox, mut child: std::process::Child) {
    assert!(
        s.command("/bin/kill", ".")
            .args(["-INT", &child.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    run::until(|| child.try_wait().unwrap().is_some());
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty());
    let err: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(err["run_id"], ID);
    assert_eq!(err["code"], "run_interrupted");
}

fn hold_preparation(s: &RunSandbox) -> std::process::Child {
    fs::write(
        s.path(ROOT).join(".gitattributes"),
        "WORKSPACE.md filter=hold\n",
    )
    .unwrap();
    s.git(
        ROOT,
        &[
            "config",
            "filter.hold.clean",
            r#"
        echo $$ > "$HOME/pids"
        i=0
        while [ ! -f "$HOME/release" ] && [ "$i" -lt 150 ]; do
            /bin/sleep 0.05
            i=$((i + 1))
        done
        /bin/cat
    "#,
        ],
    );
    fs::write(s.path(ROOT).join("WORKSPACE.md"), "changed").unwrap();
    let start = client(
        s,
        ROOT,
        &[
            "run",
            "start",
            "--run-id",
            ID,
            "--",
            "/bin/sh",
            "-c",
            "touch launched",
        ],
    );
    run::until(|| s.path("pids").exists());
    start
}

#[test]
fn interrupt_during_preparation_preserves_the_attempt_without_launching() {
    let s = RunSandbox::new();
    let start = hold_preparation(&s);
    let duplicate = client(
        &s,
        ROOT,
        &["run", "start", "--wait", "--run-id", ID, "--", "./other"],
    );
    std::thread::sleep(std::time::Duration::from_millis(150));
    interrupt(&s, start);
    fs::write(s.path("release"), "").unwrap();
    let result = s.json(".", &["run", "wait", ID]);
    assert_eq!(result["state"], "start_failed");
    assert_eq!(result["error"]["kind"], "run_interrupted");
    assert!(result["started_at_ms"].is_null());
    assert!(!s.path(ROOT).join("launched").exists());
    let output = duplicate.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty());
    let err: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(err["code"], "run_interrupted");
}

#[test]
fn an_interrupted_duplicate_cannot_cancel_the_original_preparation() {
    let s = RunSandbox::new();
    let owner = hold_preparation(&s);
    let duplicate = client(
        &s,
        ROOT,
        &["run", "start", "--wait", "--run-id", ID, "--", "./other"],
    );
    std::thread::sleep(std::time::Duration::from_millis(150));
    interrupt(&s, duplicate);
    assert_eq!(s.json(".", &["run", "stop", ID])["accepted"], false);
    fs::write(s.path("release"), "").unwrap();
    let output = owner.wait_with_output().unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert_eq!(s.json(".", &["run", "wait", ID])["exit_code"], 0);
    assert!(s.path(ROOT).join("launched").exists());
}

#[test]
fn interrupting_waiters_leaves_the_program_and_other_waiters_undisturbed() {
    let s = RunSandbox::new();
    let script = r#"
        echo "$$ $PPID" > "$HOME/pids"
        for i in {1..150}; do
            if [ -f "$HOME/release" ]; then exit 42; fi
            /bin/sleep 0.05
        done
        exit 1
    "#;
    let submitting = client(
        &s,
        ROOT,
        &[
            "run",
            "start",
            "--wait",
            "--run-id",
            ID,
            "--",
            "/bin/bash",
            "-c",
            script,
        ],
    );
    run::until(|| s.path("pids").exists());
    let args = ["run", "wait", ID];
    let mut observer = client(&s, ".", &args);
    let waiting = client(&s, ".", &args);
    std::thread::sleep(std::time::Duration::from_millis(150));
    interrupt(&s, submitting);
    interrupt(&s, waiting);
    assert!(observer.try_wait().unwrap().is_none());
    assert_eq!(s.json(".", &["run", "status", ID])["state"], "running");
    fs::write(s.path("release"), "").unwrap();
    let output = observer.wait_with_output().unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    let status: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(status["exit_code"], 42);
    assert_eq!(s.finished(ID)["exit_code"], 42);
}

#[test]
fn graceful_stop_reaches_the_group_and_allows_checkpointing_until_explicit_force() {
    let s = RunSandbox::new();
    let script = r#"
        (
            trap 'echo saving > "$HOME/child-saving"' TERM
            touch "$HOME/ready"
            for i in {1..150}; do /bin/sleep 0.05; done
            touch "$HOME/survived"
        ) &
        trap 'echo saving > "$HOME/saving"' TERM
        echo "$! $$ $PPID" > "$HOME/pids"
        for i in {1..150}; do /bin/sleep 0.05; done
    "#;
    s.json(
        ROOT,
        &[
            "run",
            "start",
            "--run-id",
            ID,
            "--",
            "/bin/bash",
            "-c",
            script,
        ],
    );
    run::until(|| s.path("pids").exists() && s.path("ready").exists());
    let receipt = s.json(".", &["run", "stop", ID]);
    assert_eq!(receipt["accepted"], true);
    assert_eq!(receipt["signal"], 15);
    run::until(|| s.path("saving").exists() && s.path("child-saving").exists());
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let running = s.json(".", &["run", "status", ID]);
    assert_eq!(running["state"], "running");
    assert_eq!(running["stop_requests"][0]["signal"], 15);
    assert!(running["exited_at_ms"].is_null());
    let forced = s.json(".", &["run", "stop", ID, "--force"]);
    assert_eq!(forced["accepted"], true);
    assert_eq!(forced["signal"], 9);
    let status = s.json(".", &["run", "wait", ID]);
    assert_eq!(status["signal"], 9);
    assert!(status["exit_code"].is_null());
    assert_eq!(status["stop_requests"][1]["signal"], 9);
    s.wait_for_exit();
    assert!(!s.path("survived").exists());
    assert_eq!(s.json(".", &["run", "stop", ID])["accepted"], false);
    assert_eq!(s.json(".", &["run", "status", ID]), status);
}

#[test]
fn stop_racing_normal_completion_does_not_invent_a_signal_exit() {
    let s = RunSandbox::new();
    let script = r#"
        trap '' TERM
        echo "$$ $PPID" > "$HOME/pids"
        for i in {1..120}; do
            if [ -f "$HOME/release" ]; then exit 23; fi
            /bin/sleep 0.02
        done
        exit 1
    "#;
    s.json(
        ROOT,
        &[
            "run",
            "start",
            "--run-id",
            ID,
            "--",
            "/bin/bash",
            "-c",
            script,
        ],
    );
    run::until(|| s.path("pids").exists());
    let stop = client(&s, ".", &["run", "stop", ID]);
    fs::write(s.path("release"), "").unwrap();
    let output = stop.wait_with_output().unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    let receipt: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let result = s.json(".", &["run", "wait", ID]);
    assert_eq!(result["exit_code"], 23);
    assert!(result["signal"].is_null());
    let requests = result["stop_requests"].as_array().unwrap();
    assert_eq!(
        requests.len(),
        usize::from(receipt["accepted"].as_bool().unwrap())
    );
}

fn service(s: &RunSandbox) -> std::process::Child {
    use std::io::Read;
    let mut child = client(s, ".", &["--execution-runtime"]);
    child.stdout.take().unwrap().read_exact(&mut [0]).unwrap();
    child
}

fn crash(mut child: std::process::Child) {
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
}

#[test]
fn runtime_loss_during_execution_ends_wait_without_claiming_exit_or_signalling_by_pid() {
    let s = RunSandbox::new();
    let runtime = service(&s);
    let script = r#"
        echo "$$" >> "$HOME/pids"
        echo once >> "$HOME/count"
        echo log
        for i in {1..200}; do
            if [ -e "$HOME/release" ]; then echo survived; exit 0; fi
            /bin/sleep 0.05
        done
    "#;
    s.json(
        ROOT,
        &[
            "run",
            "start",
            "--run-id",
            ID,
            "--",
            "/bin/bash",
            "-c",
            script,
        ],
    );
    run::until(|| s.path("count").exists());
    let mut waiter = client(&s, ".", &["run", "wait", ID]);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(waiter.try_wait().unwrap().is_none());
    crash(runtime);
    let observed = s.json(".", &["run", "status", ID]);
    let history = s.json(".", &["run", "list"]);
    let independent = s.json(
        ROOT,
        &[
            "run",
            "start",
            "--",
            "/bin/bash",
            "-c",
            r#"echo "$$ $PPID" >> "$HOME/pids"
        for i in {1..200}; do
            if [ -e "$HOME/release" ]; then exit 42; fi
            /bin/sleep 0.05
        done"#,
        ],
    );
    assert_eq!(
        s.json(".", &["run", "stop", "--force", ID])["accepted"],
        false
    );
    fs::write(s.path("release"), "").unwrap();
    assert_eq!(
        s.finished(independent["run_id"].as_str().unwrap())["exit_code"],
        42
    );
    run::until(|| waiter.try_wait().unwrap().is_some());
    let output = waiter.wait_with_output().unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert_eq!(observed["state"], "exit_unknown");
    assert_eq!(history[0]["run_id"], ID);
    assert_eq!(history[0]["state"], observed["state"]);
    assert!(observed["started_at_ms"].is_number());
    assert!(observed["exited_at_ms"].is_null());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
        observed
    );
    assert_eq!(s.json(".", &["run", "wait", ID]), observed);
    assert_eq!(
        s.json(ROOT, &["run", "start", "--run-id", ID, "--", "./other"]),
        observed
    );
    s.wait_for_exit();
    let result = s.json(".", &["run", "result", ID]);
    assert_eq!(result["state"], "exit_unknown");
    assert_eq!(
        fs::read_to_string(result["stdout"].as_str().unwrap()).unwrap(),
        "log\nsurvived\n"
    );
    assert_eq!(fs::read_to_string(s.path("count")).unwrap(), "once\n");
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn runtime_loss_before_spawn_confirms_no_program_was_started() {
    let s = RunSandbox::new();
    let runtime = service(&s);
    let start = hold_preparation(&s);
    crash(runtime);
    fs::write(s.path("release"), "").unwrap();
    let output = start.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let err: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(err["run_id"], ID);
    let status = s.json(".", &["run", "status", ID]);
    s.json(ROOT, &["run", "start", "--wait", "--", "/usr/bin/true"]);
    assert_eq!(status["state"], "start_failed");
    assert_eq!(status["error"]["kind"], "runtime");
    assert!(status["started_at_ms"].is_null());
    assert_eq!(s.json(".", &["run", "wait", ID]), status);
    assert_eq!(s.json(".", &["run", "stop", ID])["accepted"], false);
    assert!(!s.path(ROOT).join("launched").exists());
}

#[test]
fn interrupted_settlement_retains_exit_and_completed_evidence() {
    let s = RunSandbox::new();
    let runtime = service(&s);
    fs::write(s.path(ROOT).join("input"), "original").unwrap();
    fs::File::create(s.path(ROOT).join("large"))
        .unwrap()
        .set_len(512 << 20)
        .unwrap();
    s.json(
        ROOT,
        &[
            "run",
            "start",
            "--run-id",
            ID,
            "--copy-before",
            "input",
            "--after",
            "output",
            "--after",
            "large",
            "--",
            "/bin/sh",
            "-c",
            "echo ran > output; echo log >&2; exit 23",
        ],
    );
    run::until(|| {
        let result = s.json(".", &["run", "result", ID]);
        result["state"] == "settling" && result["files"][1]["size"] == 4
    });
    crash(runtime);
    s.json(ROOT, &["run", "start", "--wait", "--", "/usr/bin/true"]);
    s.wait_for_exit();
    let status = s.json(".", &["run", "wait", ID]);
    assert_eq!(status["state"], "unsettled");
    assert_eq!(status["exit_code"], 23);
    assert!(status["exited_at_ms"].is_number());
    let result = s.json(".", &["run", "result", ID]);
    assert_eq!(result["state"], "unsettled");
    assert_eq!(
        fs::read_to_string(result["stderr"].as_str().unwrap()).unwrap(),
        "log\n"
    );
    assert_eq!(
        fs::read_to_string(result["files"][0]["copy"]["path"].as_str().unwrap()).unwrap(),
        "original"
    );
    assert_eq!(result["files"][1]["size"], 4);
    assert_eq!(result["files"].as_array().unwrap().len(), 2);
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn lost_stop_receipt_preserves_acceptance_without_inventing_an_exit() {
    use std::{
        io::{Read, Write},
        os::unix::net::UnixStream,
    };
    let s = RunSandbox::new();
    let runtime = service(&s);
    let script = r#"
        trap 'echo stop >> "$HOME/stops"' TERM
        echo $$ > "$HOME/pids"
        for i in {1..200}; do
            if [ -e "$HOME/release" ]; then touch "$HOME/done"; exit 0; fi
            /bin/sleep 0.05
        done
    "#;
    s.json(
        ROOT,
        &[
            "run",
            "start",
            "--run-id",
            ID,
            "--",
            "/bin/bash",
            "-c",
            script,
        ],
    );
    run::until(|| s.path("pids").exists());
    // A CLI cannot deterministically disconnect after sending the last byte.
    let mut socket = UnixStream::connect(s.path(".ai4ld/exec.sock")).unwrap();
    let mut version = [0];
    socket.read_exact(&mut version).unwrap();
    socket.write_all(&version).unwrap();
    let frame = serde_json::to_vec(&serde_json::json!({"Stop": [ID, false]})).unwrap();
    socket
        .write_all(&(frame.len() as u32).to_be_bytes())
        .unwrap();
    socket.write_all(&frame).unwrap();
    drop(socket);
    run::until(|| {
        s.path("stops").exists()
            && s.json(".", &["run", "status", ID])["stop_requests"][0]["signal"] == 15
    });
    crash(runtime);
    s.json(ROOT, &["run", "start", "--wait", "--", "/usr/bin/true"]);
    assert_eq!(
        s.json(".", &["run", "stop", ID, "--force"])["accepted"],
        false
    );
    fs::write(s.path("release"), "").unwrap();
    let status = s.json(".", &["run", "wait", ID]);
    assert_eq!(status["state"], "exit_unknown");
    assert_eq!(status["stop_requests"][0]["signal"], 15);
    assert!(status["signal"].is_null());
    assert!(status["exit_code"].is_null());
    s.wait_for_exit();
    assert_eq!(fs::read_to_string(s.path("stops")).unwrap(), "stop\n");
    assert!(s.path("done").exists());
}

#[test]
fn interrupt_during_login_environment_lookup_prevents_launch() {
    let s = RunSandbox::new();
    std::os::unix::fs::symlink("/usr/bin/touch", s.path("local-touch")).unwrap();
    fs::write(
        s.path(".zprofile"),
        r#"
echo $$ > "$HOME/pids"
for i in {1..150}; do
    [[ -f "$HOME/release" ]] && break
    /bin/sleep 0.05
done
export PATH="$HOME:$PATH"
"#,
    )
    .unwrap();
    let start = s
        .command(env!("CARGO_BIN_EXE_ai4ld"), ROOT)
        .env("SHELL", "/bin/zsh")
        .env("PATH", "/usr/bin:/bin")
        .args([
            "run",
            "start",
            "--run-id",
            ID,
            "--",
            "local-touch",
            "launched",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    run::until(|| s.path("pids").exists());
    interrupt(&s, start);
    fs::write(s.path("release"), "").unwrap();
    let result = s.json(".", &["run", "wait", ID]);
    assert_eq!(result["state"], "start_failed");
    assert_eq!(result["error"]["kind"], "run_interrupted");
    assert!(!s.path(ROOT).join("launched").exists());
}

#[test]
fn waiters_keep_confirmed_exit_when_the_run_store_becomes_read_only() {
    use std::os::unix::fs::PermissionsExt;
    let s = RunSandbox::new();
    let store = s.path("Library/Application Support/AI4ld/runs");
    let script = r#"
        echo "$$ $PPID" > "$HOME/pids"
        for i in {1..150}; do
            if [ -e "$HOME/go" ]; then echo data > output; exit 7; fi
            /bin/sleep 0.05
        done
        exit 1
    "#;
    let submit = client(
        &s,
        ROOT,
        &[
            "run",
            "start",
            "--wait",
            "--run-id",
            ID,
            "--after",
            "output",
            "--",
            "/bin/bash",
            "-c",
            script,
        ],
    );
    run::until(|| {
        s.path("pids").exists() && s.json(".", &["run", "status", ID])["state"] == "running"
    });
    let observer = client(&s, ".", &["run", "wait", ID]);
    fs::set_permissions(&store, fs::Permissions::from_mode(0o500)).unwrap();
    fs::write(s.path("go"), "").unwrap();
    let outputs = [submit, observer].map(|child| child.wait_with_output().unwrap());
    fs::set_permissions(&store, fs::Permissions::from_mode(0o700)).unwrap();
    for out in outputs {
        assert!(out.status.success(), "{out:?}");
        let status: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(status["exit_code"], 7, "{out:?}");
        assert!(status["exited_at_ms"].is_number());
        assert_eq!(status["state"], "unsettled");
        let warning: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(warning["code"], "run_store_error");
        assert_eq!(warning["level"], "warning");
        assert_eq!(warning["run_id"], ID);
    }
    s.wait_for_exit();
    let stored = s.json(".", &["run", "result", ID]);
    assert_eq!(stored["state"], "exit_unknown");
    assert!(stored["exit_code"].is_null());
}

#[test]
fn losing_the_service_and_store_after_start_reports_the_accepted_run_id() {
    use std::os::unix::fs::PermissionsExt;
    let s = RunSandbox::new();
    let runtime = service(&s);
    let store = s.path("Library/Application Support/AI4ld/runs");
    let script = r#"echo $$ > "$HOME/pids"; exec /bin/sleep 1"#;
    let submit = client(
        &s,
        ROOT,
        &["run", "start", "--wait", "--", "/bin/sh", "-c", script],
    );
    run::until(|| {
        s.path("pids").exists() && s.json(".", &["run", "list"])[0]["state"] == "running"
    });
    let id = s.json(".", &["run", "list"])[0]["run_id"].clone();
    fs::set_permissions(&store, fs::Permissions::from_mode(0o000)).unwrap();
    crash(runtime);
    let out = submit.wait_with_output().unwrap();
    fs::set_permissions(&store, fs::Permissions::from_mode(0o700)).unwrap();
    s.json(ROOT, &["run", "start", "--wait", "--", "/usr/bin/true"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty());
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["run_id"], id);
    assert!(error["message"].as_str().unwrap().contains("已启动"));
}
