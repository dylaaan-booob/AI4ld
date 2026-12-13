use super::{Receipt, RunId, State, Status, Submission, runtime};
use crate::{
    Error, ErrorKind, Report, Result,
    library::{
        Library, completion,
        search::{Delivery, Query, State as SearchState, Summary},
        sources::{SourceLookup, SourceReceipt, SourceResults},
    },
    provider::{CancellationToken, Coordinator, Wait},
    registry::RegistryStatus,
    storage,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    env, fs,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    process::Command,
    signal::unix::Signal,
    sync::{Mutex, Semaphore, watch},
    task::JoinSet,
    time::{sleep, timeout},
};
use uuid::Uuid;

pub const SERVICE_MODE: &str = "--execution-runtime";
const VERSION: u8 = 11;
// A single control byte on the submitting connection only. EOF never cancels.
const CANCEL_PREPARATION: u8 = 1;
const MAX_FRAME: usize = 4 * 1024 * 1024;
// Charge the prefix and payload while reading only. A slow sender cannot
// reserve unbounded frame buffers, and executing a Run consumes no permits.
static FRAME_BYTES: Semaphore = Semaphore::const_new(32 * 1024 * 1024);
const HANDSHAKE: Duration = Duration::from_secs(5);

fn socket_path() -> io::Result<PathBuf> {
    let dir = storage::home_dir()?.join(".ai4ld");
    match fs::DirBuilder::new().mode(0o700).create(&dir) {
        Err(err) if err.kind() != io::ErrorKind::AlreadyExists => return Err(err),
        _ => {}
    }
    let meta = dir.symlink_metadata()?;
    // SAFETY: geteuid has no arguments or preconditions.
    if !meta.is_dir() || meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "需要当前用户私有的服务目录",
        ));
    }
    let path = dir.join("exec.sock");
    std::os::unix::net::SocketAddr::from_pathname(&path)
        .map_err(|_| io::Error::other("执行服务套接字路径过长"))?;
    Ok(path)
}

fn check_peer(socket: &UnixStream) -> io::Result<()> {
    let peer = socket.peer_cred()?;
    // SAFETY: geteuid has no arguments or preconditions.
    if peer.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "本地连接属于其他用户",
        ));
    }
    Ok(())
}

async fn check_version(socket: &mut UnixStream) -> io::Result<()> {
    if socket.read_u8().await? != VERSION {
        return Err(io::Error::other("服务协议版本不一致"));
    }
    Ok(())
}

async fn send<T: Serialize>(socket: &mut UnixStream, value: &T) -> io::Result<()> {
    let frame = serde_json::to_vec(value)?;
    if frame.len() > MAX_FRAME {
        return Err(io::Error::other("本地消息过大"));
    }
    socket.write_u32(frame.len() as u32).await?;
    socket.write_all(&frame).await
}

async fn receive<T: DeserializeOwned>(socket: &mut (impl AsyncReadExt + Unpin)) -> io::Result<T> {
    let size = socket.read_u32().await? as usize;
    if size > MAX_FRAME {
        return Err(io::Error::other("本地消息过大"));
    }
    let _budget = FRAME_BYTES
        .try_acquire_many((size + size_of::<u32>()) as u32)
        .map_err(|_| io::Error::other("本地消息接收缓冲区已满"))?;
    let mut frame = vec![0; size];
    socket.read_exact(&mut frame).await?;
    Ok(serde_json::from_slice(&frame)?)
}

fn socket_identity(path: &Path) -> io::Result<Option<(u64, u64)>> {
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    // SAFETY: geteuid has no arguments or preconditions.
    if !meta.file_type().is_socket() || meta.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "服务端点不属于当前用户或不是套接字",
        ));
    }
    Ok(Some((meta.dev(), meta.ino())))
}

