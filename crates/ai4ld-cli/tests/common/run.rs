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
        if thread::panicking() {
            // A failed handshake can leave a test listener or stale socket.
            // Wait for the service owner, not for that path to disappear.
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
        } else {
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
        if thread::panicking() {
            if let Err(error) = self.cleanup() {
                eprintln!("sample cleanup: {error}");
            }
        } else {
            self.wait_for_exit();
        }
    }
}
