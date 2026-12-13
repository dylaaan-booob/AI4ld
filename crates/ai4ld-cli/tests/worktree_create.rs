mod common;

use common::Sandbox;
use serde_json::json;
use std::fs;

const MAIN: &str = "Research/P/main";

fn project() -> Sandbox {
    let s = Sandbox::new();
    s.json(".", &["project", "create", "P"]);
    s
}

#[test]
fn from_external_subdirectory_inherits_only_its_committed_contents() {
    let s = project();
    s.git(MAIN, &["worktree", "add", "../../../first"]);
    s.git(MAIN, &["worktree", "add", "../../../second"]);
    fs::create_dir(s.path("second/sub")).unwrap();
    let note = s.path("second/WORKSPACE.md");
    fs::write(&note, "published").unwrap();
    s.git("second", &["commit", "-am", "findings"]);
    let head = s.git("second", &["rev-parse", "HEAD"]);
    fs::write(&note, "staged").unwrap();
    s.git("second", &["add", "WORKSPACE.md"]);
    fs::write(&note, "draft").unwrap();
    fs::write(s.path("second/extra"), "extra").unwrap();
    let result = s.json(".", &["-C", "second/sub", "worktree", "create", "探索"]);
    let target = s.path("Research/P/探索");
    assert_eq!(
        result,
        json!({
            "directory":target,
            "project":{"name":"P","main_worktree":s.path(MAIN)},
            "worktree":{"path":target,"head":head,"branch":"探索"},
            "workspace_note":{"path":target.join("WORKSPACE.md"),"exists":true}
        })
    );
    assert_eq!(fs::read(target.join("WORKSPACE.md")).unwrap(), b"published");
    assert!(!target.join("extra").exists());
    assert_eq!(s.git_bytes("second", &["show", ":WORKSPACE.md"]), b"staged");
    assert_eq!(fs::read(note).unwrap(), b"draft");
    assert_eq!(s.git("second", &["rev-parse", "HEAD"]), head);

    s.git(&target, &["branch", "-m", "later"]);
    assert_eq!(s.json(&target, &["context"])["worktree"]["branch"], "later");
    let trees = s.json("first", &["worktree", "list"]);
    assert!(trees.as_array().unwrap().iter().any(|tree| tree
        == &json!({
            "path":target,"branch":"later","head":head,"current":false
        })));
}

#[test]
fn start_point_and_branch_are_independent_of_the_worktree_name() {
    let s = project();
    let first = s.git(MAIN, &["rev-parse", "HEAD"]);
    s.git(MAIN, &["branch", "base"]);
    s.git(MAIN, &["commit", "--allow-empty", "-m", "next"]);
    let conflict = s.expect_exit(
        MAIN,
        &["worktree", "create", "x", "--branch", "b", "--detach"],
        2,
    );
    assert!(
        String::from_utf8(conflict.stderr)
            .unwrap()
            .contains("--detach")
    );

    let named = s.json(
        MAIN,
        &[
            "worktree",
            "create",
            "路线 A",
            "--branch",
            "research/a",
            "--from",
            "base",
        ],
    );
    let detached = s.json(
        MAIN,
        &["worktree", "create", "路线 B", "--detach", "--from", &first],
    );
    assert_eq!(
        named["worktree"],
        json!({"path":s.path("Research/P/路线 A"),"branch":"research/a","head":first})
    );
    assert_eq!(
        detached["worktree"],
        json!({"path":s.path("Research/P/路线 B"),"branch":null,"head":first})
    );
    assert_eq!(
        s.git(MAIN, &["branch", "--format=%(refname:short)"]),
        "base\nresearch/a\ntrunk"
    );
}

