use super::{Publication, PublicationType, normalize_issn};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssnRole {
    Print,
    Electronic,
    Linking,
    Unspecified,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceNumber {
    pub value: String,
    pub role: IssnRole,
}

impl SourceNumber {
    pub(crate) fn add(numbers: &mut Vec<Self>, raw: &str, role: IssnRole) {
        if let Some(value) = normalize_issn(raw) {
            let number = Self { value, role };
            if !numbers.contains(&number) {
                numbers.push(number);
            }
        }
    }
}

impl super::Evidence {
    pub(crate) fn observe_issn(&mut self, raw: &str, role: IssnRole) {
        let roles = &mut self.discovery.issn_roles;
        let before = roles.len();
        SourceNumber::add(roles, raw, role);
        if let Some(number) = roles.get(before)
            && !self.issns.contains(&number.value)
        {
            self.issns.push(number.value.clone());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Journal,
    Conference,
    PreprintPlatform,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLocation {
    pub index: Option<usize>,
    pub primary: bool,
    pub id: Option<String>,
    pub source_type: Option<String>,
    pub landing_page_url: Option<String>,
}

/// The venue reported by one observation of this publication record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicationSource {
    pub kind: SourceKind,
    pub name: Option<String>,
    pub source_id: Option<String>,
    pub issns: Vec<SourceNumber>,
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub article_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<SourceLocation>,
}

impl Publication<'_> {
    pub(super) fn publication_source(self) -> Option<PublicationSource> {
        let meta = self.metadata;
        // A typed provider observation can supply a serial number even
        // without location metadata. Bare matching clues are not evidence.
        let discovery = match meta.discovery {
            Some(observed) => observed,
            None if self.source.is_some() && meta.publication_type.is_some() => {
                &super::Discovery::default()
            }
            None => return None,
        };
        let kind = match meta.publication_type {
            Some(PublicationType::Journal) => SourceKind::Journal,
            Some(PublicationType::Conference) => SourceKind::Conference,
            Some(PublicationType::Preprint) => SourceKind::PreprintPlatform,
            None => SourceKind::Other,
        };
        let source_id = self.source_id.and_then(crate::source_id);
        let mut issns = discovery.issn_roles.clone();
        for raw in meta.issns.iter().copied().chain(self.issn) {
            if !issns.iter().any(|n| n.value == raw) {
                SourceNumber::add(&mut issns, raw, IssnRole::Unspecified);
            }
        }
        if meta.source_name.is_none() && source_id.is_none() && issns.is_empty() {
            return None;
        }
        Some(PublicationSource {
            kind,
            name: meta.source_name.map(str::to_owned),
            source_id,
            issns,
            version: discovery.version.clone(),
            volume: meta.volume.map(str::to_owned),
            issue: meta.issue.map(str::to_owned),
            pages: meta.pages.map(str::to_owned),
            article_number: meta.article_number.map(str::to_owned),
            location: discovery.openalex.as_ref().and_then(|work| {
                let Some(index) = work.selected else {
                    return work.unindexed_primary.as_deref().cloned();
                };
                let pos = work.positions.get(index)?;
                Some(SourceLocation {
                    index: Some(index),
                    primary: Some(index) == work.primary,
                    id: pos.id.clone(),
                    source_type: pos.source_type.clone(),
                    landing_page_url: discovery
                        .locations
                        .iter()
                        .find(|l| l.index == index && l.kind == super::LinkKind::Landing)
                        .map(|l| l.url.clone()),
                })
            }),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceAttribution {
    pub source_id: Option<String>,
    pub basis: SourceBasis,
    pub candidate_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceBasis {
    Direct,
    Issn,
    Unresolved,
}

impl super::Bibliography {
    pub(super) fn source_numbers(&self) -> Vec<String> {
        let mut numbers = vec![];
        for fact in &self.publication_sources {
            if fact.value.source_id.is_some() {
                // A direct position supersedes the need for new probes. Old
                // coverage still names valid targets for an explicit refresh.
                return self
                    .coverage
                    .iter()
                    .filter_map(|c| match &c.lookup.target {
                        super::LookupTarget::Issn(issn) => Some(issn.clone()),
                        _ => None,
                    })
                    .collect();
            }
            for number in &fact.value.issns {
                if !numbers.contains(&number.value) {
                    numbers.push(number.value.clone());
                }
            }
        }
        numbers
    }

    pub(super) fn source_candidates(
        &self,
        db: &rusqlite::Connection,
    ) -> rusqlite::Result<(std::collections::BTreeSet<String>, bool)> {
        use super::sources::{SourceTarget, identities};
        let mut ids = std::collections::BTreeSet::new();
        let mut compatible = true;
        for number in self.source_numbers() {
            for (id, kind) in identities(db, &SourceTarget::Issn(number))? {
                let kind = kind.as_str();
                compatible &= self.publication_sources.iter().all(|f| match f.value.kind {
                    SourceKind::Journal => kind == "journal",
                    SourceKind::Conference => kind == "conference",
                    SourceKind::PreprintPlatform => kind == "repository",
                    SourceKind::Other => matches!(kind, "book series" | "other"),
                });
                ids.insert(id);
            }
        }
        Ok((ids, compatible))
    }

    pub(super) fn attribute_source(&mut self, db: &rusqlite::Connection) -> rusqlite::Result<()> {
        use super::{LookupStatus, LookupTarget};
        let direct: std::collections::BTreeSet<_> = self
            .publication_sources
            .iter()
            .filter_map(|f| f.value.source_id.clone())
            .collect();
        if !direct.is_empty() {
            let unique = direct.len() == 1;
            self.source_attribution = Some(SourceAttribution {
                source_id: if unique {
                    direct.first().cloned()
                } else {
                    None
                },
                basis: if unique {
                    SourceBasis::Direct
                } else {
                    SourceBasis::Unresolved
                },
                candidate_ids: direct.into_iter().collect(),
            });
            return Ok(());
        }
        let numbers = self.source_numbers();
        if numbers.is_empty() {
            return Ok(());
        }
        let (mut ids, compatible) = self.source_candidates(db)?;
        let mut complete = true;
        let mut matched = false;
        for number in numbers {
            let key = LookupTarget::Issn(number);
            match self.coverage.iter().find(|c| {
                c.source.provider == "openalex"
                    && c.lookup.purpose == "source"
                    && c.lookup.target == key
            }) {
                Some(c) if c.lookup.status == LookupStatus::Matched => {
                    matched = true;
                    ids.insert(c.source.record_id.clone());
                }
                Some(c) if c.lookup.status == LookupStatus::Empty => (),
                _ => complete = false,
            }
        }
        let resolved = complete && matched && compatible && ids.len() == 1;
        self.source_attribution = Some(SourceAttribution {
            source_id: if resolved { ids.first().cloned() } else { None },
            basis: if resolved {
                SourceBasis::Issn
            } else {
                SourceBasis::Unresolved
            },
            candidate_ids: ids.into_iter().collect(),
        });
        Ok(())
    }
}