fn remove_socket(path: &Path, identity: (u64, u64)) -> io::Result<()> {
    if socket_identity(path)? == Some(identity) {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn lock_file(name: &str) -> io::Result<fs::File> {
    let dir = storage::app_dir()?;
    fs::create_dir_all(&dir)?;
    fs::File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join(name))
}

async fn connect(path: &Path, start_service: bool) -> io::Result<UnixStream> {
    // Serialize cold starts through readiness, never through launch or settlement.
    let startup = lock_file("execution-start.lock")?;
    loop {
        match startup.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) => sleep(Duration::from_millis(10)).await,
            Err(fs::TryLockError::Error(error)) => return Err(error),
        }
    }
    socket_identity(path)?;
    let mut socket = match UnixStream::connect(path).await {
        Ok(socket) => socket,
        Err(err)
            if start_service
                && matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
        {
            let mut service = Command::new(env::current_exe()?)
                .arg(SERVICE_MODE)
                .current_dir(storage::home_dir()?)
                .env_clear()
                .env("HOME", storage::home_dir()?)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            if !matches!(service.stdout.take().unwrap().read_u8().await, Ok(VERSION)) {
                return Err(io::Error::other("执行服务未就绪，已有实例可能仍在运行"));
            }
            UnixStream::connect(path).await?
        }
        Err(err) => return Err(err),
    };
    check_peer(&socket)?;
    check_version(&mut socket).await?;
    if path.symlink_metadata()?.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "需要当前用户私有的服务端点",
        ));
    }
    socket.write_u8(VERSION).await?;
    Ok(socket)
}

#[derive(Serialize, Deserialize)]
enum Request {
    Start(Box<Submission>),
    Search { search_id: Uuid, background: bool },
    CancelSearch(Uuid),
    LookupSources(SourceLookup),
    Registry(RegistryAction),
    Verify { session: Uuid, id: Uuid },
    Completion(Uuid),
    CancelCompletion(Uuid),
    Wait(RunId),
    Stop(RunId, bool),
}

pub(super) type ActiveRuns = Arc<Mutex<HashMap<RunId, runtime::Control>>>;

pub(super) async fn submit(
    request: Submission,
    interrupt: &mut Signal,
) -> io::Result<Result<(Report<Receipt>, UnixStream)>> {
    let mut socket = tokio::select! {
        connected = request_socket(Request::Start(Box::new(request))) => connected?,
        _ = interrupt.recv() => return Err(io::ErrorKind::Interrupted.into()),
    };
    tokio::select! {
        received = receive::<Result<Report<Receipt>>>(&mut socket) => Ok(received?.map(|reply| (reply, socket))),
        _ = interrupt.recv() => {
            let _ = socket.write_u8(CANCEL_PREPARATION).await;
            Err(io::ErrorKind::Interrupted.into())
        }
    }
}

pub(super) async fn wait(
    id: RunId,
    submission: Option<UnixStream>,
) -> io::Result<Option<Report<Status>>> {
    let mut socket = match submission {
        Some(socket) => socket,
        None => request_socket(Request::Wait(id)).await?,
    };
    receive(&mut socket).await
}

#[tokio::main(flavor = "current_thread")]
pub(super) async fn stop(id: RunId, force: bool) -> io::Result<Result<Report<bool>>> {
    let mut socket = request_socket(Request::Stop(id, force)).await?;
    receive(&mut socket).await
}

async fn request_socket(request: Request) -> io::Result<UnixStream> {
    let start_service = matches!(
        request,
        Request::Start(_)
            | Request::LookupSources(_)
            | Request::Registry(_)
            | Request::Search { .. }
            | Request::Completion(_)
            | Request::Verify { .. }
    );
    let mut socket = timeout(HANDSHAKE, connect(&socket_path()?, start_service)).await??;
    timeout(HANDSHAKE, send(&mut socket, &request)).await??;
    Ok(socket)
}

type ActiveRequests = Arc<Mutex<HashMap<Uuid, CancellationToken>>>;

async fn cancel_active(
    active: &ActiveRequests,
    id: Uuid,
    socket: &mut UnixStream,
) -> io::Result<()> {
    let token = active.lock().await.get(&id).cloned();
    if let Some(cancel) = &token {
        cancel.cancel();
    }
    timeout(HANDSHAKE, send(socket, &token.is_some())).await?
}

