mod common;
#[path = "common/run.rs"]
mod run;

use run::RunSandbox;
use serde_json::Value;
use std::fs;

const MAIN: &str = "Research/study/main";

fn snapshot(s: &RunSandbox, root: &str, script: &str) -> Value {
    let started = s.json(
        root,
        &["run", "start", "--snapshot", "--", "/bin/sh", "-c", script],
    );
    let result = s.finished(started["run_id"].as_str().unwrap());
    assert_eq!(result["exit_code"], 0, "{result}");
    assert_eq!(result["snapshot"]["available"], true);
    assert_eq!(result["snapshot"]["protected"], true);
    assert!(
        result["snapshot"]["retained_at_ms"].as_u64().unwrap()
            <= result["started_at_ms"].as_u64().unwrap()
    );
    let reference = result["snapshot"]["reference"].as_str().unwrap();
    assert!(reference.starts_with("refs/ai4ld/runs/"));
    assert_eq!(
        result["snapshot"]["oid"],
        s.git(MAIN, &["rev-parse", reference])
    );
    result
}

#[test]
fn both_worktrees_protect_disk_c_without_moving_head_a_or_index_b() {
    let s = RunSandbox::new();
    fs::write(s.path(MAIN).join("file"), "A").unwrap();
    s.git(MAIN, &["add", "."]);
    s.git(MAIN, &["commit", "-m", "base"]);
    s.git(
        MAIN,
        &[
            "worktree",
            "add",
            "-b",
            "experiment",
            s.path("linked").to_str().unwrap(),
        ],
    );
    for root in [MAIN, "linked"] {
        let file = s.path(root).join("file");
        fs::write(&file, "B").unwrap();
        s.git(root, &["add", "file"]);
        fs::write(&file, "C").unwrap();
        let index = s.git(
            root,
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        );
        let before = fs::read(&index).unwrap();
        let head = s.git(root, &["rev-parse", "HEAD"]);
        let refs = s.git(root, &["show-ref", "--heads"]);
        let branch = s.git(root, &["symbolic-ref", "HEAD"]);
        let result = snapshot(&s, root, r#"test -z "$GIT_INDEX_FILE" && printf D > file"#);
        assert_eq!(fs::read(index).unwrap(), before);
        assert_eq!(s.git(root, &["rev-parse", "HEAD"]), head);
        assert_eq!(s.git(root, &["symbolic-ref", "HEAD"]), branch);
        assert_eq!(s.git(root, &["show-ref", "--heads"]), refs);
        assert_eq!(s.git_bytes(root, &["show", "HEAD:file"]), b"A");
        assert_eq!(s.git_bytes(root, &["show", ":file"]), b"B");
        assert_eq!(fs::read_to_string(file).unwrap(), "D");
        let reference = result["snapshot"]["reference"].as_str().unwrap();
        assert_eq!(
            s.git_bytes(MAIN, &["cat-file", "blob", &format!("{reference}:file")]),
            b"C"
        );
    }
}

#[test]
fn tracked_paths_only_preserve_staged_additions_raw_bytes_links_and_disk_deletions() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let s = RunSandbox::new();
    let root = s.path(MAIN);
    fs::create_dir(root.join("dir")).unwrap();
    for name in ["dir/secret", "remove", "recreated"] {
        fs::write(root.join(name), "tracked").unwrap();
    }
    s.git(MAIN, &["add", "."]);
    s.git(MAIN, &["commit", "-m", "tracked"]);
    s.git(MAIN, &["rm", "recreated"]);
    fs::remove_file(root.join("remove")).unwrap();
    fs::remove_dir_all(root.join("dir")).unwrap();
    fs::write(s.path("secret"), "outside").unwrap();
    symlink(s.path(""), root.join("dir")).unwrap();
    for name in ["untracked", "recreated", "ignored"] {
        fs::write(root.join(name), "exclude").unwrap();
    }
    fs::write(root.join(".git/info/exclude"), "ignored\n").unwrap();
    fs::write(root.join(".gitattributes"), "new text\n").unwrap();
    let new = root.join("new");
    fs::write(&new, "staged").unwrap();
    symlink("../target", root.join("link")).unwrap();
    s.git(MAIN, &["add", "new", "link"]);
    fs::write(&new, b"disk\r\nraw\xff \n").unwrap();
    fs::set_permissions(&new, fs::Permissions::from_mode(0o755)).unwrap();
    let result = snapshot(&s, MAIN, "true");
    let oid = result["snapshot"]["oid"].as_str().unwrap();
    assert_eq!(
        s.git(MAIN, &["ls-tree", "-r", "--name-only", oid]),
        "WORKSPACE.md\nlink\nnew"
    );
    assert!(
        s.git(MAIN, &["ls-tree", oid, "new"])
            .starts_with("100755 blob")
    );
    assert!(
        s.git(MAIN, &["ls-tree", oid, "link"])
            .starts_with("120000 blob")
    );
    assert_eq!(
        s.git_bytes(MAIN, &["cat-file", "blob", &format!("{oid}:link")]),
        b"../target"
    );
    assert_eq!(
        s.git_bytes(MAIN, &["cat-file", "blob", &format!("{oid}:new")]),
        b"disk\r\nraw\xff \n"
    );
    assert_eq!(
        fs::read_to_string(root.join("recreated")).unwrap(),
        "exclude"
    );
}

