use crate::{Context, Error, ErrorKind, Report, Result, WorkspaceNote, context, git, research_dir};
use std::{fs, path::Path};

pub fn validate_directory_name(name: &str) -> Result<()> {
    if name.trim().is_empty() || matches!(name, "." | "..") || name.contains(['/', '\\', '\0']) {
        return Err(Error::new(
            ErrorKind::InvalidDirectoryName,
            "需要单个有效目录名",
            Path::new(name),
        ));
    }
    Ok(())
}

pub fn create_project(name: &str) -> Result<Report<Context>> {
    validate_directory_name(name)?;
    let research = research_dir()?;
    crate::config::check_research_dir(&research.path)?;
    if !research.explicit {
        fs::create_dir_all(&research.path).map_err(|e| Error::io(&research.path, e))?;
    }
    let container = crate::resolve_directory(&research.path)?.join(name);
    fs::create_dir(&container).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => Error::new(
            ErrorKind::PathAlreadyExists,
            "项目容器路径已存在",
            &container,
        ),
        _ => Error::io(&container, e),
    })?;
    let main = container.join("main");
    fs::create_dir(&main).map_err(|e| Error::io(&main, e))?;
    initialize_repository(&main)?;
    configure_project(&main, "..", name)?;
    let created = initialize_note(&main, true).map_err(|mut err| {
        err.message = format!(
            "主工作树 {} 已初始化并写入 ai4ld.worktreeRoot 与 ai4ld.name。{}",
            main.display(),
            err.message
        );
        err
    })?;
    if !created {
        return Err(Error::new(
            ErrorKind::WorkspaceNoteCommitFailed,
            "项目已注册，已有笔记或删除状态保持不变，未执行首次提交",
            &main.join("WORKSPACE.md"),
        ));
    }
    context(&main)
}

pub(crate) fn initialize_repository(root: &Path) -> Result<()> {
    git::text(root, &["init"]).map_err(|mut err| {
        err.message = "git init 失败，目标目录已存在。".into();
        if root.join(".git").is_dir() {
            err.message.push_str("已核实 .git 目录存在。");
        }
        err
    })?;
    Ok(())
}

pub(crate) fn configure_project(root: &Path, worktree_root: &str, name: &str) -> Result<()> {
    for (key, value) in [("ai4ld.worktreeRoot", worktree_root), ("ai4ld.name", name)] {
        git::text(root, &["config", "--local", "--replace-all", key, value]).map_err(
            |mut err| {
                err.message = format!("未能写入仓库共享配置 {key}。");
                for field in ["ai4ld.worktreeRoot", "ai4ld.name"] {
                    if let Ok(actual) = git::text(root, &["config", "--local", "--get", field]) {
                        err.message.push_str(&format!("当前 {field} 为 {actual}。"));
                    }
                }
                err
            },
        )?;
    }
    Ok(())
}

/// Return true only for a file created by this invocation.
pub(crate) fn initialize_note(root: &Path, commit: bool) -> Result<bool> {
    let note = WorkspaceNote::inspect(root)?;
    // A missing file can still be in the index, or deleted from the index relative to HEAD.
    if note.exists
        || !git::text(root, &["ls-files", "--cached", "--", "WORKSPACE.md"])?.is_empty()
        || !git::text(
            root,
            &["diff", "--cached", "--name-only", "--", "WORKSPACE.md"],
        )?
        .is_empty()
    {
        return Ok(false);
    }
    fs::File::create_new(&note.path).map_err(|e| Error::io(&note.path, e))?;
    if commit {
        let ignored = git::run(root, &["check-ignore", "--quiet", "--", "WORKSPACE.md"])?;
        match ignored.status.code() {
            Some(0) => {
                return Err(Error::new(
                    ErrorKind::WorkspaceNoteIgnored,
                    "已创建空笔记，Git 忽略规则阻止了必要的提交",
                    &note.path,
                ));
            }
            Some(1) => (),
            _ => return Err(git::failure(root, &ignored)),
        }
        git::text(root, &["add", "--", "WORKSPACE.md"])
            .map_err(|err| note_failure(root, &note.path, "暂存", err))?;
        git::text(
            root,
            &[
                "commit",
                "--only",
                "-m",
                "Initialize workspace note",
                "--",
                "WORKSPACE.md",
            ],
        )
        .map_err(|err| note_failure(root, &note.path, "提交", err))?;
    }
    Ok(true)
}

pub(crate) fn describe_head(root: &Path, message: &mut String) {
    if let Ok(tree) = crate::Worktree::read(root.to_owned()) {
        message.push_str(&format!(
            "当前分支 {}，HEAD {}。",
            tree.branch.as_deref().unwrap_or("detached"),
            tree.head.as_deref().unwrap_or("尚无提交")
        ));
    }
}

pub(crate) fn describe_note(root: &Path, message: &mut String) {
    match WorkspaceNote::inspect(root) {
        Ok(note) if note.exists => message.push_str("笔记文件存在。"),
        Ok(_) => message.push_str("笔记文件缺失。"),
        Err(err) => message.push_str(&err.message),
    }
}

fn note_failure(root: &Path, path: &Path, step: &str, err: Error) -> Error {
    let mut message = format!("已创建空笔记，{step}失败。");
    describe_note(root, &mut message);
    describe_head(root, &mut message);
    if let Ok(entries) = git::text(root, &["ls-files", "--cached", "--", "WORKSPACE.md"]) {
        message.push_str(if entries.is_empty() {
            "暂存区无笔记条目。"
        } else {
            "暂存区有笔记条目。"
        });
    }
    Error::new(ErrorKind::WorkspaceNoteCommitFailed, message, path)
        .because(err.cause.filter(|s| !s.is_empty()).unwrap_or(err.message))
}
