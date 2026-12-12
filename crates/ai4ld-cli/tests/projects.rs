mod common;
use common::Sandbox;
use serde_json::json;
use std::fs;

const LIST: &[&str] = &["project", "list"];
const INDEX: &str = "Library/Application Support/AI4ld/projects.json";

fn known(s: &Sandbox, dir: &str) {
    s.git(".", &["init", dir]);
    s.git(dir, &["config", "--local", "ai4ld.name", "概率"]);
    s.json(dir, &["context"]);
}

#[test]
fn list_rechecks_only_known_projects_without_needing_workspace_state() {
    let s = Sandbox::new();
    s.git(".", &["init", "unknown"]);
    s.git("unknown", &["config", "ai4ld.name", "unknown"]);
    assert_eq!(s.json(".", LIST), json!([]));
    assert!(!s.path(INDEX).exists());
    s.failure(
        ".",
        &["-C", "missing", "project", "list"],
        "invalid_directory",
    );

    known(&s, "main");
    s.git("main", &["config", "ai4ld.name", "概率 研究"]);
    s.git("main", &["config", "ai4ld.worktreeRoot", "/invalid"]);
    fs::create_dir(s.path("main/WORKSPACE.md")).unwrap();
    fs::write(s.path("main/.git/refs/heads/trunk"), "corrupt\n").unwrap();
    assert_eq!(
        s.json(".", LIST),
        json!([{"name":"概率 研究","main_worktree":s.path("main")}])
    );
}

#[test]
fn list_cleans_stale_locations_and_identifies_current_repositories_by_path() {
    let s = Sandbox::new();
    for dir in ["old", "other", "former", "empty"] {
        known(&s, dir);
    }
    fs::rename(s.path("old"), s.path("moved")).unwrap();
    s.json("moved", &["context"]);
    let copy = std::process::Command::new("cp")
        .arg("-R")
        .arg(s.path("moved"))
        .arg(s.path("copy"))
        .status()
        .unwrap();
    assert!(copy.success());
    s.json("copy", &["context"]);

    fs::rename(s.path("other"), s.path("away")).unwrap();
    s.git(".", &["init", "other"]);
    s.git("other", &["config", "ai4ld.name", "replacement"]);
    s.git("former", &["config", "ai4ld.name", "   "]);
    fs::remove_dir_all(s.path("empty/.git")).unwrap();
    fs::create_dir(s.path("empty/.git")).unwrap();
    let expected = json!([
       {"name":"概率","main_worktree":s.path("copy")},
       {"name":"概率","main_worktree":s.path("moved")},
       {"name":"replacement","main_worktree":s.path("other")}
    ]);
    assert_eq!(s.json(".", LIST), expected);
    s.git("former", &["config", "ai4ld.name", "would reappear"]);
    fs::rename(s.path("away"), s.path("old")).unwrap();
    s.git("empty", &["init"]);
    s.git("empty", &["config", "ai4ld.name", "new"]);
    assert_eq!(s.json(".", LIST), expected);
}

#[test]
fn unavailable_projects_are_warned_individually_and_reappear_after_repair() {
    use std::os::unix::fs::PermissionsExt;
    let s = Sandbox::new();
    for dir in ["a", "b", "c"] {
        known(&s, dir);
    }
    let config = s.path("a/.git/config");
    let original = fs::read(&config).unwrap();
    fs::write(&config, "[invalid").unwrap();
    let locked = s.path("b/.git");
    let permissions = fs::metadata(&locked).unwrap().permissions();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let out = s.cli(".", LIST);
    fs::set_permissions(&locked, permissions).unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        json!([{"name":"概率","main_worktree":s.path("c")}])
    );
    let warnings: Vec<serde_json::Value> = String::from_utf8(out.stderr)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    for dir in ["a", "b"] {
        assert!(warnings.iter().any(|w| w["level"] == "warning"
            && w["code"] == "project_unavailable"
            && w["path"] == json!(s.path(dir).join(".git"))
            && w["cause"].is_string()));
    }
    for dir in ["b", "c"] {
        fs::write(s.path(dir).join(".git/config"), "[invalid").unwrap();
    }
    let out = s.cli(".", LIST);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"[]\n");
    assert_eq!(String::from_utf8(out.stderr).unwrap().lines().count(), 3);
    for dir in ["a", "b", "c"] {
        fs::write(s.path(dir).join(".git/config"), &original).unwrap();
    }
    assert_eq!(s.json(".", LIST).as_array().unwrap().len(), 3);
}

