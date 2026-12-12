use std::{
    env,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub fn home_dir() -> io::Result<PathBuf> {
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
