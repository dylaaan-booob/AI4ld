mod common;

use ai4ld_core::library::{Admission, Library, Publication};
use common::Sandbox;
use serde_json::json;
use std::fs;

const APP: &str = "Library/Application Support/AI4ld";

fn admit(s: &Sandbox, doi: &str) -> String {
    let Admission::Created(paper) = Library::in_app_dir(&s.path(APP))
        .admit(Publication {
            title: Some("边界条件"),
            doi: Some(doi),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!("expected new paper");
    };
    paper.paper_id.to_string()
}

#[test]
fn raw_empty_markdown_is_distinct_from_missing_and_unreadable_papers() {
    let s = Sandbox::new();
    let missing = "1873c893-4908-4672-b295-fa128164d51b";
    s.failure(
        ".",
        &["library", "note", "read", missing],
        "paper_not_found",
    );
    let id = admit(&s, "10.1234/abc");
    let read = ["library", "note", "read", &id];
    let note = s.cli(".", &read);
    assert!(note.stdout.is_empty() && note.stderr.is_empty());
    assert_eq!(
        s.json(".", &["library", "note", "read", &id, "--base"]),
        json!({"paper_id": id, "markdown": ""})
    );
    s.failure(
        ".",
        &["-C", "absent", "library", "note", "read", &id],
        "invalid_directory",
    );
    fs::write(s.path(APP).join("library.sqlite"), "broken").unwrap();
    s.failure(".", &read, "library_store_error");
}

#[test]
fn redirected_notes_and_bases_keep_the_exact_bytes_across_calls() {
    let s = Sandbox::new();
    let id = admit(&s, "10.1234/abc");
    fs::create_dir(s.path("编辑")).unwrap();
    let file = s.path("编辑/原文");
    let save = [
        "-C",
        "编辑",
        "library",
        "note",
        "save",
        &id,
        "--base",
        "基准",
        "--proposed",
        "提案",
    ];
    let mut previous = "";
    for text in ["首段\n\n末段", "首段\n\n末段\n", "中文\r\n\n", ""] {
        let base = s.json(".", &["library", "note", "read", &id, "--base"]);
        assert_eq!(base, json!({"paper_id": id, "markdown": previous}));
        fs::write(s.path("编辑/基准"), base.to_string()).unwrap();
        fs::write(s.path("编辑/提案"), text).unwrap();
        assert_eq!(s.json(".", &save)["status"], "saved");
        let result = s
            .command(env!("CARGO_BIN_EXE_ai4ld"), ".")
            .args(["library", "note", "read", &id])
            .stdout(fs::File::create(&file).unwrap())
            .output()
            .unwrap();
        assert!(
            result.status.success() && result.stderr.is_empty(),
            "{result:?}"
        );
        assert_eq!(fs::read(&file).unwrap(), text.as_bytes());
        previous = text;
    }
    fs::write(
        s.path("编辑/基准"),
        s.cli(".", &["library", "note", "read", &id, "--base"])
            .stdout,
    )
    .unwrap();
    assert_eq!(s.json(".", &save)["status"], "unchanged");
}

#[test]
fn an_unusable_base_reports_how_to_reread_the_target_and_never_writes() {
    let s = Sandbox::new();
    let id = admit(&s, "10.1234/abc");
    let other = admit(&s, "10.1234/other");
    let save = save_args(&id);
    s.expect_exit(".", &save[..6], 2);
    fs::write(s.path("draft.md"), "提案").unwrap();
    let reread = format!("ai4ld library note read {id} --base");
    for text in [
        json!({"paper_id":id}).to_string(),
        "invalid".to_owned(),
        s.json(".", &["library", "note", "read", &other, "--base"])
            .to_string(),
    ] {
        fs::write(s.path("base.json"), text).unwrap();
        let err = s.failure(".", &save, "invalid_note_base");
        assert!(err["message"].as_str().unwrap().contains(&reread), "{err}");
        assert!(!err["cause"].as_str().unwrap().is_empty());
    }
    let base = s.json(".", &["library", "note", "read", &id, "--base"]);
    assert_eq!(base["markdown"], "");
    fs::write(s.path("base.json"), base.to_string()).unwrap();
    fs::write(s.path("draft.md"), [0xff]).unwrap();
    let err = s.failure(".", &save, "io_error");
    assert_eq!(err["path"], json!(s.path("draft.md")));
    assert_eq!(
        s.json(".", &["library", "note", "read", &id, "--base"]),
        base
    );
}

#[test]
fn independent_projects_and_old_commits_refer_to_the_same_live_note() {
    let s = Sandbox::new();
    let id = admit(&s, "10.1234/abc");
    let a = "A";
    let b = "B";
    for dir in [a, b] {
        fs::create_dir(s.path(dir)).unwrap();
        let project = s.json(".", &["project", "register", dir, "--name", "同名项目"]);
        assert_eq!(project["project"]["name"], "同名项目");
    }
    let reference = format!("原始论证\n文献 {id}\n");
    fs::write(s.path("A/WORKSPACE.md"), &reference).unwrap();
    s.git(a, &["add", "WORKSPACE.md"]);
    s.git(a, &["commit", "-m", "保存文献引用"]);
    let revision = s.git(a, &["rev-parse", "HEAD"]);
    let read = ["library", "note", "read", &id, "--base"];
    let save = [
        "library",
        "note",
        "save",
        &id,
        "--base",
        "../base.json",
        "--proposed",
        "../draft.md",
    ];
    for (dir, old, new) in [(a, "", "第一次阅读"), (b, "第一次阅读", "复核后\n")] {
        let base = s.json(dir, &read);
        assert_eq!(base["markdown"], old);
        fs::write(s.path("base.json"), base.to_string()).unwrap();
        fs::write(s.path("draft.md"), new).unwrap();
        assert_eq!(s.json(dir, &save)["status"], "saved");
    }
    assert_eq!(s.git(a, &["rev-parse", "HEAD"]), revision);
    assert_eq!(s.git(a, &["status", "--porcelain"]), "");
    assert_eq!(fs::read(s.path("B/WORKSPACE.md")).unwrap(), b"");
    fs::write(s.path("A/WORKSPACE.md"), "移除引用\n").unwrap();
    s.git(a, &["commit", "-am", "移除引用"]);
    s.git(a, &["worktree", "add", "--detach", "../old", &revision]);
    let historical = fs::read_to_string(s.path("old/WORKSPACE.md")).unwrap();
    assert_eq!(historical, reference);
    let old_id = historical.split_whitespace().last().unwrap();
    assert_eq!(
        s.cli("old", &["library", "note", "read", old_id]).stdout,
        "复核后\n".as_bytes()
    );
    assert_eq!(
        fs::read_to_string(s.path("A/WORKSPACE.md")).unwrap(),
        "移除引用\n"
    );
    s.git(a, &["worktree", "remove", "../old"]);
    for dir in [a, b] {
        s.json(dir, &["project", "unregister"]);
    }
    assert_eq!(
        s.json(".", &read),
        json!({"paper_id":id,"markdown":"复核后\n"})
    );
}

fn save_args(id: &str) -> [&str; 8] {
    [
        "library",
        "note",
        "save",
        id,
        "--base",
        "base.json",
        "--proposed",
        "draft.md",
    ]
}

fn submit(s: &Sandbox, id: &str, base: &serde_json::Value, text: &str) -> serde_json::Value {
    fs::write(s.path("base.json"), base.to_string()).unwrap();
    fs::write(s.path("draft.md"), text).unwrap();
    s.json(".", &save_args(id))
}

#[test]
fn clean_merge_needs_review_and_a_third_edit_requires_another_review() {
    let s = Sandbox::new();
    let id = admit(&s, "10.1234/abc");
    let read = ["library", "note", "read", &id, "--base"];
    let empty = s.json(".", &read);
    let original = "假设\r\n\r\n实验\r\n\r\n结果";
    assert_eq!(submit(&s, &id, &empty, original)["status"], "saved");
    let base = s.json(".", &read);
    let first = "新假设\r\n\r\n实验\r\n\r\n结果";
    assert_eq!(submit(&s, &id, &base, first)["status"], "saved");
    let proposed = "假设\r\n\r\n实验\r\n\r\n新结果";
    let candidate = "新假设\r\n\r\n实验\r\n\r\n新结果";
    let review = submit(&s, &id, &base, proposed);
    assert_eq!(
        review,
        json!({
            "status":"needs_review", "current":{"paper_id":id, "markdown":first},
            "proposed": proposed, "candidate":candidate, "conflicted":false
        })
    );
    assert_eq!(s.json(".", &read), review["current"]);
    let third = "新假设\r\n\r\n新实验\r\n\r\n结果";
    assert_eq!(
        submit(&s, &id, &review["current"], third)["status"],
        "saved"
    );
    let next = submit(&s, &id, &review["current"], candidate);
    let combined = "新假设\r\n\r\n新实验\r\n\r\n新结果";
    assert_eq!(next["status"], "needs_review");
    assert_eq!(next["candidate"], combined);
    assert_eq!(next["current"]["markdown"], third);
    assert_eq!(s.json(".", &read), next["current"]);
    assert_eq!(
        submit(&s, &id, &next["current"], combined)["status"],
        "saved"
    );
    assert_eq!(s.json(".", &read)["markdown"], combined);
}

#[test]
fn conflicting_paragraphs_return_a_candidate_for_resolution() {
    let s = Sandbox::new();
    let id = admit(&s, "10.1234/abc");
    let read = ["library", "note", "read", &id, "--base"];
    let empty = s.json(".", &read);
    let original = "样本 A\n\n第1段\n第2段\n第3段\n\n结论 A\n\n";
    submit(&s, &id, &empty, original);
    let base = s.json(".", &read);
    let first = "样本 B\n\n第1段\n第2段\n第3段\n\n结论 B\n\n";
    submit(&s, &id, &base, first);
    let proposed = "样本 C\n\n第1段\n第2段\n第3段\n\n结论 C\n\n";
    let review = submit(&s, &id, &base, proposed);
    assert_eq!(
        review,
        json!({
            "status":"needs_review", "current":{"paper_id":id, "markdown":first},
            "proposed": proposed, "conflicted":true,
            "candidate":"<<<<<<< Current\n样本 B\n=======\n样本 C\n>>>>>>> Proposed\n\n第1段\n第2段\n第3段\n\n<<<<<<< Current\n结论 B\n=======\n结论 C\n>>>>>>> Proposed\n\n"
        })
    );
    assert_eq!(s.json(".", &read), review["current"]);
    fs::write(s.path("base.json"), review["current"].to_string()).unwrap();
    fs::write(s.path("draft.md"), review["candidate"].as_str().unwrap()).unwrap();
    s.failure(".", &save_args(&id), "unresolved_note_conflict");
    assert_eq!(s.json(".", &read), review["current"]);
    let resolved = "分别讨论样本 B 和 C\n\n";
    assert_eq!(
        submit(&s, &id, &review["current"], resolved)["status"],
        "saved"
    );
    assert_eq!(s.json(".", &read)["markdown"], resolved);
}

#[test]
fn a_failed_merge_tool_does_not_report_a_conflict_or_save() {
    let s = Sandbox::new();
    let id = admit(&s, "10.1234/abc");
    let read = ["library", "note", "read", &id, "--base"];
    let base = s.json(".", &read);
    submit(&s, &id, &base, "Current");
    let latest = s.json(".", &read);
    let save = save_args(&id);
    fs::write(s.path("draft.md"), "提案").unwrap();
    fs::create_dir(s.path("bin")).unwrap();
    std::os::unix::fs::symlink("/usr/bin/false", s.path("bin/git")).unwrap();
    let out = s
        .command(env!("CARGO_BIN_EXE_ai4ld"), ".")
        .env("PATH", s.path("bin"))
        .args(save)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty());
    let diagnostic: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(diagnostic["code"], "note_merge_failed");
    fs::write(s.path("draft.md"), "Git 遇到二进制内容\0").unwrap();
    s.failure(".", &save, "note_merge_failed");
    assert_eq!(s.json(".", &read), latest);
}