#[test]
fn empty_snapshot_requires_head_and_unborn_branch_can_protect_staged_additions() {
    let s = RunSandbox::new();
    let root = s.path(MAIN);
    s.git(MAIN, &["rm", "WORKSPACE.md"]);
    let empty = snapshot(&s, MAIN, "true");
    assert_eq!(
        s.git(
            MAIN,
            &["ls-tree", empty["snapshot"]["oid"].as_str().unwrap()]
        ),
        ""
    );
    s.git(MAIN, &["switch", "--orphan", "new"]);
    fs::write(root.join("file"), "new").unwrap();
    let error = s.failure(
        MAIN,
        &[
            "run",
            "start",
            "--snapshot",
            "--",
            "/bin/sh",
            "-c",
            "touch wrong",
        ],
        "run_snapshot_failed",
    );
    let failed = s.json(".", &["run", "result", error["run_id"].as_str().unwrap()]);
    assert_eq!(failed["state"], "start_failed");
    assert_eq!(failed["worktree"]["branch"], "new");
    assert!(failed["snapshot"].is_null());
    assert!(!root.join("wrong").exists());
    s.git(MAIN, &["add", "file"]);
    fs::write(root.join("file"), "latest").unwrap();
    let result = snapshot(&s, MAIN, "true");
    let oid = result["snapshot"]["oid"].as_str().unwrap();
    assert_eq!(
        s.git_bytes(MAIN, &["cat-file", "blob", &format!("{oid}:file")]),
        b"latest"
    );
    assert!(s.json(MAIN, &["context"])["worktree"]["head"].is_null());
}

#[test]
fn per_run_refs_outlive_branch_deletion_and_result_rechecks_the_original_repository() {
    let s = RunSandbox::new();
    s.git(MAIN, &["switch", "-c", "temporary"]);
    fs::write(s.path(MAIN).join("WORKSPACE.md"), "commit").unwrap();
    s.git(MAIN, &["commit", "-am", "experiment"]);
    let head = s.git(MAIN, &["rev-parse", "HEAD"]);
    let first = snapshot(&s, MAIN, "echo changed > WORKSPACE.md");
    assert_eq!(first["snapshot"]["oid"], head);
    let second = snapshot(&s, MAIN, "true");
    assert_ne!(
        first["snapshot"]["reference"],
        second["snapshot"]["reference"]
    );
    s.git(MAIN, &["switch", "-f", "trunk"]);
    s.git(MAIN, &["branch", "-D", "temporary"]);
    s.git(MAIN, &["reflog", "expire", "--expire=now", "--all"]);
    s.git(MAIN, &["gc", "--prune=now"]);
    for (result, expected) in [(&first, "commit"), (&second, "changed\n")] {
        let reference = result["snapshot"]["reference"].as_str().unwrap();
        assert_eq!(
            s.git_bytes(
                MAIN,
                &["cat-file", "blob", &format!("{reference}:WORKSPACE.md")]
            ),
            expected.as_bytes()
        );
    }
    let read_first = || s.json(".", &["run", "result", first["run_id"].as_str().unwrap()]);
    s.git(
        MAIN,
        &[
            "update-ref",
            "-d",
            first["snapshot"]["reference"].as_str().unwrap(),
        ],
    );
    let unprotected = read_first();
    assert_eq!(unprotected["snapshot"]["protected"], false);
    assert_eq!(unprotected["snapshot"]["available"], true);
    let first_id = first["run_id"].as_str().unwrap();
    let restored = s.json(".", &["run", "snapshot", first_id]);
    assert_eq!(restored["protected"], true);
    assert_eq!(restored["oid"], head);
    fs::rename(s.path(MAIN), s.path("moved")).unwrap();
    s.failure(".", &["run", "snapshot", first_id], "run_snapshot_failed");
    let inaccessible = read_first();
    assert_eq!(inaccessible["snapshot"]["available"], false);
    assert_eq!(inaccessible["snapshot"]["oid"], head);
}

