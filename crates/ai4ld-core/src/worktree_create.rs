use crate::{
    Context, Error, ErrorKind, Report, Repository, Result, WorkspaceNote, context, git,
    resolve_directory, validate_directory_name,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn invalid_root(path: &Path) -> Error {
    Error::new(
        ErrorKind::InvalidWorktreeRoot,
        "ai4ld.worktreeRoot 不可用，请以主工作树为基准设置相对路径，例如 git config --local --replace-all ai4ld.worktreeRoot ..",
        path,
    )
}

pub fn resolve_worktree_root(main: &Path, value: &str) -> Result<PathBuf> {
    if value.trim().is_empty() || Path::new(value).is_absolute() {
        return Err(invalid_root(main));
    }
    crate::resolve_location(&main.join(value)).map_err(|mut err| {
        err.kind = ErrorKind::InvalidWorktreeRoot;
        err.message = invalid_root(main).message;
        err
    })
}

pub enum Checkout<'a> {
    NewBranch(Option<&'a str>),
    Detached,
}

pub fn create_worktree(
    directory: &Path,
    name: &str,
    checkout: Checkout<'_>,
    from: Option<&str>,
) -> Result<Report<Context>> {
    validate_directory_name(name)?;
    let repo = Repository::discover(&resolve_directory(directory)?)?;
    let project = repo.project()?;
    let config = git::run(
        &repo.root,
        &["config", "--local", "--get", "ai4ld.worktreeRoot"],
    )?;
    if config.status.code() == Some(1) {
        return Err(invalid_root(&project.main_worktree));
    }
    let root = resolve_worktree_root(&project.main_worktree, &git::output(&repo.root, config)?)?;
    let target = root.join(name);
    let mut args = vec!["worktree", "add"];
    let branch = match checkout {
        Checkout::NewBranch(value) => Some(value.unwrap_or(name)),
        Checkout::Detached => None,
    };
    if let Some(branch) = branch {
        validate_branch(&repo.root, branch)?;
        args.extend(["-b", branch]);
    } else {
        args.push("--detach");
    }
    let start = from.unwrap_or("HEAD");
    // Unqualified revisions can resolve to a tag before a local branch.
    let revision = if from.is_some() && branch_exists(&repo.root, start)? {
        format!("refs/heads/{start}")
    } else {
        start.to_owned()
    };
    let commit = git::text(
        &repo.root,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{revision}^{{commit}}"),
        ],
    )
    .map_err(|mut err| {
        err.kind = ErrorKind::InvalidStartPoint;
        err.message = format!("无法将起点 {start} 解析为提交");
        err
    })?;
    let path = target.to_str().ok_or_else(|| invalid_root(&root))?;
    fs::create_dir_all(&root).map_err(|e| invalid_root(&root).because(e))?;
    // Git accepts pre-existing empty directories. Reserve this path exclusively.
    fs::create_dir(&target).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => Error::new(
            ErrorKind::PathAlreadyExists,
            "工作树目标路径已存在",
            &target,
        ),
        std::io::ErrorKind::PermissionDenied => invalid_root(&root).because(e),
        _ => Error::io(&target, e),
    })?;
    args.extend(["--", path, &commit]);
    git::text(&repo.root, &args).map_err(|mut err| {
        err.path = Some(target.clone());
        err.message = "git worktree add 失败。".into();
        if let Some(branch) = branch
            && let Ok(head) = git::text(
                &repo.root,
                &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
            )
        {
            err.message
                .push_str(&format!("分支 {branch} 指向 {head}。"));
        }
        if let Ok(actual) = Repository::discover(&target)
            && actual.common == repo.common
            && actual.root == target
        {
            err.message.push_str("目标工作树存在。");
            crate::create::describe_head(&target, &mut err.message);
            match WorkspaceNote::inspect(&target) {
                Ok(note) if note.exists => err.message.push_str("笔记文件存在。"),
                Ok(_) => err.message.push_str("笔记文件缺失。"),
                Err(note_error) => err.message.push_str(&note_error.message),
            }
        } else if target.is_dir() {
            err.message.push_str("目标目录存在，未确认工作树。");
        }
        err
    })?;
    crate::create::initialize_note(&target, true).map_err(|mut err| {
        let mut status = format!("关联工作树 {} 已检出。", target.display());
        if err.kind != ErrorKind::WorkspaceNoteCommitFailed {
            crate::create::describe_head(&target, &mut status);
        }
        err.message.insert_str(0, &status);
        err
    })?;
    context(&target)
}

fn validate_branch(root: &Path, branch: &str) -> Result<()> {
    let check = git::run(root, &["check-ref-format", "--branch", branch])?;
    // --branch can expand @{-n}; require a literal name for the new ref.
    if !check.status.success() || git::output(root, check)? != branch {
        return Err(Error::new(
            ErrorKind::InvalidBranchName,
            format!("无效的新分支名 {branch}，可用 --branch 指定合法名称或用 --detach 直接检出"),
            root,
        ));
    }
    if branch_exists(root, branch)? {
        return Err(Error::new(
            ErrorKind::BranchAlreadyExists,
            format!("分支 {branch} 已存在"),
            root,
        ));
    }
    Ok(())
}

fn branch_exists(root: &Path, branch: &str) -> Result<bool> {
    let exists = git::run(
        root,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )?;
    match exists.status.code() {
        Some(1) => Ok(false),
        Some(0) => Ok(true),
        _ => Err(git::failure(root, &exists)),
    }
}
