use super::{Receipt, Submission, runtime};
use crate::{Report, Result, storage};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    env, fs,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    process::Command,
    task::JoinSet,
    time::{sleep, timeout},
};

pub const SERVICE_MODE: &str = "--execution-runtime";
const VERSION: u8 = 1;
const MAX_FRAME: usize = 4 * 1024 * 1024;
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
    Ok(dir.join("exec.sock"))
}

async fn send<T: Serialize>(socket: &mut UnixStream, value: &T) -> io::Result<()> {
    let frame = serde_json::to_vec(value)?;
    if frame.len() > MAX_FRAME {
        return Err(io::Error::other("本地消息过大"));
    }
    socket.write_u32(frame.len() as u32).await?;
    socket.write_all(&frame).await
}

async fn receive<T: DeserializeOwned>(socket: &mut UnixStream) -> io::Result<T> {
    let size = socket.read_u32().await? as usize;
    if size > MAX_FRAME {
        return Err(io::Error::other("本地消息过大"));
    }
    let mut frame = vec![0; size];
    socket.read_exact(&mut frame).await?;
    Ok(serde_json::from_slice(&frame)?)
}

async fn connect(path: &Path) -> io::Result<UnixStream> {
    let mut socket = match UnixStream::connect(path).await {
        Ok(socket) => socket,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let mut service = Command::new(env::current_exe()?)
                .arg(SERVICE_MODE)
                .current_dir(storage::home_dir()?)
                .env_clear()
                .env("HOME", storage::home_dir()?)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            if service.stdout.take().unwrap().read_u8().await? != VERSION {
                return Err(io::Error::other("启动服务失败"));
            }
            UnixStream::connect(path).await?
        }
        Err(err) => return Err(err),
    };
    if socket.read_u8().await? != VERSION {
        return Err(io::Error::other("服务协议版本不一致"));
    }
    Ok(socket)
}

#[tokio::main(flavor = "current_thread")]
pub(super) async fn submit(request: Submission) -> io::Result<Result<Report<Receipt>>> {
    let mut socket = timeout(HANDSHAKE, connect(&socket_path()?)).await??;
    send(&mut socket, &request).await?;
    receive(&mut socket).await
}

async fn handle(mut socket: UnixStream) -> io::Result<()> {
    socket.write_u8(VERSION).await?;
    let request: Submission = timeout(HANDSHAKE, receive(&mut socket)).await??;
    let (reply, running) = tokio::task::spawn_blocking(move || runtime::launch(request)).await?;
    // Loss of the receipt does not release the service from its obligations.
    let sent = timeout(HANDSHAKE, send(&mut socket, &reply)).await;
    drop(socket);
    if let Some(child) = running {
        child.settle().await;
    }
    sent?
}

#[tokio::main(flavor = "current_thread")]
pub async fn serve() -> io::Result<()> {
    // SAFETY: setsid has no pointer arguments. This is the dedicated service process.
    if unsafe { libc::setsid() } == -1 {
        return Err(io::Error::last_os_error());
    }
    let path = socket_path()?;
    let listener = UnixListener::bind(&path)?;
    io::stdout().write_all(&[VERSION])?;
    io::stdout().flush()?;
    let mut active = JoinSet::new();
    loop {
        tokio::select! {
            connection = listener.accept() => {
                let (socket, _) = connection?;
                active.spawn(handle(socket));
            }
            Some(_) = active.join_next(), if !active.is_empty() => {}
            _ = sleep(Duration::from_secs(1)), if active.is_empty() => break,
        }
    }
    fs::remove_file(path)
}
