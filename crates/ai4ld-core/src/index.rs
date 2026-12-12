use crate::storage;
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

pub fn read(path: &Path) -> io::Result<BTreeSet<PathBuf>> {
    match fs::read(path) {
        Ok(bytes) => {
            let paths: BTreeSet<PathBuf> = serde_json::from_slice(&bytes)?;
            if paths.iter().any(|p| !p.is_absolute()) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "项目索引包含相对路径",
                ));
            }
            Ok(paths)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(e) => Err(e),
    }
}

pub fn record(common: &Path) -> io::Result<()> {
    let path = storage::app_dir()?.join("projects.json");
    let _lock = storage::write_lock(&path)?;
    let mut paths = read(&path)?;
    if !paths.insert(common.to_owned()) {
        return Ok(());
    }
    storage::publish(&path, &serde_json::to_vec(&paths)?)
}