async fn handle(
    mut socket: UnixStream,
    runs: ActiveRuns,
    searches: ActiveRequests,
    completions: ActiveRequests,
) -> io::Result<()> {
    check_peer(&socket)?;
    let request: Request = timeout(HANDSHAKE, async {
        socket.write_u8(VERSION).await?;
        check_version(&mut socket).await?;
        receive(&mut socket).await
    })
    .await??;
    let request = match request {
        Request::Start(request) => request,
        Request::Search {
            search_id,
            background,
        } => {
            let (accepted, receipt) = tokio::sync::oneshot::channel();
            let wait = Wait::default();
            let cancel = wait.cancel.clone();
            {
                let mut active = searches.lock().await;
                let std::collections::hash_map::Entry::Vacant(entry) = active.entry(search_id)
                else {
                    return Err(io::Error::other("检索正在执行"));
                };
                entry.insert(cancel.clone());
            }
            // Keep parsing and SQLite off the service loop while sharing its network driver.
            let mut task = tokio::task::spawn_blocking(move || {
                let lib = Library::local()?;
                let client = Coordinator::local().map_err(|_| {
                    search_error(search_id, ErrorKind::Runtime, "无法创建 Provider 客户端")
                })?;
                let execution = lib.start_search(search_id)?;
                if background {
                    let _ = accepted.send(execution.summary.clone());
                }
                tokio::runtime::Handle::current().block_on(execution.execute(&client, wait))
            });
            if background && let Ok(summary) = receipt.await {
                let sent = timeout(HANDSHAKE, send(&mut socket, &Result::Ok(summary))).await;
                // The handler remains in the service JoinSet even if the receipt is lost.
                let result = task.await;
                searches.lock().await.remove(&search_id);
                result?.map_err(|e| io::Error::other(e.message))?;
                return sent?;
            }
            let reply = tokio::select! {
                done = &mut task => done,
                _ = socket.read_u8() => {
                    cancel.cancel();
                    task.await
                }
            };
            searches.lock().await.remove(&search_id);
            return timeout(HANDSHAKE, send(&mut socket, &reply?)).await?;
        }
        Request::Registry(action) => {
            let wait = Wait::default();
            let cancel = wait.cancel.clone();
            let mut task = tokio::task::spawn_blocking(move || {
                let registry = Library::local()?.source_registry();
                let client = Coordinator::local()
                    .map_err(|_| source_error(ErrorKind::Runtime, "无法创建名录下载客户端"))?;
                tokio::runtime::Handle::current().block_on(async {
                    match action {
                        RegistryAction::Check => {
                            registry.check(&client, wait).await.map(|value| Report {
                                value,
                                warnings: vec![],
                            })
                        }
                        RegistryAction::Update => registry.update(&client, wait).await,
                    }
                })
            });
            let reply = tokio::select! {
                done=&mut task=>done,
                _=socket.read_u8()=>{cancel.cancel();task.await},
            };
            return timeout(HANDSHAKE, send(&mut socket, &reply?)).await?;
        }
        Request::LookupSources(lookup) => {
            let wait = Wait::default();
            let cancel = wait.cancel.clone();
            let mut task = tokio::task::spawn_blocking(move || {
                let lib = Library::local()?;
                let client = Coordinator::local()
                    .map_err(|_| source_error(ErrorKind::Runtime, "无法创建 Provider 客户端"))?;
                tokio::runtime::Handle::current()
                    .block_on(lib.source_receipt(&lookup, &client, wait))
            });
            let reply = tokio::select! {
                done=&mut task=>done,
                _=socket.read_u8()=>{cancel.cancel();task.await},
            };
            return timeout(HANDSHAKE, send(&mut socket, &reply?)).await?;
        }
        Request::Verify { session, id } => {
            let wait = Wait::default();
            let cancel = wait.cancel.clone();
            let mut task = tokio::task::spawn_blocking(move || {
                let lib = Library::local()?;
                let Ok(client) = Coordinator::local() else {
                    return Ok(Some(crate::provider::pages::Problem::Transport(
                        crate::provider::Failure::LocalResource,
                    )));
                };
                tokio::runtime::Handle::current()
                    .block_on(lib.verify_candidate(session, id, &client, wait))
            });
            let reply = tokio::select! {
                done=&mut task=>done,
                _=socket.read_u8()=>{cancel.cancel();task.await}
            };
            return timeout(HANDSHAKE, send(&mut socket, &reply?)).await?;
        }
        Request::Completion(id) => {
            let (accepted, receipt) = tokio::sync::oneshot::channel();
            let wait = Wait::default();
            {
                let mut active = completions.lock().await;
                let std::collections::hash_map::Entry::Vacant(entry) = active.entry(id) else {
                    return Err(io::Error::other("补全正在执行"));
                };
                entry.insert(wait.cancel.clone());
            }
            let task = tokio::task::spawn_blocking(move || {
                let lib = Library::local()?;
                let client = Coordinator::local().map_err(|_| {
                    completion_error(id, ErrorKind::Runtime, "无法创建 Provider 客户端")
                })?;
                tokio::runtime::Handle::current().block_on(lib.run_completion(
                    id,
                    &client,
                    wait,
                    || {
                        let _ = accepted.send(());
                    },
                ))
            });
            let sent = if receipt.await.is_ok() {
                Some(timeout(HANDSHAKE, send(&mut socket, &Result::Ok(()))).await)
            } else {
                None
            };
            let result = task.await;
            completions.lock().await.remove(&id);
            if let Some(sent) = sent {
                result?.map_err(|e| io::Error::other(e.message))?;
                return sent?;
            }
            return timeout(HANDSHAKE, send(&mut socket, &result?.map(|_| ()))).await?;
        }
        Request::CancelCompletion(id) => return cancel_active(&completions, id, &mut socket).await,
        Request::CancelSearch(id) => return cancel_active(&searches, id, &mut socket).await,
        Request::Stop(id, force) => {
            let reply = runtime::stop(&runs, id, force).await;
            return timeout(HANDSHAKE, send(&mut socket, &reply)).await?;
        }
        Request::Wait(id) => {
            let done = runs.lock().await.get(&id).map(|run| run.done.clone());
            let outcome = if let Some(mut done) = done {
                tokio::select! {
                    _ = done.changed() => done.borrow().clone(),
                    _ = socket.read_u8() => return Ok(()),
                }
            } else {
                None
            };
            return timeout(HANDSHAKE, send(&mut socket, &outcome.as_deref())).await?;
        }
    };
    let id = request.run_id;
    let registry = runs.clone();
    let wait = request.wait_for_exit;
    let (done, observer) = watch::channel(None);
    let cancel = Arc::new(AtomicBool::new(false));
    let token = cancel.clone();
    let mut launch =
        tokio::task::spawn_blocking(move || runtime::launch(*request, &registry, observer, &token));
    let (reply, running) = tokio::select! {
        result = &mut launch => result?,
        message = socket.read_u8() => {
            if matches!(message, Ok(CANCEL_PREPARATION)) {
                cancel.store(true, Ordering::Relaxed);
            }
            launch.await?
        }
    };
    let owned = done.receiver_count() > 0;
    // Loss of the receipt does not release the service from its obligations.
    let sent = timeout(HANDSHAKE, send(&mut socket, &reply)).await;
    let Some(child) = running else {
        if owned {
            runs.lock().await.remove(&id);
        }
        return sent?;
    };
    let waiting = wait.then_some(socket);
    let outcome = child.settle().await;
    {
        let mut runs = runs.lock().await;
        if outcome
            .as_ref()
            .is_some_and(|r| matches!(r.value.state, State::Unsettled))
        {
            // Release the Run lock. A racing waiter can still obtain the
            // unsaved exit from this instance until it goes idle.
            runs.get_mut(&id).unwrap().owner.take();
        } else {
            runs.remove(&id);
        }
        done.send_replace(outcome.clone());
    }
    sent??;
    if let Some(mut socket) = waiting {
        timeout(HANDSHAKE, send(&mut socket, &outcome.as_deref())).await??;
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
pub async fn serve() -> io::Result<()> {
    // SAFETY: setsid has no pointer arguments. This is the dedicated service process.
    if unsafe { libc::setsid() } == -1 {
        return Err(io::Error::last_os_error());
    }
    let path = socket_path()?;
    // Keep ownership even when the socket is unlinked during an active Run.
    let owner = lock_file("execution.lock")?;
    let startup = lock_file("execution-start.lock")?;
    owner.try_lock()?;
    if let Some(identity) = socket_identity(&path)? {
        match UnixStream::connect(&path).await {
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                remove_socket(&path, identity)?
            }
            Err(e) => return Err(e),
            Ok(_) => return Err(io::Error::other("执行服务端点正在使用")),
        }
    }
    let listener = UnixListener::bind(&path)?;
    let identity = socket_identity(&path)?.ok_or_else(|| io::Error::other("执行服务端点已失效"))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    io::stdout().write_all(&[VERSION])?;
    io::stdout().flush()?;
    let runs = ActiveRuns::default();
    let searches = ActiveRequests::default();
    let completions = ActiveRequests::default();
    let mut active = JoinSet::new();
    loop {
        tokio::select! {
            connection = listener.accept() => {
                match connection {
                    Ok((socket, _)) => { active.spawn(handle(socket, runs.clone(), searches.clone(),completions.clone())); }
                    // A transient accept error (including descriptor pressure)
                    // must not abandon active runs or spin on a full table.
                    Err(_) => sleep(Duration::from_millis(20)).await,
                }
            }
            Some(_) = active.join_next(), if !active.is_empty() => {}
            _ = sleep(Duration::from_secs(1)), if active.is_empty() => {
                // A connecting CLI holds this lock until its handler is active.
                // Otherwise keep it until new clients can safely start a successor.
                if startup.try_lock().is_ok() {
                    let cleanup = remove_socket(&path, identity);
                    drop(listener);
                    drop(owner);
                    return cleanup;
                }
            }
        }
    }
}

fn source_error(kind: ErrorKind, message: &str) -> Error {
    Error {
        kind,
        message: message.into(),
        path: None,
        cause: None,
        run_id: None,
        completion_id: None,
        search_id: None,
    }
}

#[derive(Serialize, Deserialize)]
pub enum RegistryAction {
    Check,
    Update,
}

#[tokio::main(flavor = "current_thread")]
pub async fn source_registry(action: RegistryAction) -> Result<Report<RegistryStatus>> {
    let runtime = |e| {
        source_error(
            ErrorKind::Runtime,
            "无法确认名录操作结果，请用 source registry status 复查",
        )
        .because(e)
    };
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
        .map_err(runtime)?;
    let mut socket = request_socket(Request::Registry(action))
        .await
        .map_err(runtime)?;
    receive_interruptible(&mut socket, &mut interrupt)
        .await
        .map_err(runtime)?
}

async fn receive_interruptible<T: DeserializeOwned>(
    socket: &mut UnixStream,
    interrupt: &mut Signal,
) -> io::Result<T> {
    let (mut read, mut write) = socket.split();
    let receive = receive::<T>(&mut read);
    tokio::pin!(receive);
    tokio::select! {
        result = &mut receive => result,
        _ = interrupt.recv() => {
            let _ = write.shutdown().await;
            receive.await
        }
    }
}

#[tokio::main(flavor = "current_thread")]
pub async fn lookup_sources(lookup: SourceLookup) -> Result<Report<SourceResults>> {
    let lookup = lookup.checked()?;
    let socket_error = |e| source_error(ErrorKind::Runtime, "无法确认来源查找结果").because(e);
    let lib = Library::local()?;
    let receipt = if let Some(local) = lib.local_source_receipt(&lookup)? {
        local
    } else {
        let mut socket = request_socket(Request::LookupSources(lookup))
            .await
            .map_err(socket_error)?;
        receive::<Result<SourceReceipt>>(&mut socket)
            .await
            .map_err(socket_error)??
    };
    let mut value = lib.read_sources(receipt)?;
    let mut warnings: Vec<_> = value
        .report
        .preference_warning
        .take()
        .into_iter()
        .map(|e| *e)
        .collect();
    if let Some(problem) = value.report.problems.first() {
        let error = source_error(ErrorKind::SearchFailed, "未能完整查证出版来源")
            .because(serde_json::to_string(problem).unwrap());
        if value.sources.is_empty() {
            return Err(error);
        }
        warnings.push(error);
    }
    Ok(Report { value, warnings })
}

fn search_error(id: Uuid, kind: ErrorKind, message: &str) -> Error {
    Error {
        kind,
        message: message.into(),
        path: None,
        cause: None,
        run_id: None,
        completion_id: None,
        search_id: Some(Box::new(id)),
    }
}

#[tokio::main(flavor = "current_thread")]
pub async fn search(session_id: Uuid, query: Query, background: bool) -> Result<Report<Summary>> {
    let lib = Library::local()?;
    let search_id = Uuid::new_v4();
    let runtime = |e: io::Error| {
        search_error(
            search_id,
            ErrorKind::Runtime,
            "无法确认检索结果，请按检索 ID 核查",
        )
        .because(e)
    };
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
        .map_err(runtime)?;
    let recording = lib.record_search(session_id, search_id, query)?;
    let received = async {
        let mut socket = request_socket(Request::Search {
            search_id,
            background,
        })
        .await?;
        receive_interruptible::<Result<Summary>>(&mut socket, &mut interrupt).await
    }
    .await;
    drop(recording);
    let received = match received {
        Ok(reply) => reply,
        Err(error) => {
            let status = lib.search_status(search_id);
            if let Ok(summary) = status
                && matches!(summary.delivery, Delivery::Accepted)
                && (background
                    || (summary.finished_at_ms.is_some() && summary.execution_problem.is_none()))
            {
                Ok(summary)
            } else {
                return Err(runtime(error));
            }
        }
    };
    let value = received.map_err(|mut e| {
        e.search_id = Some(Box::new(search_id));
        e
    })?;
    let mut warnings = vec![];
    warnings.extend(search_preference_warning(&value));
    if let Some(id) = value.first_delivery_problem {
        warnings.push(completion_error(
            id,
            ErrorKind::Runtime,
            "检索结果已保存，增量补全交付受阻，请按补全 ID 核实",
        ));
    }
    if !background && let Some(problem) = value.first_problem {
        let mut error = search_error(
            search_id,
            ErrorKind::SearchFailed,
            "检索未完成，请按检索 ID 查看分组和已保存结果",
        );
        error.cause = Some(serde_json::to_string(&problem).unwrap());
        if matches!(value.state, SearchState::Failed | SearchState::Cancelled) {
            return Err(error);
        }
        warnings.push(error);
    }
    Ok(Report { value, warnings })
}

// Waiting only observes persisted results. An interrupt withdraws this
// observer, without cancelling any independent execution.
async fn wait_until_settled<T>(
    mut read: impl FnMut() -> Result<(SearchState, T)>,
    interrupted: Error,
) -> Result<T> {
    let mut interrupt =
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt()) {
            Ok(signal) => signal,
            Err(error) => {
                return Err(Error {
                    kind: ErrorKind::Runtime,
                    message: "无法监听中断".into(),
                    ..interrupted
                }
                .because(error));
            }
        };
    loop {
        let (state, status) = read()?;
        if !matches!(state, SearchState::Running | SearchState::Recorded) {
            return Ok(status);
        }
        tokio::select! {
            _ = sleep(Duration::from_millis(100)) => (),
            _ = interrupt.recv() => return Err(interrupted),
        }
    }
}

