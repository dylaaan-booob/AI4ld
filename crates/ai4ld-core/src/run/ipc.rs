use super::{Receipt, RunId, State, Status, Submission, runtime};
use crate::{
    Error, ErrorKind, Report, Result,
    library::{
        Library, completion,
        material::{Acquisition, BodyDownload, Import, Target},
        search::{Delivery, Query, State as SearchState, Summary},
        sources::{SourceLookup, SourceReceipt, SourceResults},
    },
    local_ipc::{
        HANDSHAKE, bind, client, handshake, lock_file, receive, remove_socket, send, socket_path,
        startup_lock,
    },
    provider::{CancellationToken, Coordinator, Wait},
    registry::RegistryStatus,
    storage,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    env,
    io::{self, Write},
    path::Path,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    process::Command,
    signal::unix::Signal,
    sync::{Mutex, watch},
    task::JoinSet,
    time::{sleep, timeout},
};
use uuid::Uuid;

pub const SERVICE_MODE: &str = "--execution-runtime";
const VERSION: u8 = 18;
// A single control byte on the submitting connection only. EOF never cancels.
const CANCEL_PREPARATION: u8 = 1;

async fn connect(path: &Path, start_service: bool) -> io::Result<UnixStream> {
    // Serialize cold starts through readiness, never through launch or settlement.
    let _startup = startup_lock("execution-start.lock").await?;
    match client(path, VERSION).await {
        Ok(socket) => Ok(socket),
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
                .env("HOME", storage::system_home()?)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            if !matches!(service.stdout.take().unwrap().read_u8().await, Ok(VERSION)) {
                return Err(io::Error::other("执行服务未就绪，已有实例可能仍在运行"));
            }
            client(path, VERSION).await
        }
        Err(err) => Err(err),
    }
}

