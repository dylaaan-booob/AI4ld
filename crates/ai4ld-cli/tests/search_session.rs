mod common;

use common::Sandbox;
use serde_json::json;
use std::fs;

const APP: &str = "Library/Application Support/AI4ld";

#[test]
fn a_session_started_outside_a_project_can_be_read_from_another_directory() {
    let s = Sandbox::new();
    fs::create_dir(s.path("other")).unwrap();
    fs::create_dir_all(s.path(APP)).unwrap();
    let index = s.path(APP).join("projects.json");
    fs::write(&index, "unreadable index").unwrap();
    let context = "疗效评估\n第二轮";
    let session = s.json(".", &["search", "session", "create", "--context", context]);
    let id = session["session_id"].as_str().unwrap();
    uuid::Uuid::parse_str(id).unwrap();
    assert_eq!(session, json!({"session_id": id, "context": context}));
    assert_eq!(s.json("other", &["search", "session", "show", id]), session);
    assert_eq!(s.json(".", &["library", "list"]), json!([]));
    assert_eq!(fs::read_to_string(index).unwrap(), "unreadable index");
    assert!(!s.path(APP).join("runs").exists());
}

#[test]
fn concurrent_empty_sessions_are_distinct_and_discoverable() {
    let s = Sandbox::new();
    assert_eq!(s.json(".", &["search", "session", "list"]), json!([]));
    let gate = std::sync::Barrier::new(6);
    let sessions = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..6)
            .map(|_| {
                scope.spawn(|| {
                    gate.wait();
                    s.json(".", &["search", "session", "create"])
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().unwrap())
            .collect::<Vec<_>>()
    });
    let listed = s.json(".", &["search", "session", "list"]);
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), sessions.len());
    for (i, session) in sessions.iter().enumerate() {
        assert!(!sessions[..i].contains(session));
        assert!(listed.contains(session));
        let id = session["session_id"].as_str().unwrap();
        assert_eq!(
            s.json(".", &["search", "session", "show", id]),
            json!({"session_id": id, "context": null})
        );
    }
}

#[test]
fn deleting_a_session_after_worktree_removal_preserves_other_sessions_and_papers() {
    use ai4ld_core::library::{Admission, Library, Publication};

    let s = Sandbox::new();
    let library = Library::in_app_dir(&s.path(APP));
    let Admission::Created(paper) = library
        .admit(Publication {
            title: Some("对照试验"),
            doi: Some("10.1234/trial"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!("expected a new paper");
    };
    let paper_id = paper.paper_id.to_string();
    let detail = s.json(".", &["library", "show", &paper_id]);
    let keep = s.json(".", &["search", "session", "create", "--context", "对照"]);
    let main = "Research/study/main";
    let tree = "Research/study/review";
    s.json(".", &["project", "create", "study"]);
    s.json(main, &["worktree", "create", "review", "--detach"]);
    let session = s.json(".", &["-C", tree, "search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    assert!(s.git(tree, &["status", "--porcelain"]).is_empty());
    s.git(main, &["worktree", "remove", "../review"]);
    s.json(main, &["project", "unregister"]);
    assert_eq!(s.json(main, &["search", "session", "show", id]), session);
    assert_eq!(
        s.json(main, &["search", "session", "list"]),
        json!([session, keep])
    );
    s.expect_exit(".", &["search", "session", "delete", "invalid"], 2);
    s.failure(
        ".",
        &["--directory", tree, "search", "session", "delete", id],
        "invalid_directory",
    );
    assert_eq!(
        s.json(".", &["search", "session", "delete", id]),
        json!({"session_id": id, "status": "deleted"})
    );
    for command in ["show", "delete"] {
        let error = s.failure(
            ".",
            &["search", "session", command, id],
            "search_session_not_found",
        );
        assert_eq!(error["cause"], id);
    }
    assert_eq!(s.json(main, &["search", "session", "list"]), json!([keep]));
    assert_eq!(s.json(main, &["library", "show", &paper_id]), detail);
}
