use crate::{Error, ErrorKind, Project, Report, Repository, Result, git, storage};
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

pub fn list_projects() -> Result<Report<Vec<Project>>> {
    let path = storage::app_dir()
        .map_err(|e| Error::io(Path::new("projects.json"), e))?
        .join("projects.json");
    let paths = read(&path).map_err(|e| {
        Error::new(ErrorKind::IndexReadFailed, "无法读取项目索引", &path).because(e)
    })?;
    if !paths.is_empty() {
        git::text(path.parent().unwrap(), &["--version"])?;
    }
    let mut value = Vec::new();
    let mut warnings = Vec::new();
    let mut stale = Vec::new();
    for common in paths {
        match verify(&common) {
            Ok(Some(project)) => value.push(project),
            Ok(None) => stale.push(common),
            Err(e) => warnings.push(
                Error::new(ErrorKind::ProjectUnavailable, "无法核实科研项目", &common)
                    .because(e.cause.unwrap_or(e.message)),
            ),
        }
    }
    if !stale.is_empty()
        && let Err(e) = clean(&path, &stale)
    {
        warnings
            .push(Error::new(ErrorKind::IndexUpdateFailed, "无法清理项目索引", &path).because(e));
    }
    Ok(Report { value, warnings })
}

// Only a confirmed absence of the repository or its identity permits removal.
fn verify(common: &Path) -> Result<Option<Project>> {
    match fs::metadata(common) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Ok(None),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(Error::io(common, e)),
    }
    let Some(main) = common.parent() else {
        return Ok(None);
    };
    match Repository::discover(main).and_then(|repo| {
        if repo.common == common {
            repo.project().map(Some)
        } else {
            Ok(None)
        }
    }) {
        Err(e) if e.kind == ErrorKind::NotARepository => {
            // Git tests access to HEAD, objects and refs during discovery.
            // Traversing "." also checks directory search permission.
            for entry in ["HEAD", "objects/.", "refs/."] {
                let path = common.join(entry);
                if let Err(e) = fs::File::open(&path)
                    && !matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    )
                {
                    return Err(Error::io(&path, e));
                }
            }
            Ok(None)
        }
        Err(e) if e.kind == ErrorKind::ProjectNotRegistered => Ok(None),
        result => result,
    }
}

fn clean(path: &Path, stale: &[PathBuf]) -> io::Result<()> {
    let _lock = storage::write_lock(path)?;
    let mut latest = read(path)?;
    let original_len = latest.len();
    for common in stale {
        if latest.contains(common) && matches!(verify(common), Ok(None)) {
            latest.remove(common);
        }
    }
    if latest.len() != original_len {
        storage::publish(path, &serde_json::to_vec(&latest)?)?;
    }
    Ok(())
}

pub fn forget(common: &PathBuf) -> io::Result<()> {
    let path = storage::app_dir()?.join("projects.json");
    clean(&path, std::slice::from_ref(common))
}
