use super::{AccessSettings, Error, ErrorKind, Path, Result, Uuid};
use crate::library::{
    Bibliography, Identifier, IssnRole, Library, SourceKind, sources::SourceTarget,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub source: MappingSource,
    pub service_id: Uuid,
    pub revision: Uuid,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MappingSource {
    Conference {
        source_id: String,
    },
    Journal {
        issns: Vec<String>,
        source_id: Option<String>,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MappingTarget {
    Conference {
        source_id: String,
    },
    Journal {
        issn: String,
        source_id: Option<String>,
    },
}

pub fn journal(issn: &str, source_id: Option<&str>) -> Result<MappingSource> {
    identify_journal(issn, source_id, &[], &mut None)
}

fn identify_journal(
    issn: &str,
    source_id: Option<&str>,
    saved: &[String],
    pairs: &mut Option<Vec<(String, String)>>,
) -> Result<MappingSource> {
    let path = crate::config::config_path()?;
    let issn = crate::library::normalize_issn(issn)
        .ok_or_else(|| Error::new(ErrorKind::Config, "需要有效的期刊 ISSN 或 eISSN", &path))?;
    let library = Library::local()?;
    let known = library.known_sources(&SourceTarget::Issn(issn.clone()))?;
    let pairs = match pairs {
        Some(pairs) => pairs,
        None => pairs.insert(library.journal_pairs()?),
    };
    let partner = |n: &str| {
        let mut matches = pairs.iter().filter_map(|(a, b)| {
            if a == n {
                Some(b)
            } else if b == n {
                Some(a)
            } else {
                None
            }
        });
        let first = matches.next()?;
        matches.all(|m| m == first).then_some(first)
    };
    // The pair itself must be unique in both directions. A shared number
    // cannot carry identity or introduce a second journal's identifiers.
    let paired = if known.len() <= 1
        && let Some(other) = partner(&issn)
        && partner(other) == Some(&issn)
    {
        let evidence = library.known_sources(&SourceTarget::Issn(other.clone()))?;
        match (known.as_slice(), evidence.as_slice()) {
            (_, []) => Some((other, None)),
            ([], [e]) => Some((other, Some(e.source.id.clone()))),
            _ => None,
        }
    } else {
        None
    };
    let paired_id = paired.as_ref().and_then(|(_, id)| id.clone());
    let id = match source_id {
        Some(id) => Some(
            crate::source_id(id)
                .filter(|id| {
                    known.iter().any(|e| e.source.id == *id) || paired_id.as_ref() == Some(id)
                })
                .ok_or_else(|| {
                    Error::new(ErrorKind::Config, "请先核实该期刊的来源身份和号码", &path)
                })?,
        ),
        None => match known.as_slice() {
            [] => paired_id,
            [e] => Some(e.source.id.clone()),
            _ => None,
        },
    };
    let mut issns = vec![issn];
    if let Some((other, _)) = paired {
        issns.push(other.clone());
    }
    if let Some(id) = &id {
        for source in library.source_descriptions(id)? {
            if source.kind != "journal" {
                return Err(Error::new(ErrorKind::Config, "来源类型与期刊冲突", &path));
            }
            for n in source.issns {
                if !issns.contains(&n) {
                    issns.push(n);
                }
            }
        }
    }
    // Removing a Paper need not invalidate the verified identifiers saved
    // with a mapping. Do not restore them across conflicting pairs or IDs.
    let has_pair = |number: &str| pairs.iter().any(|(a, b)| a == number || b == number);
    if !saved.is_empty() && known.len() <= 1 && !has_pair(&issns[0]) {
        for n in saved {
            if !issns.contains(n)
                && !has_pair(n)
                && library
                    .known_sources(&SourceTarget::Issn(n.clone()))?
                    .is_empty()
            {
                issns.push(n.clone());
            }
        }
    }
    Ok(MappingSource::Journal {
        issns,
        source_id: id,
    })
}

impl AccessSettings {
    pub(super) fn map(
        &mut self,
        target: MappingTarget,
        service_id: Uuid,
        revision: Option<Uuid>,
        path: &Path,
    ) -> Result<()> {
        if !self.services.iter().any(|s| s.id == service_id) {
            return Err(Error::new(
                ErrorKind::AccessConflict,
                "服务已移除或不存在，请重新读取配置",
                path,
            ));
        }
        let source = match target {
            MappingTarget::Journal { issn, source_id } => journal(&issn, source_id.as_deref())?,
            MappingTarget::Conference { source_id } => {
                let source_id = crate::source_id(&source_id).ok_or_else(|| {
                    Error::new(ErrorKind::Config, "需要有效的会议 OpenAlex Source ID", path)
                })?;
                if !conference(&source_id)? {
                    return Err(Error::new(
                        ErrorKind::Config,
                        "已有来源类型与会议冲突",
                        path,
                    ));
                }
                MappingSource::Conference { source_id }
            }
        };
        let previous = self.mappings.iter_mut().find(|m| m.source.same_as(&source));
        if previous.as_ref().map(|m| m.revision) != revision {
            return Err(conflict(path));
        }
        let new = Mapping {
            source,
            service_id,
            revision: Uuid::new_v4(),
        };
        if let Some(mapping) = previous {
            if mapping.service_id != service_id || mapping.source != new.source {
                *mapping = new;
            }
        } else {
            self.mappings.push(new);
        }
        Ok(())
    }

    pub(super) fn unmap(&mut self, revision: Uuid, path: &Path) -> Result<()> {
        let i = self
            .mappings
            .iter()
            .position(|m| m.revision == revision)
            .ok_or_else(|| conflict(path))?;
        self.mappings.remove(i);
        Ok(())
    }

    pub(super) fn validate_mappings(&self, path: &Path) -> Result<()> {
        for (i, mapping) in self.mappings.iter().enumerate() {
            let valid_id = |id: &String| crate::source_id(id).as_ref() == Some(id);
            let valid = match &mapping.source {
                MappingSource::Conference { source_id } => valid_id(source_id),
                MappingSource::Journal { issns, source_id } => {
                    !issns.is_empty()
                        && crate::normalized(issns, crate::library::normalize_issn).as_ref()
                            == Some(issns)
                        && source_id.as_ref().is_none_or(valid_id)
                }
            };
            if !valid
                || !self.services.iter().any(|s| s.id == mapping.service_id)
                || self.mappings[..i].iter().any(|other| {
                    other.revision == mapping.revision || other.source.same_as(&mapping.source)
                })
            {
                return Err(Error::new(ErrorKind::Config, "来源映射无效或重复", path));
            }
        }
        Ok(())
    }

    pub(super) fn unlink(&mut self, id: Uuid, unlink: Vec<Uuid>, path: &Path) -> Result<()> {
        let related: Vec<_> = self
            .mappings
            .iter()
            .filter(|m| m.service_id == id)
            .collect();
        if related.len() != unlink.len() || related.iter().any(|m| !unlink.contains(&m.revision)) {
            let sources = related
                .into_iter()
                .map(|m| match &m.source {
                    MappingSource::Conference { source_id } => format!("会议 {source_id}"),
                    MappingSource::Journal { issns, source_id } => issns
                        .iter()
                        .chain(source_id)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" / "),
                })
                .collect::<Vec<_>>()
                .join("、");
            return Err(Error::new(
                ErrorKind::AccessConflict,
                format!("请重新核对并确认将一并解除的来源映射（{sources}）"),
                path,
            ));
        }
        self.mappings.retain(|m| m.service_id != id);
        Ok(())
    }
}

fn conflict(path: &Path) -> Error {
    Error::new(
        ErrorKind::AccessConflict,
        "来源映射已变更或版本不符，请重新读取配置",
        path,
    )
}

fn conference(id: &str) -> Result<bool> {
    Ok(Library::local()?
        .source_descriptions(id)?
        .iter()
        .all(|s| s.kind == "conference"))
}

impl MappingSource {
    // Read all retained observations for this ID. A later observation can omit an
    // earlier number. Never traverse a second ID via a shared number.
    fn current(&self, pairs: &mut Option<Vec<(String, String)>>) -> Result<Option<Self>> {
        let (issns, source_id) = match self {
            Self::Conference { source_id } => {
                return Ok(conference(source_id)?.then(|| self.clone()));
            }
            Self::Journal { issns, source_id } => (issns, source_id),
        };
        match identify_journal(&issns[0], source_id.as_deref(), &issns[1..], pairs) {
            Ok(source) => Ok(Some(source)),
            Err(error) if error.kind == ErrorKind::Config => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Conference { source_id: a }, Self::Conference { source_id: b }) => a == b,
            (Self::Conference { .. }, _) | (_, Self::Conference { .. }) => false,
            (
                Self::Journal {
                    issns: left,
                    source_id: a,
                },
                Self::Journal {
                    issns: right,
                    source_id: b,
                },
            ) => match (a, b) {
                (Some(a), Some(b)) => a == b,
                _ => left.iter().any(|n| right.contains(n)),
            },
        }
    }
}

#[derive(Serialize)]
pub struct RecordAccess {
    pub version: Identifier,
    pub source_id: Option<String>,
    pub issns: Vec<String>,
    pub service_ids: Vec<Uuid>,
    pub default_service_id: Option<Uuid>,
}

pub fn resolve(key: &str) -> Result<Vec<RecordAccess>> {
    let paper = Library::local()?.get(key)?;
    let settings = super::settings()?;
    let mut mappings = vec![];
    let mut pairs = None;
    for m in settings.mappings {
        if let Some(source) = m.source.current(&mut pairs)? {
            mappings.push((source, m.service_id));
        }
    }
    let for_record = |version: &Identifier, book: &Bibliography| {
        let source_id = book
            .source_attribution
            .as_ref()
            .and_then(|a| a.source_id.clone());
        let venues = || book.publication_sources.iter().map(|f| &f.value);
        let direct = venues().any(|v| v.source_id.is_some());
        let mut issns = vec![];
        let mut service_ids = vec![];
        for venue in venues() {
            let target = match venue.kind {
                SourceKind::Journal => {
                    let mut numbers = vec![];
                    for n in &venue.issns {
                        if n.role != IssnRole::Linking {
                            numbers.push(n.value.clone());
                            if !issns.contains(&n.value) {
                                issns.push(n.value.clone());
                            }
                        }
                    }
                    if direct && venue.source_id.is_none() {
                        continue;
                    }
                    MappingSource::Journal {
                        issns: numbers,
                        source_id: venue.source_id.clone().or_else(|| source_id.clone()),
                    }
                }
                SourceKind::Conference => {
                    let Some(id) = &venue.source_id else {
                        continue;
                    };
                    MappingSource::Conference {
                        source_id: id.clone(),
                    }
                }
                SourceKind::PreprintPlatform | SourceKind::Other => continue,
            };
            for (source, id) in &mappings {
                if source.same_as(&target) && !service_ids.contains(id) {
                    service_ids.push(*id);
                }
            }
        }
        let default_service_id = match service_ids.as_slice() {
            [id] => Some(*id),
            _ => None,
        };
        RecordAccess {
            version: version.clone(),
            source_id,
            issns,
            service_ids,
            default_service_id,
        }
    };
    let mut output = vec![for_record(&paper.primary_identity, &paper.bibliography)];
    for draft in paper.preprints {
        if draft.primary_identity != paper.primary_identity {
            output.push(for_record(&draft.primary_identity, &draft.bibliography));
        }
    }
    Ok(output)
}
