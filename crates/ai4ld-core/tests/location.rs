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

#[test]
fn configured_worktree_root_must_resolve_relative_to_main() {
    use ai4ld_core::{ErrorKind, resolve_worktree_root};
    let root = tempfile::tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let main = base.join("main");
    fs::create_dir(&main).unwrap();
    fs::write(base.join("file"), "").unwrap();
    symlink("absent", base.join("broken")).unwrap();
    for value in ["", "   ", "/absolute", "../file/child", "../broken"] {
        assert_eq!(
            resolve_worktree_root(&main, value).unwrap_err().kind,
            ErrorKind::InvalidWorktreeRoot
        );
    }
    let future = resolve_worktree_root(&main, "../未来 目录/sub").unwrap();
    assert_eq!(future, base.join("未来 目录/sub"));
    assert!(!future.exists());
}

#[test]
fn registration_keeps_worktree_root_relative_to_main() {
    use ai4ld_core::registration_worktree_root;
    use std::path::Path;
    let root = tempfile::tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let main = base.join("projects/main");
    fs::create_dir_all(&main).unwrap();
    for (input, expected) in [
        ("projects/main", "."),
        ("projects/main/proof", "proof"),
        ("projects", ".."),
        ("external/trees", "../../external/trees"),
    ] {
        assert_eq!(
            registration_worktree_root(&base, &main, Path::new(input)).unwrap(),
            Path::new(expected)
        );
    }
}
