use super::{RunResult, now_ms, store};
use crate::{Error, ErrorKind, Report, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

#[derive(Clone, Serialize, Deserialize)]
pub struct FilePlan {
    pub before: Vec<PathBuf>,
    pub copy_before: Vec<PathBuf>,
    pub after: Vec<PathBuf>,
    pub copy_after: Vec<PathBuf>,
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
    pub copy: Option<ManagedCopy>,
}

#[derive(Serialize, Deserialize)]
pub struct ManagedCopy {
    pub path: PathBuf,
    #[serde(flatten)]
    pub current: Current,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Current {
    pub readable: bool,
    pub verified_at_ms: Option<u64>,
    pub sha256: Option<String>,
    pub matches: Option<bool>,
}

fn observe(
    path: &Path,
    hash: bool,
    mut output: impl FnMut(&[u8]),
) -> io::Result<(u64, Option<String>)> {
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
    let mut input = Read::by_ref(&mut file).take(meta.len() + 1);
    let mut buf = [0; 64 * 1024];
    let mut size = 0;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        output(&buf[..n]);
        digest.update(&buf[..n]);
        size += n as u64;
    }
    let end = file.metadata()?;
    if size != meta.len() || end.ctime() != meta.ctime() || end.ctime_nsec() != meta.ctime_nsec() {
        return Err(io::Error::other("读取期间文件发生变化"));
    }
    Ok((size, Some(format!("{:x}", digest.finalize()))))
}

fn temporary_copy() -> io::Result<NamedTempFile> {
    let root = store::root().map_err(|err| io::Error::other(err.cause.unwrap_or(err.message)))?;
    let dir = root.join("copies");
    fs::create_dir_all(&dir)?;
    NamedTempFile::new_in(dir)
}

fn publish(temp: NamedTempFile, hash: &str) -> io::Result<ManagedCopy> {
    let path = temp.path().with_file_name(hash);
    temp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o400))?;
    // Only one publisher can claim this digest. Validate an existing object
    // before reusing it, even if another process has just published it.
    if let Err(err) = temp.persist_noclobber(&path) {
        if err.error.kind() != io::ErrorKind::AlreadyExists {
            return Err(err.error);
        }
        if !path.symlink_metadata()?.is_file()
            || observe(&path, true, |_| {})?.1.as_deref() != Some(hash)
        {
            return Err(io::Error::other("已有托管副本与文件内容不符"));
        }
    }
    Ok(ManagedCopy {
        path,
        current: Current {
            readable: true,
            sha256: None,
            verified_at_ms: None,
            matches: None,
        },
    })
}

fn capture(path: PathBuf, phase: Phase, defer_hash: bool, copy: bool) -> Association {
    // Finish hashing even when the destination failed. The observation still
    // belongs to this association, but only a published copy is recoverable.
    let mut pending = copy.then(temporary_copy);
    let observed = observe(&path, copy || !defer_hash, |bytes| {
        if let Some(Ok(temp)) = &mut pending
            && let Err(err) = temp.write_all(bytes)
        {
            pending = Some(Err(err));
        }
    });
    let (observed_at_ms, size, sha256, mut error) = match observed {
        Ok((size, hash)) => (Some(now_ms()), Some(size), hash, None),
        Err(err) => (None, None, None, Some(err.to_string())),
    };
    let mut copy = None;
    if let (Some(temp), Some(hash)) = (pending, &sha256) {
        match temp.and_then(|file| publish(file, hash)) {
            Ok(saved) => copy = Some(saved),
            Err(err) => error = Some(format!("未能保存托管副本，{err}")),
        }
    }
    Association {
        phase,
        path,
        observed_at_ms,
        size,
        sha256,
        error,
        current: None,
        copy,
    }
}

fn problem(id: &str, path: &Path, message: &str, cause: impl ToString) -> Error {
    let mut err = Error::new(ErrorKind::RunFile, message, path).because(cause);
    err.run_id = Some(id.to_owned());
    err
}

impl Association {
    pub(super) fn warning(&self, id: &str) -> Option<Error> {
        Some(problem(
            id,
            &self.path,
            "未能采集运行文件",
            self.error.as_ref()?,
        ))
    }
}

impl RunResult {
    pub(super) fn inspect_files(&mut self, verify: bool, warnings: &mut Vec<Error>) {
        // Check a shared path once so every comparison uses the same observation.
        let mut paths = HashMap::new();
        let id = &self.status.run_id;
        let mut inspect = |path: &Path, expected: &Option<String>, managed: bool| {
            let current = paths.entry(path.to_owned()).or_insert_with(|| {
                let checked = observe(path, verify, |_| {});
                if verify && let Err(err) = &checked {
                    warnings.push(problem(id, path, "未能校验当前文件", err));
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
            let matches = current
                .sha256
                .as_ref()
                .zip(expected.as_ref())
                .map(|(now, then)| now == then);
            if managed && matches == Some(false) {
                warnings.push(problem(
                    id,
                    path,
                    "托管副本校验失败",
                    "内容与采集时的哈希不符",
                ));
            }
            Current {
                matches,
                ..current.clone()
            }
        };
        for file in &mut self.files {
            file.current = Some(inspect(&file.path, &file.sha256, false));
            if let Some(copy) = &mut file.copy {
                copy.current = inspect(&copy.path, &file.sha256, true);
            }
        }
        warnings.extend(self.files.iter().filter_map(|file| file.warning(id)));
    }

    pub(super) fn capture(&mut self, phase: Phase) -> Vec<Error> {
        let (paths, copies) = match phase {
            Phase::Before => (&self.file_plan.before, &self.file_plan.copy_before),
            Phase::After => (&self.file_plan.after, &self.file_plan.copy_after),
            Phase::Supplement => unreachable!(),
        };
        let mut warnings = vec![];
        let count = paths.len() + copies.len();
        for (index, (path, copy)) in paths
            .iter()
            .map(|p| (p, false))
            .chain(copies.iter().map(|p| (p, true)))
            .enumerate()
        {
            let file = capture(
                self.directory.join(path),
                phase,
                self.file_plan.defer_hash,
                copy,
            );
            warnings.extend(file.warning(&self.status.run_id));
            self.files.push(file);
            // Publish before the next observation or program lookup can
            // block. The final output is saved with the finished state.
            if (matches!(phase, Phase::Before) || index + 1 < count)
                && let Err(mut err) = store::save(self)
            {
                err.run_id = Some(self.status.run_id.clone());
                warnings.push(err);
            }
        }
        warnings
    }
}

pub fn attach(
    id: &str,
    directory: &Path,
    path: &Path,
    defer_hash: bool,
    copy: bool,
) -> Result<Report<Association>> {
    let run_id = store::read(id)?.status.run_id;
    let value = capture(directory.join(path), Phase::Supplement, defer_hash, copy);
    let mut warnings = Vec::from_iter(value.warning(&run_id));
    if let Err(mut err) = store::append(&run_id, &value) {
        err.message = "无法保存补充的文件关联".into();
        err.run_id = Some(run_id);
        warnings.push(err);
    }
    Ok(Report { value, warnings })
}
