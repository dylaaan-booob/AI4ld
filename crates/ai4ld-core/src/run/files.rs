use super::{RunResult, now_ms, store};
use crate::{Error, ErrorKind, Report, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
pub struct FilePlan {
    pub before: Vec<PathBuf>,
    pub after: Vec<PathBuf>,
    pub defer_hash: bool,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Before,
    After,
    Supplement,
}

#[derive(Serialize, Deserialize)]
pub struct Association {
    pub phase: Phase,
    pub path: PathBuf,
    pub observed_at_ms: Option<u64>,
    pub error: Option<String>,
    pub size: Option<u64>,
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<Current>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Current {
    pub readable: bool,
    pub verified_at_ms: Option<u64>,
    pub sha256: Option<String>,
    pub matches: Option<bool>,
}

fn observe(path: &Path, hash: bool) -> io::Result<(u64, Option<String>)> {
    let mut file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::other("需要普通文件"));
    }
    if !hash {
        return Ok((meta.len(), None));
    }
    let mut digest = Sha256::new();
    let size = io::copy(&mut file.by_ref().take(meta.len() + 1), &mut digest)?;
    let end = file.metadata()?;
    if size != meta.len() || end.ctime() != meta.ctime() || end.ctime_nsec() != meta.ctime_nsec() {
        return Err(io::Error::other("读取期间文件发生变化"));
    }
    Ok((size, Some(format!("{:x}", digest.finalize()))))
}

fn capture(path: PathBuf, phase: Phase, defer_hash: bool) -> Association {
    let (observed_at_ms, size, sha256, error) = match observe(&path, !defer_hash) {
        Ok((size, hash)) => (Some(now_ms()), Some(size), hash, None),
        Err(err) => (None, None, None, Some(err.to_string())),
    };
    Association {
        phase,
        path,
        observed_at_ms,
        size,
        sha256,
        error,
        current: None,
    }
}

impl Association {
    fn warning(&self, id: &str) -> Option<Error> {
        Some(self.problem(id, "未能采集运行文件", self.error.as_ref()?))
    }

    fn problem(&self, id: &str, message: &str, cause: impl ToString) -> Error {
        let mut err = Error::new(ErrorKind::RunFile, message, &self.path).because(cause);
        err.run_id = Some(id.to_owned());
        err
    }
}

impl RunResult {
    pub(super) fn inspect_files(&mut self, verify: bool, warnings: &mut Vec<Error>) {
        // Check a shared path once so every comparison uses the same observation.
        let mut paths = HashMap::new();
        let id = &self.status.run_id;
        for file in &mut self.files {
            warnings.extend(file.warning(id));
            let current = paths.entry(&file.path).or_insert_with(|| {
                let checked = observe(&file.path, verify);
                if verify && let Err(err) = &checked {
                    warnings.push(file.problem(id, "未能校验当前文件", err));
                }
                let readable = checked.is_ok();
                let sha256 = checked.ok().and_then(|(_, hash)| hash);
                Current {
                    readable,
                    verified_at_ms: sha256.as_ref().map(|_| now_ms()),
                    sha256,
                    matches: None,
                }
            });
            file.current = Some(Current {
                matches: current
                    .sha256
                    .as_ref()
                    .zip(file.sha256.as_ref())
                    .map(|(now, then)| now == then),
                ..current.clone()
            });
        }
    }

    pub(super) fn capture(&mut self, phase: Phase) -> Vec<Error> {
        let paths = match phase {
            Phase::Before => &self.file_plan.before,
            Phase::After => &self.file_plan.after,
            Phase::Supplement => unreachable!(),
        };
        let mut warnings = vec![];
        for path in paths {
            let file = capture(self.directory.join(path), phase, self.file_plan.defer_hash);
            warnings.extend(file.warning(&self.status.run_id));
            self.files.push(file);
        }
        warnings
    }
}

pub fn attach(
    id: &str,
    directory: &Path,
    path: &Path,
    defer_hash: bool,
) -> Result<Report<Association>> {
    let run_id = store::read(id)?.status.run_id;
    let value = capture(directory.join(path), Phase::Supplement, defer_hash);
    let mut warnings = Vec::from_iter(value.warning(&run_id));
    if let Err(mut err) = store::append(&run_id, &value) {
        err.message = "无法保存补充的文件关联".into();
        err.run_id = Some(run_id);
        warnings.push(err);
    }
    Ok(Report { value, warnings })
}