#[test]
fn ordinary_run_can_later_protect_the_verified_commit_even_after_switching_branches() {
    let s = RunSandbox::new();
    s.git(MAIN, &["switch", "-c", "trial"]);
    fs::write(s.path(MAIN).join("WORKSPACE.md"), "original").unwrap();
    s.git(MAIN, &["commit", "-am", "trial"]);
    let head = s.git(MAIN, &["rev-parse", "HEAD"]);
    let refs = s.git(MAIN, &["show-ref"]);
    let receipt = s.json(
        MAIN,
        &[
            "run",
            "start",
            "--",
            "/bin/sh",
            "-c",
            "echo replaced > WORKSPACE.md",
        ],
    );
    let id = receipt["run_id"].as_str().unwrap();
    let result = s.finished(id);
    assert!(result["snapshot"].is_null());
    assert_eq!(s.git(MAIN, &["show-ref"]), refs);
    assert_eq!(result["head_matches_disk"], true);
    s.git(MAIN, &["switch", "-f", "trunk"]);
    s.git(MAIN, &["branch", "-D", "trial"]);
    let retained = s.json(".", &["run", "snapshot", id]);
    assert_eq!(retained["oid"], head);
    assert_eq!(s.json(".", &["run", "result", id])["snapshot"], retained);
    assert!(
        retained["retained_at_ms"].as_u64().unwrap() >= result["exited_at_ms"].as_u64().unwrap()
    );
    let reference = retained["reference"].as_str().unwrap();
    assert_eq!(
        s.git_bytes(
            MAIN,
            &["cat-file", "blob", &format!("{reference}:WORKSPACE.md")]
        ),
        b"original"
    );
}

#[test]
fn apparently_clean_git_status_cannot_substitute_for_startup_content_evidence() {
    let s = RunSandbox::new();
    let note = s.path(MAIN).join("WORKSPACE.md");
    s.git(
        MAIN,
        &["update-index", "--assume-unchanged", "WORKSPACE.md"],
    );
    fs::write(&note, "uncommitted").unwrap();
    let refs = s.git(MAIN, &["show-ref"]);
    let objects = s.git(MAIN, &["count-objects", "-v"]);
    let receipt = s.json(MAIN, &["run", "start", "--", "/usr/bin/true"]);
    let id = receipt["run_id"].as_str().unwrap();
    let result = s.finished(id);
    assert_eq!(result["has_uncommitted_changes"], false);
    assert_eq!(result["head_matches_disk"], false);
    assert_eq!(result["head_available"], true);
    fs::write(note, "").unwrap();
    s.failure(".", &["run", "snapshot", id], "run_snapshot_failed");
    assert_eq!(s.git(MAIN, &["show-ref"]), refs);
    assert_eq!(s.git(MAIN, &["count-objects", "-v"]), objects);
}

#[test]
fn a_missing_blob_blocks_late_protection_even_when_the_commit_remains() {
    let s = RunSandbox::new();
    fs::write(s.path(MAIN).join("WORKSPACE.md"), "input").unwrap();
    s.git(MAIN, &["commit", "-am", "input"]);
    let receipt = s.json(MAIN, &["run", "start", "--", "/usr/bin/true"]);
    let id = receipt["run_id"].as_str().unwrap();
    assert_eq!(s.finished(id)["head_matches_disk"], true);
    let blob = s.git(MAIN, &["rev-parse", "HEAD:WORKSPACE.md"]);
    fs::remove_file(
        s.path(MAIN)
            .join(".git/objects")
            .join(&blob[..2])
            .join(&blob[2..]),
    )
    .unwrap();
    s.git(MAIN, &["cat-file", "-e", "HEAD^{tree}"]);
    s.failure(".", &["run", "snapshot", id], "run_snapshot_failed");
    let result = s.json(".", &["run", "result", id]);
    assert_eq!(result["head_available"], false);
    assert!(result["snapshot"].is_null());
}

