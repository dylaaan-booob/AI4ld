use super::{
    Phase, Receipt, RunId, RunResult, RunWorkspace, State, Status, StopRequest, Submission,
    ipc::ActiveRuns, now_ms, program, store,
};
use crate::{Error, ErrorKind, Report, Repository, Result, Worktree, git, resolve_directory};
use std::{os::unix::process::ExitStatusExt, process::Stdio, sync::Arc};
use tokio::{
    process::{Child, Command},
    sync::{mpsc, oneshot, watch},
};

pub(super) type Outcome = Option<Arc<Report<Status>>>;

pub(super) struct Control {
    pub(super) owner: Option<std::fs::File>,
    pub(super) done: watch::Receiver<Outcome>,
    stop: Option<mpsc::Sender<Stop>>,
}

struct Stop {
    signal: i32,
    reply: oneshot::Sender<Result<Report<bool>>>,
}

pub(super) fn stop_signal(force: bool) -> i32 {
    if force { libc::SIGKILL } else { libc::SIGTERM }
}

pub(super) async fn stop(runs: &ActiveRuns, id: RunId, force: bool) -> Result<Report<bool>> {
    let sender = runs.lock().await.get(&id).and_then(|run| run.stop.clone());
    if let Some(sender) = sender {
        let (reply, result) = oneshot::channel();
        let request = Stop {
            signal: stop_signal(force),
            reply,
        };
        if sender.send(request).await.is_ok()
            && let Ok(response) = result.await
        {
            return response;
        }
    }
    Ok(Report {
        value: false,
        warnings: vec![],
    })
}

pub(super) struct Running {
    child: Child,
    requests: mpsc::Receiver<Stop>,
    record: RunResult,
}

