mod common;
use common::Sandbox;
use serde_json::json;
use std::fs;

#[test]
fn register_directory_in_place_without_staging_or_committing() {
    let s = Sandbox::new();
    let root = s.path("探索 1");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("paper"), "摘要").unwrap();
    let result = s.json(".", &["project", "register", "探索 1"]);
    assert_eq!(
        result,
        json!({
            "directory": root,
            "project": {"name":"探索 1", "main_worktree":root},
            "worktree": {"path":root, "branch":"trunk", "head":null},
            "workspace_note": {"path":root.join("WORKSPACE.md"), "exists":true}
        })
    );
    assert_eq!(fs::read(root.join("WORKSPACE.md")).unwrap(), b"");
    assert_eq!(fs::read_to_string(root.join("paper")).unwrap(), "摘要");
    assert_eq!(s.git(&root, &["ls-files"]), "");
    assert_eq!(
        s.git(&root, &["config", "--local", "ai4ld.worktreeRoot"]),
        "../探索 1.worktrees"
    );
}

#[test]
fn register_from_linked_subdirectory_uses_main_name_and_preserves_changes() {
    let s = Sandbox::new();
    s.git(".", &["init", "primary"]);
    s.git("primary", &["commit", "--allow-empty", "-m", "base"]);
    let sha = s.git("primary", &["rev-parse", "HEAD"]);
    s.git("primary", &["worktree", "add", "--detach", "../external"]);
    fs::create_dir(s.path("external/sub")).unwrap();
    fs::write(s.path("external/change"), "staged").unwrap();
    s.git("external", &["add", "change"]);
    fs::write(s.path("external/change"), "more").unwrap();
    let result = s.json(".", &["project", "register", "external/sub"]);
    assert_eq!(result["directory"], json!(s.path("external/sub")));
    assert_eq!(
        result["project"],
        json!({"name":"primary","main_worktree":s.path("primary")})
    );
    assert_eq!(
        result["worktree"],
        json!({"head":sha,"branch":null,"path":s.path("external")})
    );
    assert_eq!(
        result["workspace_note"],
        json!({"path":s.path("external/WORKSPACE.md"),"exists":true})
    );
    assert_eq!(s.git("external", &["show", ":change"]), "staged");
    assert_eq!(
        fs::read_to_string(s.path("external/change")).unwrap(),
        "more"
    );
    assert_eq!(
        s.git("primary", &["config", "--local", "ai4ld.worktreeRoot"]),
        "../primary.worktrees"
    );
    let main = s.json("primary", &["context"]);
    assert_eq!(main["project"], result["project"]);
    assert_eq!(main["workspace_note"]["exists"], false);
    assert!(!s.path("external/sub/.git").exists());
}

#[test]
fn effective_directory_controls_both_registration_paths() {
    let s = Sandbox::new();
    s.git(".", &["init", "primary"]);
    s.git("primary", &["commit", "--allow-empty", "-m", "base"]);
    s.git(
        "primary",
        &["worktree", "add", "--detach", "../elsewhere/external"],
    );
    fs::create_dir(s.path("elsewhere/external/sub")).unwrap();
    let c = s.json(
        ".",
        &[
            "-C",
            "elsewhere",
            "project",
            "register",
            "external/sub",
            "--name",
            "其他 / 名称",
            "--worktree-root",
            "future/trees",
        ],
    );
    assert_eq!(c["project"]["name"], "其他 / 名称");
    assert_eq!(c["directory"], json!(s.path("elsewhere/external/sub")));
    assert_eq!(
        s.git("primary", &["config", "--local", "ai4ld.worktreeRoot"]),
        "../elsewhere/future/trees"
    );
    assert!(!s.path("elsewhere/future").exists());
}

