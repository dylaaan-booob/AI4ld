mod common;
use common::Sandbox;
use serde_json::json;
use std::fs;

#[test]
fn context_keeps_subdirectory_and_unborn_branch_without_creating_note() {
    let s = Sandbox::new();
    s.git(".", &["init", "论文/main"]);
    s.git(
        "论文/main",
        &["config", "--local", "ai4ld.name", "概率 研究"],
    );
    fs::create_dir(s.path("论文/main/sub")).unwrap();
    let note = s.path("论文/main/WORKSPACE.md");
    assert_eq!(
        s.json(".", &["-C", "论文/main/sub", "context"]),
        json!({
            "directory":s.path("论文/main/sub"),
            "project":{"name":"概率 研究","main_worktree":s.path("论文/main")},
            "worktree":{"path":s.path("论文/main"),"branch":"trunk","head":null},
            "workspace_note":{"path":note,"exists":false}
        })
    );
    assert!(!note.exists());
}

#[test]
fn linked_detached_context_uses_shared_name_and_actual_checkout() {
    let s = Sandbox::new();
    s.git(".", &["init", "primary"]);
    s.git("primary", &["config", "ai4ld.name", "shared"]);
    s.git("primary", &["config", "ai4ld.worktreeRoot", "/invalid"]);
    s.git("primary", &["config", "extensions.worktreeConfig", "true"]);
    s.git("primary", &["commit", "--allow-empty", "-m", "init"]);
    let sha = s.git("primary", &["rev-parse", "HEAD"]);
    s.git(
        "primary",
        &["worktree", "add", "--detach", "../linked tree"],
    );
    s.git(
        "linked tree",
        &["config", "--worktree", "ai4ld.name", "override"],
    );
    fs::create_dir(s.path("linked tree/sub")).unwrap();
    std::os::unix::fs::symlink("linked tree/sub", s.path("alias")).unwrap();
    let note = s.path("linked tree/WORKSPACE.md");
    fs::write(&note, [0xff]).unwrap();
    assert_eq!(
        s.json(".", &["context", "--directory", "alias"]),
        json!({
            "directory":s.path("linked tree/sub"),
            "project":{"name":"shared","main_worktree":s.path("primary")},
            "worktree":{"path":s.path("linked tree"),"branch":null,"head":sha},
            "workspace_note":{"path":note,"exists":true}
        })
    );
}

#[test]
fn invalid_explicit_directory_never_falls_back_to_cwd() {
    let s = Sandbox::new();
    s.git(".", &["init"]);
    s.git(".", &["config", "ai4ld.name", "project"]);
    fs::write(s.path("file"), "data").unwrap();
    for path in ["file", "missing"] {
        s.failure(".", &["-C", path, "context"], "invalid_directory");
    }
}

#[test]
fn context_reports_distinct_discovery_failures() {
    let s = Sandbox::new();
    s.git(".", &["init", "main"]);
    s.git(".", &["config", "--global", "ai4ld.name", "global"]);
    s.failure(".", &["context"], "not_a_repository");
    s.failure("main/.git", &["context"], "not_a_worktree");
    s.failure("main", &["context"], "project_not_registered");
    s.git("main", &["config", "ai4ld.name", "   "]);
    s.failure("main", &["context"], "project_not_registered");
    s.git("main", &["config", "ai4ld.name", "outer"]);
    s.git("main", &["init", "inner"]);
    s.failure("main/inner", &["context"], "nested_repository");
    s.git(".", &["init", "--bare", "bare"]);
    s.failure("bare", &["context"], "unsupported_repository_layout");
    s.git(".", &["init", "--separate-git-dir", "metadata", "separate"]);
    s.failure("separate", &["context"], "unsupported_repository_layout");
}

