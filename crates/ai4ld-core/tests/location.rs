use ai4ld_core::resolve_location;
use std::{fs, os::unix::fs::symlink};

#[test]
fn resolve_missing_directory_after_symlink_and_parent_components_without_creating_it() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    fs::create_dir_all(base.join("real/sub")).unwrap();
    symlink("real/sub", base.join("alias")).unwrap();
    let target = resolve_location(&base.join("alias/../../alias/../new/../future/notes")).unwrap();
    assert_eq!(target, base.join("real/future/notes"));
    assert!(!base.join("real/new").exists());
    assert!(!base.join("real/future").exists());
}
