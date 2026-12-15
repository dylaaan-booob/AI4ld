//! Shared originals. File bytes never cross the execution service socket.
mod acquisition;
mod article;
mod body;
mod discovery;
pub use body::{BodyDownload, CurrentResponse};
pub use discovery::{AccessEvent, AccessReason, AccessResult, Attempt, BodyEvidence};
mod download;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use download::serve_download_sample;
mod output;
mod page;
use super::Library;
use crate::{Error, ErrorKind, Report, Result};
pub use acquisition::{Acquisition, State, Transfer};
pub(crate) use output::PrivateOutput;
pub use output::create_transfer_output;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS material_acquisitions (
    acquisition_id BLOB PRIMARY KEY NOT NULL,
    paper_id BLOB NOT NULL,
    summary TEXT NOT NULL,
    cancel_requested INTEGER NOT NULL DEFAULT 0,
    active INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS paper_acquisitions ON material_acquisitions(paper_id) WHERE active;
CREATE TABLE IF NOT EXISTS materials (
    paper_id BLOB NOT NULL REFERENCES papers(paper_id) ON DELETE CASCADE,
    material_id BLOB PRIMARY KEY NOT NULL,
    original_id BLOB UNIQUE NOT NULL,
    body INTEGER NOT NULL,
    filename TEXT NOT NULL,
    acquisition TEXT NOT NULL,
    source TEXT,
    version TEXT,
    version_evidence TEXT NOT NULL,
    is_pdf INTEGER NOT NULL,
    device INTEGER NOT NULL,
    inode INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS paper_materials ON materials(paper_id);
CREATE UNIQUE INDEX IF NOT EXISTS single_body ON materials(paper_id) WHERE body=1;
";

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Body,
    Supplement,
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AcquisitionMethod {
    Import,
    Download,
}

impl ToSql for AcquisitionMethod {
    fn to_sql(&self, dest: Assign<'_>) -> rusqlite::Result<()> {
        match self {
            Self::Import => "import",
            Self::Download => "download",
        }
        .to_sql(dest)
    }
}

impl FromSql for AcquisitionMethod {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "import" => Ok(Self::Import),
            "download" => Ok(Self::Download),
            _ => Err(FromSqlError::Other("未知原件获取方式".into())),
        }
    }
}

