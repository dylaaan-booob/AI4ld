use crate::{Error, ErrorKind, Result};
use std::{
    env,
    ffi::{CString, OsStr, OsString},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

type Environment = Vec<(OsString, OsString)>;

pub(super) fn resolve(
    directory: &Path,
    program: &str,
    environment: &mut Environment,
) -> Result<PathBuf> {
    if program.contains('/') {
        return Ok(directory.join(program));
    }
    let search = |vars: &Environment| {
        env::split_paths(value(vars, "PATH")?)
            .map(|entry| directory.join(entry).join(program))
            .find(|candidate| executable(candidate))
    };
    if let Some(path) = search(environment) {
        return Ok(path);
    }
    if let Some(shell) = login_environment(directory, environment)
        && let Some(path) = search(&shell)
    {
        for (key, val) in shell {
            if let Some((_, current)) = environment.iter_mut().find(|(k, _)| k == &key) {
                if key == "PATH" {
                    let mut paths: Vec<_> = env::split_paths(current).collect();
                    for entry in env::split_paths(&val) {
                        if !paths.contains(&entry) {
                            paths.push(entry);
                        }
                    }
                    *current = env::join_paths(paths).unwrap();
                }
            } else {
                environment.push((key, val));
            }
        }
        return Ok(path);
    }
    Err(Error::new(
        ErrorKind::ProgramStart,
        "已记录本次尝试，未找到可执行程序",
        directory,
    ))
}

fn value<'a>(vars: &'a Environment, name: &str) -> Option<&'a OsStr> {
    vars.iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_os_str())
}

fn executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: the NUL-terminated path remains valid for this call.
    unsafe { libc::access(path.as_ptr(), libc::X_OK) == 0 }
}

fn login_environment(directory: &Path, caller: &Environment) -> Option<Environment> {
    let shell = Path::new(value(caller, "SHELL")?);
    if !shell.is_absolute() {
        return None;
    }
    // Separate login chatter from NUL-delimited exports. Neither the requested
    // program nor its arguments ever enter the shell command.
    let output = Command::new(shell)
        .args(["-lc", r"/usr/bin/printf '\0'; exec /usr/bin/env -0"])
        .current_dir(directory)
        .env_clear()
        .envs(caller.iter().map(|(k, v)| (k, v)))
        .env("PWD", directory)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(
        output
            .stdout
            .split(|&byte| byte == 0)
            .skip(1)
            .filter_map(|entry| {
                let equals = entry.iter().position(|&byte| byte == b'=')?;
                Some((
                    OsStr::from_bytes(&entry[..equals]).to_owned(),
                    OsStr::from_bytes(&entry[equals + 1..]).to_owned(),
                ))
            })
            .collect(),
    )
}
