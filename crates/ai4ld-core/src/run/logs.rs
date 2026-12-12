use super::store;
use crate::{Error, ErrorKind, Result};
use serde::Serialize;
use std::{
    fs::File,
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

#[derive(Clone, Copy)]
pub enum LogStream {
    Stdout,
    Stderr,
}

#[derive(Serialize)]
pub struct Logs {
    pub stdout: LogStatus,
    pub stderr: LogStatus,
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LogStatus {
    Readable { size: u64 },
    Missing,
    Unreadable,
}

fn open(path: &Path) -> io::Result<(File, u64)> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::other("日志应为普通文件"));
    }
    Ok((file, meta.len()))
}

pub(super) fn inspect(path: &Path) -> LogStatus {
    match open(path) {
        Ok((_, size)) => LogStatus::Readable { size },
        Err(e) if e.kind() == io::ErrorKind::NotFound => LogStatus::Missing,
        Err(_) => LogStatus::Unreadable,
    }
}

pub fn read_log(id: &str, stream: LogStream, mut dest: impl Write) -> Result<()> {
    let run = store::read(id)?;
    let path = match stream {
        LogStream::Stdout => run.stdout,
        LogStream::Stderr => run.stderr,
    };
    let (file, size) = open(&path).map_err(|e| {
        let mut err = if e.kind() == io::ErrorKind::NotFound {
            Error::new(ErrorKind::RunLogMissing, "运行日志不存在", &path)
        } else {
            Error::new(ErrorKind::RunLogUnreadable, "无法打开运行日志", &path)
        };
        err.run_id = Some(run.status.run_id);
        err.because(e)
    })?;
    // A descendant can still be appending after the main process has exited.
    io::copy(&mut file.take(size), &mut dest)
        .and_then(|_| dest.flush())
        .map_err(|e| Error::io(&path, e))
}
