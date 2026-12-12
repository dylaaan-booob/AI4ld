use crate::{Error, ErrorKind, Report, Result, git, index};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Serialize, serde::Deserialize)]
pub struct Project {
    pub name: String,
    pub main_worktree: PathBuf,
}

#[derive(Debug, Serialize, serde::Deserialize)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub head: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct WorkspaceNote {
    pub path: PathBuf,
    pub exists: bool,
}

#[derive(Debug, Serialize)]
pub struct Context {
    pub directory: PathBuf,
    pub project: Project,
    pub worktree: Worktree,
    pub workspace_note: WorkspaceNote,
}

pub fn resolve_directory(directory: &Path) -> Result<PathBuf> {
    let directory = directory.canonicalize().map_err(|e| {
        Error::new(ErrorKind::InvalidDirectory, "无法定位目录", directory).because(e)
    })?;
    if !directory.is_dir() {
        return Err(Error::new(
            ErrorKind::InvalidDirectory,
            "需要传入目录",
            &directory,
        ));
    }
    Ok(directory)
}

pub fn context(directory: &Path) -> Result<Report<Context>> {
    let directory = resolve_directory(directory)?;
    let repo = Repository::discover(&directory)?;
    let project = repo.project()?;
    let worktree = Worktree::read(repo.root)?;
    let workspace_note = WorkspaceNote::inspect(&worktree.path)?;
    Ok(Report::discovered(
        Context {
            directory,
            project,
            worktree,
            workspace_note,
        },
        &repo.common,
        Vec::new(),
    ))
}

pub fn unregister_project(directory: &Path) -> Result<Report<Project>> {
    let repo = Repository::discover(&resolve_directory(directory)?)?;
    let project = repo.project()?;
    for key in ["ai4ld.worktreeRoot", "ai4ld.name"] {
        git::run(&repo.root, &["config", "--local", "--unset-all", key])
            .and_then(|out| {
                // --unset-all returns 5 if the key is absent.
                if out.status.success()
                    || (key == "ai4ld.worktreeRoot" && out.status.code() == Some(5))
                {
                    Ok(())
                } else {
                    Err(git::failure(&repo.root, &out))
                }
            })
            .map_err(|mut e| {
                e.message = if key == "ai4ld.name" {
                    "ai4ld.worktreeRoot 已移除或原本缺失，未能移除 ai4ld.name".into()
                } else {
                    "未能移除 ai4ld.worktreeRoot，尚未处理 ai4ld.name".into()
                };
                e
            })?;
    }
    let mut warnings = Vec::new();
    if let Err(e) = index::forget(&repo.common) {
        warnings.push(
            Error::new(
                ErrorKind::IndexUpdateFailed,
                "已解除注册，未能清理项目索引",
                &repo.common,
            )
            .because(e),
        );
    }
    Ok(Report {
        value: project,
        warnings,
    })
}

