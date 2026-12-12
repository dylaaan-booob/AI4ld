use super::{RunResult, now_ms, store};
use crate::{Error, ErrorKind, Report, Result, git};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsStr,
    fs,
    io::{Seek, Write},
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::Path,
    process::{Command, Stdio},
};

#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    pub oid: String,
    pub reference: String,
    pub retained_at_ms: u64,
    pub available: bool,
    pub protected: bool,
}

fn command(root: &Path) -> Command {
    let mut cmd = git::command(root);
    cmd.env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(["--no-replace-objects", "--no-optional-locks"]);
    cmd
}

fn text(root: &Path, cmd: &mut Command) -> Result<String> {
    let out = cmd.output().map_err(|e| Error::io(root, e))?;
    if !out.status.success() {
        return Err(Error::new(ErrorKind::Git, "Git 快照操作失败", root).because(out.status));
    }
    git::output(root, out)
}

fn input(root: &Path, bytes: &[u8]) -> Result<fs::File> {
    let mut info = tempfile::tempfile().map_err(|e| Error::io(root, e))?;
    info.write_all(bytes)
        .and_then(|_| info.rewind())
        .map_err(|e| Error::io(root, e))?;
    Ok(info)
}

// A tracked directory component replaced by a symlink no longer contains
// the indexed path. Never follow it into untracked data.
fn on_disk(root: &Path, name: &Path) -> Result<Option<fs::Metadata>> {
    let mut path = root.to_owned();
    for component in name {
        path.push(component);
        match path.symlink_metadata() {
            Ok(meta) if path == root.join(name) => return Ok(Some(meta)),
            Ok(meta) if meta.is_dir() => (),
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                return Err(Error::io(&path, err));
            }
            _ => return Ok(None),
        }
    }
    Ok(None)
}

fn entries(root: &Path, write: bool) -> Result<Vec<u8>> {
    let listing = command(root)
        .args(["ls-files", "--cached", "--stage", "-z"])
        .output()
        .map_err(|e| Error::io(root, e))?;
    if !listing.status.success() {
        return Err(git::failure(root, &listing));
    }
    let mut files = Vec::new();
    for entry in listing.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let mut parts = entry.splitn(2, |b| *b == b'\t');
        let gitlink = parts.next().unwrap().starts_with(b"160000 ");
        let path = parts
            .next()
            .ok_or_else(|| Error::new(ErrorKind::Git, "无法解析 Git 索引", root))?;
        let name = Path::new(OsStr::from_bytes(path));
        let Some(meta) = on_disk(root, name)? else {
            continue;
        };
        let mode = if meta.is_symlink() {
            "120000"
        } else if meta.is_file() {
            if meta.permissions().mode() & 0o100 != 0 {
                "100755"
            } else {
                "100644"
            }
        } else if gitlink && meta.is_dir() {
            "160000"
        } else if meta.is_dir() {
            continue;
        } else {
            return Err(Error::new(
                ErrorKind::Git,
                "无法留存跟踪路径上的特殊文件",
                &root.join(name),
            ));
        };
        files.push((name, mode));
    }
    // An unmerged path can have several index stages but only one disk version.
    files.dedup();
    // Use the raw ls-tree -rz format, also accepted by update-index. Hash
    // regular files in batches, bypassing clean filters and line conversion.
    let hash = || {
        let mut cmd = command(root);
        cmd.arg("hash-object").arg("--no-filters");
        if write {
            cmd.arg("-w");
        }
        cmd
    };
    let mut info = Vec::new();
    for batch in files.chunks(64) {
        let mut regular = batch
            .iter()
            .filter(|(_, mode)| mode.starts_with("100"))
            .map(|(name, _)| name)
            .peekable();
        let hashes = if regular.peek().is_some() {
            text(root, hash().arg("--").args(regular))?
        } else {
            String::new()
        };
        let mut hashes = hashes.lines();
        for &(name, mode) in batch {
            let link;
            let (kind, oid) = if mode == "160000" {
                // Do not let Git discover the enclosing repository for an
                // uninitialized submodule. Only the checked out commit belongs here.
                let path = root.join(name);
                link = text(
                    &path,
                    command(&path).args([
                        "--git-dir=.git",
                        "rev-parse",
                        "--verify",
                        "HEAD^{commit}",
                    ]),
                )
                .map_err(|_| Error::new(ErrorKind::Git, "无法确认子模块检出的提交", &path))?;
                ("commit", link.as_str())
            } else if mode == "120000" {
                let path = root.join(name);
                let target = fs::read_link(&path).map_err(|e| Error::io(&path, e))?;
                link = text(
                    root,
                    hash()
                        .arg("--stdin")
                        .stdin(input(root, target.as_os_str().as_bytes())?),
                )?;
                ("blob", link.as_str())
            } else {
                (
                    "blob",
                    hashes
                        .next()
                        .ok_or_else(|| Error::new(ErrorKind::Git, "Git 未返回文件哈希", root))?,
                )
            };
            info.extend_from_slice(format!("{mode} {kind} {oid}\t").as_bytes());
            info.extend_from_slice(name.as_os_str().as_bytes());
            info.push(0);
        }
    }
    Ok(info)
}

fn tree(root: &Path, entries: &[u8]) -> Result<String> {
    let info = input(root, entries)?;
    let dir = tempfile::tempdir().map_err(|e| Error::io(root, e))?;
    let index = || {
        let mut cmd = command(root);
        cmd.env("GIT_INDEX_FILE", dir.path().join("index"));
        cmd
    };
    text(
        root,
        index()
            .args(["update-index", "-z", "--index-info"])
            .stdin(info),
    )?;
    text(root, index().arg("write-tree"))
}

