mod files;
mod ipc;
mod logs;
mod program;
mod runtime;
mod snapshot;
mod store;

use crate::{Error, ErrorKind, Project, Report, Result, Worktree};
use serde::{Deserialize, Serialize};
use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    time::SystemTime,
};
use tokio::signal::unix::{Signal, SignalKind, signal};

pub use files::{Association, Current, FilePlan, ManagedCopy, Phase, attach};
#[cfg(feature = "test-support")]
pub(crate) use ipc::serve_inner;
pub(crate) use ipc::verify;
pub use ipc::{
    RegistryAction, SERVICE_MODE, acquire_body, cancel_completion, cancel_search, complete,
    deliver_completion, discover, discover_until, lookup_sources, search, search_with_progress,
    serve, source_registry, submit_body, submit_material, submit_supplement, wait_completion,
    wait_completion_with_progress, wait_material, wait_material_with_progress, wait_search,
    wait_search_with_progress,
};
pub use logs::{LogStatus, LogStream, Logs, read_log};
pub use snapshot::{Snapshot, snapshot};
pub use uuid::Uuid as RunId;

#[derive(Serialize, Deserialize)]
struct Submission {
    run_id: RunId,
    directory: PathBuf,
    program: String,
    args: Vec<String>,
    snapshot: bool,
    file_plan: FilePlan,
    wait_for_exit: bool,
    environment: Vec<(OsString, OsString)>,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub enum Receipt {
    Existing(Box<Status>),
    Started { run_id: String },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Preparing,
    Starting,
    StartUnknown,
    StartFailed,
    Running,
    ExitUnknown,
    Settling,
    Unsettled,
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
    #[serde(default)]
    pub stop_requests: Vec<StopRequest>,
}

impl Status {
    fn active(&self) -> bool {
        matches!(
            self.state,
            State::Preparing | State::Starting | State::Running | State::Settling
        )
    }

