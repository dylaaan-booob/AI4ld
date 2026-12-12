mod ipc;
mod runtime;
mod store;

use crate::{Error, ErrorKind, Project, Report, Result, Worktree};
use serde::{Deserialize, Serialize};
use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub use ipc::{SERVICE_MODE, serve};
pub use uuid::Uuid as RunId;

#[derive(Serialize, Deserialize)]
struct Submission {
    run_id: RunId,
    directory: PathBuf,
    program: String,
    args: Vec<String>,
    environment: Vec<(OsString, OsString)>,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub enum Receipt {
    Existing(Status),
    Started { run_id: String },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Preparing,
    StartFailed,
    Running,
    Finished,
}

#[derive(Serialize, Deserialize)]
pub struct Status {
    pub run_id: String,
    pub state: State,
    pub created_at_ms: u64,
    pub started_at_ms: Option<u64>,
    pub exited_at_ms: Option<u64>,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub error: Option<Error>,
}

#[derive(Serialize, Deserialize)]
pub struct RunResult {
    #[serde(flatten)]
    pub status: Status,
    pub directory: PathBuf,
    #[serde(flatten)]
    pub workspace: Option<RunWorkspace>,
    pub stdout: PathBuf,
    pub stderr: PathBuf,
    pub program: PathBuf,
    pub args: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub struct RunWorkspace {
    pub project: Project,
    pub worktree: Worktree,
    pub has_uncommitted_changes: bool,
    pub has_untracked_files: bool,
    pub git_common_dir: PathBuf,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn start(
    directory: &Path,
    program: String,
    args: Vec<String>,
    run_id: Option<RunId>,
) -> Result<Report<Receipt>> {
    let run_id = run_id.unwrap_or_else(RunId::new_v4);
    let location = env::current_dir()
        .map_err(|e| Error::io(directory, e))?
        .join(directory);
    let request = Submission {
        run_id,
        directory: location,
        program,
        args,
        environment: env::vars_os().collect(),
    };
    ipc::submit(request)
        .map_err(|e| {
            Error::new(
                ErrorKind::Runtime,
                "无法确认启动，请按 Run ID 核实",
                directory,
            )
            .because(e)
        })
        .and_then(|reply| reply)
        .map_err(|mut e| {
            e.run_id = Some(run_id.to_string());
            e
        })
}

pub fn result(id: &str) -> Result<Report<RunResult>> {
    Ok(Report {
        value: store::read(id)?,
        warnings: vec![],
    })
}

pub fn status(id: &str) -> Result<Report<Status>> {
    Ok(Report {
        value: store::read(id)?.status,
        warnings: vec![],
    })
}
