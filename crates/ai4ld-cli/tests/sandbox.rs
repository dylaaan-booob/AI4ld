mod common;

use common::Sandbox;
use std::{fs, panic::catch_unwind};

#[test]
fn unexpected_cli_failure_stops_setup_before_follow_up_writes() {
    let s = Sandbox::new();
    s.json(".", &["project", "create", "study"]);
    let sibling = s.path("Research/marker");
    fs::write(&sibling, "keep").unwrap();

    let result = catch_unwind(|| {
        s.cli(".", &["project", "create", "study"]);
        fs::write(&sibling, "changed").unwrap();
    });

    assert_eq!(fs::read_to_string(sibling).unwrap(), "keep");
    assert!(result.is_err());
    s.failure(".", &["project", "create", "study"], "path_already_exists");
}

#[test]
fn subprocess_cannot_start_in_another_sandbox() {
    let s = Sandbox::new();
    let other = Sandbox::new();
    std::os::unix::fs::symlink(other.path("."), s.path("alias")).unwrap();
    for cwd in [s.path("alias"), other.path("."), s.path("missing")] {
        let result = catch_unwind(|| s.git(&cwd, &["init"]));
        assert!(!other.path(".git").exists());
        assert!(result.is_err(), "accepted {cwd:?}");
    }
}
