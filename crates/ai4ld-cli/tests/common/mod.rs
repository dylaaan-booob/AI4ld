use serde_json::Value;
use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::TempDir;

pub struct Sandbox(TempDir);

impl Sandbox {
    pub fn new() -> Self {
        let s = Self(tempfile::tempdir().unwrap());
        std::fs::write(
            s.home().join(".gitconfig"),
            "[user]\n\tname = Scientist\n\temail = test@example.org\n[init]\n\tdefaultBranch = trunk\n",
        )
        .unwrap();
        s
    }

    pub fn home(&self) -> &Path {
        self.0.path()
    }

    pub fn path(&self, path: impl AsRef<Path>) -> PathBuf {
        self.home().canonicalize().unwrap().join(path)
    }

    pub fn command(&self, program: &str, cwd: impl AsRef<Path>) -> Command {
        let root = self.path("");
        let cwd = root.join(cwd).canonicalize().unwrap();
        assert!(
            cwd.starts_with(&root),
            "working directory outside sandbox: {cwd:?}"
        );
        let mut command = Command::new(program);
        command
            .current_dir(cwd)
            .env_clear()
            .env("PATH", env::var_os("PATH").unwrap())
            .env("HOME", self.0.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0");
        command
    }

    pub fn git_bytes(&self, cwd: impl AsRef<Path>, args: &[&str]) -> Vec<u8> {
        let out = self.command("git", cwd).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        out.stdout
    }

    #[allow(dead_code, reason = "Git helpers vary by test target")]
    pub fn git(&self, cwd: impl AsRef<Path>, args: &[&str]) -> String {
        String::from_utf8(self.git_bytes(cwd, args))
            .unwrap()
            .trim_end()
            .to_owned()
    }

    pub fn cli(&self, cwd: impl AsRef<Path>, args: &[&str]) -> Output {
        self.expect_exit(cwd, args, 0)
    }

    pub fn expect_exit(&self, cwd: impl AsRef<Path>, args: &[&str], code: i32) -> Output {
        let out = self
            .command(env!("CARGO_BIN_EXE_ai4ld"), cwd)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{args:?} {out:?}");
        if code != 0 {
            assert!(out.stdout.is_empty() && !out.stderr.is_empty(), "{out:?}");
        }
        out
    }

    pub fn json(&self, cwd: impl AsRef<Path>, args: &[&str]) -> Value {
        let out = self.cli(cwd, args);
        assert!(out.stderr.is_empty(), "{out:?}");
        assert_eq!(out.stdout.split(|c| *c == b'\n').count(), 2);
        serde_json::from_slice(&out.stdout).unwrap()
    }

    pub fn failure(&self, cwd: impl AsRef<Path>, args: &[&str], code: &str) -> Value {
        Self::failure_output(self.expect_exit(cwd, args, 1), code)
    }

    pub fn failure_output(out: Output, code: &str) -> Value {
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
        let value: Value =
            serde_json::from_slice(&out.stderr).unwrap_or_else(|_| panic!("{out:?}"));
        assert_eq!(value["level"], "error");
        assert_eq!(value["code"], code, "{value}");
        assert!(!value["message"].as_str().unwrap().is_empty());
        value
    }
}
