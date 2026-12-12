mod common;
#[path = "common/run.rs"]
mod run;

use run::RunSandbox;
use serde_json::Value;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Output};

const ROOT: &str = "Research/study/main";

fn executable(path: &Path, script: &str) {
    fs::write(path, script).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn completed(s: &RunSandbox, out: Output) -> Value {
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    let receipt: Value = serde_json::from_slice(&out.stdout).unwrap();
    let result = s.finished(receipt["run_id"].as_str().unwrap());
    assert_eq!(result["exit_code"], 0, "{result}");
    result
}

#[test]
fn concurrent_worktrees_use_their_own_path_environment_and_project_files() {
    let s = RunSandbox::new();
    s.git(
        ROOT,
        &[
            "worktree",
            "add",
            "--detach",
            s.path("external").to_str().unwrap(),
        ],
    );
    let cases = [
        ("Research/study/main/计算", "alpha"),
        ("external/sub", "beta"),
    ];
    let jobs = cases.map(|(dir, name)| {
        let cwd = s.path(dir);
        fs::create_dir_all(cwd.join(name)).unwrap();
        fs::write(cwd.join("config"), format!("local-{name}\n")).unwrap();
        fs::create_dir(cwd.join("other")).unwrap();
        fs::write(cwd.join("other/tool"), "not executable").unwrap();
        executable(
            &cwd.join(name).join("tool"),
            &format!(
                r#"#!/bin/sh
echo "$$ $PPID" >> "$HOME/pids"
read -r config < config
printf '%s\n' "$PPID" "$PWD" "{name}" "$config" "$TRIAL" "$1"
"#
            ),
        );
        s.command(env!("CARGO_BIN_EXE_ai4ld"), ".")
            .env("PATH", format!("other:{name}:/usr/bin:/bin"))
            .env("TRIAL", format!("env-{name}"))
            .args([
                "-C",
                dir,
                "run",
                "start",
                "--",
                "tool",
                &format!("arg-{name}"),
            ])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    });
    let mut service = None;
    for ((dir, name), job) in cases.into_iter().zip(jobs) {
        let result = completed(&s, job.wait_with_output().unwrap());
        let cwd = s.path(dir);
        assert_eq!(
            result["program"],
            cwd.join(name).join("tool").to_str().unwrap()
        );
        let output = fs::read_to_string(result["stdout"].as_str().unwrap()).unwrap();
        let (pid, proof) = output.split_once('\n').unwrap();
        assert_eq!(service.get_or_insert(pid.to_owned()), pid);
        assert_eq!(
            proof,
            format!(
                "{}\n{name}\nlocal-{name}\nenv-{name}\narg-{name}\n",
                cwd.display()
            )
        );
    }
}

#[test]
fn login_shell_supplements_missing_tools_without_reinterpreting_the_command() {
    let s = RunSandbox::new();
    let tool = "probe$(touch injected)";
    fs::create_dir(s.path("工具 目录")).unwrap();
    let path = s.path("工具 目录").join(tool);
    executable(
        &path,
        r#"#!/bin/sh
read line && exit 1
printf '%s\n' "$TRIAL" "$EXTRA" "$PATH" "$@"
"#,
    );
    fs::write(
        s.path(".zprofile"),
        r#"
echo 'noisy login'
echo 'private startup message' >&2
export PATH="$HOME/工具 目录"
export TRIAL='shell default'
export EXTRA='line 1
line=2'
"#,
    )
    .unwrap();
    let args = [
        "-C",
        "--help",
        "",
        "样本 1",
        "|",
        ">result",
        "$(touch evaluated)",
    ];
    let out = s
        .command(env!("CARGO_BIN_EXE_ai4ld"), ".")
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", s.path("").canonicalize().unwrap())
        .env("SHELL", "/bin/zsh")
        .env("TRIAL", "caller")
        .env("TOKEN", "not-for-the-record")
        .args(["-C", ROOT, "run", "start", "--", tool])
        .args(args)
        .output()
        .unwrap();
    let result = completed(&s, out);
    assert_eq!(result["program"], path.to_str().unwrap());
    assert_eq!(result["args"], serde_json::json!(args));
    assert!(!result.to_string().contains("not-for-the-record"));
    assert_eq!(
        fs::read_to_string(result["stdout"].as_str().unwrap()).unwrap(),
        format!(
            "caller\nline 1\nline=2\n/usr/bin:/bin:{}\n-C\n--help\n\n样本 1\n|\n>result\n$(touch evaluated)\n",
            s.path("工具 目录").display()
        )
    );
    assert!(
        fs::read(result["stderr"].as_str().unwrap())
            .unwrap()
            .is_empty()
    );
    for file in ["injected", "result", "evaluated"] {
        assert!(!s.path(ROOT).join(file).exists());
    }
}

#[test]
fn explicit_paths_and_path_hits_use_the_effective_directory_without_login() {
    let s = RunSandbox::new();
    let cwd = s.path(ROOT);
    let path = cwd.join("我的 程序");
    std::os::unix::fs::symlink("/usr/bin/printenv", &path).unwrap();
    fs::write(s.path(".zprofile"), "touch \"$HOME/login\"").unwrap();
    for program in ["./我的 程序", path.to_str().unwrap(), "我的 程序"] {
        let out = s
            .command(env!("CARGO_BIN_EXE_ai4ld"), ".")
            .env("SHELL", "/bin/zsh")
            .env("PWD", s.path("."))
            .env("PATH", ":/usr/bin:/bin")
            .args(["-C", ROOT, "run", "start", "--", program, "PWD"])
            .output()
            .unwrap();
        let result = completed(&s, out);
        assert_eq!(Path::new(result["program"].as_str().unwrap()), path);
        assert_eq!(
            fs::read_to_string(result["stdout"].as_str().unwrap())
                .unwrap()
                .trim_end(),
            cwd.to_str().unwrap()
        );
        assert!(!s.path("login").exists());
    }
}

#[test]
fn missing_tool_keeps_the_attempt_and_prelaunch_evidence_without_disclosing_secrets() {
    let s = RunSandbox::new();
    executable(&s.path(ROOT).join("probe"), "#!/bin/sh\ntouch wrong\n");
    fs::write(s.path(".zprofile"), "echo \"$TOKEN\" >&2\nexit 3\n").unwrap();
    let out = s
        .command(env!("CARGO_BIN_EXE_ai4ld"), ROOT)
        .env("SHELL", "/bin/zsh")
        .env("PATH", "/usr/bin:/bin")
        .env("TOKEN", "private-env")
        .args([
            "run",
            "start",
            "--before",
            "WORKSPACE.md",
            "--",
            "probe",
            "private-arg",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty());
    let err: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["code"], "program_start_failed");
    assert!(!err.to_string().contains("private-"));
    assert!(!s.path(ROOT).join("wrong").exists());
    let result = s.json(".", &["run", "result", err["run_id"].as_str().unwrap()]);
    assert_eq!(result["state"], "start_failed");
    assert!(result["started_at_ms"].is_null());
    assert_eq!(result["program"], "probe");
    assert_eq!(result["args"], serde_json::json!(["private-arg"]));
    assert!(!result.to_string().contains("private-env"));
    assert_eq!(result["files"][0]["phase"], "before");
    s.failure(
        ROOT,
        &["run", "start", "--", "ai4ld-missing-probe-13"],
        "program_start_failed",
    );
}