    fn interrupted(&mut self, owner_gone: bool) {
        self.state = match self.state {
            State::Preparing if owner_gone => {
                self.error = Some(Error {
                    kind: ErrorKind::Runtime,
                    message: "执行服务在准备期间中断，程序未启动".into(),
                    path: None,
                    cause: None,
                    run_id: Some(self.run_id.clone()),
                    completion_id: None,
                    search_id: None,
                });
                State::StartFailed
            }
            State::Preparing | State::Starting => State::StartUnknown,
            State::Running => State::ExitUnknown,
            State::Settling => State::Unsettled,
            _ => return,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct StopRequest {
    pub signal: i32,
    pub accepted_at_ms: u64,
}

#[derive(Serialize, Deserialize)]
pub struct StopReceipt {
    pub run_id: String,
    pub signal: i32,
    pub accepted: bool,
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
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub logs: Option<Logs>,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub file_plan: FilePlan,
    pub files: Vec<Association>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Snapshot>,
}

#[derive(Serialize, Deserialize)]
pub struct RunWorkspace {
    pub project: Project,
    pub worktree: Worktree,
    pub has_uncommitted_changes: bool,
    pub has_untracked_files: bool,
    pub git_common_dir: PathBuf,
    pub head_matches_disk: Option<bool>,
    pub head_available: Option<bool>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[tokio::main(flavor = "current_thread")]
pub async fn start(
    directory: &Path,
    program: String,
    args: Vec<String>,
    run_id: Option<RunId>,
    snapshot: bool,
    file_plan: FilePlan,
    wait_for_exit: bool,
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
        snapshot,
        file_plan,
        wait_for_exit,
        environment: env::vars_os().collect(),
    };
    let mut interrupt = signal(SignalKind::interrupt()).map_err(|e| Error::io(directory, e))?;
    let (mut report, socket) = ipc::submit(request, &mut interrupt)
        .await
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::Interrupted {
                return Error::new(
                    ErrorKind::RunInterrupted,
                    "已中断提交，取消请求仅适用于未完成的启动准备，请按 Run ID 核实",
                    directory,
                );
            }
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
        })?;
    if wait_for_exit {
        let started = matches!(report.value, Receipt::Started { .. });
        let completed = if started {
            wait_for(run_id, &mut interrupt, Some(socket)).await
        } else {
            wait_stored(&run_id.to_string(), &mut interrupt).await
        }
        .map_err(|mut err| {
            err.run_id = Some(run_id.to_string());
            if started {
                err.message = format!("程序已启动，{}", err.message);
            }
            err
        })?;
        report.value = runtime::existing(completed.value)?.value;
        report.warnings.extend(completed.warnings);
    }
    Ok(report)
}

#[tokio::main(flavor = "current_thread")]
pub async fn wait(id: &str) -> Result<Report<Status>> {
    let mut interrupt =
        signal(SignalKind::interrupt()).map_err(|e| Error::io(Path::new("."), e))?;
    wait_stored(id, &mut interrupt).await
}

fn stored_outcome(record: RunResult) -> Report<Status> {
    let warnings = record
        .files
        .iter()
        .filter(|file| matches!(file.phase, Phase::After))
        .filter_map(|file| file.warning(&record.status.run_id))
        .collect();
    Report {
        value: record.status,
        warnings,
    }
}

async fn wait_stored(id: &str, interrupt: &mut Signal) -> Result<Report<Status>> {
    let (id, record) = store::read_identified(id)?;
    if matches!(record.status.state, State::Finished | State::StartFailed) {
        return Ok(stored_outcome(record));
    }
    wait_for(id, interrupt, None).await
}

async fn wait_for(
    run_id: RunId,
    interrupt: &mut Signal,
    submission: Option<tokio::net::UnixStream>,
) -> Result<Report<Status>> {
    tokio::select! {
        outcome = ipc::wait(run_id, submission) => {
            if let Ok(Some(report)) = outcome {
                return Ok(report);
            }
        },
        _ = interrupt.recv() => return Err(Error {
            kind: ErrorKind::RunInterrupted,
            message: "已中断本次等待，未请求停止程序".into(),
            path: None,
            cause: None,
            run_id: Some(run_id.to_string()),
            completion_id: None,
            search_id: None,
        })
    };
    let mut latest = stored_outcome(store::read(&run_id.to_string())?);
    latest.value.interrupted(false);
    Ok(latest)
}

pub fn stop(id: &str, force: bool) -> Result<Report<StopReceipt>> {
    let (id, record) = store::read_identified(id)?;
    let current = record.status;
    let mut reply = Report {
        value: StopReceipt {
            run_id: current.run_id,
            signal: runtime::stop_signal(force),
            accepted: false,
        },
        warnings: vec![],
    };
    if matches!(current.state, State::Running) {
        let accepted = ipc::stop(id, force).map_err(|err| Error {
            kind: ErrorKind::Runtime,
            message: "无法确认停止请求，请按 Run ID 核实".into(),
            path: None,
            cause: Some(err.to_string()),
            run_id: Some(id.to_string()),
            completion_id: None,
            search_id: None,
        })??;
        reply.value.accepted = accepted.value;
        reply.warnings = accepted.warnings;
    }
    Ok(reply)
}

pub fn result(id: &str, verify: bool) -> Result<Report<RunResult>> {
    let mut value = store::read(id)?;
    let mut warnings = vec![];
    match store::supplements(&value.status.run_id) {
        Ok(files) => value.files.extend(files),
        Err(mut err) => {
            err.message = "无法读取补充的文件关联".into();
            err.run_id = Some(value.status.run_id.clone());
            warnings.push(err);
        }
    }
    value.logs = Some(Logs {
        stdout: logs::inspect(&value.stdout),
        stderr: logs::inspect(&value.stderr),
    });
    value.inspect_snapshot();
    value.inspect_files(verify, &mut warnings);
    Ok(Report { value, warnings })
}

#[derive(Serialize)]
pub struct RunSummary {
    #[serde(flatten)]
    pub status: Status,
    pub directory: PathBuf,
    pub program: PathBuf,
    #[serde(flatten)]
    pub workspace: Option<RunWorkspace>,
}

pub fn list() -> Result<Report<Vec<RunSummary>>> {
    Ok(Report {
        value: store::list()?,
        warnings: vec![],
    })
}

pub fn status(id: &str) -> Result<Report<Status>> {
    Ok(Report {
        value: store::read(id)?.status,
        warnings: vec![],
    })
}

#[tokio::main(flavor = "current_thread")]
pub async fn screen(
    session: uuid::Uuid,
    decision: crate::library::search::Decision,
    requested: &[uuid::Uuid],
) -> crate::library::search::ScreeningResult {
    crate::library::Library::local()
        .map_err(|error| {
            Box::new(crate::library::search::ScreeningFailure {
                error,
                session_id: session,
                failed_id: None,
                settled: vec![],
                warnings: vec![],
            })
        })?
        .screen(session, decision, requested)
        .await
}
