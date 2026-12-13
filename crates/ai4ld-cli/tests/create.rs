mod common;

use common::Sandbox;
use serde_json::{Value, json};
use std::fs;

#[test]
fn new_project_uses_git_initial_branch_and_returns_final_context() {
    let s = Sandbox::new();
    let name = "概率 研究";
    let main = s.path("Research/概率 研究/main");
    let context = s.json(".", &["project", "create", name]);
    let head = s.git(&main, &["rev-parse", "HEAD"]);
    let note = main.join("WORKSPACE.md");
    assert_eq!(
        context,
        json!({
            "directory": main,
            "project":{"name":name, "main_worktree":main},
            "worktree":{"path":main, "branch":"trunk", "head":head},
            "workspace_note":{"path":note,"exists":true}
        })
    );
    assert_eq!(fs::read(note).unwrap(), b"");
    assert_eq!(s.git(&main, &["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(
        s.git(&main, &["log", "-1", "--format=%an <%ae>"]),
        "Scientist <test@example.org>"
    );
    assert_eq!(
        s.git(&main, &["ls-tree", "--name-only", "HEAD"]),
        "WORKSPACE.md"
    );
    assert_eq!(s.git_bytes(&main, &["show", "HEAD:WORKSPACE.md"]), b"");
    assert_eq!(
        s.git(&main, &["config", "--local", "ai4ld.worktreeRoot"]),
        ".."
    );
    assert_eq!(s.git(&main, &["config", "--local", "ai4ld.name"]), name);
    let index = s.path("Library/Application Support/AI4ld/projects.json");
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(index).unwrap()).unwrap(),
        json!([main.join(".git")])
    );
    assert_eq!(
        s.json(&main, &["worktree", "list"]),
        json!([
            {"path":main, "branch":"trunk", "head":head, "current":true}
        ])
    );
    s.failure(main.parent().unwrap(), &["context"], "not_a_repository");
}

#[test]
fn refuses_invalid_names_and_existing_containers() {
    let s = Sandbox::new();
    s.failure(
        ".",
        &["project", "create", "../P"],
        "invalid_directory_name",
    );
    s.failure(
        ".",
        &["-C", "missing", "project", "create", "P"],
        "invalid_directory",
    );
    assert!(!s.path("Research").exists());
    let existing = s.path("Research/P");
    fs::create_dir_all(&existing).unwrap();
    fs::write(existing.join("data"), "keep").unwrap();
    let error = s.failure(".", &["project", "create", "P"], "path_already_exists");
    assert_eq!(error["path"], json!(existing));
    assert_eq!(fs::read(existing.join("data")).unwrap(), b"keep");
    assert!(!existing.join("main").exists());
}

#[test]
fn explicit_research_directory_is_never_recreated_or_replaced_by_default() {
    let s = Sandbox::new();
    for dir in ["External", "Research"] {
        let out = s.cli(".", &["config", "set", "research-dir", dir]);
        assert!(out.status.success(), "{out:?}");
        fs::remove_dir(s.path(dir)).unwrap();
        s.failure(".", &["project", "create", "P"], "invalid_directory");
        assert!(!s.path(dir).exists() && !s.path("Research").exists());
    }
}

#[test]
fn external_git_initialization_blocks_creation_before_writes() {
    let s = Sandbox::new();
    let safe = s.json(".", &["project", "create", "A"]);
    assert!(
        s.cli(".", &["config", "set", "research-dir", "outside/area"])
            .status
            .success()
    );
    s.git(".", &["init", "outside"]);
    s.failure(
        ".",
        &["project", "create", "B"],
        "research_dir_in_repository",
    );
    assert!(!s.path("outside/area/B").exists());
    assert_eq!(s.json("Research/A/main", &["context"]), safe);

    let t = Sandbox::new();
    t.git(".", &["init"]);
    t.failure(
        ".",
        &["project", "create", "C"],
        "research_dir_in_repository",
    );
    assert!(!t.path("Research").exists());
}

#[test]
fn honors_ignore_rules_without_losing_registered_identity() {
    let s = Sandbox::new();
    let ignore = s.path("ignore");
    fs::write(&ignore, "WORKSPACE.md\n").unwrap();
    s.git(
        ".",
        &[
            "config",
            "--global",
            "core.excludesFile",
            ignore.to_str().unwrap(),
        ],
    );
    let err = s.failure(".", &["project", "create", "P"], "workspace_note_ignored");
    let main = s.path("Research/P/main");
    assert_eq!(err["path"], json!(main.join("WORKSPACE.md")));
    assert!(err["message"].as_str().unwrap().contains("ai4ld.name"));
    let context = s.json(&main, &["context"]);
    assert_eq!(context["project"]["name"], "P");
    assert_eq!(context["workspace_note"]["exists"], true);
    assert_eq!(context["worktree"]["branch"], "trunk");
    assert_eq!(context["worktree"]["head"], Value::Null);
    assert_eq!(s.git(&main, &["ls-files"]), "");
    assert_eq!(
        s.git(&main, &["check-ignore", "WORKSPACE.md"]),
        "WORKSPACE.md"
    );
}

