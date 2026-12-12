use crate::{
    Context, Error, ErrorKind, Report, Result, WorkspaceNote, context,
    create::{configure_project, initialize_note, initialize_repository},
    resolve_directory,
    workspace::Repository,
};
use std::{fs, path::Path};

pub fn register_project(
    directory: &Path,
    target: &Path,
    name: Option<&str>,
    worktree_root: Option<&Path>,
) -> Result<Report<Context>> {
    let directory = resolve_directory(directory)?;
    let target = resolve_directory(&directory.join(target))?;
    let repo = match Repository::discover(&target) {
        Ok(repo) => Some(repo),
        Err(e) if e.kind == ErrorKind::NotARepository => None,
        Err(e) => return Err(e),
    };
    let main = repo
        .as_ref()
        .map_or(target.as_path(), |r| r.common.parent().unwrap());
    if let Ok(default) = crate::research_dir()?.path.canonicalize()
        && (default == target
            || default == main
            || repo.as_ref().is_some_and(|r| r.root == default))
    {
        return Err(Error::new(
            ErrorKind::ResearchDirRegistration,
            "不能注册默认科研目录，请指定实际项目目录",
            &default,
        ));
    }
    if let Some(repo) = &repo {
        match repo.project() {
            Ok(_) => return context(&target),
            Err(e) if e.kind == ErrorKind::ProjectNotRegistered => (),
            Err(e) => return Err(e),
        }
    }
    let basename = main
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| Error::new(ErrorKind::InvalidDirectory, "无法取得主工作树目录名", main))?;
    let name = name.unwrap_or(basename);
    if name.trim().is_empty() {
        return Err(Error::new(
            ErrorKind::InvalidProjectName,
            "项目名称不能为空",
            main,
        ));
    }
    let location = match worktree_root {
        Some(path) => registration_worktree_root(&directory, main, path)?,
        None => format!("../{basename}.worktrees").into(),
    };
    let location = location.to_str().ok_or_else(|| {
        Error::new(
            ErrorKind::InvalidDirectory,
            "工作树目录名不是 UTF-8",
            &location,
        )
    })?;
    let root = if let Some(repo) = &repo {
        crate::Worktree::read(repo.root.clone())?;
        &repo.root
    } else {
        check_children(&target)?;
        WorkspaceNote::inspect(&target)?;
        initialize_repository(&target)?;
        &target
    };
    let created = initialize_note(root, false)?;
    configure_project(root, location, name).map_err(|mut error| {
        if created {
            error.message.push_str(&format!(
                "已补建空笔记 {}。",
                root.join("WORKSPACE.md").display()
            ));
        }
        error
    })?;
    context(&target)
}

fn check_children(target: &Path) -> Result<()> {
    let entries = fs::read_dir(target).map_err(|e| Error::io(target, e))?;
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(target, e))?;
        let child = entry.path();
        if entry.file_name() == ".git" {
            return Err(Error::new(
                ErrorKind::UnsupportedRepositoryLayout,
                "已有 .git 入口，Git 无法识别有效工作树",
                &child,
            ));
        }
        if !entry
            .file_type()
            .map_err(|e| Error::io(&child, e))?
            .is_dir()
        {
            continue;
        }
        let marker = child.join(".git");
        // Bare repositories have a HEAD directly in the child instead of .git.
        let head = child.join("HEAD");
        if marker.try_exists().map_err(|e| Error::io(&marker, e))?
            || (head.try_exists().map_err(|e| Error::io(&head, e))?
                && crate::git::probe(&child)?.is_some())
        {
            return Err(Error::new(
                ErrorKind::NestedRepository,
                "子目录中有 Git 入口，请指定实际工作树",
                &child,
            ));
        }
    }
    Ok(())
}

/// Convert a caller-supplied worktree location to the shared Git configuration
/// value. Both the effective directory and main worktree are canonical paths.
pub fn registration_worktree_root(
    directory: &Path,
    main: &Path,
    input: &Path,
) -> Result<std::path::PathBuf> {
    let target = crate::resolve_location(&directory.join(input))?;
    if main == target {
        return Ok(".".into());
    }
    let mut relative = std::path::PathBuf::new();
    for parent in main.ancestors() {
        if let Ok(rest) = target.strip_prefix(parent) {
            if !rest.as_os_str().is_empty() {
                relative.push(rest);
            }
            return Ok(relative);
        }
        relative.push("..");
    }
    Err(Error::new(
        ErrorKind::InvalidDirectory,
        "无法确定相对主工作树的路径",
        &target,
    ))
}
