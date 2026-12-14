//! Private desktop IPC shared by the GUI and local Rust callers.
mod get;
pub mod task;
pub mod transfer;
pub use get::*;

use crate::{access::prepare, local_ipc as ipc, storage};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    env, fs, io,
    os::unix::{fs::MetadataExt, net::UnixListener, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::UnixStream,
    time::{sleep, timeout},
};
use uuid::Uuid;

const VERSION: u8 = 13;
const STARTUP: Duration = Duration::from_secs(20);
const ENDPOINT: &str = "browser.sock";

/// Held across CEF initialization and shutdown, independent of the socket lifetime.
pub struct DesktopHost {
    _owner: fs::File,
    instance: Instance,
    _cache: fs::File,
    root: PathBuf,
    path: PathBuf,
    identity: (u64, u64),
    listener: UnixListener,
}

impl DesktopHost {
    #[tokio::main(flavor = "current_thread")]
    pub async fn claim() -> io::Result<Self> {
        let path = ipc::socket_path(ENDPOINT)?;
        let owner = ipc::lock_file("browser.lock")?;
        owner.try_lock()?;
        let instance = Instance {
            release: env!("CARGO_PKG_VERSION").into(),
            data: data_id()?,
            pid: std::process::id(),
            id: Uuid::new_v4(),
        };
        let root = storage::app_dir()?.join("Chromium");
        fs::create_dir_all(&root)?;
        let root = root.canonicalize()?;
        // Flock the actual directory so aliases in different data environments contend.
        let cache = fs::File::open(&root)?;
        cache
            .try_lock()
            .map_err(|e| io::Error::other(format!("CEF 根缓存目录不可用：{e}")))?;
        let (listener, identity) = ipc::bind(&path).await?;
        Ok(Self {
            _owner: owner,
            instance,
            _cache: cache,
            root,
            path,
            identity,
            listener: listener.into_std()?,
        })
    }