#[test]
fn rejects_invalid_names_and_existing_branches_before_creating_parent() {
    let s = project();
    s.git(MAIN, &["config", "ai4ld.worktreeRoot", "../new/trees"]);
    s.git(MAIN, &["branch", "old"]);
    let old = s.git(MAIN, &["rev-parse", "old"]);
    s.git(MAIN, &["commit", "--allow-empty", "-m", "next"]);
    for name in ["/abs", "nested/x", "x\\y", ".", ".."] {
        s.failure(
            MAIN,
            &["worktree", "create", name, "--detach"],
            "invalid_directory_name",
        );
    }
    let err = s.failure(
        MAIN,
        &["worktree", "create", "有 空格"],
        "invalid_branch_name",
    );
    for flag in ["--branch", "--detach"] {
        assert!(err["message"].as_str().unwrap().contains(flag));
    }
    s.failure(
        MAIN,
        &["worktree", "create", "x", "--branch", "bad..branch"],
        "invalid_branch_name",
    );
    s.failure(
        MAIN,
        &["worktree", "create", "a", "--branch", "old"],
        "branch_already_exists",
    );
    assert_eq!(s.git(MAIN, &["rev-parse", "old"]), old);
    assert!(!s.path("Research/P/new").exists());
}

#[test]
fn invalid_start_point_never_creates_a_branch_or_parent() {
    let s = project();
    s.git(MAIN, &["config", "ai4ld.worktreeRoot", "../future"]);
    s.failure(
        MAIN,
        &["worktree", "create", "a", "--from", "absent"],
        "invalid_start_point",
    );
    s.failure(
        MAIN,
        &[
            "worktree",
            "create",
            "b",
            "--detach",
            "--from",
            "HEAD:WORKSPACE.md",
        ],
        "invalid_start_point",
    );
    assert_eq!(
        s.git(MAIN, &["branch", "--format=%(refname:short)"]),
        "trunk"
    );
    assert!(!s.path("Research/P/future").exists());
    s.git(".", &["init", "empty"]);
    s.git("empty", &["config", "ai4ld.name", "Empty"]);
    s.git("empty", &["config", "ai4ld.worktreeRoot", "../empty.trees"]);
    s.failure("empty", &["worktree", "create", "c"], "invalid_start_point");
    assert!(!s.path("empty.trees").exists());
}

#[test]
fn only_shared_configuration_controls_new_locations() {
    let s = project();
    s.git(MAIN, &["worktree", "add", "../../../outside"]);
    s.git(
        MAIN,
        &["config", "--local", "--unset", "ai4ld.worktreeRoot"],
    );
    s.git(
        MAIN,
        &["config", "--global", "ai4ld.worktreeRoot", "../global"],
    );
    s.git(MAIN, &["config", "extensions.worktreeConfig", "true"]);
    s.git(
        "outside",
        &["config", "--worktree", "ai4ld.worktreeRoot", "../override"],
    );
    let err = s.failure(
        "outside",
        &["worktree", "create", "test"],
        "invalid_worktree_root",
    );
    assert!(
        err["message"]
            .as_str()
            .unwrap()
            .contains("git config --local")
    );
    fs::write(s.path("Research/P/file"), "preserve").unwrap();
    s.git(
        MAIN,
        &["config", "--local", "ai4ld.worktreeRoot", "../file"],
    );
    s.failure(
        "outside",
        &["worktree", "create", "test"],
        "invalid_worktree_root",
    );
    s.git(
        MAIN,
        &[
            "config",
            "--local",
            "ai4ld.worktreeRoot",
            "../新 目录/trees",
        ],
    );
    let ctx = s.json("outside", &["worktree", "create", "test"]);
    assert_eq!(
        ctx["directory"],
        json!(s.path("Research/P/新 目录/trees/test"))
    );
    assert!(s.path("outside/.git").exists());
    assert!(!s.path("Research/P/override").exists());
}

#[test]
fn never_adopts_an_existing_path_even_when_git_would() {
    let s = project();
    let parent = s.path("Research/P");
    fs::create_dir(parent.join("empty")).unwrap();
    std::os::unix::fs::symlink("missing", parent.join("broken")).unwrap();
    for name in ["empty", "broken", "main"] {
        let err = s.failure(MAIN, &["worktree", "create", name], "path_already_exists");
        assert_eq!(err["path"], json!(parent.join(name)));
    }
    assert!(parent.join("broken").is_symlink());
    assert_eq!(fs::read_dir(parent.join("empty")).unwrap().count(), 0);
    assert_eq!(
        s.git(MAIN, &["branch", "--format=%(refname:short)"]),
        "trunk"
    );
}

