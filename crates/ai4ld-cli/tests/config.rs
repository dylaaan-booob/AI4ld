mod common;
use common::Sandbox;
use std::{fs, os::unix::fs::symlink};

const GET: &[&str] = &["config", "get", "research-dir"];
const FILE: &str = "Library/Application Support/AI4ld/config.toml";

fn text(s: &Sandbox, args: &[&str]) -> String {
    let out = s.cli(".", args);
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn initial_research_directory_is_reported_without_writing_anything() {
    let s = Sandbox::new();
    assert_eq!(text(&s, GET), format!("{}\n", s.path("Research").display()));
    assert!(!s.path("Research").exists());
    assert!(!s.path(FILE).exists());
}

#[test]
fn set_resolves_the_input_from_the_effective_directory_and_saves_its_real_path() {
    let s = Sandbox::new();
    fs::create_dir_all(s.path("base/actual")).unwrap();
    symlink("actual", s.path("base/link")).unwrap();
    let target = s.path("base/actual/计算 方法/notes");
    let expected = format!("{}\n", target.display());
    assert_eq!(
        text(
            &s,
            &[
                "-C",
                "base",
                "config",
                "set",
                "research-dir",
                "link/计算 方法/notes"
            ]
        ),
        expected
    );
    assert!(target.is_dir());
    assert_eq!(text(&s, GET), expected);
    fs::write(target.join("data"), "ok").unwrap();
    assert_eq!(
        text(
            &s,
            &["config", "set", "research-dir", target.to_str().unwrap()]
        ),
        expected
    );
    assert_eq!(fs::read_to_string(target.join("data")).unwrap(), "ok");
}

#[test]
fn existing_and_future_directories_in_unregistered_or_linked_worktrees_are_rejected() {
    let s = Sandbox::new();
    s.git(".", &["init", "root"]);
    s.git("root", &["commit", "--allow-empty", "-m", "init"]);
    s.git("root", &["worktree", "add", "--detach", "../linked"]);
    fs::create_dir(s.path("linked/sub")).unwrap();
    symlink("linked/sub", s.path("alias")).unwrap();
    let before = text(&s, &["config", "set", "research-dir", "safe"]);
    for target in [
        "root",
        "root/new/sub",
        "linked",
        "linked/sub",
        "alias/../new/sub",
        "missing/../root/new",
    ] {
        s.failure(
            ".",
            &["config", "set", "research-dir", target],
            "research_dir_in_repository",
        );
        assert_eq!(text(&s, GET), before);
    }
    assert!(!s.path("linked/new").exists());
    assert!(!s.path("root/new").exists());
    assert!(!s.path("missing").exists());
}

#[test]
fn invalid_config_never_falls_back_or_gets_overwritten() {
    let s = Sandbox::new();
    let config = s.path(FILE);
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    let check = || {
        for args in [GET, &["config", "set", "research-dir", "new"]] {
            let err = s.failure(".", args, "config_error");
            assert_eq!(err["path"], serde_json::json!(config));
        }
        assert!(!s.path("new").exists());
    };
    for damaged in ["[", "research_dir = 3", "research_dir = 'relative'"] {
        fs::write(&config, damaged).unwrap();
        check();
        assert_eq!(fs::read_to_string(&config).unwrap(), damaged);
    }
    fs::remove_file(&config).unwrap();
    fs::create_dir(&config).unwrap();
    check();
    fs::remove_dir(&config).unwrap();
    symlink("missing", &config).unwrap();
    check();
    assert!(config.is_symlink());
}

#[test]
fn explicit_default_is_saved_once_even_if_the_directory_later_disappears() {
    use std::os::unix::fs::MetadataExt;
    let s = Sandbox::new();
    let before = text(&s, GET);
    let set = ["config", "set", "research-dir", "Research"];
    assert_eq!(text(&s, &set), before);
    let config = s.path(FILE);
    let old = fs::File::open(&config).unwrap();
    assert!(
        fs::read_to_string(&config)
            .unwrap()
            .contains("research_dir")
    );
    fs::remove_dir(s.path("Research")).unwrap();
    assert_eq!(text(&s, GET), before);
    assert!(!s.path("Research").exists());
    assert_eq!(text(&s, &set), before);
    assert!(s.path("Research").is_dir());
    assert_eq!(
        old.metadata().unwrap().ino(),
        config.metadata().unwrap().ino()
    );

    fs::write(s.path("file"), "data").unwrap();
    s.failure(
        ".",
        &["config", "set", "research-dir", "file"],
        "invalid_directory",
    );
    assert_eq!(text(&s, GET), before);
    assert_eq!(fs::read_to_string(s.path("file")).unwrap(), "data");
}

#[test]
fn publish_failure_reports_the_existing_directory_and_preserves_the_old_config() {
    use std::os::unix::fs::PermissionsExt;
    let s = Sandbox::new();
    let before = text(&s, &["config", "set", "research-dir", "old"]);
    let config = s.path(FILE);
    let app = config.parent().unwrap();
    let mode = app.metadata().unwrap().permissions();
    fs::set_permissions(app, fs::Permissions::from_mode(0o555)).unwrap();
    let output = s.cli(".", &["config", "set", "research-dir", "new/sub"]);
    fs::set_permissions(app, mode).unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty());
    let err: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(err["code"], "config_error");
    assert_eq!(err["path"], serde_json::json!(config));
    assert!(s.path("new/sub").is_dir());
    assert!(
        err["message"]
            .as_str()
            .unwrap()
            .contains(s.path("new/sub").to_str().unwrap()),
        "{err}"
    );
    assert!(err["cause"].is_string());
    assert_eq!(text(&s, GET), before);
}