struct OriginalMetadata {
    filename: String,
    version: Option<String>,
    version_evidence: Option<BodyEvidence>,
    is_pdf: bool,
    acquisition: AcquisitionMethod,
    source: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Import {
    pub target: Target,
    pub file: PathBuf,
    pub version: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Materials {
    pub paper_id: Uuid,
    pub has_note: bool,
    pub items: Vec<Material>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Material {
    pub paper_id: Uuid,
    pub material_id: Uuid,
    pub original_id: Uuid,
    pub kind: Kind,
    pub filename: String,
    pub version: Option<String>,
    pub version_evidence: Option<BodyEvidence>,
    pub is_pdf: bool,
    pub acquisition: AcquisitionMethod,
    pub source: Option<String>,
    pub availability: Availability,
    pub path: Option<PathBuf>,
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Available,
    Missing,
    Inaccessible,
    Changed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    device: i64,
    inode: i64,
}

impl Identity {
    fn of(metadata: &fs::Metadata) -> Self {
        Self {
            device: metadata.dev() as i64,
            inode: metadata.ino() as i64,
        }
    }
    fn check(self, path: &Path) -> Availability {
        match File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW_ANY)
            .open(path)
            .and_then(|f| f.metadata())
        {
            Ok(m) if m.is_file() && self == Self::of(&m) => Availability::Available,
            Ok(_) => Availability::Changed,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Availability::Missing,
            Err(e) if e.raw_os_error() == Some(libc::ELOOP) => Availability::Changed,
            Err(_) => Availability::Inaccessible,
        }
    }
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
pub struct Original {
    pub paper_id: Uuid,
    pub material_id: Uuid,
    pub original_id: Uuid,
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    New { paper_id: Uuid, kind: Kind },
    Replace(Original),
    Repair(Original),
}

impl Target {
    pub fn paper_id(self) -> Uuid {
        match self {
            Self::New { paper_id, .. } => paper_id,
            Self::Replace(item) | Self::Repair(item) => item.paper_id,
        }
    }
}

pub enum Access {
    Open,
    Locate,
}

impl Material {
    fn observe(&mut self, directory: &Path, identity: Identity) {
        let path = directory
            .join(self.original_id.to_string())
            .join(&self.filename);
        self.availability = identity.check(&path);
        self.path = (self.availability == Availability::Available).then_some(path);
    }
}

impl Library {
    fn documents(&self, paper_id: Uuid) -> Result<PathBuf> {
        // Resolve the Library root itself (e.g. /tmp on macOS). Never follow
        // symlinks below it when accessing managed directories and originals.
        let app = self.path.parent().unwrap();
        Ok(app
            .canonicalize()
            .map_err(|e| Error::io(app, e))?
            .join("Documents")
            .join(paper_id.to_string()))
    }

    pub fn materials(&self, paper_id: Uuid) -> Result<Materials> {
        let db = self.reader()?.ok_or_else(|| self.missing_paper(paper_id))?;
        let tx = db.unchecked_transaction().map_err(|e| self.problem(e))?;
        let has_note = tx
            .query_row(
                "SELECT note<>'' FROM papers WHERE paper_id=?1",
                [paper_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| self.problem(e))?
            .ok_or_else(|| self.missing_paper(paper_id))?;
        let items = self
            .originals(&tx, paper_id)?
            .into_iter()
            .map(|(item, _)| item)
            .collect();
        Ok(Materials {
            paper_id,
            has_note,
            items,
        })
    }

    pub(super) fn originals(
        &self,
        db: &Connection,
        paper_id: Uuid,
    ) -> Result<Vec<(Material, Identity)>> {
        self.selected_originals(db, paper_id, None)
    }

    fn selected_originals(
        &self,
        db: &Connection,
        paper_id: Uuid,
        material_id: Option<Uuid>,
    ) -> Result<Vec<(Material, Identity)>> {
        let dir = self.documents(paper_id)?;
        let mut query = db
            .prepare(
                "SELECT material_id, original_id, body, filename, version, is_pdf, device, inode, acquisition, source, version_evidence
             FROM materials WHERE paper_id=?1 AND (?2 IS NULL OR material_id=?2) ORDER BY body DESC, rowid",
            )
            .map_err(|e| self.problem(e))?;
        query
            .query_map(params![paper_id, material_id], |row| {
                let identity = Identity {
                    device: row.get(6)?,
                    inode: row.get(7)?,
                };
                let mut item = Material {
                    paper_id,
                    material_id: row.get(0)?,
                    original_id: row.get(1)?,
                    kind: if row.get(2)? {
                        Kind::Body
                    } else {
                        Kind::Supplement
                    },
                    filename: row.get(3)?,
                    version: row.get(4)?,
                    version_evidence: super::search::decode(row, 10)?,
                    is_pdf: row.get(5)?,
                    acquisition: row.get(8)?,
                    source: row.get(9)?,
                    availability: Availability::Missing,
                    path: None,
                };
                item.observe(&dir, identity);
                Ok((item, identity))
            })
            .and_then(|rows| rows.collect())
            .map_err(|e| self.problem(e))
    }

    fn current_original(&self, db: &Connection, target: Original) -> Result<(Material, Identity)> {
        let observed = self
            .selected_originals(db, target.paper_id, Some(target.material_id))?
            .pop()
            .filter(|(item, _)| item.original_id == target.original_id)
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::StaleOriginal,
                    "材料或原件已变化，请重新核对 material list",
                    &self.path,
                )
                .because(target.original_id)
            })?;
        let (kind, reason) = match observed.0.availability {
            Availability::Available | Availability::Missing => return Ok(observed),
            Availability::Changed => (
                ErrorKind::OriginalChanged,
                "原件路径处的文件已被替换，保留现场",
            ),
            Availability::Inaccessible => {
                (ErrorKind::OriginalInaccessible, "原件无法访问，保留现场")
            }
        };
        Err(Error::new(kind, reason, &self.path).because(target.original_id))
    }

    pub fn access_original(&self, target: Original, action: Access) -> Result<Material> {
        let db = self
            .reader()?
            .ok_or_else(|| self.missing_paper(target.paper_id))?;
        let (item, _) = self.current_original(&db, target)?;
        let path = item.path.as_ref().ok_or_else(|| {
            Error::new(
                ErrorKind::OriginalMissing,
                "原件已缺失，可用 material repair 修复",
                &self.path,
            )
            .because(target.original_id)
        })?;
        let mut command = std::process::Command::new("/usr/bin/open");
        if matches!(action, Access::Locate) {
            command.arg("-R");
        }
        let failure = Error::new(
            ErrorKind::OriginalOpenFailed,
            "macOS 无法打开或定位原件",
            path,
        );
        match command.arg(path).output() {
            Ok(result) if result.status.success() => Ok(item),
            Ok(result) => Err(failure.because(String::from_utf8_lossy(&result.stderr).trim())),
            Err(error) => Err(failure.because(error)),
        }
    }

    pub fn remove_material(&self, target: Original) -> Result<Report<Original>> {
        let mut db = self
            .open_existing(OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_paper(target.paper_id))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let (item, identity) = self.current_original(&tx, target)?;
        self.check_idle(&tx, item.paper_id, item.material_id, item.kind)?;
        tx.execute(
            "DELETE FROM materials WHERE material_id=?1",
            [target.material_id],
        )
        .map_err(|e| self.problem(e))?;
        tx.execute(
            "UPDATE papers SET revision=?1 WHERE paper_id=?2",
            params![Uuid::new_v4(), target.paper_id],
        )
        .map_err(|e| self.problem(e))?;
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(Report {
            value: target,
            warnings: identity.retire(item).err().into_iter().collect(),
        })
    }

    fn check_target(
        &self,
        db: &Connection,
        target: Target,
    ) -> Result<(Kind, Option<(Material, Identity)>)> {
        let (paper_id, kind) = match target {
            Target::New { paper_id, kind } => (paper_id, kind),
            Target::Replace(original) | Target::Repair(original) => {
                let observed = self.current_original(db, original)?;
                if matches!(target, Target::Repair(_)) {
                    if observed.0.availability != Availability::Missing {
                        return Err(Error::new(
                            ErrorKind::OriginalPresent,
                            "原件仍可用，修复仅适用于确认缺失的原件",
                            &self.path,
                        )
                        .because(original.original_id));
                    }
                } else if observed.0.availability == Availability::Missing {
                    return Err(Error::new(
                        ErrorKind::OriginalMissing,
                        "原件已缺失，请使用 material repair",
                        &self.path,
                    )
                    .because(original.original_id));
                }
                return Ok((observed.0.kind, Some(observed)));
            }
        };
        let occupied = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM materials WHERE paper_id=?1 AND body=1)
             FROM papers WHERE paper_id=?1",
                [paper_id],
                |r| r.get::<_, bool>(0),
            )
            .optional()
            .map_err(|e| self.problem(e))?
            .ok_or_else(|| self.missing_paper(paper_id))?;
        if kind == Kind::Body && occupied {
            return Err(Error::new(
                ErrorKind::BodyExists,
                "已有正文，普通导入不能替换原件",
                &self.path,
            )
            .because(paper_id));
        }
        Ok((kind, None))
    }

    /// Copy a local original under the execution service's ownership. Progress
    /// reports bytes written and the initial source size, before publication.
    fn copy_import(
        &self,
        db: &mut Connection,
        task: &mut Acquisition,
        request: Import,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<Report<Material>> {
        let Import { file, version, .. } = request;

        let paper_id = task.paper_id;
        let kind = task.kind;
        let failure =
            |e| Error::new(ErrorKind::MaterialCopyFailed, "无法复制本地普通文件", &file).because(e);
        let mut input = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(&file)
            .map_err(failure)?;
        let metadata = input.metadata().map_err(failure)?;
        if !metadata.is_file() {
            return Err(Error::new(
                ErrorKind::MaterialCopyFailed,
                "导入源必须是普通文件",
                &file,
            ));
        }
        let mut prefix = [0u8; 5];
        let count = io::copy(&mut (&mut input).take(5), &mut &mut prefix[..]).map_err(failure)?;
        if kind == Kind::Body && &prefix != b"%PDF-" {
            return Err(Error::new(
                ErrorKind::InvalidBody,
                "正文必须以 %PDF- 开头",
                &file,
            ));
        }
        let filename = file
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| Error::new(ErrorKind::Io, "缺少文件名", &file))?
            .to_owned();
        let output = self.private_output(paper_id)?;
        let (mut writer, identity) = output.create().map_err(failure)?;
        let mut last = None;
        let copied = copy_file(
            input,
            &mut writer,
            &prefix[..count as usize],
            metadata.len(),
            |written, total| {
                task.bytes = written;
                task.total = Some(total);
                let checkpoint = written == total
                    || last.is_none_or(|t: std::time::Instant| t.elapsed().as_millis() >= 50);
                if checkpoint {
                    self.save_acquisition(db, task)
                        .map_err(|e| io::Error::other(e.message))?;
                    last = Some(std::time::Instant::now());
                }
                progress(written, total);
                if checkpoint && written < total {
                    return self
                        .cancel_requested(db, task.acquisition_id)
                        .map(|cancel| !cancel)
                        .map_err(|e| io::Error::other(e.message));
                }
                Ok(true)
            },
        );
        task.transfer = match copied {
            Ok(true) => Transfer::Completed,
            Ok(false) => Transfer::Cancelled,
            Err(_) => Transfer::Failed,
        };
        let closed = close_writer(writer);
        task.writer_closed = closed.is_ok();
        if let Err(error) = closed.and(copied) {
            return Err(cleanup_error(failure(error), output.clean(identity)));
        }
        if task.transfer == Transfer::Cancelled {
            return Err(cleanup_error(
                Error::new(ErrorKind::MaterialCancelled, "材料获取已取消", &file),
                output.clean(identity),
            ));
        }
        let metadata = OriginalMetadata {
            filename,
            version,
            version_evidence: None,
            is_pdf: &prefix == b"%PDF-",
            acquisition: AcquisitionMethod::Import,
            source: None,
        };
        self.publish_original(db, task, output, identity, metadata)
    }

    fn publish_original(
        &self,
        db: &mut Connection,
        task: &mut Acquisition,
        output: PrivateOutput,
        identity: Identity,
        metadata: OriginalMetadata,
    ) -> Result<Report<Material>> {
        if let Err(error) = self.save_acquisition(db, task) {
            return Err(cleanup_error(error, output.clean(identity)));
        }
        let mut item = Material {
            paper_id: task.paper_id,
            material_id: task.material_id,
            original_id: output.id,
            kind: task.kind,
            filename: metadata.filename,
            version: metadata.version,
            version_evidence: metadata.version_evidence,
            is_pdf: metadata.is_pdf,
            acquisition: metadata.acquisition,
            source: metadata.source,
            availability: Availability::Missing,
            path: None,
        };
        let dir = output.path.parent().unwrap().parent().unwrap();
        let path = dir.join(output.id.to_string()).join(&item.filename);
        if let Err(e) = identity.publish(&output, &path) {
            let error =
                Error::new(ErrorKind::MaterialPublicationFailed, "无法发布原件", &path).because(e);
            return Err(cleanup_error(error, output.clean(identity)));
        }
        let result = self.associate(db, task, &output.paper, &mut item, identity);
        let cleanup = output.clean(identity);
        let previous = match result {
            Ok(previous) => previous,
            Err(error) => {
                return Err(cleanup_error(
                    cleanup_error(error, cleanup),
                    identity.remove(&path),
                ));
            }
        };
        let mut warnings: Vec<_> = cleanup.err().into_iter().collect();
        if let Some((old, old_identity)) = previous {
            warnings.extend(old_identity.retire(old).err());
        }
        Ok(Report {
            value: item,
            warnings,
        })
    }

    fn associate(
        &self,
        db: &mut Connection,
        task: &mut Acquisition,
        owner: &File,
        item: &mut Material,
        identity: Identity,
    ) -> Result<Option<(Material, Identity)>> {
        let paper_id = task.paper_id;
        let dir = self.documents(paper_id)?;
        let failure = |e| {
            Error::new(
                ErrorKind::MaterialAssociationFailed,
                "无法提交原件关联",
                &self.path,
            )
            .because(e)
        };
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(failure)?;
        let (_, previous) = self.check_target(&tx, task.target)?;
        if task.article.is_some() && !self.check_article(&tx, task)?.agrees(&task.observed) {
            return Err(Error::new(
                ErrorKind::MaterialAssociationFailed,
                "正文响应与目标出版记录不符",
                &self.path,
            ));
        }
        let current = open_directory(&dir)
            .and_then(|d| d.metadata())
            .map_err(|e| Error::io(&dir, e))?;
        if Identity::of(&current)
            != Identity::of(&owner.metadata().map_err(|e| Error::io(&dir, e))?)
        {
            return Err(Error::new(
                ErrorKind::MaterialAssociationFailed,
                "原件目录已改变",
                &dir,
            ));
        }
        item.observe(&dir, identity);
        if item.path.is_none() {
            return Err(Error::new(
                ErrorKind::MaterialAssociationFailed,
                "无法核实已发布的原件",
                &dir,
            ));
        }
        tx.execute(
            "UPDATE papers SET revision=?1 WHERE paper_id=?2",
            params![Uuid::new_v4(), paper_id],
        )
        .map_err(failure)?;
        let changed = tx
            .execute(
                if previous.is_some() {
                    "UPDATE materials SET original_id=?3, filename=?5, version=?6, is_pdf=?7,
                 device=?8, inode=?9, acquisition=?10, source=?11,version_evidence=?12 WHERE paper_id=?1 AND material_id=?2 AND body=?4"
                } else {
                    "INSERT INTO materials (paper_id, material_id, original_id, body, filename,
                                        version, is_pdf, device, inode, acquisition, source, version_evidence)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)"
                },
                params![
                    task.paper_id,
                    task.material_id,
                    item.original_id,
                    task.kind == Kind::Body,
                    item.filename,
                    item.version,
                    item.is_pdf,
                    identity.device,
                    identity.inode,
                    item.acquisition,
                    item.source,super::search::encode(&item.version_evidence).map_err(failure)?
                ],
            )
            .map_err(failure)?;
        if changed != 1 {
            return Err(Error::new(
                ErrorKind::MaterialAssociationFailed,
                "材料目标已变化",
                &dir,
            ));
        }
        task.state = State::Succeeded;
        task.material = Some(item.clone());
        self.save_acquisition(&tx, task)?;
        tx.commit().map_err(failure)?;
        Ok(previous)
    }
}

