mod common;
#[path = "common/run.rs"]
mod run;

use run::RunSandbox;
use serde_json::Value;

const ROOT: &str = "Research/study/main";
const ID: &str = "ED1852CB-4083-47FD-B963-3674B79ED481";

#[test]
fn caller_can_save_an_id_before_start_and_query_it_as_written() {
    let s = RunSandbox::new();
    let receipt = s.json(
        ROOT,
        &["run", "start", "--run-id", ID, "--", "/usr/bin/true"],
    );
    assert_eq!(receipt, serde_json::json!({"run_id": ID.to_lowercase()}));
    assert_eq!(s.finished(ID)["exit_code"], 0);
    s.expect_exit(
        ROOT,
        &["run", "start", "--run-id", "invalid", "--", "/usr/bin/true"],
        2,
    );
}

fn concurrent_starts(id: &str, start: impl Fn() -> Value + Sync) -> Vec<Value> {
    const CLIENTS: usize = 6;
    let gate = std::sync::Barrier::new(CLIENTS);
    let responses = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..CLIENTS)
            .map(|_| {
                scope.spawn(|| {
                    gate.wait();
                    start()
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(
        responses
            .iter()
            .filter(|r| r.get("state").is_none())
            .count(),
        1,
        "{id}: {responses:?}"
    );
    for response in &responses {
        assert_eq!(response["run_id"], id.to_lowercase());
    }
    responses
}

#[test]
fn concurrent_submissions_share_one_attempt_then_a_new_id_repeats_the_experiment() {
    let s = RunSandbox::new();
    let warm = s.json(ROOT, &["run", "start", "--", "/usr/bin/true"]);
    s.finished(warm["run_id"].as_str().unwrap());
    let script = r#"
        echo "$$ $PPID" >> "$HOME/pids"
        echo trial >> "$HOME/count"
        for i in {1..200}; do
            if [ -f "$HOME/release" ]; then exit 4; fi
            /bin/sleep 0.05
        done
        exit 1
    "#;
    let start = |id| {
        s.json(
            ROOT,
            &[
                "run",
                "start",
                "--run-id",
                id,
                "--",
                "/bin/bash",
                "-c",
                script,
            ],
        )
    };
    for response in concurrent_starts(ID, || start(ID)) {
        if let Some(state) = response.get("state") {
            assert!(state == "preparing" || state == "starting" || state == "running");
        }
    }
    let retry = || {
        s.json(
            ".",
            &[
                "run",
                "start",
                "--run-id",
                &ID.to_lowercase(),
                "--before",
                "missing",
                "--",
                "./other",
                "changed",
            ],
        )
    };
    assert_eq!(retry()["state"], "running");
    std::fs::write(s.path("release"), "").unwrap();
    let original = s.finished(ID);
    assert_eq!(original["exit_code"], 4);
    assert_eq!(original["files"], serde_json::json!([]));
    s.wait_for_exit();
    assert_eq!(retry(), s.json(".", &["run", "status", ID]));
    assert_eq!(s.json(".", &["run", "result", ID]), original);
    assert_eq!(std::fs::read_to_string(s.path("count")).unwrap(), "trial\n");
    let next = "41627c4d-40d2-460a-9e71-f5a8621b0047";
    start(next);
    assert_eq!(s.finished(next)["exit_code"], 4);
    assert_eq!(
        std::fs::read_to_string(s.path("count")).unwrap(),
        "trial\ntrial\n"
    );
}

#[test]
#[ignore = "100 rounds of concurrent Run ID submissions against one Run Store"]
fn repeated_concurrent_submissions() {
    let s = RunSandbox::new();
    let warm = s.json(ROOT, &["run", "start", "--wait", "--", "/usr/bin/true"]);
    assert_eq!(warm["exit_code"], 0);
    let script = r#"echo "$$ $PPID" >> "$HOME/pids"; echo "$1" >> "$HOME/effects""#;
    // The last field identifies the round in CLI diagnostics.
    let ids: Vec<_> = (1..=100)
        .map(|round| format!("ed1852cb-4083-47fd-b963-{round:012}"))
        .collect();

    // Start the next round while earlier runs may still be settling.
    for id in &ids {
        let responses = concurrent_starts(id, || {
            s.json(
                ROOT,
                &[
                    "run", "start", "--run-id", id, "--", "/bin/sh", "-c", script, "trial", id,
                ],
            )
        });
        for response in responses {
            if let Some(state) = response.get("state") {
                assert!(
                    matches!(
                        state.as_str(),
                        Some("preparing" | "starting" | "running" | "settling" | "finished")
                    ),
                    "{id}: {response}"
                );
            }
        }
    }
    for id in &ids {
        let status = s.json(".", &["run", "wait", id]);
        assert_eq!(status["run_id"], *id);
        assert_eq!(status["state"], "finished", "{id}: {status}");
        assert_eq!(status["exit_code"], 0, "{id}: {status}");
    }
    let effects = std::fs::read_to_string(s.path("effects")).unwrap();
    let mut actual: Vec<_> = effects.lines().collect();
    actual.sort_unstable();
    assert_eq!(actual, ids);
}

#[test]
fn retry_keeps_failed_attempts_even_when_corrected_program_can_now_start() {
    let s = RunSandbox::new();
    for (id, directory, code) in [
        (ID, ROOT, "program_start_failed"),
        (
            "4863253e-4edb-42df-879e-d9a6b4cc8569",
            ".",
            "not_a_repository",
        ),
    ] {
        let error = s.failure(
            directory,
            &["run", "start", "--run-id", id, "--", "./missing"],
            code,
        );
        let original = s.json(".", &["run", "result", id]);
        assert_eq!(original["state"], "start_failed");
        assert_eq!(original["error"]["message"], error["message"]);
        let retry = [
            "run",
            "start",
            "--run-id",
            id,
            "--",
            "/bin/sh",
            "-c",
            "echo retried >> \"$HOME/count\"",
        ];
        assert_eq!(s.failure(ROOT, &retry, code), error);
        assert_eq!(s.json(".", &["run", "result", id]), original);
    }
    assert!(!s.path("count").exists());
    let fresh = "e0749482-8420-43a4-8745-66c1a9602d77";
    s.json(
        ROOT,
        &[
            "run",
            "start",
            "--run-id",
            fresh,
            "--",
            "/bin/sh",
            "-c",
            "echo retried >> \"$HOME/count\"",
        ],
    );
    assert_eq!(s.finished(fresh)["exit_code"], 0);
    assert_eq!(
        std::fs::read_to_string(s.path("count")).unwrap(),
        "retried\n"
    );
}

#[test]
fn losing_the_client_during_preparation_does_not_cancel_or_repeat_the_run() {
    let s = RunSandbox::new();
    // A real Git clean filter keeps preparation observable until the caller disconnects.
    std::fs::write(
        s.path(ROOT).join(".gitattributes"),
        "WORKSPACE.md filter=observe\n",
    )
    .unwrap();
    let filter = r#"
        echo preparing >> "$HOME/observations"
        i=0
        while [ ! -e "$HOME/release" ] && [ "$i" -lt 200 ]; do
            /bin/sleep 0.05
            i=$((i + 1))
        done
        /bin/cat
    "#;
    s.git(ROOT, &["config", "filter.observe.clean", filter]);
    std::fs::write(s.path(ROOT).join("WORKSPACE.md"), "changed").unwrap();
    let args = [
        "run",
        "start",
        "--run-id",
        ID,
        "--",
        "/bin/sh",
        "-c",
        r#"echo "$$ $PPID" > "$HOME/pids"; echo "$TRIAL" >> "$HOME/count""#,
    ];
    let mut client = s
        .command(env!("CARGO_BIN_EXE_ai4ld"), ROOT)
        .env("TRIAL", "original")
        .args(args)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    run::until(|| s.path("observations").exists());
    client.kill().unwrap();
    let out = client.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let status = s.json(".", &["run", "status", ID]);
    assert_eq!(status["state"], "preparing");
    assert_eq!(s.json(ROOT, &args), status);
    assert!(!s.path("count").exists());
    std::fs::write(s.path("release"), "").unwrap();
    assert_eq!(s.finished(ID)["exit_code"], 0);
    assert_eq!(s.json(ROOT, &args)["state"], "finished");
    assert_eq!(
        std::fs::read_to_string(s.path("count")).unwrap(),
        "original\n"
    );
    assert_eq!(
        std::fs::read_to_string(s.path("observations")).unwrap(),
        "preparing\n"
    );
}