fn repository(common: &Path) -> Command {
    let mut cmd = command(common);
    cmd.arg("--git-dir=.");
    cmd
}

// Read the target tree and its contents, without walking commit history or
// other refs. rev-list alone only checks whether blobs exist. Discard the
// stream and disable compression, delta search and reuse of packed data.
fn available(common: &Path, oid: &str) -> bool {
    let Ok(tree) = input(common, format!("{oid}^{{tree}}\n").as_bytes()) else {
        return false;
    };
    repository(common)
        .args([
            "pack-objects",
            "--revs",
            "--stdout",
            "--window=0",
            "--compression=0",
            "--no-reuse-object",
        ])
        .stdin(tree)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn protect(common: &Path, id: &str, oid: String) -> Result<Snapshot> {
    let reference = format!("refs/ai4ld/runs/{id}");
    text(
        common,
        repository(common).args(["update-ref", "--no-deref", &reference, &oid, ""]),
    )?;
    Ok(Snapshot {
        oid,
        reference,
        retained_at_ms: now_ms(),
        available: true,
        protected: true,
    })
}

fn matches_head(root: &Path, head: &str) -> Option<bool> {
    let listing = command(root).args(["ls-tree", "-rz", head]).output().ok()?;
    if !listing.status.success() {
        return None;
    }
    Some(entries(root, false).ok()? == listing.stdout)
}

fn snapshot_error(mut err: Error) -> Error {
    err.kind = ErrorKind::RunSnapshot;
    err.message = format!("未能留存启动前版本，{}", err.message);
    err
}

impl RunResult {
    pub(super) fn prepare_snapshot(
        &mut self,
        requested: bool,
        tracked_changes: bool,
    ) -> Result<()> {
        let ws = self.workspace.as_mut().unwrap();
        let root = &ws.worktree.path;
        if !requested {
            if !tracked_changes && let Some(head) = &ws.worktree.head {
                ws.head_matches_disk = matches_head(root, head);
            }
            return Ok(());
        }
        let files = entries(root, true).map_err(snapshot_error)?;
        if ws.worktree.head.is_none() && files.is_empty() {
            return Err(Error::new(
                ErrorKind::RunSnapshot,
                "尚无首次提交，工作树中也没有可留存的跟踪文件",
                root,
            ));
        }
        let tree = tree(root, &files).map_err(snapshot_error)?;
        let oid = match &ws.worktree.head {
            Some(head)
                if text(
                    root,
                    command(root).args(["rev-parse", &format!("{head}^{{tree}}")]),
                )
                .map_err(snapshot_error)?
                    == tree =>
            {
                head.clone()
            }
            _ => tree,
        };
        ws.head_matches_disk = ws.worktree.head.as_ref().map(|head| head == &oid);
        if !available(&ws.git_common_dir, &oid) {
            return Err(Error::new(
                ErrorKind::RunSnapshot,
                "无法从原仓库读取启动前版本",
                &ws.git_common_dir,
            ));
        }
        self.snapshot =
            Some(protect(&ws.git_common_dir, &self.status.run_id, oid).map_err(snapshot_error)?);
        Ok(())
    }

    pub(super) fn inspect_snapshot(&mut self) {
        let Some(ws) = &mut self.workspace else {
            return;
        };
        let common = &ws.git_common_dir;
        ws.head_available = ws.worktree.head.as_ref().map(|oid| available(common, oid));
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.protected = text(
                common,
                repository(common).args(["show-ref", "--verify", "--hash", &snapshot.reference]),
            )
            .is_ok_and(|oid| oid == snapshot.oid);
            snapshot.available = if ws.head_matches_disk == Some(true) {
                ws.head_available == Some(true)
            } else {
                available(common, &snapshot.oid)
            };
        }
    }
}

pub fn snapshot(id: &str) -> Result<Report<Snapshot>> {
    let mut record = store::read(id)?;
    record.inspect_snapshot();
    let Some(ws) = record.workspace else {
        return Err(Error::new(
            ErrorKind::RunSnapshot,
            "缺少启动前工作空间记录",
            &record.directory,
        ));
    };
    let common = &ws.git_common_dir;
    let id = &record.status.run_id;
    let (oid, readable) = match record.snapshot {
        Some(value) if value.protected && value.available => {
            return Ok(Report {
                value,
                warnings: vec![],
            });
        }
        Some(snapshot) => (snapshot.oid, snapshot.available),
        None => {
            let head = ws
                .worktree
                .head
                .filter(|_| ws.head_matches_disk == Some(true))
                .ok_or_else(|| {
                    Error::new(ErrorKind::RunSnapshot, "缺少可核实启动前版本的证据", common)
                })?;
            (head, ws.head_available == Some(true))
        }
    };
    if !readable {
        return Err(Error::new(
            ErrorKind::RunSnapshot,
            "无法从原仓库读取启动前版本",
            common,
        ));
    }
    let value = protect(common, id, oid).map_err(snapshot_error)?;
    store::save_snapshot(id, &value).map_err(|mut error| {
        error.message = format!(
            "已在 {} 留存 {}，但无法更新运行记录",
            value.reference, value.oid
        );
        error
    })?;
    Ok(Report {
        value,
        warnings: vec![],
    })
}
