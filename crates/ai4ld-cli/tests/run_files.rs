mod common;
#[path = "common/run.rs"]
mod run;
#[path = "common/run_file.rs"]
mod run_file;

use run::RunSandbox;
use std::fs;

const ROOT: &str = "Research/study/main";
const C: &str = "6b23c0d5f35d1b11f9b683f0b0a617355deb11277d91ae091d399c655b87940d";
const D: &str = "3f39d5c348e5b79d06e842c114e6cc571583bbf44e4b0ebfda1a01ec05745d43";
const E: &str = "a9f51566bd6705f7ea6ad54bb9deb449f795582d6529a0e22207b8981233ec58";

#[test]
fn each_association_keeps_the_content_observed_at_its_own_time() {
    let s = RunSandbox::new();
    let dir = "Research/study/main/研究";
    fs::create_dir(s.path(dir)).unwrap();
    let file = s.path(dir).join("data");
    fs::write(&file, "C").unwrap();
    let receipt = s.json(
        ".",
        &[
            "-C",
            dir,
            "run",
            "start",
            "--before",
            "data",
            "--after",
            "data",
            "--",
            "/bin/sh",
            "-c",
            "printf D > data; exit 4",
        ],
    );
    let id = receipt["run_id"].as_str().unwrap();
    let settled = s.finished(id);
    assert_eq!(settled["exit_code"], 4);
    assert_eq!(settled["files"][0]["sha256"], C);
    assert_eq!(settled["files"][1]["sha256"], D);

    fs::write(&file, "E").unwrap();
    s.json(".", &["-C", ROOT, "run", "attach", id, "研究/data"]);
    let result = s.json(".", &["run", "result", id]);
    let files = result["files"].as_array().unwrap();
    assert_eq!(files.len(), 3);
    for (association, (phase, digest)) in
        files
            .iter()
            .zip([("before", C), ("after", D), ("supplement", E)])
    {
        assert_eq!(association["phase"], phase);
        assert_eq!(association["sha256"], digest);
        assert_eq!(association["size"], 1);
        assert_eq!(association["path"], file.to_str().unwrap());
    }
    let time = |i: usize| files[i]["observed_at_ms"].as_u64().unwrap();
    assert!(time(0) <= result["started_at_ms"].as_u64().unwrap());
    assert!(result["exited_at_ms"].as_u64().unwrap() <= time(1));
    assert!(time(1) <= time(2));

    let checked = s.json(".", &["run", "result", id, "--verify"]);
    for (i, matches) in [false, false, true].iter().enumerate() {
        let current = &checked["files"][i]["current"];
        assert_eq!(current["readable"], true);
        assert_eq!(current["sha256"], E);
        assert_eq!(current["matches"], *matches);
    }

    s.json(ROOT, &["project", "unregister"]);
    fs::remove_file(&file).unwrap();
    let missing = s.cli(".", &["run", "result", id, "--verify"]);
    let result: serde_json::Value = serde_json::from_slice(&missing.stdout).unwrap();
    for (i, hash) in [C, D, E].iter().enumerate() {
        let past = &result["files"][i];
        assert_eq!(past["sha256"], *hash);
        assert_eq!(past["current"]["readable"], false);
        assert!(past["current"]["matches"].is_null());
    }
    let warning: serde_json::Value = serde_json::from_slice(&missing.stderr).unwrap();
    assert_eq!(warning["level"], "warning");
    assert_eq!(warning["code"], "run_file_failed");
}

#[test]
fn checking_the_current_file_never_backdates_a_deferred_hash() {
    let s = RunSandbox::new();
    let external = s.path("外部 数据");
    fs::write(&external, "C").unwrap();
    let receipt = s.json(
        ROOT,
        &[
            "run",
            "start",
            "--before",
            external.to_str().unwrap(),
            "--defer-hash",
            "--",
            "/usr/bin/true",
        ],
    );
    let id = receipt["run_id"].as_str().unwrap();
    let settled = s.finished(id);
    let original = &settled["files"][0];
    assert_eq!(original["size"], 1);
    assert!(original["sha256"].is_null());
    fs::write(&external, "E").unwrap();
    let checked = s.json(".", &["run", "result", id, "--verify"]);
    let file = &checked["files"][0];
    assert!(file["sha256"].is_null());
    assert_eq!(file["current"]["sha256"], E);
    assert!(file["current"]["matches"].is_null());
    assert!(
        file["current"]["verified_at_ms"].as_u64().unwrap()
            >= settled["exited_at_ms"].as_u64().unwrap()
    );
    assert_eq!(s.json(".", &["run", "result", id]), settled);
}

