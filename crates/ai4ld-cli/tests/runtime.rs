mod common;
use run::process::{Process, set_handshake_timeouts};
#[path = "common/run.rs"]
mod run;

use run::RunSandbox;
use std::{collections::HashSet, fs, sync::Barrier, thread};

const ROOT: &str = "Research/study/main";
const SOCKET: &str = ".ai4ld/exec.sock";

const HOLD_RUN: &str = r#"echo "$$ $PPID" > "$HOME/pids"
        for i in {1..200}; do
            if [ -e "$HOME/resume" ]; then echo done >> "$HOME/effects"; exit 0; fi
            /bin/sleep 0.05
        done
        exit 1"#;

#[test]
fn simultaneous_submissions_share_one_service_and_each_run_once() {
    let s = RunSandbox::new();
    let gate = Barrier::new(8);
    let script = r#"echo "$$ $PPID" >> "$HOME/pids"; echo "$1" >> "$HOME/effects""#;
    let receipts = thread::scope(|scope| {
        let mut clients = Vec::new();
        for i in 0..8 {
            let (s, gate) = (&s, &gate);
            clients.push(scope.spawn(move || {
                gate.wait();
                s.json(
                    ROOT,
                    &[
                        "run",
                        "start",
                        "--",
                        "/bin/bash",
                        "-c",
                        script,
                        "probe",
                        &i.to_string(),
                    ],
                )
            }));
        }
        clients
            .into_iter()
            .map(|c| c.join().unwrap())
            .collect::<Vec<_>>()
    });
    let mut ids = HashSet::new();
    for receipt in &receipts {
        let id = receipt["run_id"].as_str().unwrap();
        assert!(ids.insert(id));
        assert_eq!(s.finished(id)["exit_code"], 0);
    }
    let effects = fs::read_to_string(s.path("effects")).unwrap();
    let mut effects: Vec<_> = effects.lines().collect();
    effects.sort();
    assert_eq!(effects, ["0", "1", "2", "3", "4", "5", "6", "7"]);
    let pids = fs::read_to_string(s.path("pids")).unwrap();
    let parents: HashSet<_> = pids
        .lines()
        .map(|line| line.split_once(' ').unwrap().1)
        .collect();
    assert_eq!(parents.len(), 1, "{pids}");
    s.wait_for_exit();
    assert!(!s.path(SOCKET).exists());
}

#[test]
fn a_refused_socket_is_replaced_but_an_unrelated_file_is_preserved() {
    use std::os::unix::{fs::DirBuilderExt, net::UnixListener};
    let s = RunSandbox::new();
    fs::DirBuilder::new()
        .mode(0o700)
        .create(s.path(".ai4ld"))
        .unwrap();
    let path = s.path(SOCKET);
    let command = [
        "run",
        "start",
        "--",
        "/bin/bash",
        "-c",
        r#"echo "$$ $PPID" >> "$HOME/pids"; echo started >> "$HOME/effects""#,
    ];
    fs::write(&path, "untouched").unwrap();
    let error = s.failure(ROOT, &command, "runtime_error");
    assert_eq!(fs::read_to_string(&path).unwrap(), "untouched");
    fs::remove_file(&path).unwrap();
    assert!(error["run_id"].is_string());
    drop(UnixListener::bind(&path).unwrap());
    let result = s
        .command(env!("CARGO_BIN_EXE_ai4ld"), ROOT)
        .args(command)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let receipt: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    let id = receipt["run_id"].as_str().unwrap();
    assert_eq!(s.finished(id)["exit_code"], 0);
    s.wait_for_exit();
    assert_eq!(s.json(".", &["run", "status", id])["state"], "finished");
    s.cli(".", &["project", "list"]);
    assert!(!path.exists());
    let next = s.json(ROOT, &command);
    assert_ne!(receipt["run_id"], next["run_id"]);
    assert_eq!(s.finished(next["run_id"].as_str().unwrap())["exit_code"], 0);
    assert_eq!(
        fs::read_to_string(s.path("effects")).unwrap(),
        "started\nstarted\n"
    );
}