#[test]
fn missing_system_git_fails_the_whole_query_and_keeps_the_index() {
    let s = Sandbox::new();
    known(&s, "main");
    let before = fs::read(s.path(INDEX)).unwrap();
    let out = s
        .command(env!("CARGO_BIN_EXE_ai4ld"), ".")
        .env("PATH", s.path("."))
        .args(LIST)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stderr).unwrap()["code"],
        "git_error"
    );
    assert_eq!(fs::read(s.path(INDEX)).unwrap(), before);
}

#[test]
fn index_read_errors_do_not_masquerade_as_an_empty_list() {
    let s = Sandbox::new();
    let index = s.path(INDEX);
    fs::create_dir_all(&index).unwrap();
    s.failure(".", LIST, "index_read_failed");
    fs::remove_dir(&index).unwrap();
    for broken in ["[", r#"["relative/.git"]"#] {
        fs::write(&index, broken).unwrap();
        let err = s.failure(".", LIST, "index_read_failed");
        assert_eq!(
            fs::canonicalize(err["path"].as_str().unwrap()).unwrap(),
            index
        );
        assert_eq!(fs::read_to_string(&index).unwrap(), broken);
    }
}

#[test]
fn cleanup_write_failure_preserves_the_verified_list_and_warns() {
    let s = Sandbox::new();
    known(&s, "gone");
    known(&s, "kept");
    fs::rename(s.path("gone"), s.path("moved")).unwrap();
    let before = fs::read(s.path(INDEX)).unwrap();
    use std::os::unix::fs::PermissionsExt;
    let parent = s.path(INDEX).parent().unwrap().to_owned();
    let permissions = fs::metadata(&parent).unwrap().permissions();
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o555)).unwrap();
    let out = s.cli(".", LIST);
    fs::set_permissions(&parent, permissions).unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        json!([{"name":"概率","main_worktree":s.path("kept")}])
    );
    let warning: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(warning["level"], "warning");
    assert_eq!(warning["code"], "index_update_failed");
    assert_eq!(fs::read(s.path(INDEX)).unwrap(), before);
}

#[test]
fn cleanup_and_concurrent_discovery_merge_latest_paths_without_rewriting_stable_index() {
    use std::os::unix::fs::MetadataExt;
    let s = Sandbox::new();
    known(&s, "anchor");
    known(&s, "old");
    fs::rename(s.path("old"), s.path("moved")).unwrap();
    for dir in ["b", "c", "d"] {
        s.git(".", &["init", dir]);
        s.git(dir, &["config", "ai4ld.name", "概率"]);
    }
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                let list = s.json(".", LIST);
                let projects = list.as_array().unwrap();
                assert!(
                    projects
                        .iter()
                        .any(|p| p["main_worktree"] == json!(s.path("anchor")))
                );
                assert!(
                    projects
                        .iter()
                        .all(|p| p["main_worktree"] != json!(s.path("old")))
                );
            });
        }
        for dir in ["moved", "b", "c", "d", "c"] {
            let s = &s;
            scope.spawn(move || s.json(dir, &["context"]));
        }
    });
    let index = s.path(INDEX);
    let old = fs::File::open(&index).unwrap();
    let before: Vec<std::path::PathBuf> = serde_json::from_reader(&old).unwrap();
    assert_eq!(
        before,
        ["anchor", "b", "c", "d", "moved"].map(|name| s.path(name).join(".git"))
    );
    assert_eq!(s.json(".", LIST).as_array().unwrap().len(), 5);
    assert_eq!(
        old.metadata().unwrap().ino(),
        index.metadata().unwrap().ino()
    );
}

const UNREGISTER: &[&str] = &["project", "unregister"];

#[test]
fn unregister_from_linked_worktree_keeps_content_and_git_state() {
    let s = Sandbox::new();
    known(&s, "main");
    s.git("main", &["config", "ai4ld.worktreeRoot", ".."]);
    s.git("main", &["config", "ai4ld.other", "keep"]);
    s.git("main", &["commit", "--allow-empty", "-m", "original"]);
    s.git("main", &["worktree", "add", "-b", "proof", "../linked"]);
    fs::create_dir(s.path("linked/sub")).unwrap();
    fs::create_dir(s.path("linked/WORKSPACE.md")).unwrap();
    fs::write(s.path("linked/data"), "staged").unwrap();
    s.git("linked", &["add", "data"]);
    fs::write(s.path("linked/data"), "unsaved").unwrap();
    fs::write(s.path("main/WORKSPACE.md"), "findings").unwrap();
    let trees = s.git("main", &["worktree", "list", "--porcelain"]);
    let refs = s.git("main", &["show-ref"]);
    assert_eq!(
        s.json("linked/sub", UNREGISTER),
        json!({"name":"概率","main_worktree":s.path("main")})
    );
    assert_eq!(
        s.git("main", &["config", "--local", "--get-regexp", "^ai4ld\\."]),
        "ai4ld.other keep"
    );
    assert_eq!(s.git("main", &["worktree", "list", "--porcelain"]), trees);
    assert_eq!(s.git("main", &["show-ref"]), refs);
    assert_eq!(s.git("linked", &["show", ":data"]), "staged");
    assert_eq!(
        fs::read_to_string(s.path("linked/data")).unwrap(),
        "unsaved"
    );
    assert_eq!(
        fs::read_to_string(s.path("main/WORKSPACE.md")).unwrap(),
        "findings"
    );
    assert!(s.path("linked/WORKSPACE.md").is_dir());
    s.failure("main", &["context"], "project_not_registered");
    s.failure("linked", UNREGISTER, "project_not_registered");
    s.git("main", &["config", "ai4ld.name", "again"]);
    assert_eq!(s.json(".", LIST), json!([]));
}

