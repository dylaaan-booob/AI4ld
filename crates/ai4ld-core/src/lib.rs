pub mod access;
pub mod browser;
mod config;
mod create;
mod git;
mod index;
pub mod library;
mod local_ipc;
pub mod provider;
mod register;
pub mod registry;
#[doc(hidden)]
pub mod review;
pub mod run;
mod storage;
mod workspace;
mod worktree_create;

pub use config::*;
pub use create::*;
pub use index::list_projects;
pub use register::*;
pub use storage::app_dir;
pub use workspace::*;
pub use worktree_create::*;

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    pub path: Option<PathBuf>,
    pub cause: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_id: Option<Box<uuid::Uuid>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_id: Option<Box<uuid::Uuid>>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Config,
    AccessConflict,
    ResearchDirInRepository,
    ResearchDirRegistration,
    InvalidDirectory,
    InvalidProjectName,
    InvalidDirectoryName,
    PathAlreadyExists,
    UserInterventionRequired,
    IndexReadFailed,
    IndexUpdateFailed,
    LibraryStore,
    InvalidRegistry,
    RegistryAccess,
    RegistryChanged,
    UnsupportedRegistryFormat,
    MaterialCancelled,
    AcquisitionInterrupted,
    AcquisitionNotFound,
    MaterialCopyFailed,
    InvalidSupplementTarget,
    MaterialDownloadFailed,
    InvalidBody,
    NoBodySource,
    BodyExists,
    MaterialBusy,
    OriginalPresent,
    OriginalOpenFailed,
    OriginalMissing,
    OriginalInaccessible,
    OriginalChanged,
    StaleOriginal,
    MaterialCleanupFailed,
    MaterialPublicationFailed,
    MaterialAssociationFailed,
    PaperNotFound,
    SearchSessionNotFound,
    SearchInterrupted,
    SearchFailed,
    SearchNotFound,
    CompletionNotFound,
    CompletionInterrupted,
    InvalidQuery,
    InvalidNoteBase,
    UnresolvedNoteConflict,
    NoteMergeFailed,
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
    RunNotFound,
    RunInterrupted,
    RunStore,
    RunLogMissing,
    RunLogUnreadable,
    RunFile,
    RunSnapshot,
    Runtime,
    ProgramStart,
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
            run_id: None,
            completion_id: None,
            search_id: None,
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

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