#[test]
fn failed_associations_survive_the_caller_and_do_not_change_a_signal_exit() {
    let s = RunSandbox::new();
    let started = s.cli(
        ROOT,
        &[
            "run",
            "start",
            "--before",
            ".",
            "--after",
            "new",
            "--after",
            "missing",
            "--",
            "/bin/sh",
            "-c",
            "printf D > new; kill -TERM $$",
        ],
    );
    let receipt: serde_json::Value = serde_json::from_slice(&started.stdout).unwrap();
    let id = receipt["run_id"].as_str().unwrap();
    let warning = |stderr: &[u8]| {
        let value: serde_json::Value = serde_json::from_slice(stderr).unwrap();
        assert_eq!(value["level"], "warning");
        assert_eq!(value["run_id"], id);
        assert_eq!(value["code"], "run_file_failed");
    };
    warning(&started.stderr);
    s.wait_for_exit();
    let out = s.cli(".", &["run", "result", id]);
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["signal"], 15);
    assert_eq!(result["files"][0]["size"], serde_json::Value::Null);
    assert_eq!(result["files"][1]["sha256"], D);
    assert_eq!(result["files"][2]["phase"], "after");
    assert!(result["files"][2]["observed_at_ms"].is_null());
    assert!(result["files"][2]["error"].is_string());
    let stderr = std::str::from_utf8(&out.stderr).unwrap();
    assert_eq!(stderr.lines().count(), 2);
    stderr.lines().for_each(|line| warning(line.as_bytes()));
    warning(&s.cli(".", &["run", "attach", id, "absent"]).stderr);
    s.failure(
        ".",
        &["run", "attach", "missing", "absent"],
        "run_not_found",
    );
}

#[test]
fn pending_output_and_concurrent_supplements_are_independent_of_settlement() {
    let s = RunSandbox::new();
    let script = r#"
        echo "$$ $PPID" > "$HOME/pids"
        for i in {1..200}; do
            if [ -e release ]; then printf D > result; exit 0; fi
            /bin/sleep 0.05
        done
        exit 1
    "#;
    let receipt = s.json(
        ROOT,
        &[
            "run",
            "start",
            "--after",
            "result",
            "--",
            "/bin/bash",
            "-c",
            script,
        ],
    );
    let id = receipt["run_id"].as_str().unwrap();
    let running = s.json(".", &["run", "result", id]);
    assert_eq!(running["file_plan"]["after"], serde_json::json!(["result"]));
    assert_eq!(running["files"], serde_json::json!([]));
    std::thread::scope(|scope| {
        for path in ["a", "b"] {
            fs::write(s.path(path), "C").unwrap();
            let s = &s;
            scope.spawn(move || {
                let file = s.json(".", &["run", "attach", id, path]);
                assert_eq!(file["sha256"], C);
            });
        }
    });
    fs::write(s.path(ROOT).join("release"), "").unwrap();
    let settled = s.finished(id);
    let files = settled["files"].as_array().unwrap();
    assert_eq!(settled["exit_code"], 0);
    assert_eq!(files.len(), 3);
    for (path, digest) in [("a", C), ("b", C), ("Research/study/main/result", D)] {
        assert!(
            files
                .iter()
                .any(|file| file["path"] == s.path(path).to_str().unwrap()
                    && file["sha256"] == digest)
        );
    }
}