#[test]
fn conflicting_note_objects_are_reported_and_preserved() {
    use std::os::unix::{
        fs::{MetadataExt, symlink},
        net::UnixListener,
    };
    let s = Sandbox::new();
    s.git(".", &["init"]);
    s.git(".", &["config", "ai4ld.name", "project"]);
    let note = s.path("WORKSPACE.md");
    let check = |kind: &str| {
        let inode = fs::symlink_metadata(&note).unwrap().ino();
        let error = s.failure(".", &["context"], "workspace_note_conflict");
        assert_eq!(error["path"], json!(note));
        assert!(error["message"].as_str().unwrap().contains(kind));
        assert_eq!(fs::symlink_metadata(&note).unwrap().ino(), inode);
    };
    fs::create_dir(&note).unwrap();
    check("目录");
    fs::remove_dir(&note).unwrap();
    symlink("target", &note).unwrap();
    check("符号链接");
    fs::write(s.path("target"), "data").unwrap();
    check("符号链接");
    fs::remove_file(&note).unwrap();
    let _socket = UnixListener::bind(&note).unwrap();
    check("特殊文件");
}

#[test]
fn reports_actual_worktrees_and_marks_only_caller_current_without_inspecting_notes() {
    let s = Sandbox::new();
    s.git(".", &["init", "main"]);
    s.git("main", &["config", "ai4ld.name", "project"]);
    let main = s.path("main");
    assert_eq!(
        s.json("main", &["worktree", "list"]),
        json!([{"path":main,"branch":"trunk","head":null,"current":true}])
    );
    s.git("main", &["commit", "--allow-empty", "-m", "init"]);
    let sha = s.git("main", &["rev-parse", "HEAD"]);
    s.git(
        "main",
        &["worktree", "add", "--lock", "--detach", "../locked tree"],
    );
    fs::create_dir(s.path("locked tree/sub")).unwrap();
    fs::create_dir(s.path("locked tree/WORKSPACE.md")).unwrap();
    assert_eq!(
        s.json("locked tree/sub", &["worktree", "list"]),
        json!([
            {"path":main,"branch":"trunk","head":sha,"current":false},
            {"path":s.path("locked tree"),"branch":null,"head":sha,"current":true}
        ])
    );
}

#[test]
fn unavailable_worktrees_emit_individual_warnings_without_git_cleanup() {
    let s = Sandbox::new();
    s.git(".", &["init", "main"]);
    s.git("main", &["config", "ai4ld.name", "project"]);
    s.git("main", &["commit", "--allow-empty", "-m", "init"]);
    for name in ["lost", "broken"] {
        s.git(
            "main",
            &["worktree", "add", "--detach", &format!("../{name}")],
        );
    }
    fs::remove_dir_all(s.path("lost")).unwrap();
    fs::remove_file(s.path("broken/.git")).unwrap();
    let before = s.git("main", &["worktree", "list", "--porcelain"]);
    let result = s.cli("main", &["worktree", "list"]);
    assert!(result.status.success(), "{result:?}");
    let trees: Vec<serde_json::Value> = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(trees.len(), 1);
    assert_eq!(trees[0]["path"], json!(s.path("main")));
    let warnings: Vec<serde_json::Value> = String::from_utf8(result.stderr)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(warnings.len(), 2);
    for name in ["broken", "lost"] {
        assert!(warnings.iter().any(|w| w["code"] == "worktree_unavailable"
            && w["level"] == "warning"
            && w["path"] == json!(s.path(name))));
    }
    assert_eq!(before, s.git("main", &["worktree", "list", "--porcelain"]));
}

#[test]
fn concurrent_discovery_merges_common_paths_and_repeated_calls_do_not_replace_index() {
    use std::{collections::BTreeSet, os::unix::fs::MetadataExt};
    let s = Sandbox::new();
    let mut expected = BTreeSet::new();
    for name in ["a", "b", "c", "d"] {
        s.git(".", &["init", name]);
        s.git(name, &["config", "ai4ld.name", "same"]);
        expected.insert(s.path(name).join(".git"));
    }
    s.git("a", &["commit", "--allow-empty", "-m", "init"]);
    s.git("a", &["worktree", "add", "--detach", "../linked"]);
    std::thread::scope(|scope| {
        for dir in ["linked", "a", "b", "c", "d", "a", "b"] {
            let s = &s;
            scope.spawn(move || s.json(dir, &["context"]));
        }
    });
    let index = s.path("Library/Application Support/AI4ld/projects.json");
    let paths: Vec<std::path::PathBuf> =
        serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    assert_eq!(paths.len(), 4);
    assert_eq!(paths.into_iter().collect::<BTreeSet<_>>(), expected);
    let old = fs::File::open(&index).unwrap();
    s.json("linked", &["worktree", "list"]);
    assert_eq!(
        old.metadata().unwrap().ino(),
        index.metadata().unwrap().ino()
    );
    assert!(!s.path("Research").exists());
}