#[test]
fn a_replaced_endpoint_does_not_allow_takeover_or_cleanup_of_the_replacement() {
    use std::{
        io::{Read, Write},
        os::unix::{fs::MetadataExt, net::UnixListener},
    };
    let s = RunSandbox::new();
    let receipt = s.json(ROOT, &["run", "start", "--", "/bin/bash", "-c", HOLD_RUN]);
    let path = s.path(SOCKET);
    let directory = s.path(".ai4ld").symlink_metadata().unwrap();
    let original = path.symlink_metadata().unwrap();
    fs::remove_file(&path).unwrap();
    let command = [
        "run",
        "start",
        "--",
        "/bin/sh",
        "-c",
        r#"echo wrong >> "$HOME/effects""#,
    ];
    let local = s.failure(ROOT, &command, "runtime_error");
    let replacement = UnixListener::bind(&path).unwrap();
    let new_inode = path.symlink_metadata().unwrap().ino();
    let mut rejected = Process::cli(&s, ROOT, &command);
    let mut client = rejected.accept(&replacement);
    // The client closes immediately on seeing a different version. Configure
    // timeouts in accept(), before this write, to avoid EINVAL on macOS.
    client.write_all(&[255]).unwrap();
    assert_eq!(client.read(&mut [0]).unwrap(), 0);
    let rejected =
        common::Sandbox::failure_output(rejected.wait_with_output().unwrap(), "runtime_error");
    fs::write(s.path("resume"), "").unwrap();
    let result = s.finished(receipt["run_id"].as_str().unwrap());
    let pid = fs::read_to_string(s.path("pids")).unwrap();
    let service = pid.split_whitespace().nth(1).unwrap();
    run::until(|| {
        !s.command("/bin/kill", ".")
            .args(["-0", service])
            .output()
            .unwrap()
            .status
            .success()
    });
    let after = path.symlink_metadata().unwrap();
    drop(replacement);
    fs::remove_file(&path).unwrap();
    assert_eq!(after.ino(), new_inode);
    assert_eq!(result["exit_code"], 0);
    assert_eq!(fs::read_to_string(s.path("effects")).unwrap(), "done\n");
    assert!(
        local["cause"].as_str().unwrap().contains("执行服务"),
        "{local}"
    );
    assert!(
        rejected["cause"].as_str().unwrap().contains("版本"),
        "{rejected}"
    );
    assert_eq!(directory.mode() & 0o777, 0o700);
    assert_eq!(original.mode() & 0o777, 0o600);
    assert_eq!(original.uid(), directory.uid());
}

#[test]
fn invalid_clients_are_disconnected_without_interrupting_an_active_run() {
    use std::{
        io::{ErrorKind, Read, Write},
        os::unix::net::UnixStream,
        time::Duration,
    };
    let s = RunSandbox::new();
    let receipt = s.json(ROOT, &["run", "start", "--", "/bin/bash", "-c", HOLD_RUN]);
    let id = receipt["run_id"].as_str().unwrap();
    assert_eq!(s.json(".", &["run", "status", id])["state"], "running");
    for frame in [
        None,
        Some(&[0, 0][..]),
        Some(&[0, 64, 0, 1]),
        Some(&[0, 0, 0, 1, b'{']),
    ] {
        let mut client = UnixStream::connect(s.path(SOCKET)).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut version = [0];
        client.read_exact(&mut version).unwrap();
        assert_eq!(version, [15]);
        let payload = match frame {
            None => vec![255],
            Some(bytes) => [version.as_slice(), bytes].concat(),
        };
        client.write_all(&payload).unwrap();
        if payload.len() == 3 {
            client.shutdown(std::net::Shutdown::Write).unwrap();
        }
        match client.read(&mut version) {
            Ok(0) => {}
            Err(e) if e.kind() == ErrorKind::ConnectionReset => {}
            other => panic!("{payload:?}: {other:?}"),
        }
    }
    assert_eq!(s.json(".", &["run", "status", id])["state"], "running");
    let other = s.json(
        ROOT,
        &[
            "run",
            "start",
            "--",
            "/bin/bash",
            "-c",
            r#"echo "$$ $PPID" >> "$HOME/pids""#,
        ],
    );
    assert_eq!(
        s.finished(other["run_id"].as_str().unwrap())["exit_code"],
        0
    );
    fs::write(s.path("resume"), "").unwrap();
    assert_eq!(s.finished(id)["exit_code"], 0);
    assert_eq!(fs::read_to_string(s.path("effects")).unwrap(), "done\n");
}