#[test]
fn retained_input_survives_overwrite_and_removal_of_the_project() {
    let s = RunSandbox::new();
    fs::write(s.path(ROOT).join("data"), "C").unwrap();
    let receipt = s.json(
        ROOT,
        &[
            "run",
            "start",
            "--copy-before",
            "data",
            "--after",
            "data",
            "--",
            "/bin/sh",
            "-c",
            "printf D > data",
        ],
    );
    let id = receipt["run_id"].as_str().unwrap();
    s.finished(id);
    s.wait_for_exit();
    s.json(ROOT, &["project", "unregister"]);
    fs::remove_dir_all(s.path(ROOT)).unwrap();

    let result = s.json(".", &["run", "result", id]);
    let input = &result["files"][0];
    assert_eq!(input["sha256"], C);
    assert_eq!(input["size"], 1);
    assert_eq!(input["current"]["readable"], false);
    assert_eq!(input["copy"]["readable"], true);
    assert_eq!(
        fs::read(input["copy"]["path"].as_str().unwrap()).unwrap(),
        b"C"
    );
    assert_eq!(result["files"][1]["sha256"], D);
    assert!(result["files"][1]["copy"].is_null());
}

#[test]
fn a_late_write_changes_only_the_supplemental_copy() {
    let s = RunSandbox::new();
    let script = r#"
        echo "$$ $PPID" > "$HOME/pids"
        printf D > data
        (
            for i in {1..200}; do
                if [ -e release ]; then printf E > data; exit 0; fi
                /bin/sleep 0.05
            done
            exit 1
        ) &
        echo "$!" >> "$HOME/pids"
        exit 4
    "#;
    let receipt = s.json(
        ROOT,
        &[
            "run",
            "start",
            "--copy-after",
            "data",
            "--",
            "/bin/bash",
            "-c",
            script,
        ],
    );
    let id = receipt["run_id"].as_str().unwrap();
    let settled = s.finished(id);
    assert_eq!(settled["exit_code"], 4);
    fs::write(s.path(ROOT).join("release"), "").unwrap();
    s.wait_for_exit();
    let attached = s.json(ROOT, &["run", "attach", id, "data", "--copy"]);
    assert_eq!(attached["sha256"], E);
    let result = s.json(".", &["run", "result", id, "--verify"]);
    for (i, (hash, bytes)) in [(D, b"D"), (E, b"E")].into_iter().enumerate() {
        let file = &result["files"][i];
        assert_eq!(file["sha256"], hash);
        assert_eq!(file["current"]["matches"], i == 1);
        assert_eq!(
            fs::read(file["copy"]["path"].as_str().unwrap()).unwrap(),
            bytes
        );
    }
}

#[test]
fn concurrent_runs_share_one_copy_of_identical_binary_content() {
    let s = RunSandbox::new();
    let bytes = vec![0xff; 5 * 1024 * 1024];
    let ids = ["a", "b"].map(|path| {
        fs::write(s.path(path), &bytes).unwrap();
        let receipt = s.json(ROOT, &["run", "start", "--", "/usr/bin/true"]);
        receipt["run_id"].as_str().unwrap().to_owned()
    });
    std::thread::scope(|scope| {
        for (id, path) in ids.iter().zip(["a", "b"]) {
            let s = &s;
            scope.spawn(move || {
                let file = s.json(".", &["run", "attach", id, path, "--copy"]);
                assert_eq!(file["size"], 5 * 1024 * 1024);
            });
        }
    });
    let [a, b] = ids.map(|id| s.finished(&id)["files"][0].clone());
    assert_ne!(a["path"], b["path"]);
    assert_eq!(a["copy"]["path"], b["copy"]["path"]);
    for (name, file) in [("a", &a), ("b", &b)] {
        assert!(file["observed_at_ms"].is_number());
        fs::remove_file(run_file::sample(&s, name, &file["path"])).unwrap();
    }
    assert_eq!(
        fs::read(a["copy"]["path"].as_str().unwrap()).unwrap(),
        bytes
    );
}

