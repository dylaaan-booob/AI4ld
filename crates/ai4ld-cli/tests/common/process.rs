//! Bounded waits for explicitly spawned clients and execution services.
use crate::run::RunSandbox;
use std::{
    fs::File,
    io::{self, Read, Seek},
    os::unix::{
        fs::FileExt,
        net::{UnixListener, UnixStream},
    },
    process::{Child, Command, ExitStatus, Output},
    thread,
    time::{Duration, Instant},
};

pub fn set_handshake_timeouts(stream: &UnixStream) {
    let timeout = Some(Duration::from_secs(5));
    stream.set_read_timeout(timeout).unwrap();
    stream.set_write_timeout(timeout).unwrap();
}

pub struct Process {
    child: Child,
    stdout: File,
    stderr: File,
}

// Each integration target uses a different subset of the process fixture.
#[allow(dead_code)]
impl Process {
    pub fn spawn(command: &mut Command) -> Self {
        Self::try_spawn(command).unwrap()
    }

    pub(super) fn try_spawn(command: &mut Command) -> io::Result<Self> {
        // Large outputs must not fill a pipe while we poll for exit.
        let stdout = tempfile::tempfile()?;
        let stderr = tempfile::tempfile()?;
        let child = command
            .stdout(stdout.try_clone()?)
            .stderr(stderr.try_clone()?)
            .spawn()?;
        Ok(Self {
            child,
            stdout,
            stderr,
        })
    }

    pub fn cli(s: &RunSandbox, cwd: &str, args: &[&str]) -> Self {
        Self::spawn(s.command(env!("CARGO_BIN_EXE_ai4ld"), cwd).args(args))
    }

    pub fn service(s: &RunSandbox) -> Self {
        let mut service = Self::cli(s, ".", &["--execution-runtime"]);
        let mut version = [0];
        let deadline = Instant::now() + Duration::from_secs(5);
        while service.stdout.read_at(&mut version, 0).unwrap() == 0 {
            service.check_pending(deadline, "execution runtime readiness");
        }
        assert_eq!(version, [16]);
        service
    }

    fn check_pending(&mut self, deadline: Instant, stage: &str) {
        if let Some(status) = self.try_wait().unwrap() {
            panic!(
                "{stage}: child exited early ({status}): {:?}",
                Self::read(&mut self.stderr).unwrap()
            );
        }
        assert!(
            Instant::now() < deadline,
            "{stage}: timed out (pid {})",
            self.id()
        );
        thread::sleep(Duration::from_millis(10));
    }

    pub fn accept(&mut self, listener: &UnixListener) -> UnixStream {
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    set_handshake_timeouts(&stream);
                    return stream;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    self.check_pending(deadline, "accept")
                }
                Err(e) => panic!("accept: {e}"),
            }
        }
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }
    pub fn has_diagnostic(&self) -> bool {
        self.stderr.metadata().unwrap().len() > 0
    }

    pub fn kill(&mut self) -> io::Result<()> {
        self.child.kill()
    }
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(status) = self.try_wait()? {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("waiting for child {}", self.id()),
                ));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn read(file: &mut File) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        file.rewind()?;
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    pub fn wait_with_output(mut self) -> io::Result<Output> {
        Ok(Output {
            status: self.wait()?,
            stdout: Self::read(&mut self.stdout)?,
            stderr: Self::read(&mut self.stderr)?,
        })
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if !matches!(self.try_wait(), Ok(Some(_))) {
            let _ = self.kill();
            if let Err(e) = self.wait() {
                eprintln!("child {} cleanup: {e}", self.id());
            }
        }
    }
}
