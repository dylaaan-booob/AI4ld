use crate::library::{Library, sources::SharedIssn};
use crate::{Error, ErrorKind, Result, git, resolve_directory, storage};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

#[derive(Default, Deserialize, Serialize)]
struct Settings {
    research_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sources: Option<SourceSettings>,
    access: Option<crate::access::AccessSettings>,
    #[serde(flatten)]
    other: toml::Table,
}

pub(crate) fn config_path() -> Result<PathBuf> {
    storage::app_dir()
        .map(|app| app.join("config.toml"))
        .map_err(|e| Error {
            run_id: None,
            completion_id: None,
            search_id: None,
            kind: ErrorKind::Config,
            message: "无法定位应用目录".into(),
            path: None,
            cause: Some(e.to_string()),
        })
}

fn read(path: &Path) -> Result<Settings> {
    let contents = match fs::symlink_metadata(path) {
        Ok(_) => fs::read_to_string(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(e) => Err(e),
    }
    .map_err(|e| Error::new(ErrorKind::Config, "无法读取配置", path).because(e))?;
    let settings: Settings = toml::from_str(&contents).map_err(|e| {
        // TOML's diagnostic quotes input lines, including rejected URLs and form values.
        let error = Error::new(ErrorKind::Config, "无法解析配置", path);
        if let Some(span) = e.span() {
            let line = contents
                .bytes()
                .take(span.start)
                .filter(|b| *b == b'\n')
                .count()
                + 1;
            error.because(format!("请检查第 {line} 行"))
        } else {
            error
        }
    })?;
    if settings
        .research_dir
        .as_ref()
        .is_some_and(|dir| !dir.is_absolute())
    {
        return Err(Error::new(
            ErrorKind::Config,
            "research_dir 必须是绝对路径",
            path,
        ));
    }
    Ok(settings)
}

#[derive(Debug)]
pub struct ResearchDirectory {
    pub path: PathBuf,
    /// Explicit paths must not be recreated on project creation, even when
    /// the user chose the same location as the built-in default.
    pub explicit: bool,
}

pub fn research_dir() -> Result<ResearchDirectory> {
    let path = config_path()?;
    let configured = read(&path)?.research_dir;
    Ok(ResearchDirectory {
        explicit: configured.is_some(),
        path: match configured {
            Some(dir) => dir,
            None => storage::home_dir()
                .map_err(|e| Error::io(&path, e))?
                .join("Research"),
        },
    })
}

pub fn set_research_dir(directory: &Path, target: &Path) -> Result<PathBuf> {
    let target = resolve_location(&directory.join(target))?;
    check_research_dir(&target)?;
    let path = config_path()?;
    let _lock = storage::write_lock(&path)
        .map_err(|e| Error::new(ErrorKind::Config, "无法锁定配置", &path).because(e))?;
    let mut settings = read(&path)?;
    fs::create_dir_all(&target).map_err(|e| Error::io(&target, e))?;
    let target = resolve_directory(&target)?;
    // A project needs to create a directory here. Exercise that operation
    // under the caller's actual permissions before publishing the setting.
    tempfile::tempdir_in(&target)
        .and_then(|probe| probe.close())
        .map_err(|e| Error::io(&target, e))?;
    if settings.research_dir.as_ref() == Some(&target) {
        return Ok(target);
    }
    settings.research_dir = Some(target.clone());
    let failure = || {
        Error::new(
            ErrorKind::Config,
            format!(
                "目录 {} 已存在，未能保存新配置，原配置保持不变",
                target.display()
            ),
            &path,
        )
    };
    let contents = toml::to_string(&settings).map_err(|e| failure().because(e))?;
    storage::publish(&path, contents.as_bytes()).map_err(|e| failure().because(e))?;
    Ok(target)
}

/// Resolve existing symlinks before applying "..", even when some components
/// are missing and no filesystem changes are permitted yet.
pub fn resolve_location(path: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(path).map_err(|e| Error::io(path, e))?;
    let mut resolved = PathBuf::new();
    for component in path.components() {
        if component == Component::ParentDir {
            resolved.pop();
            continue;
        }
        resolved.push(component);
        match fs::symlink_metadata(&resolved) {
            Ok(_) => resolved = resolve_directory(&resolved)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(Error::io(&resolved, e)),
        }
    }
    Ok(resolved)
}

pub(crate) fn check_research_dir(target: &Path) -> Result<()> {
    for parent in target.ancestors() {
        if parent.try_exists().map_err(|e| Error::io(parent, e))? {
            if git::in_repository(parent)? {
                return Err(Error::new(
                    ErrorKind::ResearchDirInRepository,
                    "默认科研目录不能位于 Git 仓库内",
                    target,
                ));
            }
            return Ok(());
        }
    }
    Err(Error::new(
        ErrorKind::InvalidDirectory,
        "无法定位已有父目录",
        target,
    ))
}

#[derive(Default, Serialize, Deserialize)]
struct SourceSettings {
    #[serde(flatten)]
    known: Sources,
    #[serde(flatten)]
    other: toml::Table,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FollowedJournal {
    pub source_id: String,
    pub name: String,
    pub issn: Vec<String>,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Sources {
    /// Ordered default scope. A number appears once regardless of its owners.
    pub issn: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub journals: Vec<FollowedJournal>,
    /// Only overlaps need an explicit record of the independent selection.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also_by_number: Vec<String>,
    pub conference: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub arxiv: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub biorxiv: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub medrxiv: Vec<String>,
}

pub(crate) fn source_id(raw: &str) -> Option<String> {
    let value = raw.trim().to_ascii_lowercase();
    let n = value
        .strip_prefix("https://openalex.org/")
        .unwrap_or(&value)
        .strip_prefix('s')?;
    (!n.is_empty() && !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("S{n}"))
}

pub(crate) fn normalized(
    ids: &[String],
    normalize: fn(&str) -> Option<String>,
) -> Option<Vec<String>> {
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for id in ids {
        let id = normalize(id)?;
        if seen.insert(id.clone()) {
            out.push(id)
        }
    }
    Some(out)
}

fn journal_numbers(issn: &[String], path: &Path) -> Result<Vec<String>> {
    normalized(issn, crate::library::normalize_issn)
        .ok_or_else(|| Error::new(ErrorKind::Config, "需要有效的期刊 ISSN 或 eISSN", path))
}

impl Sources {
    fn checked(self, path: &Path) -> Result<Self> {
        Ok(Self {
            journals: self.journals,
            also_by_number: self.also_by_number,
            issn: journal_numbers(&self.issn, path)?,
            biorxiv: normalized(&self.biorxiv, crate::provider::rxiv::category)
                .ok_or_else(|| Error::new(ErrorKind::Config, "需要有效的 bioRxiv 类别", path))?,
            medrxiv: normalized(&self.medrxiv, crate::provider::rxiv::category)
                .ok_or_else(|| Error::new(ErrorKind::Config, "需要有效的 medRxiv 类别", path))?,
            arxiv: normalized(&self.arxiv, crate::provider::arxiv::category).ok_or_else(|| {
                Error::new(ErrorKind::Config, "需要有效的 arXiv 类别，例如 cs.LG", path)
            })?,
            conference: normalized(&self.conference, source_id).ok_or_else(|| {
                Error::new(ErrorKind::Config, "需要有效的会议 OpenAlex Source ID", path)
            })?,
        })
    }

    pub(crate) fn read(path: &Path) -> Result<Self> {
        read(path)?.sources.unwrap_or_default().known.checked(path)
    }
}

#[derive(Debug, Serialize)]
pub struct SourcePreferences {
    #[serde(flatten)]
    pub sources: Sources,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shared_issn: Vec<SharedIssn>,
}

impl SourcePreferences {
    fn current(sources: Sources) -> Result<Self> {
        let shared_issn = if sources.issn.is_empty() {
            vec![]
        } else {
            Library::local()?.shared_issns(&sources.issn)?
        };
        Ok(Self {
            sources,
            shared_issn,
        })
    }
}

pub fn sources() -> Result<SourcePreferences> {
    SourcePreferences::current(Sources::read(&config_path()?)?)
}

pub fn set_sources(
    issn: Option<Vec<String>>,
    conference: Option<Vec<String>>,
    arxiv: Option<Vec<String>>,
    biorxiv: Option<Vec<String>>,
    medrxiv: Option<Vec<String>>,
) -> Result<SourcePreferences> {
    update_sources(|sources, path| {
        if let Some(issn) = issn {
            sources.issn = journal_numbers(&issn, path)?;
            sources.also_by_number.retain(|n| sources.issn.contains(n));
            sources.journals.retain_mut(|journal| {
                if journal.issn.is_empty() {
                    return true;
                }
                journal.issn.retain(|n| sources.issn.contains(n));
                !journal.issn.is_empty()
            });
        }
        if let Some(conference) = conference {
            sources.conference = conference;
        }
        if let Some(arxiv) = arxiv {
            sources.arxiv = arxiv;
        }
        if let Some(biorxiv) = biorxiv {
            sources.biorxiv = biorxiv;
        }
        if let Some(medrxiv) = medrxiv {
            sources.medrxiv = medrxiv;
        }
        Ok(())
    })
}

fn journal_id(id: &str, path: &Path) -> Result<String> {
    source_id(id)
        .ok_or_else(|| Error::new(ErrorKind::Config, "需要有效的期刊 OpenAlex Source ID", path))
}

pub fn follow_journal(id: &str, issn: Vec<String>) -> Result<SourcePreferences> {
    follow_verified_journal(|path| journal_id(id, path), issn)
}

pub fn follow_paper_journal(key: &str, issn: Vec<String>) -> Result<SourcePreferences> {
    follow_verified_journal(
        |path| {
            Library::local()?
                .get(key)?
                .bibliography
                .source_attribution
                .and_then(|a| a.source_id)
                .ok_or_else(|| Error::new(ErrorKind::Config, "当前书目没有已核实的期刊来源", path))
        },
        issn,
    )
}

fn follow_verified_journal(
    target: impl FnOnce(&Path) -> Result<String>,
    issn: Vec<String>,
) -> Result<SourcePreferences> {
    update_sources(|sources, path| {
        let id = target(path)?;
        let facts = Library::local()?.source_descriptions(&id)?;
        let source = facts
            .first()
            .ok_or_else(|| Error::new(ErrorKind::Config, "请先核实期刊来源", path))?;
        if facts.iter().any(|s| s.kind != "journal") {
            return Err(Error::new(
                ErrorKind::Config,
                "指定来源的期刊身份不成立或存在冲突",
                path,
            ));
        }
        let issn = journal_numbers(&issn, path)?;
        if (issn.is_empty() && facts.iter().any(|s| !s.issns.is_empty()))
            || issn
                .iter()
                .any(|n| !facts.iter().any(|s| s.issns.contains(n)))
        {
            return Err(Error::new(
                ErrorKind::Config,
                "请用 --issn 选择该刊已核实的一个或多个号码",
                path,
            ));
        }
        sources.select(FollowedJournal {
            source_id: id,
            name: source.name.clone(),
            issn,
        });
        Ok(())
    })
}

impl Sources {
    pub(crate) fn select(&mut self, selected: FollowedJournal) {
        for n in &selected.issn {
            if self.issn.contains(n) && !self.journals.iter().any(|j| j.issn.contains(n)) {
                self.also_by_number.push(n.clone());
            }
        }
        self.issn.extend_from_slice(&selected.issn);
        if let Some(current) = self
            .journals
            .iter_mut()
            .find(|j| j.source_id == selected.source_id)
        {
            let old = std::mem::replace(current, selected);
            self.release(old);
        } else {
            self.journals.push(selected);
        }
    }

    fn release(&mut self, old: FollowedJournal) {
        for n in old.issn {
            if !self.journals.iter().any(|j| j.issn.contains(&n)) {
                if self.also_by_number.contains(&n) {
                    self.also_by_number.retain(|direct| *direct != n);
                } else {
                    self.issn.retain(|number| *number != n);
                }
            }
        }
    }
}

pub fn unfollow_journal(id: &str) -> Result<SourcePreferences> {
    update_sources(|sources, path| {
        let id = journal_id(id, path)?;
        if let Some(index) = sources.journals.iter().position(|j| j.source_id == id) {
            let old = sources.journals.remove(index);
            sources.release(old);
        }
        Ok(())
    })
}

fn update_sources(
    change: impl FnOnce(&mut Sources, &Path) -> Result<()>,
) -> Result<SourcePreferences> {
    let path = config_path()?;
    change_sources(
        &path,
        |value| change(value, &path),
        SourcePreferences::current,
    )
}

pub(crate) fn change_sources<T>(
    path: &Path,
    change: impl FnOnce(&mut Sources) -> Result<()>,
    result: impl FnOnce(Sources) -> Result<T>,
) -> Result<T> {
    let error = || Error::new(ErrorKind::Config, "无法保存关注来源", path);
    let _lock = storage::write_lock(path).map_err(|e| error().because(e))?;
    let mut settings = read(path)?;
    let previous = &mut settings.sources.get_or_insert_default().known;
    let mut value = previous.clone();
    change(&mut value)?;
    let value = value.checked(path)?;
    if value == *previous {
        return result(value);
    }
    *previous = value.clone();
    let output = result(value)?;
    let contents = toml::to_string(&settings).map_err(|e| error().because(e))?;
    storage::publish(path, contents.as_bytes()).map_err(|e| error().because(e))?;
    Ok(output)
}

pub(crate) fn access_settings(
    change: Option<crate::access::Change>,
    check: impl FnOnce(&[uuid::Uuid]) -> Result<()>,
) -> Result<crate::access::AccessSettings> {
    let path = config_path()?;
    let _lock = if change.is_some() {
        Some(
            storage::write_lock(&path)
                .map_err(|e| Error::new(ErrorKind::Config, "无法锁定配置", &path).because(e))?,
        )
    } else {
        None
    };
    let mut config = read(&path)?;
    let current = config.access.get_or_insert_default();
    current.validate(&path)?;
    if let Some(change) = change {
        let old = current.clone();
        current.apply(change, &path)?;
        current.validate(&path)?;
        if *current != old {
            let affected = old
                .services
                .iter()
                .filter(|s| !current.services.contains(s))
                .map(|s| s.id)
                .collect::<Vec<_>>();
            check(&affected)?;
            let error = || Error::new(ErrorKind::Config, "无法保存访问配置，原配置保持不变", &path);
            let contents = toml::to_string(&config).map_err(|_| error())?;
            storage::publish(&path, contents.as_bytes()).map_err(|e| error().because(e))?;
        }
    }
    Ok(config.access.unwrap())
}