#[test]
fn a_damaged_copy_is_neither_reused_nor_overwritten() {
    let s = RunSandbox::new();
    fs::write(s.path(ROOT).join("data"), "C").unwrap();
    let start = [
        "run",
        "start",
        "--copy-before",
        "data",
        "--copy-after",
        "missing",
        "--",
        "/bin/sh",
        "-c",
        "exit 4",
    ];
    let first = s.json(
        ROOT,
        &[
            "run",
            "start",
            "--copy-before",
            "data",
            "--",
            "/usr/bin/true",
        ],
    );
    let id = first["run_id"].as_str().unwrap();
    let result = s.finished(id);
    let path = run_file::sample(
        &s,
        format!("Library/Application Support/AI4ld/runs/copies/{C}"),
        &result["files"][0]["copy"]["path"],
    );
    assert_eq!(fs::read(&path).unwrap(), b"C");
    fs::remove_file(&path).unwrap();
    let missing = s.json(".", &["run", "result", id]);
    assert_eq!(missing["files"][0]["current"]["readable"], true);
    assert_eq!(missing["files"][0]["copy"]["readable"], false);

    use std::io::Write;
    fs::File::create_new(&path)
        .unwrap()
        .write_all(b"D")
        .unwrap();
    let verified = s.cli(".", &["run", "result", id, "--verify"]);
    let warning: serde_json::Value = serde_json::from_slice(&verified.stderr).unwrap();
    assert_eq!(warning["code"], "run_file_failed");
    assert_eq!(warning["path"], path.to_str().unwrap());
    let result: serde_json::Value = serde_json::from_slice(&verified.stdout).unwrap();
    assert_eq!(result["files"][0]["copy"]["matches"], false);
    assert_eq!(result["files"][0]["current"]["matches"], true);

    let out = s.cli(ROOT, &start);
    let warning: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(warning["level"], "warning");
    let receipt: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    s.wait_for_exit();
    let settled = s.cli(".", &["run", "result", receipt["run_id"].as_str().unwrap()]);
    let result: serde_json::Value = serde_json::from_slice(&settled.stdout).unwrap();
    assert_eq!(result["exit_code"], 4);
    assert_eq!(result["files"][0]["sha256"], C);
    assert_eq!(result["files"][0]["size"], 1);
    for file in result["files"].as_array().unwrap() {
        assert!(file["copy"].is_null());
        assert!(file["error"].is_string());
    }
    assert_eq!(
        std::str::from_utf8(&settled.stderr)
            .unwrap()
            .lines()
            .count(),
        2
    );
    assert_eq!(fs::read(path).unwrap(), b"D");
}

#[test]
fn waiting_surfaces_exit_capture_warnings_without_changing_program_status() {
    let s = RunSandbox::new();
    let started = s.cli(
        ROOT,
        &[
            "run", "start", "--wait", "--after", "missing", "--", "/bin/sh", "-c", "exit 7",
        ],
    );
    let status: serde_json::Value = serde_json::from_slice(&started.stdout).unwrap();
    assert_eq!(status["state"], "finished");
    assert_eq!(status["exit_code"], 7);
    let id = status["run_id"].as_str().unwrap();
    s.wait_for_exit();
    let waited = s.cli(".", &["run", "wait", id]);
    assert_eq!(started.stdout, waited.stdout);
    for out in [started, waited] {
        let warning: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(warning["level"], "warning");
        assert_eq!(warning["code"], "run_file_failed");
        assert_eq!(warning["run_id"], id);
    }
}

#[test]
fn fault_injection_refuses_another_samples_file_or_a_link_to_it() {
    use std::{os::unix::fs::symlink, panic::catch_unwind};
    let s = common::Sandbox::new();
    let other = common::Sandbox::new();
    let marker = other.path("marker");
    fs::write(&marker, "preserve").unwrap();
    symlink(&marker, s.path("alias")).unwrap();
    symlink(other.path(""), s.path("dir")).unwrap();
    fs::hard_link(&marker, s.path("linked")).unwrap();
    for (expected, reported) in [
        ("local", marker.clone()),
        ("alias", s.path("alias")),
        ("dir/marker", s.path("dir/marker")),
        ("linked", s.path("linked")),
    ] {
        let result = catch_unwind(|| run_file::sample(&s, expected, &serde_json::json!(reported)));
        assert!(result.is_err(), "accepted {reported:?}");
    }
    assert_eq!(fs::read(marker).unwrap(), b"preserve");
}