#[test]
fn concurrent_get_and_set_only_observe_complete_config_and_preserve_other_settings() {
    let s = Sandbox::new();
    let config = s.path(FILE);
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, "other = 42\n").unwrap();
    let dirs = ["a", "b", "c", "d"];
    let paths = dirs.map(|dir| format!("{}\n", s.path(dir).display()));
    text(&s, &["config", "set", "research-dir", dirs[0]]);
    s.git(".", &["init", "project"]);
    s.git("project", &["config", "ai4ld.name", "A"]);
    std::thread::scope(|scope| {
        scope.spawn(|| assert_eq!(s.json("project", &["context"])["project"]["name"], "A"));
        for (dir, expected) in dirs.iter().zip(&paths) {
            let sandbox = &s;
            scope.spawn(move || {
                for _ in 0..3 {
                    assert_eq!(
                        &text(sandbox, &["config", "set", "research-dir", dir]),
                        expected
                    );
                }
            });
            scope.spawn(|| {
                for _ in 0..6 {
                    assert!(paths.contains(&text(&s, GET)));
                }
            });
        }
    });
    assert!(paths.contains(&text(&s, GET)));
    assert!(fs::read_to_string(config).unwrap().contains("other = 42"));
}

#[test]
fn only_research_dir_is_supported_and_relative_paths_use_a_valid_directory() {
    let s = Sandbox::new();
    for args in [
        &["config", "set", "other", "target"][..],
        &["config", "get", "other"],
        &["config", "set", "research-dir"],
    ] {
        let out = s.cli(".", args);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty() && !out.stderr.is_empty());
    }
    s.failure(
        ".",
        &["-C", "absent", "config", "get", "research-dir"],
        "invalid_directory",
    );
    s.failure(
        ".",
        &["-C", "absent", "config", "set", "research-dir", "target"],
        "invalid_directory",
    );
    assert!(!s.path(FILE).exists());
    let help = s.cli(".", &["config", "set", "--help"]);
    assert!(help.status.success());
    let message = String::from_utf8(help.stdout).unwrap();
    assert!(message.contains("research-dir") && message.contains("相对路径"));
}

#[test]
fn unwritable_research_directory_cannot_replace_a_working_location() {
    use std::os::unix::fs::PermissionsExt;
    let s = Sandbox::new();
    let before = text(&s, &["config", "set", "research-dir", "safe"]);
    let locked = s.path("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    let error = s.failure(
        ".",
        &["config", "set", "research-dir", "locked"],
        "io_error",
    );
    assert_eq!(error["path"], serde_json::json!(locked));
    assert_eq!(text(&s, GET), before);
}