#[test]
fn late_snapshot_survives_the_running_program_settling() {
    let s = RunSandbox::new();
    let script = r#"
        echo "$$ $PPID" > "$HOME/pids"
        for i in {1..200}; do
            if [ -e "$HOME/go" ]; then exit 0; fi
            /bin/sleep 0.05
        done
        exit 1
    "#;
    let receipt = s.json(MAIN, &["run", "start", "--", "/bin/bash", "-c", script]);
    let id = receipt["run_id"].as_str().unwrap();
    let retained = s.json(".", &["run", "snapshot", id]);
    fs::write(s.path("go"), "").unwrap();
    let result = s.finished(id);
    assert_eq!(result["exit_code"], 0);
    assert_eq!(result["snapshot"], retained);
}

#[test]
fn failed_launch_preserves_a_published_snapshot_and_an_occupied_ref_blocks_launch() {
    let s = RunSandbox::new();
    let err = s.failure(
        MAIN,
        &["run", "start", "--snapshot", "--", "./missing"],
        "program_start_failed",
    );
    let result = s.json(".", &["run", "result", err["run_id"].as_str().unwrap()]);
    assert_eq!(result["snapshot"]["protected"], true);
    let id = "a3224306-30e8-461a-a7d5-2bcee246c03c";
    let reference = format!("refs/ai4ld/runs/{id}");
    s.git(MAIN, &["update-ref", &reference, "HEAD"]);
    let refs = s.git(MAIN, &["show-ref"]);
    fs::write(s.path(MAIN).join("WORKSPACE.md"), "changed").unwrap();
    s.failure(
        MAIN,
        &[
            "run",
            "start",
            "--run-id",
            id,
            "--snapshot",
            "--",
            "/bin/sh",
            "-c",
            "touch wrong",
        ],
        "run_snapshot_failed",
    );
    assert!(!s.path(MAIN).join("wrong").exists());
    assert_eq!(s.git(MAIN, &["show-ref"]), refs);
    assert!(s.json(".", &["run", "result", id])["snapshot"].is_null());
}

#[test]
fn gitlink_tracks_the_checked_out_commit_without_copying_submodule_files() {
    let s = RunSandbox::new();
    s.git(".", &["init", "lib"]);
    s.git("lib", &["commit", "--allow-empty", "-m", "base"]);
    s.git(
        MAIN,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            s.path("lib").to_str().unwrap(),
            "lib",
        ],
    );
    s.git(MAIN, &["commit", "-m", "submodule"]);
    let clean = snapshot(&s, MAIN, "true");
    assert_eq!(
        clean["snapshot"]["oid"],
        s.git(MAIN, &["rev-parse", "HEAD"])
    );
    let sub = "Research/study/main/lib";
    s.git(sub, &["commit", "--allow-empty", "-m", "next"]);
    let current = s.git(sub, &["rev-parse", "HEAD"]);
    let changed = snapshot(&s, MAIN, "true");
    let oid = changed["snapshot"]["oid"].as_str().unwrap();
    assert_eq!(
        s.git(MAIN, &["ls-tree", oid, "lib"]),
        format!("160000 commit {current}\tlib")
    );
    s.git(MAIN, &["submodule", "deinit", "--force", "lib"]);
    s.failure(
        MAIN,
        &["run", "start", "--snapshot", "--", "/usr/bin/touch", "ran"],
        "run_snapshot_failed",
    );
    assert!(!s.path(MAIN).join("ran").exists());
}

#[test]
fn unreadable_blob_invalidates_the_snapshot_and_blocks_new_protection() {
    use std::os::unix::fs::PermissionsExt;
    let s = RunSandbox::new();
    fs::write(s.path(MAIN).join("data"), "input").unwrap();
    s.git(MAIN, &["add", "data"]);
    s.git(MAIN, &["commit", "-m", "input"]);
    let protected = snapshot(&s, MAIN, "true");
    let id = protected["run_id"].as_str().unwrap();
    let oid = s.git(MAIN, &["rev-parse", "HEAD:data"]);
    let blob = s
        .path(MAIN)
        .join(".git/objects")
        .join(&oid[..2])
        .join(&oid[2..]);
    fs::set_permissions(&blob, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(blob, "bad").unwrap();
    let result = s.json(".", &["run", "result", id]);
    assert_eq!(result["head_available"], false);
    assert_eq!(result["snapshot"]["available"], false);
    s.failure(".", &["run", "snapshot", id], "run_snapshot_failed");
    s.failure(
        MAIN,
        &["run", "start", "--snapshot", "--", "/usr/bin/touch", "ran"],
        "run_snapshot_failed",
    );
    assert!(!s.path(MAIN).join("ran").exists());
}