fn initial_record(request: &Submission) -> Result<RunResult> {
    let logs = store::root()?.join(request.run_id.to_string());
    Ok(RunResult {
        stdout: logs.join("stdout"),
        stderr: logs.join("stderr"),
        logs: None,
        status: Status {
            run_id: request.run_id.to_string(),
            state: State::Preparing,
            created_at_ms: now_ms(),
            started_at_ms: None,
            exited_at_ms: None,
            exit_code: None,
            signal: None,
            error: None,
            stop_requests: vec![],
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
    let changes = git::command(&worktree.path)
        .env("LC_ALL", "C")
        .args([
            "--no-optional-locks",
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=normal",
            "--no-renames",
        ])
        .output()
        .map_err(|e| {
            Error::new(ErrorKind::Git, "无法查询启动前 Git 状态", &worktree.path).because(e)
        })?;
    if !changes.status.success() {
        return Err(
            Error::new(ErrorKind::Git, "无法查询启动前 Git 状态", &worktree.path)
                .because(changes.status),
        );
    }
    // Git can exit successfully after skipping inaccessible directories or
    // ignore files. Do not treat arbitrary filter output as a status failure.
    if changes.stderr.split(|b| *b == b'\n').any(|line| {
        line.starts_with(b"warning: could not open directory ")
            || line.starts_with(b"warning: unable to access ")
            || line.starts_with(b"warning: could not read ")
            || line.starts_with(b"error: ")
    }) {
        return Err(Error::new(
            ErrorKind::Git,
            "未能完整读取启动前 Git 状态",
            &worktree.path,
        ));
    }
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

pub(super) fn existing(status: Status) -> Result<Report<Receipt>> {
    if let State::StartFailed = status.state
        && let Some(mut error) = status.error
    {
        error.run_id = Some(status.run_id);
        return Err(error);
    }
    Ok(Report {
        value: Receipt::Existing(Box::new(status)),
        warnings: vec![],
    })
}

pub(super) fn launch(
    mut request: Submission,
    runs: &ActiveRuns,
    observer: watch::Receiver<Outcome>,
    cancelled: &std::sync::atomic::AtomicBool,
) -> (Result<Report<Receipt>>, Option<Running>) {
    let mut record = match initial_record(&request) {
        Ok(record) => record,
        Err(err) => return (Err(err), None),
    };
    // Claim the ID before even running Git. A duplicate can observe preparation in progress.
    let mut active = runs.blocking_lock();
    match store::claim(&record) {
        Ok(store::Claim::Owner(owner)) => {
            active.insert(
                request.run_id,
                Control {
                    owner: Some(owner),
                    done: observer,
                    stop: None,
                },
            );
        }
        Ok(store::Claim::Existing(status)) => return (existing(*status), None),
        Err(err) => return (Err(err), None),
    }
    drop(active);
    let check = || {
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(Error::new(
                ErrorKind::RunInterrupted,
                "已取消启动准备，程序未启动",
                &request.directory,
            ));
        }
        Ok(())
    };
    let prepared = git::CALLER_ENV.sync_scope(request.environment.clone(), || {
        check()?;
        prepare(&request, &mut record)
    });
    let (child, mut warnings) = match prepared.and_then(|mut report| {
        check()?;
        report.warnings.extend(record.capture(Phase::Before));
        check()?;
        let program = program::resolve(
            &record.directory,
            &request.program,
            &mut request.environment,
        );
        check()?;
        record.program = program?;
        // Once spawn is possible, even loss of the launch receipt cannot
        // justify reporting that the program never ran.
        record.status.state = State::Starting;
        store::save(&record)?;
        check()?;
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
    let (stop, requests) = mpsc::channel(1);
    runs.blocking_lock().get_mut(&request.run_id).unwrap().stop = Some(stop);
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
    (
        reply,
        Some(Running {
            child,
            requests,
            record,
        }),
    )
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
        .env("PWD", &record.directory)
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
    fn signal_group(&self, signal: i32) -> Result<bool> {
        // Only the task which owns this child reaps it. The group leader's
        // PID cannot be reused between this check and killpg.
        let Some(pid) = self.child.id() else {
            return Ok(false);
        };
        // SAFETY: the child was spawned with process_group(0), and signal is
        // SIGTERM or SIGKILL selected locally by stop_signal.
        if unsafe { libc::killpg(pid as libc::pid_t, signal) } == 0 {
            return Ok(true);
        }
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ESRCH) {
            return Ok(false);
        }
        let mut error = Error::new(
            ErrorKind::Runtime,
            "无法向受控进程组发送信号",
            &self.record.program,
        )
        .because(err);
        error.run_id = Some(self.record.status.run_id.clone());
        Err(error)
    }

    pub(super) async fn settle(mut self) -> Outcome {
        let exit = loop {
            let request = tokio::select! {
                biased;
                exit = self.child.wait() => break exit,
                Some(request) = self.requests.recv() => request,
            };
            let accepted = self.signal_group(request.signal);
            let mut warnings = vec![];
            if matches!(accepted, Ok(true)) {
                self.record.status.stop_requests.push(StopRequest {
                    signal: request.signal,
                    accepted_at_ms: now_ms(),
                });
                let record = self.record;
                let (record, persisted) = tokio::task::spawn_blocking(move || {
                    let saved = store::save(&record);
                    (record, saved)
                })
                .await
                .unwrap();
                self.record = record;
                if let Err(mut error) = persisted {
                    error.message = "已发送信号，但未能更新运行记录".into();
                    error.run_id = Some(self.record.status.run_id.clone());
                    warnings.push(error);
                }
            }
            let _ = request
                .reply
                .send(accepted.map(|value| Report { value, warnings }));
        };
        drop(self.requests);
        let exit = exit.ok()?;
        self.record.status.exited_at_ms = Some(now_ms());
        self.record.status.exit_code = exit.code();
        self.record.status.signal = exit.signal();
        tokio::task::spawn_blocking(move || {
            let record = &mut self.record;
            record.status.state = State::Settling;
            let interim = store::save(record);
            let mut warnings = record.capture(Phase::After);
            record.status.state = State::Finished;
            let saved = store::save(record);
            if saved.is_err() {
                record.status.state = State::Unsettled;
            }
            // One diagnostic per settlement. A failed final write matters
            // even if the exit itself was recorded before file capture.
            if let Some(mut error) = saved.err().or_else(|| interim.err()) {
                error.message = "主进程已退出，结算期间未能更新运行记录".into();
                error.run_id = Some(record.status.run_id.clone());
                warnings.push(error);
            }
            Arc::new(Report {
                value: self.record.status,
                warnings,
            })
        })
        .await
        .ok()
    }
}