#[test]
fn unreadable_project_index_does_not_block_or_get_overwritten_by_discovery() {
    let s = Sandbox::new();
    s.git(".", &["init"]);
    s.git(".", &["config", "ai4ld.name", "project"]);
    let index = s.path("Library/Application Support/AI4ld/projects.json");
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    for damaged in ["{", r#"["relative/.git"]"#] {
        fs::write(&index, damaged).unwrap();
        let out = s.cli(".", &["worktree", "list"]);
        assert!(out.status.success(), "{out:?}");
        let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(result[0]["current"], true);
        let warning: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(warning["level"], "warning");
        assert_eq!(warning["code"], "index_update_failed");
        assert_eq!(fs::read_to_string(&index).unwrap(), damaged);
    }
}

#[test]
fn malformed_reference_is_not_an_unborn_branch() {
    let s = Sandbox::new();
    s.git(".", &["init"]);
    s.git(".", &["config", "ai4ld.name", "project"]);
    fs::write(s.path(".git/refs/heads/trunk"), "corrupt\n").unwrap();
    s.failure(".", &["context"], "git_error");
}

#[test]
fn clap_controls_help_version_and_usage_errors() {
    let s = Sandbox::new();
    for args in [&["--help"][..], &["worktree", "list", "--help"]] {
        let out = s.cli(".", args);
        assert!(out.status.success() && out.stderr.is_empty());
        assert!(
            String::from_utf8(out.stdout)
                .unwrap()
                .contains("--directory")
        );
    }
    let out = s.cli(".", &["--version"]);
    assert!(out.status.success() && out.stderr.is_empty());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("ai4ld {}\n", env!("CARGO_PKG_VERSION"))
    );
    for args in [&["unexpected"][..], &["context", "--json"], &["-C"]] {
        let out = s.cli(".", args);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty() && !out.stderr.is_empty());
    }
}

#[test]
fn metadata_named_dot_git_in_another_location_is_not_a_main_worktree() {
    let s = Sandbox::new();
    fs::create_dir(s.path("storage")).unwrap();
    s.git(
        ".",
        &["init", "--separate-git-dir", "storage/.git", "separate"],
    );
    s.git("separate", &["config", "ai4ld.name", "project"]);
    s.failure("separate", &["context"], "unsupported_repository_layout");
}

#[test]
fn filesystem_boundary_is_normal_end_of_repository_discovery() {
    // macOS mounts devfs separately. Only query the mount point.
    Sandbox::new().failure(".", &["-C", "/dev", "context"], "not_a_repository");
}

#[test]
fn copied_link_cannot_impersonate_another_worktree() {
    let s = Sandbox::new();
    s.git(".", &["init", "main"]);
    s.git("main", &["config", "ai4ld.name", "project"]);
    s.git("main", &["commit", "--allow-empty", "-m", "base"]);
    s.git(
        "main",
        &[
            "-c",
            "worktree.useRelativePaths=true",
            "worktree",
            "add",
            "--lock",
            "../first",
        ],
    );
    s.git("main", &["worktree", "add", "../second"]);
    fs::copy(s.path("first/.git"), s.path("second/.git")).unwrap();
    assert_eq!(s.json("first", &["context"])["worktree"]["branch"], "first");
    let out = s.cli("main", &["worktree", "list"]);
    assert!(out.status.success(), "{out:?}");
    let list: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(list.len(), 2, "{list:?}");
    assert_eq!(list[1]["path"], json!(s.path("first")));
    let warning: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(warning["code"], "worktree_unavailable");
    assert_eq!(warning["path"], json!(s.path("second")));
    s.failure(
        "second",
        &["project", "unregister"],
        "unsupported_repository_layout",
    );
    assert_eq!(s.git("main", &["config", "ai4ld.name"]), "project");
}