#[test]
fn repeat_registration_reports_current_note_without_reinitializing() {
    let s = Sandbox::new();
    s.git(".", &["init", "thesis"]);
    let note = s.path("thesis/WORKSPACE.md");
    fs::write(&note, "progress").unwrap();
    s.json(".", &["project", "register", "thesis"]);
    assert_eq!(fs::read_to_string(&note).unwrap(), "progress");
    fs::remove_file(&note).unwrap();
    let config = fs::read(s.path("thesis/.git/config")).unwrap();
    let args = [
        "project",
        "register",
        "thesis",
        "--name",
        "different",
        "--worktree-root",
        "new",
    ];
    let result = s.json(".", &args);
    assert_eq!(result["project"]["name"], "thesis");
    assert_eq!(result["workspace_note"]["exists"], false);
    assert!(!note.exists());
    std::os::unix::fs::symlink("missing", &note).unwrap();
    s.failure(".", &args, "workspace_note_conflict");
    assert!(note.is_symlink());
    assert_eq!(fs::read(s.path("thesis/.git/config")).unwrap(), config);
}

#[test]
fn register_checks_default_directory_identity_before_any_changes() {
    use std::os::unix::fs::symlink;
    let s = Sandbox::new();
    fs::create_dir(s.path("Research")).unwrap();
    symlink("Research", s.path("alias")).unwrap();
    for target in ["alias", "./Research", "Research/../alias"] {
        s.failure(
            ".",
            &["project", "register", target],
            "research_dir_registration",
        );
        assert_eq!(fs::read_dir(s.path("Research")).unwrap().count(), 0);
    }
    let set = s.cli(".", &["config", "set", "research-dir", "elsewhere"]);
    assert!(set.status.success());
    s.git(".", &["init", "elsewhere"]);
    s.failure(
        ".",
        &["project", "register", "elsewhere"],
        "research_dir_registration",
    );
    s.failure("elsewhere", &["context"], "project_not_registered");
    assert!(!s.path("elsewhere/WORKSPACE.md").exists());
}

#[test]
fn only_plain_directory_initialization_checks_direct_child_worktrees() {
    let s = Sandbox::new();
    s.git(".", &["init", "container/main"]);
    s.git("container/main", &["commit", "--allow-empty", "-m", "base"]);
    s.git(
        "container/main",
        &["worktree", "add", "--detach", "../../other/linked"],
    );
    for parent in ["container", "other"] {
        let e = s.failure(".", &["project", "register", parent], "nested_repository");
        assert!(e["message"].as_str().unwrap().contains("实际工作树"));
        assert!(!s.path(parent).join(".git").exists());
        assert!(!s.path(parent).join("WORKSPACE.md").exists());
    }
    s.git(".", &["init", "container/main/nested"]);
    s.json(".", &["project", "register", "container/main"]);
    s.git(".", &["init", "deep/sub/child"]);
    s.json(".", &["project", "register", "deep"]);
}

#[test]
fn invalid_name_and_conflicts_precede_initialization() {
    let s = Sandbox::new();
    fs::create_dir(s.path("study")).unwrap();
    s.failure(
        ".",
        &["project", "register", "study", "--name", "   "],
        "invalid_project_name",
    );
    assert!(!s.path("study/.git").exists());
    let note = s.path("study/WORKSPACE.md");
    fs::create_dir(&note).unwrap();
    s.failure(
        ".",
        &["project", "register", "study"],
        "workspace_note_conflict",
    );
    assert!(note.is_dir());
    assert!(!s.path("study/.git").exists());
}

#[test]
fn tracked_note_deletion_is_preserved_in_index_and_worktree() {
    let s = Sandbox::new();
    for repo in ["staged", "unstaged"] {
        s.git(".", &["init", repo]);
        let note = s.path(repo).join("WORKSPACE.md");
        fs::write(&note, "draft").unwrap();
        s.git(repo, &["add", "WORKSPACE.md"]);
        s.git(repo, &["commit", "-m", "base"]);
        fs::remove_file(&note).unwrap();
        if repo == "staged" {
            s.git(repo, &["add", "-u"]);
        }
        let before = s.git(repo, &["status", "--porcelain"]);
        let result = s.json(".", &["project", "register", repo]);
        assert_eq!(result["workspace_note"]["exists"], false);
        assert!(!note.exists());
        assert_eq!(s.git(repo, &["status", "--porcelain"]), before);
    }
}

