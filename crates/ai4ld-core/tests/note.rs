use ai4ld_core::{ErrorKind, WorkspaceNote};

#[test]
fn failed_metadata_lookup_is_distinct_from_a_missing_workspace_note() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("not_a_directory");
    std::fs::write(&file, "").unwrap();
    let error = WorkspaceNote::inspect(&file).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Io);
    assert_eq!(error.path, Some(file.join("WORKSPACE.md")));
    assert!(error.cause.is_some());
}
