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
    #[serde(flatten)]
    other: toml::Table,
}

fn config_path() -> Result<PathBuf> {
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
    let settings: Settings = toml::from_str(&contents)
        .map_err(|e| Error::new(ErrorKind::Config, "无法解析配置", path).because(e))?;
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

#[derive(Default, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Sources {
    pub issn: Vec<String>,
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

impl Sources {
    fn checked(self, path: &Path) -> Result<Self> {
        Ok(Self {
            issn: normalized(&self.issn, crate::library::normalize_issn).ok_or_else(|| {
                Error::new(ErrorKind::Config, "需要有效的期刊 ISSN 或 eISSN", path)
            })?,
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

pub fn sources() -> Result<Sources> {
    Sources::read(&config_path()?)
}

pub fn set_sources(
    issn: Option<Vec<String>>,
    conference: Option<Vec<String>>,
    arxiv: Option<Vec<String>>,
    biorxiv: Option<Vec<String>>,
    medrxiv: Option<Vec<String>>,
) -> Result<Sources> {
    let path = config_path()?;
    let error = || Error::new(ErrorKind::Config, "无法保存关注来源", &path);
    let _lock = storage::write_lock(&path).map_err(|e| error().because(e))?;
    let mut settings = read(&path)?;
    let previous = &mut settings.sources.get_or_insert_default().known;
    let value = Sources {
        issn: issn.unwrap_or_else(|| previous.issn.clone()),
        biorxiv: biorxiv.unwrap_or_else(|| previous.biorxiv.clone()),
        medrxiv: medrxiv.unwrap_or_else(|| previous.medrxiv.clone()),
        arxiv: arxiv.unwrap_or_else(|| previous.arxiv.clone()),
        conference: conference.unwrap_or_else(|| previous.conference.clone()),
    }
    .checked(&path)?;
    if value == *previous {
        return Ok(value);
    }
    *previous = value;
    let contents = toml::to_string(&settings).map_err(|e| error().because(e))?;
    storage::publish(&path, contents.as_bytes()).map_err(|e| error().because(e))?;
    Ok(settings.sources.unwrap().known)
}
