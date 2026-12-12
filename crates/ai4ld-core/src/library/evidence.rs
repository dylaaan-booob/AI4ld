use super::{
    Lookup, Metadata, Observation, Publication, PublicationEvent, PublicationType, Relation,
};
use serde::{Deserialize, Serialize};

/// A provider observation of one publication, retained independently of Library membership.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Evidence {
    pub source: Observation,
    pub doi: Option<String>,
    pub title: Option<String>,
    pub authors: Vec<Option<String>>,
    pub publication_type: Option<PublicationType>,
    pub abstract_text: Option<String>,
    pub source_name: Option<String>,
    pub issns: Vec<String>,
    pub volume: Option<String>,
    pub issue: Option<String>,
    pub pages: Option<String>,
    pub article_number: Option<String>,
    pub citation_count: Option<u64>,
    pub discovery: Discovery,
    pub dates: Vec<PublicationEvent>,
    pub relations: Vec<Relation>,
    pub published_dois: Vec<String>,
    pub has_preprints: Vec<String>,
    pub lookups: Vec<Lookup>,
}

impl Evidence {
    /// Borrow the same evidence for matching, selection or targeted completion.
    pub fn with_publication<T>(&self, use_record: impl FnOnce(Publication<'_>) -> T) -> T {
        let authors = self
            .authors
            .iter()
            .map(|s| s.as_deref().unwrap_or_default())
            .collect::<Vec<_>>();
        let issns = self.issns.iter().map(String::as_str).collect::<Vec<_>>();
        use_record(Publication {
            source: Some(&self.source),
            doi: self.doi.as_deref(),
            title: self.title.as_deref(),
            authors: &authors,
            has_preprints: &self
                .has_preprints
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            published_dois: &self
                .published_dois
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            issn: issns.first().copied(),
            metadata: Metadata {
                publication_type: self.publication_type,
                abstract_text: self.abstract_text.as_deref(),
                source_name: self.source_name.as_deref(),
                issns: &issns,
                volume: self.volume.as_deref(),
                issue: self.issue.as_deref(),
                pages: self.pages.as_deref(),
                article_number: self.article_number.as_deref(),
                citation_count: self.citation_count,
                discovery: Some(&self.discovery),
                dates: &self.dates,
                relations: &self.relations,
                lookups: &self.lookups,
                ..Metadata::default()
            },
            ..Publication::default()
        })
    }
}

pub fn normalize_issn(value: &str) -> Option<String> {
    let s = value.trim().to_ascii_uppercase();
    let digits = s.replace('-', "");
    if digits.len() != 8 || s.len() != 8 && (s.len() != 9 || s.as_bytes()[4] != b'-') {
        return None;
    }
    let mut total = 0;
    for (i, b) in digits.bytes().enumerate() {
        let d = match b {
            b'0'..=b'9' => b - b'0',
            b'X' if i == 7 => 10,
            _ => return None,
        };
        total += (8 - i) * usize::from(d);
    }
    (total % 11 == 0).then(|| format!("{}-{}", &digits[..4], &digits[4..]))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    Pdf,
    Landing,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub target: Option<super::Identifier>,
    pub field: String,
    pub index: usize,
    pub kind: LinkKind,
    pub url: String,
    pub version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    pub doi: Option<String>,
    pub text: Option<String>,
}

/// Ordered evidence from a single source record. Gaps identify partial fields.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discovery {
    pub raw_type: Option<String>,
    pub subtype: Option<String>,
    pub version: Option<String>,
    pub partial_authors: Vec<Option<String>>,
    pub references: Vec<Reference>,
    pub locations: Vec<Location>,
    pub gaps: Vec<String>,
}
