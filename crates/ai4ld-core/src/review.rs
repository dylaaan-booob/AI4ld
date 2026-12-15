//! Opt-in diagnostics for the paired platform build and isolated CEF samples.
//! Only fixed labels, native page numbers and HTTP status codes cross this boundary.
use std::{
    fs,
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

use crate::{browser::task::TaskId, storage};

pub fn event(page: i32, stage: &'static str) {
    record(page, stage, None);
}

pub fn record(page: i32, stage: &'static str, status: Option<u16>) {
    write(page, stage, status, None)
}

pub fn task(task: TaskId, page: i32, stage: &'static str) {
    write(page, stage, None, Some(task))
}

fn write(page: i32, stage: &'static str, status: Option<u16>, task: Option<TaskId>) {
    if !(storage::PLATFORM || cfg!(feature = "test-support")) {
        return;
    }
    let Ok(root) = storage::home_dir() else {
        return;
    };
    if !storage::PLATFORM && !root.join("AI4LD_DESKTOP_SAMPLE").is_file() {
        return;
    }
    append(&root, page, stage, status, task);
}

fn append(root: &Path, page: i32, stage: &'static str, status: Option<u16>, task: Option<TaskId>) {
    // An existing private file opts in. Removing it stops further events even in
    // a long-lived host. Never truncate or follow links, or wait on a FIFO.
    let Ok(mut file) = fs::OpenOptions::new()
        .append(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join("trace.log"))
    else {
        return;
    };
    let Ok(meta) = file.metadata() else { return };
    // SAFETY: geteuid takes no arguments.
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.mode() & 0o077 != 0
        || meta.uid() != unsafe { libc::geteuid() }
    {
        return;
    }
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let code = status.map(|n| format!(" status={n}")).unwrap_or_default();
    let owner = task.map(|id| format!(" task={id:?}")).unwrap_or_default();
    let line = format!(
        "{millis} pid={} page={page} {stage}{code}{owner}\n",
        std::process::id()
    );
    let _ = file.write_all(line.as_bytes());
}

// Only classify the request. Never include its URL or any form data.
pub fn request(page: i32, post: bool, url: &str) {
    if !(storage::PLATFORM || cfg!(feature = "test-support")) {
        return;
    }
    event(
        page,
        if !post {
            "document.request"
        } else if school_login(url) {
            "document.school_post"
        } else {
            "document.post"
        },
    );
}

fn school_login(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        u.origin().ascii_serialization() == "https://ids.xmu.edu.cn"
            && matches!(u.path(), "/authserver/login" | "/authserver/login/")
    })
}

#[cfg(test)]
#[test]
fn distinguish_school_form_from_other_posts() {
    assert!(school_login(
        "https://ids.xmu.edu.cn/authserver/login/?q=test"
    ));
    assert!(!school_login(
        "https://ids.xmu.edu.cn/authserver/loginStatus"
    ));
    assert!(!school_login("https://example.org/authserver/login"));
}

pub fn landing(page: i32, value: &str) {
    event(
        page,
        match value {
            "target" => "landing.target",
            "login" => "landing.login",
            "challenge" => "landing.challenge",
            "processing" => "landing.processing",
            "authentication" => "landing.authentication",
            "institutional_sign_in_error" => "landing.institutional_error",
            "error" | "denied" => "landing.error",
            "loading" => "landing.loading",
            "empty" => "landing.empty",
            "wos_shell" => "landing.shell",
            _ => "landing.unknown",
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    #[test]
    fn diagnostics_require_private_regular_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("trace.log");
        let emit = || append(root.path(), 3, "document.response", Some(203), None);
        emit();
        assert!(!path.exists());
        let other = root.path().join("other");
        fs::write(&other, "").unwrap();
        symlink(&other, &path).unwrap();
        emit();
        assert_eq!(fs::metadata(&other).unwrap().len(), 0);
        fs::remove_file(&path).unwrap();
        fs::hard_link(&other, &path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        emit();
        assert_eq!(fs::metadata(&other).unwrap().len(), 0);
        fs::remove_file(&other).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        emit();
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        emit();
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .ends_with("page=3 document.response status=203\n")
        );
    }
}