fn search_preference_warning(summary: &Summary) -> Option<Error> {
    let mut warning = summary.preference_warning.as_deref()?.clone();
    warning.search_id = Some(Box::new(summary.search_id));
    Some(warning)
}

#[tokio::main(flavor = "current_thread")]
pub async fn wait_search(id: Uuid) -> Result<Report<Summary>> {
    let lib = Library::local()?;
    let value = wait_until_settled(
        || {
            let status = lib.search_status(id)?;
            Ok((status.state.clone(), status))
        },
        search_error(
            id,
            ErrorKind::SearchInterrupted,
            "已中断本次等待，未请求取消检索",
        ),
    )
    .await?;
    Ok(Report {
        warnings: search_preference_warning(&value).into_iter().collect(),
        value,
    })
}

async fn request_cancellation(state: SearchState, request: Request) -> io::Result<bool> {
    if state != SearchState::Running {
        return Ok(false);
    }
    let mut socket = request_socket(request).await?;
    timeout(HANDSHAKE, receive(&mut socket)).await?
}

#[derive(Serialize)]
pub struct Cancellation {
    pub search_id: Uuid,
    pub accepted: bool,
}

#[tokio::main(flavor = "current_thread")]
pub async fn cancel_search(id: Uuid) -> Result<Cancellation> {
    let accepted = request_cancellation(
        Library::local()?.search_status(id)?.state,
        Request::CancelSearch(id),
    )
    .await
    .map_err(|e| {
        search_error(id, ErrorKind::Runtime, "无法确认取消请求，请按检索 ID 核实").because(e)
    })?;
    Ok(Cancellation {
        search_id: id,
        accepted,
    })
}

