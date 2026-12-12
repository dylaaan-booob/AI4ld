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

#[test]
fn directory_name_requires_one_literal_component() {
    for name in [
        "", "  ", ".", "..", "/abs", "x/y", "./name", "name/", "x\\y", "x\0y",
    ] {
        assert_eq!(
            ai4ld_core::validate_directory_name(name).unwrap_err().kind,
            ai4ld_core::ErrorKind::InvalidDirectoryName,
            "{name:?}"
        );
    }
    for name in ["a", "演算 1", " test ", "a.b"] {
        ai4ld_core::validate_directory_name(name).unwrap();
    }
}
