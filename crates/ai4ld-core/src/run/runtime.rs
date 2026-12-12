use super::{Phase, Receipt, RunResult, RunWorkspace, State, Status, Submission, now_ms, store};
use crate::{Error, ErrorKind, Report, Repository, Result, Worktree, git, resolve_directory};
use std::{os::unix::process::ExitStatusExt, process::Stdio};
use tokio::process::{Child, Command};

pub(super) struct Running {
    child: Child,
    record: RunResult,
}

fn initial_record(request: &Submission) -> Result<RunResult> {
    let logs = store::root()?.join(request.run_id.to_string());
    Ok(RunResult {
        stdout: logs.join("stdout"),
        stderr: logs.join("stderr"),
        status: Status {
            run_id: request.run_id.to_string(),
            state: State::Preparing,
            created_at_ms: now_ms(),
            started_at_ms: None,
            exited_at_ms: None,
            exit_code: None,
            signal: None,
            error: None,
        },
        program: request.program.clone().into(),
        args: request.args.clone(),
        file_plan: request.file_plan.clone(),
        files: vec![],
        directory: request.directory.clone(),
        workspace: None,
        snapshot: None,
    })
}

fn prepare(request: &Submission, record: &mut RunResult) -> Result<Report<()>> {
    let directory = resolve_directory(&request.directory)?;
    let repo = Repository::discover(&directory)?;
    let project = repo.project()?;
    let worktree = Worktree::read(repo.root)?;
    // Disable rename pairing so every NUL-separated entry has a status prefix.
    let changes = git::run(
        &worktree.path,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=normal",
            "--no-renames",
        ],
    )?;
    if !changes.status.success() {
        return Err(git::failure(&worktree.path, &changes));
    }
    record.program = directory.join(&request.program);
    record.directory = directory;
    record.workspace = Some(RunWorkspace {
        has_uncommitted_changes: !changes.stdout.is_empty(),
        has_untracked_files: changes
            .stdout
            .split(|b| *b == 0)
            .any(|entry| entry.starts_with(b"?? ")),
        project,
        worktree,
        git_common_dir: repo.common.clone(),
        head_matches_disk: None,
        head_available: None,
    });
    let tracked_changes = changes
        .stdout
        .split(|b| *b == 0)
        .any(|entry| !entry.is_empty() && !entry.starts_with(b"?? "));
    record.prepare_snapshot(request.snapshot, tracked_changes)?;
    store::save(record)?;
    Ok(Report::discovered((), &repo.common, vec![]))
}

fn existing(status: Status) -> Result<Report<Receipt>> {
    if let State::StartFailed = status.state
        && let Some(error) = status.error
    {
        return Err(error);
    }
    Ok(Report {
        value: Receipt::Existing(status),
        warnings: vec![],
    })
}

pub(super) fn launch(request: Submission) -> (Result<Report<Receipt>>, Option<Running>) {
    let mut record = match initial_record(&request) {
        Ok(record) => record,
        Err(err) => return (Err(err), None),
    };
    // Claim the ID before even running Git. A duplicate can observe preparation in progress.
    match store::claim(&record) {
        Ok(None) => (),
        Ok(Some(status)) => return (existing(status), None),
        Err(err) => return (Err(err), None),
    }
    let prepared = git::CALLER_ENV.sync_scope(request.environment.clone(), || {
        prepare(&request, &mut record)
    });
    let (child, mut warnings) = match prepared.and_then(|mut report| {
        report.warnings.extend(record.capture(Phase::Before));
        spawn(&record, request.environment).map(|child| (child, report.warnings))
    }) {
        Ok(child) => child,
        Err(error) => {
            record.status.state = State::StartFailed;
            record.status.error = Some(error);
            let saved = store::save(&record);
            let mut error = record.status.error.unwrap();
            if let Err(problem) = saved {
                error.message.push_str(&format!(
                    "，无法保存失败原因（{}）",
                    problem.cause.unwrap_or(problem.message)
                ));
            }
            return (Err(error), None);
        }
    };
    record.status.state = State::Running;
    record.status.started_at_ms = Some(now_ms());
    if let Err(mut err) = store::save(&record) {
        err.message = "程序已启动，但未能更新运行记录".into();
        err.run_id = Some(record.status.run_id.clone());
        warnings.push(err);
    }
    let reply = Ok(Report {
        value: Receipt::Started {
            run_id: request.run_id.to_string(),
        },
        warnings,
    });
    (reply, Some(Running { child, record }))
}

fn spawn(
    record: &RunResult,
    environment: Vec<(std::ffi::OsString, std::ffi::OsString)>,
) -> Result<Child> {
    let (stdout, stderr) = store::create_logs(record)?;
    Command::new(&record.program)
        .args(&record.args)
        .current_dir(&record.directory)
        .env_clear()
        .envs(environment)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .map_err(|e| {
            Error::new(
                ErrorKind::ProgramStart,
                "已记录本次尝试，程序未能启动",
                &record.program,
            )
            .because(e)
        })
}

impl Running {
    pub(super) async fn settle(mut self) {
        if let Ok(exit) = self.child.wait().await {
            self.record.status.exited_at_ms = Some(now_ms());
            self.record.status.exit_code = exit.code();
            self.record.status.signal = exit.signal();
            self.record.status.state = State::Finished;
            let _ = tokio::task::spawn_blocking(move || {
                self.record.capture(Phase::After);
                store::save(&self.record)
            })
            .await;
        }
    }
}