#[test]
fn oversized_bursts_of_unfinished_frames_are_cut_off_before_the_read_timeout() {
    use std::{
        io::{Read, Write},
        os::unix::net::UnixStream,
        time::Duration,
    };
    let s = RunSandbox::new();
    let command = [
        "run",
        "start",
        "--",
        "/bin/bash",
        "-c",
        r#"echo "$$ $PPID" >> "$HOME/pids""#,
    ];
    let first = s.json(ROOT, &command);
    // A valid request occupying exactly one full frame must be accepted
    // before testing that concurrent incomplete frames exhaust the budget.
    let mut control = UnixStream::connect(s.path(SOCKET)).unwrap();
    set_handshake_timeouts(&control);
    let mut version = [0];
    control.read_exact(&mut version).unwrap();
    let mut frame =
        serde_json::to_vec(&serde_json::json!({"Wait": uuid::Uuid::nil().to_string()})).unwrap();
    frame.resize(4 * 1024 * 1024, b' ');
    control.write_all(&[version[0], 0, 64, 0, 0]).unwrap();
    control.write_all(&frame).unwrap();
    let mut reply = [0; 8];
    control.read_exact(&mut reply).unwrap();
    assert_eq!(&reply, b"\0\0\0\x04null");
    let mut clients = Vec::new();
    for _ in 0..24 {
        let mut client = UnixStream::connect(s.path(SOCKET)).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut version = [0];
        client.read_exact(&mut version).unwrap();
        client.write_all(&[version[0], 0, 64, 0, 0]).unwrap();
        clients.push(client);
    }
    assert_eq!(clients.last_mut().unwrap().read(&mut [0]).unwrap(), 0);
    drop(clients);
    assert_eq!(
        s.finished(first["run_id"].as_str().unwrap())["exit_code"],
        0
    );
    let next = s.json(ROOT, &command);
    assert_eq!(s.finished(next["run_id"].as_str().unwrap())["exit_code"], 0);
}

#[test]
fn private_endpoints_are_isolated_and_remain_available_until_work_finishes() {
    use std::{os::unix::fs::PermissionsExt, time::Duration};
    let a = RunSandbox::new();
    let b = RunSandbox::new();
    let script = r#"echo "$$ $PPID" >> "$HOME/pids"
        for i in {1..180}; do
            if [ -e "$HOME/release" ]; then echo done >> "$HOME/effects"; exit 0; fi
            /bin/sleep 0.05
        done
        exit 1"#;
    let command = ["run", "start", "--", "/bin/bash", "-c", script];
    let first = a.json(ROOT, &command);
    let other = b.json(ROOT, &command);
    thread::sleep(Duration::from_millis(1100));
    let parent = |s: &RunSandbox| {
        fs::read_to_string(s.path("pids"))
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .to_owned()
    };
    assert_ne!(parent(&a), parent(&b));
    let path = a.path(SOCKET);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
    a.failure(
        ROOT,
        &["run", "start", "--", "/usr/bin/true"],
        "runtime_error",
    );
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    for (s, receipt) in [(&a, first), (&b, other)] {
        fs::write(s.path("release"), "").unwrap();
        assert_eq!(
            s.finished(receipt["run_id"].as_str().unwrap())["exit_code"],
            0
        );
        assert_eq!(fs::read_to_string(s.path("effects")).unwrap(), "done\n");
    }
}

#[test]
fn a_suspended_client_cannot_hold_other_clients_indefinitely() {
    use std::{
        os::unix::{fs::DirBuilderExt, net::UnixListener},
        time::Duration,
    };
    let s = RunSandbox::new();
    fs::DirBuilder::new()
        .mode(0o700)
        .create(s.path(".ai4ld"))
        .unwrap();
    let path = s.path(SOCKET);
    let stalled = UnixListener::bind(&path).unwrap();
    let args = ["run", "start", "--", "/usr/bin/true"];
    let mut first = Process::cli(&s, ROOT, &args);
    let client = first.accept(&stalled);
    let pid = first.id().to_string();
    let signal = |action: &str| {
        assert!(
            s.command("/bin/kill", ".")
                .args([action, &pid])
                .status()
                .unwrap()
                .success()
        )
    };
    signal("-STOP");
    let started = std::time::Instant::now();
    let second = Process::cli(&s, ROOT, &args).wait_with_output().unwrap();
    assert!(started.elapsed() < Duration::from_secs(7), "{second:?}");
    common::Sandbox::failure_output(second, "runtime_error");
    signal("-CONT");
    drop(client);
    common::Sandbox::failure_output(first.wait_with_output().unwrap(), "runtime_error");
    drop(stalled);
    fs::remove_file(&path).unwrap();
}