    pub fn service(&self) -> io::Result<DesktopService> {
        Ok(DesktopService {
            listener: self.listener.try_clone()?,
            instance: self.instance.clone(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl Drop for DesktopHost {
    fn drop(&mut self) {
        let _ = ipc::remove_socket(&self.path, self.identity);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Instance {
    release: String,
    data: (u64, u64),
    pid: u32,
    id: Uuid,
}

fn data_id() -> io::Result<(u64, u64)> {
    let data = storage::app_dir()?
        .metadata()
        .map_err(|e| io::Error::other(format!("无法核实桌面宿主数据目录：{e}")))?;
    Ok((data.dev(), data.ino()))
}

pub struct DesktopService {
    listener: UnixListener,
    instance: Instance,
}

#[derive(Serialize, Deserialize)]
pub enum BrowserCommand {
    Reopen,
    CredentialStatus,
    Prepare(prepare::Request),
    Batch(prepare::batch::Command),
    ChangeAccess(crate::access::Change),
    Task(task::TaskCommand),
    Get(GetCommand),
    Transfer(transfer::Command),
}

#[derive(Serialize, Deserialize)]
pub enum BrowserReply {
    Reopened,
    CredentialStatus(crate::access::credentials::Status),
    Prepared(Box<crate::Result<prepare::Status>>),
    Batch(Box<crate::Result<prepare::batch::Report>>),
    AccessChanged(Box<crate::Result<crate::access::AccessSettings>>),
    Task(task::TaskReply),
    Get(GetReply),
    Transfer(transfer::Snapshot),
}

type Response = Result<BrowserReply, String>;

#[derive(Serialize, Deserialize)]
enum Request {
    Execute(BrowserCommand),
    Lookup,
}

impl DesktopService {
    pub fn client(&self) -> BrowserClient {
        BrowserClient(self.instance.clone())
    }

    pub async fn run<R, F, H, T>(self, ready: R, handle: H) -> io::Result<()>
    where
        R: Fn() -> F + Clone + Send + Sync + 'static,
        F: Future<Output = bool> + Send,
        H: Fn(BrowserCommand) -> T + Clone + Send + 'static,
        T: Future<Output = Response> + Send,
    {
        let listener = tokio::net::UnixListener::from_std(self.listener)?;
        // Keep only recent completed receipts and never hold a lock across native work.
        let recent = Arc::new(Mutex::new(VecDeque::<(Uuid, Arc<Response>)>::new()));
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                sleep(Duration::from_millis(20)).await;
                continue;
            };
            let instance = self.instance.clone();
            let ready = ready.clone();
            let handle = handle.clone();
            let recent = recent.clone();
            tokio::spawn(async move {
                let (target, id, request): (Uuid, Uuid, Request) = timeout(ipc::HANDSHAKE, async {
                    ipc::handshake(&mut socket, VERSION).await?;
                    while !ready().await {
                        sleep(Duration::from_millis(25)).await;
                    }
                    ipc::send(&mut socket, &instance).await?;
                    ipc::receive(&mut socket).await
                })
                .await??;
                if target != instance.id {
                    return Err(io::Error::other("原桌面宿主已失效"));
                }
                let reply = match request {
                    Request::Execute(command) => {
                        let reply = Arc::new(handle(command).await);
                        let mut receipts = recent.lock().unwrap();
                        if receipts.len() >= 16 {
                            receipts.pop_front();
                        }
                        receipts.push_back((id, reply.clone()));
                        reply
                    }
                    Request::Lookup => recent
                        .lock()
                        .unwrap()
                        .iter()
                        .find(|(key, _)| *key == id)
                        .map(|(_, reply)| reply.clone())
                        .unwrap_or_else(|| Arc::new(Err("无法确认原操作结果".into()))),
                };
                timeout(ipc::HANDSHAKE, ipc::send(&mut socket, reply.as_ref())).await?
            });
        }
    }
}

#[derive(Debug, Clone)]
pub struct BrowserClient(Instance);

impl BrowserClient {
    pub fn pid(&self) -> u32 {
        self.0.pid
    }
    pub fn instance(&self) -> Uuid {
        self.0.id
    }

    pub async fn existing() -> io::Result<Self> {
        Self::open().await.map(|(client, _)| client)
    }

    async fn open() -> io::Result<(Self, UnixStream)> {
        timeout(STARTUP, async {
            let path = ipc::socket_path(ENDPOINT)?;
            let mut socket = ipc::client(&path, VERSION).await?;
            let peer = socket.peer_cred()?;
            let host: Instance = ipc::receive(&mut socket).await?;
            if peer.pid() != Some(host.pid as i32) {
                return Err(io::Error::other("桌面宿主进程身份不符"));
            }
            if host.release != env!("CARGO_PKG_VERSION") {
                return Err(io::Error::other("桌面宿主版本不符"));
            }
            if host.data != data_id()? {
                return Err(io::Error::other("桌面宿主数据目录不符"));
            }
            Ok((Self(host), socket))
        })
        .await?
    }

    pub async fn reopen(&self) -> io::Result<()> {
        match self.execute(BrowserCommand::Reopen).await? {
            BrowserReply::Reopened => Ok(()),
            _ => Err(io::Error::other("桌面宿主回执类型不符")),
        }
    }

    async fn original(&self) -> io::Result<UnixStream> {
        let (host, socket) = Self::open().await?;
        if host.0 != self.0 {
            return Err(io::Error::other("原桌面宿主已失效"));
        }
        Ok(socket)
    }

    pub(crate) async fn execute(&self, command: BrowserCommand) -> io::Result<BrowserReply> {
        let mut socket = self.original().await?;
        let id = Uuid::new_v4();
        let request = (self.instance(), id, Request::Execute(command));
        let received = timeout(ipc::HANDSHAKE, async {
            ipc::send(&mut socket, &request).await?;
            ipc::receive::<Response>(&mut socket).await
        })
        .await;
        let reply = match received {
            Ok(Ok(reply)) => reply,
            _ => {
                // After a possible write, only query the same instance. Never relaunch or resend.
                let lookup = async {
                    let mut socket = self.original().await?;
                    ipc::send(&mut socket, &(self.instance(), id, Request::Lookup)).await?;
                    ipc::receive::<Response>(&mut socket).await
                };
                timeout(ipc::HANDSHAKE, lookup)
                    .await
                    .map_err(io::Error::from)
                    .and_then(|result| result)
                    .map_err(|e| io::Error::other(format!("无法确认原操作结果：{e}")))?
            }
        };
        reply.map_err(io::Error::other)
    }
}

fn absent(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    )
}

impl BrowserClient {
    /// Connect to a ready instance, starting one only when the endpoint is absent or stale.
    pub async fn connect() -> io::Result<Self> {
        timeout(STARTUP, Self::connect_or_launch())
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "桌面宿主启动超时"))?
    }

    async fn connect_or_launch() -> io::Result<Self> {
        let _start = ipc::startup_lock("browser-start.lock").await?;
        match Self::existing().await {
            Err(e) if absent(&e) => {}
            other => return other,
        }
        // An unlinked endpoint does not confer ownership of a running browser.
        let owner = ipc::lock_file("browser.lock")?;
        match owner.try_lock() {
            Ok(()) => drop(owner),
            Err(fs::TryLockError::WouldBlock) => {
                return timeout(ipc::HANDSHAKE, Self::wait_for_endpoint())
                    .await
                    .map_err(|_| io::Error::other("桌面宿主仍在运行，端点不可用"))?;
            }
            Err(fs::TryLockError::Error(e)) => return Err(e),
        }
        let home = storage::home_dir()?;
        let bundle = "AI4ld.app/Contents/MacOS/ai4ld-desktop";
        let system_home = storage::system_home()?;
        let executable = if storage::PLATFORM {
            // Never fall back to an installed daily host for platform acceptance.
            env::current_exe()?.with_file_name(bundle)
        } else {
            [
                home.join("Applications").join(bundle),
                env::current_exe()?.with_file_name(bundle),
                Path::new("/Applications").join(bundle),
            ]
            .into_iter()
            .find(|p| p.is_file())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "找不到配套的 AI4ld.app"))?
        };
        let mut child = Command::new(executable)
            .arg("--background")
            .process_group(0)
            .current_dir(&home)
            .env_clear()
            .env("HOME", &system_home)
            .env("CFFIXED_USER_HOME", &system_home)
            .env("TMPDIR", env::temp_dir())
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let (exit, status) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let _ = exit.send(child.wait());
        });
        tokio::select! {
            host = Self::wait_for_endpoint() => host,
            result = status => {
                // A foreground launch can win ownership before the child starts.
                let status = result.map_err(io::Error::other)??;
                Self::existing().await.map_err(|e| io::Error::other(
                    format!("桌面宿主启动时退出（{status}）：{e}")
                ))
            }
        }
    }

    async fn wait_for_endpoint() -> io::Result<Self> {
        loop {
            match Self::existing().await {
                Err(e) if absent(&e) => sleep(Duration::from_millis(20)).await,
                other => return other,
            }
        }
    }
}
