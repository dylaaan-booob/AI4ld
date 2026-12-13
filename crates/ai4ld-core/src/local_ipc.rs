use crate::storage;
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    sync::Semaphore,
    time::sleep,
};

const MAX_FRAME: usize = 4 * 1024 * 1024;
// Charge the prefix and payload while reading only. A slow sender cannot
// reserve unbounded frame buffers, and executing a Run consumes no permits.
static FRAME_BYTES: Semaphore = Semaphore::const_new(32 * 1024 * 1024);
pub(crate) const HANDSHAKE: Duration = Duration::from_secs(5);

pub(crate) fn socket_path(name: &str) -> io::Result<PathBuf> {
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
    let path = dir.join(name);
    std::os::unix::net::SocketAddr::from_pathname(&path)
        .map_err(|_| io::Error::other("服务套接字路径过长"))?;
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

async fn check_version(socket: &mut UnixStream, version: u8) -> io::Result<()> {
    if socket.read_u8().await? != version {
        return Err(io::Error::other("服务协议版本不一致"));
    }
    Ok(())
}

pub(crate) async fn send<T: Serialize>(socket: &mut UnixStream, value: &T) -> io::Result<()> {
    let frame = serde_json::to_vec(value)?;
    if frame.len() > MAX_FRAME {
        return Err(io::Error::other("本地消息过大"));
    }
    socket.write_u32(frame.len() as u32).await?;
    socket.write_all(&frame).await
}

pub(crate) async fn receive<T: DeserializeOwned>(
    socket: &mut (impl AsyncReadExt + Unpin),
) -> io::Result<T> {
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

pub(crate) fn remove_socket(path: &Path, identity: (u64, u64)) -> io::Result<()> {
    if socket_identity(path)? == Some(identity) {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub(crate) fn lock_file(name: &str) -> io::Result<fs::File> {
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

pub(crate) async fn startup_lock(name: &str) -> io::Result<fs::File> {
    let startup = lock_file(name)?;
    loop {
        match startup.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) => sleep(Duration::from_millis(10)).await,
            Err(fs::TryLockError::Error(error)) => return Err(error),
        }
    }
    Ok(startup)
}

pub(crate) async fn client(path: &Path, version: u8) -> io::Result<UnixStream> {
    let identity = socket_identity(path)?.ok_or(io::ErrorKind::NotFound)?;
    let mut socket = UnixStream::connect(path).await?;
    check_peer(&socket)?;
    check_version(&mut socket, version).await?;
    if path.symlink_metadata()?.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "需要当前用户私有的服务端点",
        ));
    }
    if socket_identity(path)? != Some(identity) {
        return Err(io::Error::other("握手期间服务端点被替换"));
    }
    socket.write_u8(version).await?;
    Ok(socket)
}

pub(crate) async fn handshake(socket: &mut UnixStream, version: u8) -> io::Result<()> {
    check_peer(socket)?;
    socket.write_u8(version).await?;
    check_version(socket, version).await
}

pub(crate) async fn bind(path: &Path) -> io::Result<(UnixListener, (u64, u64))> {
    if let Some(identity) = socket_identity(path)? {
        match UnixStream::connect(path).await {
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                remove_socket(path, identity)?
            }
            Err(e) => return Err(e),
            Ok(_) => return Err(io::Error::other("服务端点正在使用")),
        }
    }
    let listener = UnixListener::bind(path)?;
    let identity = socket_identity(path)?.ok_or_else(|| io::Error::other("服务端点已失效"))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok((listener, identity))
}