#[test]
fn unregister_accepts_missing_location_and_preserves_unrelated_configuration() {
    let s = Sandbox::new();
    known(&s, "a");
    s.git("a", &["config", "--add", "ai4ld.name", "latest"]);
    s.git("a", &["config", "ai4ld.flag", "keep"]);
    assert_eq!(
        s.json("a", UNREGISTER),
        json!({"name":"latest","main_worktree":s.path("a")})
    );
    assert_eq!(
        s.git("a", &["config", "--local", "--get", "ai4ld.flag"]),
        "keep"
    );
    s.failure("a", &["context"], "project_not_registered");
}

#[test]
fn index_failure_after_unregister_is_a_warning_and_next_list_cleans_up() {
    let s = Sandbox::new();
    known(&s, "main");
    let index = s.path(INDEX);
    let before = fs::read(&index).unwrap();
    fs::write(&index, "[").unwrap();
    let out = s.cli("main", UNREGISTER);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        json!({"name":"概率","main_worktree":s.path("main")})
    );
    let warning: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(warning["level"], "warning");
    assert_eq!(warning["code"], "index_update_failed");
    assert_eq!(fs::read(&index).unwrap(), b"[");
    fs::write(&index, before).unwrap();
    assert_eq!(s.json(".", LIST), json!([]));
    s.git("main", &["config", "ai4ld.name", "new"]);
    assert_eq!(s.json(".", LIST), json!([]));
}

#[test]
fn unreadable_shared_config_does_not_prove_that_a_project_is_unregistered() {
    use std::os::unix::fs::PermissionsExt;
    let s = Sandbox::new();
    known(&s, "main");
    let config = s.path("main/.git/config");
    let permissions = fs::metadata(&config).unwrap().permissions();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o000)).unwrap();
    let out = s.cli(".", LIST);
    fs::set_permissions(&config, permissions).unwrap();
    assert!(out.status.success() && out.stdout == b"[]\n", "{out:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stderr).unwrap()["code"],
        "project_unavailable"
    );
    assert_eq!(s.json(".", LIST).as_array().unwrap().len(), 1);
}

#[test]
fn unregister_stops_on_unwritable_shared_config_without_forgetting_identity() {
    let s = Sandbox::new();
    known(&s, "main");
    s.git("main", &["config", "ai4ld.worktreeRoot", ".."]);
    fs::write(s.path("main/.git/config.lock"), "busy").unwrap();
    let error = s.failure("main", UNREGISTER, "git_error");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("ai4ld.worktreeRoot"),
        "{error}"
    );
    assert_eq!(s.git("main", &["config", "ai4ld.worktreeRoot"]), "..");
    assert_eq!(
        s.json(".", LIST),
        json!([{"name":"概率","main_worktree":s.path("main")}])
    );
    assert_eq!(
        fs::read_to_string(s.path("main/.git/config.lock")).unwrap(),
        "busy"
    );
}

#[test]
fn inaccessible_git_data_is_not_proof_of_a_stale_project() {
    use std::os::unix::fs::PermissionsExt;
    let s = Sandbox::new();
    known(&s, "main");
    for entry in ["objects", "refs", "HEAD"] {
        let path = s.path("main/.git").join(entry);
        let original = path.metadata().unwrap().permissions();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        let out = s.cli(".", LIST);
        fs::set_permissions(&path, original).unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, b"[]\n");
        let warning: serde_json::Value =
            serde_json::from_slice(&out.stderr).unwrap_or_else(|_| panic!("{entry}: {out:?}"));
        assert_eq!(warning["code"], "project_unavailable");
        assert_eq!(s.json(".", LIST)[0]["main_worktree"], json!(s.path("main")));
    }
}