#[tokio::main(flavor = "current_thread")]
pub async fn complete(
    paper: Uuid,
    mode: completion::Mode,
    wait: bool,
) -> Result<Report<completion::Summary>> {
    let pending = Library::local()?.record_completion(paper, mode)?;
    let summary = deliver_completion(pending).await?;
    if wait {
        await_completion(summary.completion_id).await
    } else {
        Ok(completion_report(summary))
    }
}

fn completion_report(value: completion::Summary) -> Report<completion::Summary> {
    let mut warnings = vec![];
    if let Some(error) = value.preference_warning.as_deref() {
        let mut warning = error.clone();
        warning.completion_id = Some(Box::new(value.completion_id));
        warnings.push(warning);
    }
    Report { value, warnings }
}

pub async fn deliver_completion(pending: completion::Pending) -> Result<completion::Summary> {
    let id = pending.completion_id;
    let lib = Library::local()?;
    let mut sent = false;
    let response = async {
        let mut socket = request_socket(Request::Completion(id)).await?;
        sent = true;
        timeout(HANDSHAKE, receive::<Result<()>>(&mut socket)).await?
    }
    .await;
    let failure = match response {
        Ok(Ok(())) => None,
        Ok(Err(error)) => Some((completion::Delivery::Blocked, error.message)),
        Err(e) => Some((
            if sent {
                completion::Delivery::Unconfirmed
            } else {
                completion::Delivery::Blocked
            },
            e.to_string(),
        )),
    };
    let summary = lib.reconcile_completion(id, failure).map_err(|mut e| {
        e.completion_id = Some(Box::new(id));
        e
    })?;
    if summary.delivery != completion::Delivery::Accepted {
        return Err(completion_error(
            id,
            ErrorKind::Runtime,
            "补全责任已保存，未能确认接管，请按补全 ID 核实",
        )
        .because(summary.delivery_cause.unwrap_or_default()));
    }
    Ok(summary)
}