fn ensure_directory(path: &Path) -> Result<File> {
    if let Err(e) = fs::DirBuilder::new().mode(0o700).create(path)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(Error::io(path, e));
    }
    open_directory(path).map_err(|e| Error::io(path, e))
}

fn open_directory(path: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY)
        .open(path)
}

impl Identity {
    fn publish(self, output: &PrivateOutput, path: &Path) -> io::Result<()> {
        use std::{ffi::CString, os::fd::AsRawFd};
        let part = &output.path;
        let parent = part.parent().unwrap();
        let paper = parent.parent().unwrap();
        if Identity::of(&open_directory(paper)?.metadata()?)
            != Identity::of(&output.paper.metadata()?)
            || Identity::of(&open_directory(parent)?.metadata()?)
                != Identity::of(&output.staging.metadata()?)
            || self.check(part) != Availability::Available
        {
            return Err(io::Error::other("临时文件或原件目录发生变化"));
        }
        let directory = path.parent().unwrap();
        fs::DirBuilder::new().mode(0o700).create(directory)?;
        let target = open_directory(directory)?;
        let from = CString::new(part.file_name().unwrap().as_encoded_bytes())?;
        let to = CString::new(path.file_name().unwrap().as_encoded_bytes())?;
        // SAFETY: both descriptors remain open and the NUL-terminated names
        // are relative to those pinned directories. No overwrite.
        if unsafe {
            libc::linkat(
                output.staging.as_raw_fd(),
                from.as_ptr(),
                target.as_raw_fd(),
                to.as_ptr(),
                0,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    // Move to a fresh name before unlinking. If another object arrived after
    // the initial observation, restore that entry without overwriting anything.
    fn remove(self, path: &Path) -> Result<()> {
        use std::{
            ffi::CString,
            os::fd::{AsRawFd, FromRawFd},
        };
        let failure = |e| {
            Error::new(
                ErrorKind::MaterialCleanupFailed,
                "未能安全清理原件或临时输出",
                path,
            )
            .because(e)
        };
        match self.check(path) {
            Availability::Missing => return Ok(()),
            Availability::Available => {}
            _ => {
                return Err(failure(io::Error::other(
                    "文件身份已改变或无法核实，保留现场",
                )));
            }
        }
        let dir = open_directory(path.parent().unwrap()).map_err(failure)?;
        let fd = dir.as_raw_fd();
        let name = CString::new(path.file_name().unwrap().as_encoded_bytes()).unwrap();
        let trash = CString::new(format!(".retire-{}", Uuid::new_v4())).unwrap();
        let rename = |from: &CString, to: &CString| {
            // SAFETY: both names are NUL-terminated components of the open directory.
            if unsafe { libc::renameatx_np(fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_EXCL) }
                == 0
            {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        };
        rename(&name, &trash).map_err(failure)?;
        // SAFETY: the directory is pinned, and the returned descriptor is owned here.
        let moved = unsafe {
            libc::openat(
                fd,
                trash.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            )
        };
        if moved >= 0 {
            // SAFETY: openat succeeded and no other owner holds this descriptor.
            let pinned = unsafe { File::from_raw_fd(moved) };
            if pinned
                .metadata()
                .is_ok_and(|m| m.is_file() && Self::of(&m) == self)
            {
                // SAFETY: trash is the private name in the same pinned directory.
                if unsafe { libc::unlinkat(fd, trash.as_ptr(), 0) } == 0 {
                    return Ok(());
                }
            }
        }
        if let Err(e) = rename(&trash, &name) {
            return Err(Error::new(
                ErrorKind::MaterialCleanupFailed,
                "清理失败且无法原位恢复，已保留文件",
                &path.with_file_name(trash.to_str().unwrap()),
            )
            .because(e));
        }
        Err(failure(io::Error::other(
            "清理时无法核实或移除原件，已恢复原路径",
        )))
    }

    pub(super) fn retire(self, item: Material) -> Result<()> {
        match item.path {
            Some(path) => self.remove(&path),
            None if item.availability == Availability::Missing => Ok(()),
            None => Err(Error::new(
                ErrorKind::MaterialCleanupFailed,
                "原件已改变或无法访问，保留现场",
                Path::new(&item.filename),
            )
            .because(item.original_id)),
        }
    }
}

fn copy_file(
    mut input: File,
    writer: &mut File,
    prefix: &[u8],
    total: u64,
    mut progress: impl FnMut(u64, u64) -> io::Result<bool>,
) -> io::Result<bool> {
    use std::io::Write;
    writer.write_all(prefix)?;
    let mut written = prefix.len() as u64;
    if !progress(written, total)? {
        return Ok(false);
    }
    let mut buffer = [0; 64 * 1024];
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buffer[..n])?;
        written += n as u64;
        if !progress(written, total)? {
            return Ok(false);
        }
    }
    if written != total {
        return Err(io::Error::other("复制期间源文件长度发生变化"));
    }
    writer.sync_all()?;
    Ok(true)
}

pub fn close_writer(writer: File) -> io::Result<()> {
    use std::os::fd::IntoRawFd;
    // SAFETY: into_raw_fd transfers sole ownership. Do not retry a failed close.
    if unsafe { libc::close(writer.into_raw_fd()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn cleanup_error(mut error: Error, cleanup: Result<()>) -> Error {
    if let Err(warning) = cleanup {
        error.message.push_str(&format!(
            "。{}，请检查 {}",
            warning.message,
            warning.path.unwrap().display()
        ));
    }
    error
}
