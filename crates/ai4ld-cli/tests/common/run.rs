pub mod process;
use crate::common::Sandbox;
use serde_json::Value;
use std::{
    fs, io,
    ops::Deref,
    thread,
    time::{Duration, Instant},
};

pub struct RunSandbox(Sandbox);

impl Deref for RunSandbox {
    type Target = Sandbox;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

pub fn until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !condition() {
        assert!(Instant::now() < deadline, "等待样本超时");
        thread::sleep(Duration::from_millis(25));
    }
}

impl RunSandbox {
    pub fn new() -> Self {
        let s = Self::with_browser_endpoint();
        // Also applies to public API samples. Never launch an installed desktop.
        fs::create_dir_all(s.path("Library/Application Support/AI4ld/browser.lock")).unwrap();
        s
    }

    pub fn with_browser_endpoint() -> Self {
        let s = Self(Sandbox::new());
        s.json(".", &["project", "create", "study"]);
        s
    }

    pub fn finished(&self, id: &str) -> Value {
        until(|| self.json(".", &["run", "status", id])["state"] == "finished");
        self.json(".", &["run", "result", id])
    }

    pub fn wait_for_exit(&self) {
        self.cleanup().unwrap();
    }

    // The runtime keeps one ownership file per executing request. Use its
    // UUID to ask the sample CLI to cancel, never signal an inferred PID.
    fn cancel_requests(&self) -> io::Result<()> {
        if !self.home().join(".ai4ld/exec.sock").try_exists()? {
            return Ok(());
        }
        let app = self.home().join("Library/Application Support/AI4ld");
        for entry in fs::read_dir(app)? {
            let name = entry?.file_name();
            let Some((kind, id)) = name
                .to_str()
                .and_then(|n| n.strip_suffix("-execute.lock"))
                .and_then(|n| n.split_once('-'))
            else {
                continue;
            };
            if !matches!(kind, "search" | "completion") || uuid::Uuid::parse_str(id).is_err() {
                continue;
            }
            let output = process::Process::try_spawn(
                self.command(env!("CARGO_BIN_EXE_ai4ld"), ".")
                    .args([kind, "cancel", id]),
            )?
            .wait_with_output()?;
            if !output.status.success() {
                return Err(io::Error::other(format!("cancel {kind} {id}: {output:?}")));
            }
        }
        Ok(())
    }

    fn cleanup(&self) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(15);
        let pause = |target: &str| {
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("waiting for {target}"),
                ));
            }
            thread::sleep(Duration::from_millis(25));
            Ok(())
        };
        let owner = self
            .home()
            .join("Library/Application Support/AI4ld/execution.lock");
        if owner.try_exists()? {
            let lock = fs::File::open(owner)?;
            loop {
                match lock.try_lock_shared() {
                    Ok(()) => break,
                    Err(fs::TryLockError::WouldBlock) => pause("execution service")?,
                    Err(fs::TryLockError::Error(e)) => return Err(e),
                }
            }
        }
        // A failed handshake can leave a test listener or stale socket.
        if !thread::panicking() {
            while self.home().join(".ai4ld/exec.sock").try_exists()? {
                pause("socket cleanup")?;
            }
        }
        let path = self.home().join("pids");
        if path.try_exists()? {
            for pid in fs::read_to_string(path)?.split_whitespace() {
                let id = pid.parse::<u32>().map_err(io::Error::other)?;
                if id <= 1 {
                    return Err(io::Error::other("invalid sample PID"));
                }
                while std::process::Command::new("/bin/kill")
                    .env_clear()
                    .args(["-0", pid])
                    .output()?
                    .status
                    .success()
                {
                    pause(pid)?;
                }
            }
        }
        Ok(())
    }
}

impl Drop for RunSandbox {
    fn drop(&mut self) {
        let cancellation = self.cancel_requests();
        if thread::panicking() {
            for result in [cancellation, self.cleanup()] {
                if let Err(error) = result {
                    eprintln!("sample cleanup: {error}");
                }
            }
        } else {
            self.wait_for_exit();
            cancellation.unwrap();
        }
    }
}