#[test]
fn blocked_shared_config_keeps_new_note_without_granting_identity() {
    let s = Sandbox::new();
    s.git(".", &["init", "notes"]);
    fs::write(s.path("notes/.git/config.lock"), "busy").unwrap();
    let before = fs::read(s.path("notes/.git/config")).unwrap();
    let error = s.failure(".", &["project", "register", "notes"], "git_error");
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains("ai4ld.worktreeRoot") && message.contains("WORKSPACE.md"),
        "{error}"
    );
    assert_eq!(fs::read(s.path("notes/.git/config")).unwrap(), before);
    assert_eq!(fs::read(s.path("notes/WORKSPACE.md")).unwrap(), b"");
    s.failure("notes", &["context"], "project_not_registered");
    assert_eq!(s.json(".", &["project", "list"]), json!([]));
}

#[test]
fn invalid_registration_targets_keep_their_repository_boundaries() {
    let s = Sandbox::new();
    s.git(".", &["init", "outer"]);
    s.git(".", &["init", "outer/inner"]);
    s.git(".", &["init", "--bare", "bare"]);
    s.git(".", &["init", "--separate-git-dir", "meta", "separate"]);
    fs::create_dir_all(s.path("incomplete/.git")).unwrap();
    for (target, code) in [
        ("missing", "invalid_directory"),
        ("outer/inner", "nested_repository"),
        ("bare", "unsupported_repository_layout"),
        ("separate", "unsupported_repository_layout"),
        ("incomplete", "unsupported_repository_layout"),
    ] {
        s.failure(".", &["project", "register", target], code);
        assert!(!s.path(target).join("WORKSPACE.md").exists());
    }
    assert_eq!(fs::read_dir(s.path("incomplete/.git")).unwrap().count(), 0);
    let usage = s.cli(".", &["project", "register"]);
    assert_eq!(usage.status.code(), Some(2));
}

#[test]
fn move_and_local_copy_keep_registration_but_clone_needs_explicit_registration() {
    use std::process::Command;
    let s = Sandbox::new();
    s.git(".", &["init", "study"]);
    fs::write(s.path("study/.gitignore"), "WORKSPACE.md\n").unwrap();
    s.git("study", &["add", ".gitignore"]);
    s.git("study", &["commit", "-m", "ignore notes"]);
    let registered = s.json(".", &["project", "register", "study"]);
    assert_eq!(
        s.json(".", &["project", "list"]),
        json!([registered["project"]])
    );
    fs::rename(s.path("study"), s.path("moved")).unwrap();
    assert!(
        Command::new("cp")
            .arg("-R")
            .arg(s.path("moved"))
            .arg(s.path("copy"))
            .status()
            .unwrap()
            .success()
    );
    for dir in ["moved", "copy"] {
        let c = s.json(dir, &["context"]);
        assert_eq!(
            c["project"],
            json!({"name":"study","main_worktree":s.path(dir)})
        );
    }
    s.git(".", &["clone", "moved", "clone"]);
    s.failure("clone", &["context"], "project_not_registered");
    let clone = s.json("clone", &["project", "register", "."]);
    assert_eq!(clone["project"]["name"], "clone");
    assert_eq!(clone["worktree"]["head"], registered["worktree"]["head"]);
    assert_eq!(fs::read(s.path("clone/WORKSPACE.md")).unwrap(), b"");
    assert_eq!(
        s.git("clone", &["check-ignore", "WORKSPACE.md"]),
        "WORKSPACE.md"
    );
    assert_eq!(s.git("clone", &["status", "--porcelain"]), "");
}

#[test]
fn direct_bare_repository_also_blocks_initialization() {
    let s = Sandbox::new();
    s.git(".", &["init", "--bare", "container/archive.git"]);
    s.failure(
        ".",
        &["project", "register", "container"],
        "nested_repository",
    );
    assert!(!s.path("container/.git").exists());
}