fn completion_error(id: Uuid, kind: ErrorKind, message: &str) -> Error {
    Error {
        kind,
        message: message.into(),
        path: None,
        cause: None,
        run_id: None,
        search_id: None,
        completion_id: Some(Box::new(id)),
    }
}

#[tokio::main(flavor = "current_thread")]
pub async fn wait_completion(id: Uuid) -> Result<Report<completion::Summary>> {
    await_completion(id).await
}

async fn await_completion(id: Uuid) -> Result<Report<completion::Summary>> {
    let lib = Library::local()?;
    wait_until_settled(
        || {
            let status = lib.completion_status(id)?;
            Ok((status.state.clone(), status))
        },
        completion_error(
            id,
            ErrorKind::CompletionInterrupted,
            "已中断本次等待，未请求取消补全",
        ),
    )
    .await
    .map(completion_report)
}

#[derive(Serialize)]
pub struct CompletionCancellation {
    pub completion_id: Uuid,
    pub accepted: bool,
}

#[tokio::main(flavor = "current_thread")]
pub async fn cancel_completion(id: Uuid) -> Result<CompletionCancellation> {
    let accepted = request_cancellation(
        Library::local()?.completion_status(id)?.state,
        Request::CancelCompletion(id),
    )
    .await
    .map_err(|e| {
        completion_error(id, ErrorKind::Runtime, "无法确认取消请求，请按补全 ID 核实").because(e)
    })?;
    Ok(CompletionCancellation {
        completion_id: id,
        accepted,
    })
}

pub(crate) async fn verify(
    session: Uuid,
    id: Uuid,
) -> io::Result<Option<crate::provider::pages::Problem>> {
    let mut socket = request_socket(Request::Verify { session, id }).await?;
    receive::<Result<_>>(&mut socket)
        .await?
        .map_err(|e| io::Error::other(e.message))
}