impl WorkspaceNote {
    pub fn inspect(root: &Path) -> Result<Self> {
        let note = root.join("WORKSPACE.md");
        let exists = match fs::symlink_metadata(&note) {
            Ok(meta) if meta.is_file() => true,
            Ok(meta) => {
                let kind = if meta.is_symlink() {
                    "符号链接"
                } else if meta.is_dir() {
                    "目录"
                } else {
                    "特殊文件"
                };
                return Err(Error::new(
                    ErrorKind::WorkspaceNoteConflict,
                    format!("工作区笔记路径被{kind}占用"),
                    &note,
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(Error::io(&note, e)),
        };
        Ok(Self { path: note, exists })
    }
}

impl Worktree {
    pub(crate) fn read(path: PathBuf) -> Result<Self> {
        let symbolic = git::run(&path, &["symbolic-ref", "--quiet", "HEAD"])?;
        let branch = if symbolic.status.code() == Some(1) {
            None
        } else {
            let reference = git::output(&path, symbolic)?;
            let name = reference
                .strip_prefix("refs/heads/")
                .ok_or_else(|| Error::new(ErrorKind::Git, "HEAD 未指向本地分支", &path))?;
            let check = git::run(&path, &["show-ref", "--verify", "--quiet", &reference])?;
            if check.status.code() == Some(1) {
                return Ok(Self {
                    path,
                    branch: Some(name.into()),
                    head: None,
                });
            }
            if !check.status.success() {
                return Err(git::failure(&path, &check));
            }
            Some(name.to_owned())
        };
        let head = git::text(&path, &["rev-parse", "--verify", "HEAD^{commit}"])?;
        Ok(Self {
            path,
            branch,
            head: Some(head),
        })
    }
}

pub(crate) struct Repository {
    pub root: PathBuf,
    pub common: PathBuf,
}

impl Repository {
    pub fn discover(directory: &Path) -> Result<Self> {
        use ErrorKind::*;
        let info = git::probe(directory)?
            .ok_or_else(|| Error::new(NotARepository, "目录不属于 Git 仓库", directory))?;
        let unsupported = || {
            Error::new(
                UnsupportedRepositoryLayout,
                "仅支持标准非裸仓库及其关联工作树",
                directory,
            )
        };
        let mut fields = info.splitn(3, '\n');
        if fields.next() != Some("false") {
            return Err(unsupported());
        }
        if fields.next() != Some("true") {
            return Err(Error::new(
                NotAWorktree,
                "当前目录不在 Git 工作树内",
                directory,
            ));
        }
        let common = Path::new(fields.next().ok_or_else(unsupported)?);
        let common = common.canonicalize().map_err(|e| Error::io(common, e))?;
        if common.file_name() != Some(".git".as_ref()) {
            return Err(unsupported());
        }
        let main = common.parent().unwrap();
        let root = PathBuf::from(git::text(directory, &["rev-parse", "--show-toplevel"])?);
        git::check_boundaries(directory.ancestors().take_while(|p| *p != root))?;
        if root != main
            && (!matches_worktree(&root, &common)?
                || git::text(&common, &["rev-parse", "--is-bare-repository"])? != "false")
        {
            return Err(unsupported());
        }
        if let Some(parent) = main.parent()
            && git::in_repository(parent)?
        {
            return Err(Error::new(
                NestedRepository,
                "不支持独立嵌套的 Git 仓库",
                main,
            ));
        }
        Ok(Self { root, common })
    }

    pub fn project(&self) -> Result<Project> {
        let config = git::run(&self.root, &["config", "--local", "--get", "ai4ld.name"])?;
        let missing = || {
            Error::new(
                ErrorKind::ProjectNotRegistered,
                "仓库缺少有效的共享项目名称 ai4ld.name",
                &self.root,
            )
        };
        if config.status.code() == Some(1) {
            return Err(missing());
        }
        let name = git::output(&self.root, config)?;
        if name.trim().is_empty() {
            return Err(missing());
        }
        Ok(Project {
            name,
            main_worktree: self.common.parent().unwrap().to_owned(),
        })
    }
}

// A copied .git file can resolve to the same common directory and still
// borrow another worktree's index and HEAD. Check the reverse link too.
fn matches_worktree(root: &Path, common: &Path) -> Result<bool> {
    let info = git::text(
        root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
            "--show-toplevel",
            "--absolute-git-dir",
        ],
    )?;
    let expected = format!("{}\n{}\n", common.display(), root.display());
    let Some(dir) = info.strip_prefix(&expected).map(Path::new) else {
        return Ok(false);
    };
    if dir == common {
        return Ok(common.parent() == Some(root));
    }
    let link = dir.join("gitdir");
    let value = fs::read_to_string(&link).map_err(|e| Error::io(&link, e))?;
    let marker = dir.join(value.strip_suffix('\n').unwrap_or(&value));
    Ok(marker.canonicalize().map_err(|e| Error::io(&marker, e))? == root.join(".git"))
}

#[derive(Debug, Serialize)]
pub struct ListedWorktree {
    #[serde(flatten)]
    pub worktree: Worktree,
    pub current: bool,
}

pub fn list_worktrees(directory: &Path) -> Result<Report<Vec<ListedWorktree>>> {
    let repo = Repository::discover(&resolve_directory(directory)?)?;
    repo.project()?;
    let records = git::text(&repo.root, &["worktree", "list", "--porcelain", "-z"])?;
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    for path in records
        .split('\0')
        .filter_map(|field| field.strip_prefix("worktree "))
    {
        let path = PathBuf::from(path);
        let current = path == repo.root;
        if !current {
            let actual = matches_worktree(&path, &repo.common);
            if !matches!(actual, Ok(true)) {
                let mut warning = Error::new(
                    ErrorKind::WorktreeUnavailable,
                    "目录不可用或所属工作树已变更",
                    &path,
                );
                if let Err(e) = actual {
                    warning.cause = e.cause;
                }
                warnings.push(warning);
                continue;
            }
        }
        entries.push(ListedWorktree {
            current,
            worktree: Worktree::read(path)?,
        });
    }
    Ok(Report::discovered(entries, &repo.common, warnings))
}