#[test]
fn missing_git_identity_reports_unborn_branch_and_leaves_note_staged() {
    let s = Sandbox::new();
    s.git(".", &["config", "--global", "--unset", "user.email"]);
    s.git(".", &["config", "--global", "user.useConfigOnly", "true"]);
    let err = s.failure(
        ".",
        &["project", "create", "P"],
        "workspace_note_commit_failed",
    );
    let main = s.path("Research/P/main");
    assert_eq!(err["path"], json!(main.join("WORKSPACE.md")));
    assert!(err["message"].as_str().unwrap().contains("trunk"));
    assert!(err["message"].as_str().unwrap().contains("暂存"));
    assert!(!err["cause"].as_str().unwrap().is_empty());
    assert_eq!(s.git(&main, &["status", "--porcelain"]), "A  WORKSPACE.md");
    let context = s.json(&main, &["context"]);
    assert_eq!(context["worktree"]["head"], Value::Null);
    assert_eq!(context["worktree"]["branch"], "trunk");
    assert_eq!(context["project"]["name"], "P");
}

#[test]
fn initial_commit_excludes_other_staged_paths() {
    let s = Sandbox::new();
    s.git(".", &["init", "template"]);
    fs::write(s.path("template/data"), "protected").unwrap();
    s.git("template", &["add", "data"]);
    s.git(
        ".",
        &[
            "config",
            "--global",
            "init.templateDir",
            s.path("template/.git").to_str().unwrap(),
        ],
    );
    s.json(".", &["project", "create", "P"]);
    let main = s.path("Research/P/main");
    assert_eq!(
        s.git(&main, &["ls-tree", "--name-only", "HEAD"]),
        "WORKSPACE.md"
    );
    assert_eq!(s.git_bytes(&main, &["show", ":data"]), b"protected");
    assert_eq!(s.git(&main, &["diff", "--cached", "--name-only"]), "data");
}

#[test]
fn failing_hook_keeps_changes_and_reports_actual_note_state() {
    use std::os::unix::fs::PermissionsExt;
    let s = Sandbox::new();
    s.git(
        ".",
        &[
            "config",
            "--global",
            "core.hooksPath",
            s.path("hooks").to_str().unwrap(),
        ],
    );
    fs::create_dir(s.path("hooks")).unwrap();
    let hook = s.path("hooks/pre-commit");
    fs::write(
        &hook,
        "#!/bin/sh\nmv WORKSPACE.md draft.md\necho hook-rejected >&2\nexit 3\n",
    )
    .unwrap();
    fs::set_permissions(hook, fs::Permissions::from_mode(0o755)).unwrap();
    let err = s.failure(
        ".",
        &["project", "create", "P"],
        "workspace_note_commit_failed",
    );
    assert!(err["cause"].as_str().unwrap().contains("hook-rejected"));
    assert!(err["message"].as_str().unwrap().contains("笔记文件缺失"));
    let main = s.path("Research/P/main");
    assert!(main.join("draft.md").is_file());
    assert_eq!(s.git(&main, &["ls-files"]), "WORKSPACE.md");
    assert_eq!(
        s.json(&main, &["context"])["workspace_note"]["exists"],
        false
    );
}

#[test]
fn preserves_note_deletion_and_staged_content_from_git_template() {
    let s = Sandbox::new();
    s.git(".", &["init", "template"]);
    fs::write(s.path("template/WORKSPACE.md"), "keep staged").unwrap();
    s.git("template", &["add", "WORKSPACE.md"]);
    s.git(
        ".",
        &[
            "config",
            "--global",
            "init.templateDir",
            s.path("template/.git").to_str().unwrap(),
        ],
    );
    s.failure(
        ".",
        &["project", "create", "P"],
        "workspace_note_commit_failed",
    );
    let main = s.path("Research/P/main");
    assert!(!main.join("WORKSPACE.md").exists());
    assert_eq!(
        s.git_bytes(&main, &["show", ":WORKSPACE.md"]),
        b"keep staged"
    );
    assert_eq!(s.json(&main, &["context"])["worktree"]["head"], Value::Null);
}

#[test]
fn failed_git_init_reports_existing_paths_without_retry() {
    let s = Sandbox::new();
    let template = s.path("template");
    fs::create_dir(&template).unwrap();
    fs::write(template.join("config.lock"), "locked").unwrap();
    s.git(
        ".",
        &[
            "config",
            "--global",
            "init.templateDir",
            template.to_str().unwrap(),
        ],
    );
    let err = s.failure(".", &["project", "create", "P"], "git_error");
    let main = s.path("Research/P/main");
    assert_eq!(err["path"], json!(main));
    assert!(err["message"].as_str().unwrap().contains("git init"));
    assert!(err["message"].as_str().unwrap().contains(".git"));
    assert_eq!(fs::read(main.join(".git/config.lock")).unwrap(), b"locked");
    assert!(!main.join("WORKSPACE.md").exists());
}

#[test]
fn index_failure_preserves_new_project_and_returns_final_context() {
    let s = Sandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    fs::create_dir_all(app.join("projects.json")).unwrap();
    let out = s.cli(".", &["project", "create", "P"]);
    assert!(out.status.success(), "{out:?}");
    let warning = serde_json::from_slice::<Value>(&out.stderr).unwrap();
    assert_eq!(warning["level"], "warning");
    assert_eq!(warning["code"], "index_update_failed");
    let context = serde_json::from_slice::<Value>(&out.stdout).unwrap();
    assert_eq!(
        context["worktree"]["head"],
        s.git("Research/P/main", &["rev-parse", "HEAD"])
    );
}
