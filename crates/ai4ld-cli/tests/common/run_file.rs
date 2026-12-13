use crate::common::Sandbox;
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

// Derive the target independently of the receipt before mutating a fixture.
pub fn sample(s: &Sandbox, expected: impl AsRef<Path>, reported: &serde_json::Value) -> PathBuf {
    let path = s.path(expected);
    assert_eq!(reported, path.to_str().unwrap());
    assert!(path.starts_with(s.path("")));
    assert_eq!(path.canonicalize().unwrap(), path);
    let meta = path.symlink_metadata().unwrap();
    assert!(meta.is_file(), "{path:?}");
    assert_eq!(meta.nlink(), 1, "{path:?}");
    path
}
