use crate::common::Sandbox;
use serde_json::Value;
use std::{
    fs,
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
        until(|| !self.path(".ai4ld/exec.sock").exists());
        if let Ok(pids) = fs::read_to_string(self.path("pids")) {
            for pid in pids.split_whitespace() {
                until(|| {
                    !self
                        .command("/bin/kill", ".")
                        .args(["-0", pid])
                        .output()
                        .unwrap()
                        .status
                        .success()
                });
            }
        }
    }
}

impl Drop for RunSandbox {
    fn drop(&mut self) {
        self.wait_for_exit();
    }
}