fn post_checkout(s: &Sandbox, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    let hook = s.path(MAIN).join(".git/hooks/post-checkout");
    fs::write(&hook, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(hook, fs::Permissions::from_mode(0o755)).unwrap();
}

fn without_note() -> Sandbox {
    let s = project();
    s.git(MAIN, &["rm", "WORKSPACE.md"]);
    s.git(MAIN, &["commit", "-m", "remove note"]);
    s
}

#[test]
fn only_missing_target_note_is_committed_in_both_modes() {
    let s = without_note();
    let start = s.git(MAIN, &["rev-parse", "HEAD"]);
    fs::create_dir(s.path(MAIN).join("WORKSPACE.md")).unwrap();
    post_checkout(&s, "echo keep > other && git add other");
    for (name, args, branch) in [
        (
            "one",
            vec!["worktree", "create", "one", "--detach"],
            json!(null),
        ),
        (
            "two",
            vec!["worktree", "create", "two", "--from", &start],
            json!("two"),
        ),
    ] {
        let result = s.json(MAIN, &args);
        let path = s.path("Research/P").join(name);
        let head = s.git(&path, &["rev-parse", "HEAD"]);
        assert_eq!(
            result["worktree"],
            json!({"path":path,"head":head,"branch":branch})
        );
        assert_eq!(s.git(&path, &["rev-parse", "HEAD^"]), start);
        assert_eq!(
            s.git(&path, &["diff", "--name-only", "HEAD^", "HEAD"]),
            "WORKSPACE.md"
        );
        assert_eq!(s.git_bytes(&path, &["show", "HEAD:WORKSPACE.md"]), b"");
        assert_eq!(s.git_bytes(&path, &["show", ":other"]), b"keep\n");
        assert_eq!(s.git(&path, &["status", "--porcelain"]), "A  other");
        assert_eq!(s.git(MAIN, &["rev-parse", "trunk"]), start);
    }
    assert!(s.path(MAIN).join("WORKSPACE.md").is_dir());
}

#[test]
fn failed_post_checkout_reports_the_worktree_and_actual_new_head_without_initializing() {
    let s = without_note();
    let start = s.git(MAIN, &["rev-parse", "HEAD"]);
    post_checkout(
        &s,
        "git commit --allow-empty -m hook || exit 2\necho hook-failed >&2\nexit 3",
    );
    let err = s.failure(MAIN, &["worktree", "create", "attempt"], "git_error");
    let target = s.path("Research/P/attempt");
    let actual = s.git(&target, &["rev-parse", "HEAD"]);
    assert_ne!(actual, start);
    assert_eq!(s.git(MAIN, &["rev-parse", "attempt"]), actual);
    assert_eq!(s.git(MAIN, &["rev-parse", "HEAD"]), start);
    assert!(!target.join("WORKSPACE.md").exists());
    assert_eq!(err["path"], json!(target));
    assert!(err["cause"].as_str().unwrap().contains("hook-failed"));
    for detail in ["attempt", &actual, "工作树", "笔记文件缺失"] {
        assert!(err["message"].as_str().unwrap().contains(detail), "{err}");
    }
}

#[test]
fn failed_checkout_reports_a_published_branch_without_assuming_the_tree_survived() {
    let s = project();
    fs::write(s.path(MAIN).join(".gitattributes"), "data filter=broken\n").unwrap();
    fs::write(s.path(MAIN).join("data"), "keep").unwrap();
    s.git(MAIN, &["add", "data", ".gitattributes"]);
    s.git(MAIN, &["commit", "-m", "new filter"]);
    s.git(MAIN, &["config", "filter.broken.smudge", "false"]);
    s.git(MAIN, &["config", "filter.broken.required", "true"]);
    let err = s.failure(
        MAIN,
        &["worktree", "create", "target", "--branch", "unpacked"],
        "git_error",
    );
    let head = s.git(MAIN, &["rev-parse", "refs/heads/unpacked"]);
    let message = err["message"].as_str().unwrap();
    assert!(
        message.contains("unpacked") && message.contains(&head),
        "{err}"
    );
    assert_eq!(fs::read(s.path(MAIN).join("data")).unwrap(), b"keep");
}

#[test]
fn target_note_conflict_preserves_the_checkout_and_reports_branch_and_head() {
    let s = without_note();
    std::os::unix::fs::symlink("missing", s.path(MAIN).join("WORKSPACE.md")).unwrap();
    s.git(MAIN, &["add", "WORKSPACE.md"]);
    s.git(MAIN, &["commit", "-m", "link"]);
    let err = s.failure(
        MAIN,
        &["worktree", "create", "route", "--branch", "test/link"],
        "workspace_note_conflict",
    );
    let target = s.path("Research/P/route");
    let head = s.git(&target, &["rev-parse", "HEAD"]);
    assert_eq!(s.git(MAIN, &["rev-parse", "test/link"]), head);
    assert_eq!(
        fs::read_link(target.join("WORKSPACE.md")).unwrap().to_str(),
        Some("missing")
    );
    assert_eq!(err["path"], json!(target.join("WORKSPACE.md")));
    for detail in ["test/link", &head, "符号链接"] {
        assert!(err["message"].as_str().unwrap().contains(detail), "{err}");
    }
}

#[test]
fn ignored_note_is_left_untracked_in_a_detached_worktree() {
    let s = without_note();
    fs::write(s.path(MAIN).join(".gitignore"), "WORKSPACE.md\n").unwrap();
    s.git(MAIN, &["add", ".gitignore"]);
    s.git(MAIN, &["commit", "-m", "ignore"]);
    let err = s.failure(
        MAIN,
        &["worktree", "create", "snapshot", "--detach"],
        "workspace_note_ignored",
    );
    let target = s.path("Research/P/snapshot");
    assert_eq!(err["path"], json!(target.join("WORKSPACE.md")));
    let message = err["message"].as_str().unwrap();
    assert!(
        message.contains("工作树") && message.contains("detached"),
        "{err}"
    );
    assert_eq!(fs::read(target.join("WORKSPACE.md")).unwrap(), b"");
    assert_eq!(s.git(&target, &["ls-files"]), ".gitignore");
    assert_eq!(
        s.git(&target, &["rev-parse", "HEAD"]),
        s.git(MAIN, &["rev-parse", "trunk"])
    );
}

#[test]
fn signing_failure_keeps_the_branch_and_staged_note_at_the_start_commit() {
    let s = without_note();
    let start = s.git(MAIN, &["rev-parse", "HEAD"]);
    s.git(MAIN, &["config", "commit.gpgSign", "true"]);
    s.git(MAIN, &["config", "gpg.program", "false"]);
    let err = s.failure(
        MAIN,
        &["worktree", "create", "signed"],
        "workspace_note_commit_failed",
    );
    let target = s.path("Research/P/signed");
    assert_eq!(err["path"], json!(target.join("WORKSPACE.md")));
    for detail in ["signed", &start, "暂存"] {
        assert!(err["message"].as_str().unwrap().contains(detail), "{err}");
    }
    assert!(!err["cause"].as_str().unwrap().is_empty());
    assert_eq!(
        s.git(&target, &["status", "--porcelain"]),
        "A  WORKSPACE.md"
    );
    assert_eq!(s.git(MAIN, &["rev-parse", "signed"]), start);
    assert_eq!(s.git(MAIN, &["rev-parse", "trunk"]), start);
}

#[test]
fn from_prefers_the_named_local_branch_over_a_tag_in_both_modes() {
    let s = project();
    s.git(MAIN, &["tag", "feature"]);
    s.git(MAIN, &["commit", "--allow-empty", "-m", "branch tip"]);
    let head = s.git(MAIN, &["rev-parse", "HEAD"]);
    s.git(MAIN, &["branch", "feature"]);
    s.git(MAIN, &["commit", "--allow-empty", "-m", "different HEAD"]);
    for args in [
        &["worktree", "create", "copy", "--from", "feature"][..],
        &[
            "worktree", "create", "study", "--detach", "--from", "feature",
        ],
    ] {
        assert_eq!(s.json(MAIN, args)["worktree"]["head"], head);
    }
}