#[derive(Serialize, Deserialize)]
enum Request {
    Start(Box<Submission>),
    Import {
        id: Uuid,
        request: Import,
    },
    AcquireBody {
        id: Uuid,
        target: Target,
    },
    Body {
        id: Uuid,
        request: Box<BodyDownload>,
    },
    Supplement {
        id: Uuid,
        target: Target,
        url: String,
    },
    Search {
        search_id: Uuid,
        background: bool,
    },
    CancelSearch(Uuid),
    LookupSources(SourceLookup),
    Discover(Vec<String>),
    Registry(RegistryAction),
    Verify {
        session: Uuid,
        id: Uuid,
    },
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
            | Request::Import { .. }
            | Request::AcquireBody { .. }
            | Request::Body { .. }
            | Request::Supplement { .. }
            | Request::LookupSources(_)
            | Request::Discover(_)
            | Request::Registry(_)
            | Request::Search { .. }
            | Request::Completion(_)
            | Request::Verify { .. }
    );
    let mut socket = timeout(
        HANDSHAKE,
        connect(&socket_path("exec.sock")?, start_service),
    )
    .await??;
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
    let request: Request = timeout(HANDSHAKE, async {
        handshake(&mut socket, VERSION).await?;
        receive(&mut socket).await
    })
    .await??;
    let request = match request {
        Request::Start(request) => request,
        request @ (Request::Import { .. }
        | Request::AcquireBody { .. }
        | Request::Body { .. }
        | Request::Supplement { .. }) => {
            let (accepted, receipt) = tokio::sync::oneshot::channel();
            let task = tokio::task::spawn_blocking(move || {
                let library = Library::local()?;
                let accepted = || {
                    let _ = accepted.send(());
                };
                match request {
                    Request::Import { id, request } => {
                        library.execute_import(id, request, accepted, |_, _| {})
                    }
                    Request::AcquireBody { id, target } => {
                        library.acquire_body(id, target, accepted)
                    }
                    Request::Body { id, request } => {
                        library.execute_body(id, *request, accepted, |_| {})
                    }
                    Request::Supplement { id, target, url } => {
                        library.execute_download(id, target, url, accepted)
                    }
                    _ => unreachable!(),
                }
            });
            // The service owns the acquisition through cleanup, even if the caller leaves.
            if receipt.await.is_ok() {
                let sent = timeout(HANDSHAKE, send(&mut socket, &Result::Ok(()))).await;
                let _ = task.await?;
                return sent?;
            }
            let reply = task.await?.map(|_| ());
            return timeout(HANDSHAKE, send(&mut socket, &reply)).await?;
        }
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
        Request::Discover(issns) => {
            let wait = Wait {
                deadline: Some(tokio::time::Instant::now() + Duration::from_secs(60)),
                ..Default::default()
            };
            let cancel = wait.cancel.clone();
            let mut task = tokio::task::spawn_blocking(move || {
                let client = Coordinator::local()
                    .map_err(|_| source_error(ErrorKind::Runtime, "无法创建 GOKB 客户端"))?;
                tokio::runtime::Handle::current()
                    .block_on(crate::access::gokb::query(issns, &client, wait))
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
    serve_inner().await
}

pub(crate) async fn serve_inner() -> io::Result<()> {
    // SAFETY: setsid has no pointer arguments. This is the dedicated service process.
    if unsafe { libc::setsid() } == -1 {
        return Err(io::Error::last_os_error());
    }
    let path = socket_path("exec.sock")?;
    // Keep ownership even when the socket is unlinked during an active Run.
    let owner = lock_file("execution.lock")?;
    let startup = lock_file("execution-start.lock")?;
    owner.try_lock()?;
    let (listener, identity) = bind(&path).await?;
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

#[tokio::main(flavor = "current_thread")]
pub async fn submit_material(id: Uuid, request: Import) -> Result<()> {
    let path = request.file.clone();
    let target = request.target;
    deliver_material(id, target, &path, Request::Import { id, request }).await
}

#[tokio::main(flavor = "current_thread")]
pub async fn acquire_body(id: Uuid, target: Target) -> Result<()> {
    deliver_material(
        id,
        target,
        Path::new(""),
        Request::AcquireBody { id, target },
    )
    .await
}

#[tokio::main(flavor = "current_thread")]
pub async fn submit_supplement(id: Uuid, target: Target, url: String) -> Result<()> {
    deliver_material(
        id,
        target,
        Path::new(""),
        Request::Supplement { id, target, url },
    )
    .await
}

#[tokio::main(flavor = "current_thread")]
pub async fn submit_body(id: Uuid, request: BodyDownload) -> Result<()> {
    deliver_material(
        id,
        request.target(),
        Path::new(""),
        Request::Body {
            id,
            request: Box::new(request),
        },
    )
    .await
}

async fn deliver_material(id: Uuid, target: Target, path: &Path, request: Request) -> Result<()> {
    let mut sent = false;
    let response = async {
        let mut socket = request_socket(request).await?;
        sent = true;
        timeout(HANDSHAKE, receive::<Result<()>>(&mut socket)).await?
    }
    .await;
    match response {
        Ok(reply) => reply,
        Err(cause) => {
            let (delivery, message) = if sent {
                (
                    completion::Delivery::Unconfirmed,
                    "未收到材料获取回执，请按任务 ID 核对",
                )
            } else {
                (completion::Delivery::Blocked, "无法交付材料获取")
            };
            Library::local()?.reconcile_material_delivery(
                id,
                target,
                delivery,
                Error::new(ErrorKind::Runtime, message, path).because(cause),
            )
        }
    }
}

pub fn wait_material(id: Uuid) -> Result<Acquisition> {
    wait_material_with_progress(id, |_| {})
}

#[tokio::main(flavor = "current_thread")]
pub async fn wait_material_with_progress(
    id: Uuid,
    mut progress: impl FnMut(&Acquisition),
) -> Result<Acquisition> {
    let lib = Library::local()?;
    wait_until_settled(
        || {
            let task = lib.acquisition_status(id)?;
            if !task.settled {
                progress(&task);
            }
            Ok((
                if task.settled {
                    SearchState::Completed
                } else {
                    SearchState::Running
                },
                task,
            ))
        },
        Error {
            kind: ErrorKind::AcquisitionInterrupted,
            message: "已中断本次等待，未请求取消材料获取".into(),
            path: None,
            cause: None,
            run_id: None,
            search_id: None,
            completion_id: None,
        },
    )
    .await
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

#[tokio::main(flavor = "current_thread")]
pub async fn discover(issn: &str, source_id: Option<&str>) -> Result<crate::access::Discovery> {
    let mut interrupt =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
            .map_err(|e| source_error(ErrorKind::Runtime, "无法监听查询中断").because(e))?;
    discover_until(issn, source_id, async {
        interrupt.recv().await;
    })
    .await
}

pub async fn discover_until(
    issn: &str,
    source_id: Option<&str>,
    cancel: impl Future<Output = ()>,
) -> Result<crate::access::Discovery> {
    let crate::access::MappingSource::Journal { issns, .. } =
        crate::access::journal(issn, source_id)?
    else {
        unreachable!()
    };
    let runtime = |e| source_error(ErrorKind::Runtime, "无法确认 GOKB 查询结果").because(e);
    let mut socket = request_socket(Request::Discover(issns))
        .await
        .map_err(runtime)?;
    receive_until(&mut socket, cancel).await.map_err(runtime)?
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
    receive_until(socket, interrupt.recv()).await
}

async fn receive_until<T: DeserializeOwned>(
    socket: &mut UnixStream,
    cancel: impl Future,
) -> io::Result<T> {
    let (mut read, mut write) = socket.split();
    let receive = receive::<T>(&mut read);
    tokio::pin!(receive);
    tokio::select! {
        result = &mut receive => result,
        _ = cancel => {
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

pub fn search(session_id: Uuid, query: Query, background: bool) -> Result<Report<Summary>> {
    search_with_progress(session_id, query, background, |_| {})
}

#[tokio::main(flavor = "current_thread")]
pub async fn search_with_progress(
    session_id: Uuid,
    query: Query,
    background: bool,
    mut progress: impl FnMut(&Summary),
) -> Result<Report<Summary>> {
    let observe = !background && matches!(query, Query::WosKeyword(_));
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
        let reply = receive_interruptible::<Result<Summary>>(&mut socket, &mut interrupt);
        tokio::pin!(reply);
        loop {
            tokio::select! {
                result=&mut reply=>break result,
                _=sleep(Duration::from_millis(100)), if observe=>{
                    if let Ok(status)=lib.search_status(search_id){progress(&status);}
                }
            }
        }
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
            if matches!(problem, crate::provider::pages::Problem::WosServiceMissing) {
                "请先添加 Web of Science CARSI 访问服务"
            } else if matches!(
                problem,
                crate::provider::pages::Problem::WosServiceAmbiguous
            ) {
                "存在多个 Web of Science CARSI 访问服务，请先核对服务及来源映射"
            } else {
                "检索未完成，请按检索 ID 查看分组和已保存结果"
            },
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

pub fn wait_search(id: Uuid) -> Result<Report<Summary>> {
    wait_search_with_progress(id, |_| {})
}

#[tokio::main(flavor = "current_thread")]
pub async fn wait_search_with_progress(
    id: Uuid,
    mut progress: impl FnMut(&Summary),
) -> Result<Report<Summary>> {
    let lib = Library::local()?;
    let value = wait_until_settled(
        || {
            let status = lib.search_status(id)?;
            progress(&status);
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
        await_completion(summary.completion_id, |_| {}).await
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
    await_completion(id, |_| {}).await
}

#[tokio::main(flavor = "current_thread")]
pub async fn wait_completion_with_progress(
    id: Uuid,
    progress: impl FnMut(&completion::Summary),
) -> Result<Report<completion::Summary>> {
    await_completion(id, progress).await
}

async fn await_completion(
    id: Uuid,
    mut progress: impl FnMut(&completion::Summary),
) -> Result<Report<completion::Summary>> {
    let lib = Library::local()?;
    wait_until_settled(
        || {
            let status = lib.completion_status(id)?;
            if status.state == SearchState::Running {
                progress(&status);
            }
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
