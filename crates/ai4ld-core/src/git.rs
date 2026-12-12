use crate::{Error, ErrorKind, Result};
use std::{
    fs, io,
    path::Path,
    process::{Command, Output},
};

// Git can skip a damaged or inaccessible .git and discover an outer repo.
pub fn check_boundaries<'a>(directories: impl Iterator<Item = &'a Path>) -> Result<()> {
    for directory in directories {
        let marker = directory.join(".git");
        match fs::symlink_metadata(&marker) {
            Ok(_) => {
                return Err(Error::new(
                    ErrorKind::UnsupportedRepositoryLayout,
                    "已有 .git 入口，Git 无法识别有效工作树",
                    &marker,
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(Error::io(&marker, e)),
        }
    }
    Ok(())
}

pub fn in_repository(directory: &Path) -> Result<bool> {
    if probe(directory)?.is_some() {
        return Ok(true);
    }
    check_boundaries(directory.ancestors())?;
    Ok(false)
}

// Runtime preparation runs on a blocking worker. Scope Git configuration to the
// caller without mutating the service's process environment or other requests.
tokio::task_local! {
    pub(crate) static CALLER_ENV: Vec<(std::ffi::OsString, std::ffi::OsString)>;
}

pub(crate) fn command(cwd: &Path) -> Command {
    let mut command = Command::new("git");
    let _ = CALLER_ENV.try_with(|vars| {
        command.env_clear().envs(vars.iter().map(|(k, v)| (k, v)));
    });
    command
        .current_dir(cwd)
        .env_remove("GIT_DIR")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE");
    command
}

pub fn run(cwd: &Path, args: &[&str]) -> Result<Output> {
    command(cwd)
        .args(args)
        .output()
        .map_err(|e| Error::new(ErrorKind::Git, "无法运行 Git", cwd).because(e))
}

pub fn failure(cwd: &Path, out: &Output) -> Error {
    // Git stderr may contain commands and credentials from user filters.
    if CALLER_ENV.try_with(|_| ()).is_ok() {
        return Error::new(ErrorKind::Git, "启动准备期间 Git 操作失败", cwd).because(out.status);
    }
    Error::new(ErrorKind::Git, "Git 操作失败", cwd)
        .because(String::from_utf8_lossy(&out.stderr).trim_end())
}

pub fn text(cwd: &Path, args: &[&str]) -> Result<String> {
    let out = run(cwd, args)?;
    output(cwd, out)
}

pub fn output(cwd: &Path, out: Output) -> Result<String> {
    if !out.status.success() {
        return Err(failure(cwd, &out));
    }
    let mut s = String::from_utf8(out.stdout)
        .map_err(|e| Error::new(ErrorKind::Git, "无法解析 Git 输出", cwd).because(e))?;
    if s.ends_with('\n') {
        s.pop();
    }
    Ok(s)
}

// Discovery and Run status need a stable locale. Mutating Git operations
// (including user hooks) continue to inherit the caller's locale.
pub fn probe(cwd: &Path) -> Result<Option<String>> {
    let out = command(cwd)
        .env("LC_ALL", "C")
        .args([
            "rev-parse",
            "--is-bare-repository",
            "--is-inside-work-tree",
            "--path-format=absolute",
            "--git-common-dir",
        ])
        .output()
        .map_err(|e| Error::new(ErrorKind::Git, "无法运行 Git", cwd).because(e))?;
    if !out.status.success()
        && (out
            .stderr
            .starts_with(b"fatal: not a git repository (or any of the parent directories)")
            || out
                .stderr
                .starts_with(b"fatal: not a git repository (or any parent up to mount point "))
    {
        return Ok(None);
    }
    output(cwd, out).map(Some)
}