#[test]
fn unreadable_head_prevents_registration_before_writes() {
    let s = Sandbox::new();
    s.git(".", &["init", "study"]);
    fs::write(s.path("study/.git/refs/heads/trunk"), "broken\n").unwrap();
    let config = fs::read(s.path("study/.git/config")).unwrap();
    s.failure(".", &["project", "register", "study"], "git_error");
    assert_eq!(fs::read(s.path("study/.git/config")).unwrap(), config);
    assert!(!s.path("study/WORKSPACE.md").exists());
}

#[test]
fn broken_inner_repository_never_redirects_changes_to_the_outer_project() {
    let s = Sandbox::new();
    s.git(".", &["init", "outer"]);
    s.git("outer", &["config", "ai4ld.name", "outer"]);
    s.git("outer", &["init", "inner"]);
    fs::create_dir(s.path("outer/inner/sub")).unwrap();
    fs::remove_file(s.path("outer/inner/.git/HEAD")).unwrap();
    let config = fs::read(s.path("outer/.git/config")).unwrap();
    for args in [
        &["project", "unregister"][..],
        &["project", "register", "."],
    ] {
        s.failure("outer/inner/sub", args, "unsupported_repository_layout");
        assert_eq!(fs::read(s.path("outer/.git/config")).unwrap(), config);
    }
    assert!(!s.path("outer/WORKSPACE.md").exists());
    assert!(!s.path("outer/inner/sub/.git").exists());
}

#[test]
fn inaccessible_git_metadata_does_not_make_subdirectories_available_for_initialization() {
    use std::os::unix::fs::PermissionsExt;
    let s = Sandbox::new();
    s.git(".", &["init", "main"]);
    fs::create_dir(s.path("main/sub")).unwrap();
    let objects = s.path("main/.git/objects");
    let permissions = objects.metadata().unwrap().permissions();
    fs::set_permissions(&objects, fs::Permissions::from_mode(0o000)).unwrap();
    for args in [
        &["project", "register", "main/sub"][..],
        &["config", "set", "research-dir", "main/config"],
    ] {
        s.failure(".", args, "unsupported_repository_layout");
    }
    fs::set_permissions(&objects, permissions).unwrap();
    assert!(!s.path("main/sub/.git").exists());
    assert!(!s.path("main/config").exists());
}

#[test]
fn initialization_cannot_enclose_the_configured_research_directory() {
    let s = Sandbox::new();
    assert!(
        s.cli(".", &["config", "set", "research-dir", "Research/sub"])
            .status
            .success()
    );
    std::os::unix::fs::symlink("Research", s.path("alias")).unwrap();
    s.failure(
        ".",
        &["project", "register", "alias"],
        "research_dir_registration",
    );
    assert!(!s.path("Research/.git").exists());
    assert!(!s.path("Research/WORKSPACE.md").exists());
    let created = s.json(".", &["project", "create", "valid"]);
    assert_eq!(
        created["directory"],
        json!(s.path("Research/sub/valid/main"))
    );
}

#[test]
fn register_reports_completed_git_initialization_when_note_setup_fails() {
    let s = Sandbox::new();
    fs::create_dir(s.path("template")).unwrap();
    fs::write(s.path("template/index"), "broken").unwrap();
    s.git(
        ".",
        &[
            "config",
            "--global",
            "init.templateDir",
            s.path("template").to_str().unwrap(),
        ],
    );
    fs::create_dir(s.path("study")).unwrap();
    let error = s.failure(".", &["project", "register", "study"], "git_error");
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains("已初始化") && message.contains("笔记"),
        "{error}"
    );
    assert_eq!(error["path"], json!(s.path("study")));
    assert!(error["cause"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(fs::read(s.path("study/.git/index")).unwrap(), b"broken");
    assert!(!s.path("study/WORKSPACE.md").exists());
    s.failure("study", &["context"], "project_not_registered");
}
