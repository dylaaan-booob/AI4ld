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
        let discovery = meta.discovery?;
        let kind = match meta.publication_type {
            Some(PublicationType::Journal) => SourceKind::Journal,
            Some(PublicationType::Conference) => SourceKind::Conference,
            Some(PublicationType::Preprint) => SourceKind::PreprintPlatform,
            None => SourceKind::Other,
        };
        let source_id = self.source_id.and_then(crate::source_id);
        let mut issns = discovery.issn_roles.clone();
        for &raw in meta.issns {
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
