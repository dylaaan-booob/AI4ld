mod config;
mod create;
mod git;
mod index;
mod register;
mod storage;
mod workspace;
mod worktree_create;

pub use config::*;
pub use create::*;
pub use index::list_projects;
pub use register::*;
pub use workspace::*;
pub use worktree_create::*;

use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    pub path: Option<PathBuf>,
    pub cause: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Config,
    ResearchDirInRepository,
    ResearchDirRegistration,
    InvalidDirectory,
    InvalidProjectName,
    InvalidDirectoryName,
    PathAlreadyExists,
    UserInterventionRequired,
    IndexReadFailed,
    IndexUpdateFailed,
    InvalidBranchName,
    BranchAlreadyExists,
    InvalidStartPoint,
    InvalidWorktreeRoot,
    WorktreeUnavailable,
    WorkspaceNoteConflict,
    WorkspaceNoteIgnored,
    WorkspaceNoteCommitFailed,
    NotARepository,
    NotAWorktree,
    UnsupportedRepositoryLayout,
    NestedRepository,
    ProjectNotRegistered,
    ProjectUnavailable,
    Git,
    Io,
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>, path: &Path) -> Self {
        Self {
            kind,
            message: message.into(),
            path: Some(path.to_owned()),
            cause: None,
        }
    }

    pub fn because(mut self, cause: impl ToString) -> Self {
        self.cause = Some(cause.to_string());
        self
    }

    pub fn io(path: &Path, cause: std::io::Error) -> Self {
        Self::new(ErrorKind::Io, "文件系统操作失败", path).because(cause)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub struct Report<T> {
    pub value: T,
    pub warnings: Vec<Error>,
}

impl<T> Report<T> {
    pub(crate) fn discovered(value: T, common: &Path, mut warnings: Vec<Error>) -> Self {
        if let Err(err) = index::record(common) {
            warnings.push(
                Error::new(ErrorKind::IndexUpdateFailed, "未能收录科研项目", common).because(err),
            )
        }
        Self { value, warnings }
    }
}