#[test]
fn another_writer_can_save_while_git_runs() {
    use std::os::unix::fs::PermissionsExt;

    let s = Sandbox::new();
    let id = admit(&s, "10.1234/abc");
    let read = ["library", "note", "read", &id, "--base"];
    let empty = s.json(".", &read);
    submit(&s, &id, &empty, "第一稿");
    fs::write(s.path("latest.json"), s.cli(".", &read).stdout).unwrap();
    fs::write(s.path("draft.md"), "并发提案").unwrap();
    fs::write(s.path("third.md"), "第三人的修改").unwrap();
    // Complete a second CLI write before letting system Git finish the merge.
    let wrapper = s.path("git");
    fs::write(
        &wrapper,
        r#"#!/bin/sh
set -e
export PATH="$SYSTEM_PATH"
"$CLI" -C "$HOME" library note save "$PAPER" --base latest.json --proposed third.md > "$HOME/result"
exec git "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let out = s
        .command(env!("CARGO_BIN_EXE_ai4ld"), ".")
        .env("PATH", s.path(""))
        .env("SYSTEM_PATH", std::env::var_os("PATH").unwrap())
        .env("CLI", env!("CARGO_BIN_EXE_ai4ld"))
        .env("PAPER", &id)
        .args(save_args(&id))
        .output()
        .unwrap();
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    let review: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(review["status"], "needs_review");
    assert_eq!(s.json(".", &read)["markdown"], "第三人的修改");
    let next = submit(&s, &id, &review["current"], "已复核");
    assert_eq!(next["status"], "needs_review");
    assert_eq!(next["current"]["markdown"], "第三人的修改");
}

#[test]
fn global_delete_requires_the_reviewed_uuid_and_keeps_project_history() {
    let s = Sandbox::new();
    let id = admit(&s, "10.1234/abc");
    let other = admit(&s, "10.1234/other");
    let cwd = "Research/A/main";
    s.json(".", &["project", "create", "A"]);
    fs::write(s.path(cwd).join("WORKSPACE.md"), &id).unwrap();
    s.git(cwd, &["commit", "-am", "记录文献 UUID"]);
    let revision = s.git(cwd, &["rev-parse", "HEAD"]);
    let preview = s.json(cwd, &["library", "delete-preview", &id]);
    assert_eq!(preview["paper_id"], id);
    assert_eq!(preview["title"], "边界条件");
    assert_eq!(preview["primary_identity"], json!({"doi":"10.1234/abc"}));
    assert_eq!(preview["has_note"], false);
    for effect in ["全局", "永久删除", "身份", "证据", "共享笔记", "引用"] {
        assert!(preview["impact"].as_str().unwrap().contains(effect));
    }
    let version = preview["revision"].as_str().unwrap();
    s.expect_exit(".", &["library", "delete", &id], 2);
    s.expect_exit(
        ".",
        &[
            "library",
            "delete",
            "10.1234/abc",
            "--authorized-revision",
            version,
        ],
        2,
    );
    let delete = ["library", "delete", &id, "--authorized-revision", version];
    s.failure(
        ".",
        &[
            "-C",
            "absent",
            "library",
            "delete",
            &id,
            "--authorized-revision",
            version,
        ],
        "invalid_directory",
    );
    s.json(cwd, &["project", "unregister"]);
    assert_eq!(s.json(".", &["library", "show", &id])["paper_id"], id);
    // The sandbox simulates the host having obtained explicit authorization.
    assert_eq!(
        s.json(".", &delete),
        json!({"paper_id":id,"status":"deleted"})
    );
    s.failure(".", &delete, "paper_not_found");
    s.failure(".", &["library", "show", &id], "paper_not_found");
    s.failure(".", &["library", "show", "10.1234/abc"], "paper_not_found");
    s.failure(".", &["library", "delete-preview", &id], "paper_not_found");
    assert_eq!(s.json(".", &["library", "show", &other])["paper_id"], other);
    assert_eq!(s.git(cwd, &["rev-parse", "HEAD"]), revision);
    assert_eq!(s.git(cwd, &["status", "--porcelain"]), "");
    assert_eq!(
        fs::read_to_string(s.path(cwd).join("WORKSPACE.md")).unwrap(),
        id
    );
}

#[test]
fn a_later_note_write_requires_authorization_again_even_if_text_was_restored() {
    let s = Sandbox::new();
    let id = admit(&s, "10.1234/abc");
    let read = ["library", "note", "read", &id, "--base"];
    let empty = s.json(".", &read);
    let review = s.json(".", &["library", "delete-preview", &id]);
    let delete = [
        "library",
        "delete",
        &id,
        "--authorized-revision",
        review["revision"].as_str().unwrap(),
    ];
    for text in ["新证据", ""] {
        submit(&s, &id, &s.json(".", &read), text);
        let out = s.expect_exit(".", &delete, 4);
        let diagnostic: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(diagnostic["code"], "user_intervention_required");
        assert_eq!(diagnostic["cause"], id);
        assert!(diagnostic["message"].as_str().unwrap().contains("授权"));
        assert_eq!(s.json(".", &read)["markdown"], text);
    }
    assert_eq!(s.json(".", &read), empty);
}

#[test]
fn deletion_during_merge_prevents_reviewed_candidates_from_recreating_the_note() {
    use std::os::unix::fs::PermissionsExt;

    let s = Sandbox::new();
    let id = admit(&s, "10.1234/abc");
    let read = ["library", "note", "read", &id, "--base"];
    submit(&s, &id, &s.json(".", &read), "甲\n\n乙");
    let base = s.json(".", &read);
    submit(&s, &id, &base, "甲改\n\n乙");
    let preview = s.json(".", &["library", "delete-preview", &id]);
    assert_eq!(preview["has_note"], true);
    fs::write(s.path("draft.md"), "甲\n\n乙改").unwrap();

    // Simulate the authorized host deleting the paper before system Git returns.
    let wrapper = s.path("git");
    fs::write(
        &wrapper,
        r#"#!/bin/sh
set -e
export PATH="$SYSTEM_PATH"
"$CLI" -C "$HOME" library delete "$PAPER" --authorized-revision "$REVISION" > "$HOME/deleted"
exec git "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let out = s
        .command(env!("CARGO_BIN_EXE_ai4ld"), ".")
        .env("PATH", s.path(""))
        .env("SYSTEM_PATH", std::env::var_os("PATH").unwrap())
        .env("CLI", env!("CARGO_BIN_EXE_ai4ld"))
        .env("PAPER", &id)
        .env("REVISION", preview["revision"].as_str().unwrap())
        .args(save_args(&id))
        .output()
        .unwrap();
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    let review: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(review["status"], "needs_review");
    assert_eq!(review["candidate"], "甲改\n\n乙改");
    fs::write(s.path("base.json"), review["current"].to_string()).unwrap();
    fs::write(s.path("draft.md"), review["candidate"].as_str().unwrap()).unwrap();
    s.failure(".", &save_args(&id), "paper_not_found");
    let replacement = admit(&s, "10.1234/abc");
    assert_ne!(replacement, id);
    s.failure(".", &save_args(&id), "paper_not_found");
    s.failure(".", &read, "paper_not_found");
    assert_eq!(
        s.json(".", &["library", "note", "read", &replacement, "--base"])["markdown"],
        ""
    );
}