#[test]
fn unusable_socket_paths_are_reported_before_launch() {
    use std::os::unix::fs::PermissionsExt;
    let s = RunSandbox::new();
    let command = ["run", "start", "--", "/bin/sh", "-c", "echo wrong > failed"];
    let runtime = s.path(".ai4ld");
    fs::create_dir(&runtime).unwrap();
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o755)).unwrap();
    let error = s.failure(ROOT, &command, "runtime_error");
    assert!(error["cause"].as_str().unwrap().contains("私有"));
    let deep = s.path("长".repeat(36));
    fs::create_dir(&deep).unwrap();
    let output = s
        .command(env!("CARGO_BIN_EXE_ai4ld"), ROOT)
        .env("HOME", &deep)
        .args(command)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let error: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(error["code"], "runtime_error");
    assert!(error["cause"].as_str().unwrap().contains("路径"), "{error}");
    assert!(!s.path(ROOT).join("failed").exists());
}

#[test]
fn a_submission_near_idle_exit_is_served_exactly_once() {
    use std::time::Duration;
    let s = RunSandbox::new();
    let script = r#"echo "$$ $PPID" >> "$HOME/pids"; echo once >> "$HOME/effects""#;
    for delay in [0, 980, 1000, 1020] {
        thread::sleep(Duration::from_millis(delay));
        let receipt = s.json(ROOT, &["run", "start", "--", "/bin/bash", "-c", script]);
        assert_eq!(
            s.finished(receipt["run_id"].as_str().unwrap())["exit_code"],
            0
        );
    }
    s.wait_for_exit();
    assert_eq!(
        fs::read_to_string(s.path("effects")).unwrap(),
        "once\nonce\nonce\nonce\n"
    );
}

#[test]
fn panic_during_handshake_reaps_the_client_and_preserves_the_original_failure() {
    let observer = common::Sandbox::new();
    let mut pid = None;
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let s = RunSandbox::new();
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(s.path(".ai4ld"))
            .unwrap();
        let listener = std::os::unix::net::UnixListener::bind(s.path(SOCKET)).unwrap();
        // Keep the peer open while unwinding so the client cannot exit on EOF.
        let _connection;
        let mut client = Process::cli(&s, ROOT, &["run", "start", "--", "/usr/bin/true"]);
        _connection = client.accept(&listener);
        assert!(client.try_wait().unwrap().is_none());
        pid = Some(client.id());
        panic!("handshake failed");
    }))
    .unwrap_err();
    assert_eq!(failure.downcast_ref::<&str>(), Some(&"handshake failed"));
    assert!(
        !observer
            .command("/bin/kill", ".")
            .args(["-0", &pid.unwrap().to_string()])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn endpoint_replaced_during_handshake_receives_no_submission() {
    use std::{
        io::{Read, Write},
        os::unix::{
            fs::{DirBuilderExt, PermissionsExt},
            net::UnixListener,
        },
    };
    let s = RunSandbox::new();
    fs::DirBuilder::new()
        .mode(0o700)
        .create(s.path(".ai4ld"))
        .unwrap();
    let path = s.path(SOCKET);
    let listener = UnixListener::bind(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let mut client = Process::cli(&s, ROOT, &["run", "start", "--", "/usr/bin/true"]);
    let mut connection = client.accept(&listener);
    fs::remove_file(&path).unwrap();
    let _other = UnixListener::bind(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    connection.write_all(&[15]).unwrap();
    assert_eq!(connection.read(&mut [0]).unwrap(), 0);
    common::Sandbox::failure_output(client.wait_with_output().unwrap(), "runtime_error");
    fs::remove_file(path).unwrap();
}
