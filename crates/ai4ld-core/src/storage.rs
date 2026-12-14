use std::{
    env,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

// Test builds keep their disposable HOME and mock services. Only the paired
// platform build redirects AI4ld state while preserving the macOS login home.
pub(crate) const PLATFORM: bool = cfg!(all(
    feature = "platform-review",
    not(feature = "test-support")
));

pub fn home_dir() -> io::Result<PathBuf> {
    let home = system_home()?;
    if !PLATFORM {
        return Ok(home);
    }
    private_root(&home)
}

fn private_root(home: &Path) -> io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let root = home.join(".ai4ld-review");
    if let Err(error) = fs::DirBuilder::new().mode(0o700).create(&root)
        && error.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(error);
    }
    let meta = root.symlink_metadata()?;
    // SAFETY: geteuid takes no arguments.
    if !meta.is_dir() || meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::other("验收目录必须是当前用户的私有目录"));
    }
    Ok(root)
}

pub fn system_home() -> io::Result<PathBuf> {
    env::home_dir()
        .ok_or_else(|| io::Error::other("无法定位用户主目录"))?
        .canonicalize()
}

pub fn app_dir() -> io::Result<PathBuf> {
    Ok(home_dir()?.join("Library/Application Support/AI4ld"))
}

// Keep the lock on a sibling, since publishing replaces the data inode.
pub fn write_lock(path: &Path) -> io::Result<File> {
    fs::create_dir_all(path.parent().unwrap())?;
    let lock = File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path.with_added_extension("lock"))?;
    lock.lock()?;
    Ok(lock)
}

pub fn publish(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temporary = NamedTempFile::new_in(path.parent().unwrap())?;
    temporary.write_all(bytes)?;
    temporary.persist(path)?;
    Ok(())
}

#[cfg(test)]
#[test]
fn platform_home_rejects_aliases_and_shared_directories() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let system = tempfile::tempdir().unwrap();
    let home = system.path();
    let root = private_root(home).unwrap();
    assert_ne!(root, home);
    assert_eq!(root, private_root(home).unwrap());
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(private_root(home).is_err());
    fs::remove_dir(&root).unwrap();
    symlink(home, &root).unwrap();
    assert!(private_root(home).is_err());
}
