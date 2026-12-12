use super::{Identifier, Paper, Publication};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Observation {
    pub provider: String,
    pub record_id: String,
    /// Unix time in milliseconds, as observed by the provider adapter.
    pub observed_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublicationType {
    Journal,
    Conference,
    Preprint,
}

/// A link to another record is not evidence of ownership or version equivalence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relation {
    pub kind: String,
    pub namespace: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CitationCount {
    pub count: u64,
    pub source: Observation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LookupTarget {
    Direct(Identifier),
    /// Canonical OpenAlex Work ID, e.g. W123. Never confers ownership.
    OpenAlex(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LookupStatus {
    Matched,
    Empty,
    Partial,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lookup {
    pub target: LookupTarget,
    pub purpose: String,
    pub status: LookupStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coverage {
    pub lookup: Lookup,
    pub source: Observation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventDate {
    Year(u16),
    Month(u16, u8),
    Day(u16, u8, u8),
}

impl EventDate {
    fn valid(self) -> bool {
        match self {
            Self::Year(y) => (1..=9999).contains(&y),
            Self::Month(y, m) => Self::Year(y).valid() && (1..=12).contains(&m),
            Self::Day(y, m, d) => {
                let last = match m {
                    2 if y.is_multiple_of(400) || y.is_multiple_of(4) && !y.is_multiple_of(100) => {
                        29
                    }
                    2 => 28,
                    4 | 6 | 9 | 11 => 30,
                    _ => 31,
                };
                Self::Month(y, m).valid() && (1..=last).contains(&d)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Published,
    PublishedOnline,
    SourceDate,
    Posted,
    Revised,
    Received,
    Accepted,
    Conference,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicationEvent {
    pub kind: EventKind,
    pub date: EventDate,
    pub raw: String,
    pub label: String,
    /// A date attested by the original source for this version.
    pub native: bool,
    pub revision: Option<u32>,
    pub first_version: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DateFact {
    pub event: PublicationEvent,
    pub version: Identifier,
    pub source: Observation,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Metadata<'a> {
    pub dates: &'a [PublicationEvent],
    /// Only actual probes performed for this observation. A record may have many unqueried aliases.
    pub lookups: &'a [Lookup],
    pub keywords: &'a [&'a str],
    pub subjects: &'a [&'a str],
    pub relations: &'a [Relation],
    pub citation_count: Option<u64>,
    pub abstract_text: Option<&'a str>,
    pub publication_type: Option<PublicationType>,
    pub source_name: Option<&'a str>,
    pub volume: Option<&'a str>,
    pub issue: Option<&'a str>,
    pub pages: Option<&'a str>,
    pub article_number: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact<T> {
    pub value: T,
    pub source: Option<Observation>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bibliography {
    pub dates: Vec<DateFact>,
    pub coverage: Vec<Coverage>,
    pub keywords: Vec<Fact<String>>,
    pub subjects: Vec<Fact<String>>,
    pub relations: Vec<Fact<Relation>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub has_preprints: Vec<Fact<Identifier>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conference_match: Option<super::ConferenceMatch>,
    pub citation_counts: BTreeMap<String, CitationCount>,
    pub title_source: Option<Observation>,
    pub authors: Option<Fact<Vec<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abstract_text: Option<Fact<String>>,
    pub publication_type: Option<Fact<PublicationType>>,
    pub source_name: Option<Fact<String>>,
    pub volume: Option<Fact<String>>,
    pub issue: Option<Fact<String>>,
    pub pages: Option<Fact<String>>,
    pub article_number: Option<Fact<String>>,
    pub issn: Option<Fact<String>>,
    pub source_id: Option<Fact<String>>,
}

fn text(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn fill(field: &mut Option<Fact<String>>, value: Option<&str>, source: Option<&Observation>) {
    if let Some(s) = text(value) {
        field.get_or_insert_with(|| Fact {
            value: s.to_owned(),
            source: source.cloned(),
        });
    }
}

fn union<T: PartialEq>(
    saved: &mut Vec<Fact<T>>,
    incoming: impl Iterator<Item = T>,
    source: Option<&Observation>,
) {
    for value in incoming {
        if !saved.iter().any(|f| f.value == value) {
            saved.push(Fact {
                value,
                source: source.cloned(),
            });
        }
    }
}

fn terms<'a>(values: &'a [&'a str]) -> impl Iterator<Item = String> + 'a {
    values
        .iter()
        .filter_map(|s| text(Some(s)))
        .map(str::to_owned)
}

impl Bibliography {
    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
    fn compatible_venue(&self, record: Publication<'_>) -> bool {
        let mut shared_id = false;
        for (saved, incoming) in [
            (&self.source_id, record.source_id),
            (&self.issn, record.issn),
        ] {
            if let (Some(old), Some(new)) = (saved, text(incoming)) {
                if old.value != new {
                    return false;
                }
                shared_id = true;
            }
        }
        shared_id
            || match (&self.source_name, text(record.metadata.source_name)) {
                (Some(old), Some(new)) => old.value == new,
                _ => true,
            }
    }
    fn cover(&mut self, record: Publication<'_>, source: &Observation) {
        use LookupStatus::{Empty, Matched};
        let identifiers = record.identifiers();
        let work = record
            .openalex_work
            .map(|w| w.strip_prefix("https://openalex.org/").unwrap_or(w));
        for lookup in record.metadata.lookups {
            let queried = match &lookup.target {
                LookupTarget::Direct(key) => identifiers.contains(key),
                LookupTarget::OpenAlex(key) => {
                    work == Some(key.as_str())
                        && key
                            .strip_prefix('W')
                            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                }
            };
            if !queried
                || lookup.purpose.trim().is_empty()
                || !matches!(lookup.status, Matched | Empty)
            {
                continue;
            }
            let old = self.coverage.iter_mut().find(|c| {
                c.source.provider == source.provider
                    && c.lookup.target == lookup.target
                    && c.lookup.purpose == lookup.purpose
            });
            let completed = Coverage {
                source: source.clone(),
                lookup: lookup.clone(),
            };
            match old {
                Some(old) if source.observed_at > old.source.observed_at => *old = completed,
                None => self.coverage.push(completed),
                _ => {}
            }
        }
    }

    pub(super) fn merge(&mut self, title: &str, version: &Identifier, record: Publication<'_>) {
        let source = record.source;
        if self.title_source.is_none() && text(record.title) == Some(title) {
            self.title_source = source.cloned();
        }
        if self.authors.is_none()
            && !record.authors.is_empty()
            && record.authors.iter().all(|s| !s.trim().is_empty())
        {
            self.authors = Some(Fact {
                value: record.authors.iter().map(|s| s.trim().to_owned()).collect(),
                source: source.cloned(),
            });
        }
        let meta = record.metadata;
        fill(&mut self.abstract_text, meta.abstract_text, source);
        if let Some(source) = source {
            for event in meta.dates.iter().filter(|event| event.date.valid()) {
                if !self.dates.iter().any(|d| {
                    d.version == *version
                        && d.event == *event
                        && d.source.provider == source.provider
                        && d.source.record_id == source.record_id
                }) {
                    self.dates.push(DateFact {
                        event: event.clone(),
                        version: version.clone(),
                        source: source.clone(),
                    });
                }
            }
        }
        if let Some(source) = source
            && !meta.lookups.is_empty()
        {
            self.cover(record, source);
        }
        union(&mut self.keywords, terms(meta.keywords), source);
        union(&mut self.subjects, terms(meta.subjects), source);
        union(
            &mut self.has_preprints,
            record.preprint_target().into_iter(),
            source,
        );
        union(&mut self.relations, meta.relations.iter().cloned(), source);
        if let (Some(count), Some(source)) = (meta.citation_count, source)
            && self
                .citation_counts
                .get(&source.provider)
                .is_none_or(|old| old.source.observed_at < source.observed_at)
        {
            self.citation_counts.insert(
                source.provider.clone(),
                CitationCount {
                    count,
                    source: source.clone(),
                },
            );
        }
        if self.compatible_venue(record) {
            if let Some(value) = meta.publication_type {
                self.publication_type.get_or_insert_with(|| Fact {
                    value,
                    source: source.cloned(),
                });
            }
            fill(&mut self.issn, record.issn, source);
            fill(&mut self.source_id, record.source_id, source);
            fill(&mut self.source_name, meta.source_name, source);
            fill(&mut self.volume, meta.volume, source);
            fill(&mut self.issue, meta.issue, source);
            fill(&mut self.pages, meta.pages, source);
            fill(&mut self.article_number, meta.article_number, source);
        }
    }
}

pub(super) fn read(
    db: &Connection,
    id: Uuid,
    version: &Identifier,
) -> rusqlite::Result<Box<Bibliography>> {
    let data: Option<String> = db
        .query_row(
            "SELECT payload FROM bibliographies WHERE paper_id=?1 AND version=?2",
            params![id, version],
            |row| row.get(0),
        )
        .optional()?;
    match data {
        None => Ok(Box::default()),
        Some(value) => serde_json::from_str(&value).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
        }),
    }
}

pub(super) fn supplement(
    db: &Connection,
    paper: &mut Paper,
    record: Publication<'_>,
    proof: Option<super::ConferenceMatch>,
) -> rusqlite::Result<bool> {
    let mut book = paper.bibliography.clone();
    if let Some(proof) = proof {
        book.conference_match.get_or_insert(proof);
    }
    book.merge(&paper.title, &paper.primary_identity, record);
    if paper.bibliography == book {
        return Ok(false);
    }
    if let Some(target) = record.preprint_target()
        && !paper.has_pmlr_identity()
        && record.pmlr_identity().is_none()
    {
        db.execute("INSERT OR IGNORE INTO version_targets(target,paper_id,source,toward_preprint) VALUES (?1,?2,?3,1)",params![target,paper.paper_id,paper.primary_identity])?;
    }
    let data = serde_json::to_string(&book)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    db.execute(
        "INSERT INTO bibliographies(paper_id,version,payload) VALUES (?1,?2,?3)
         ON CONFLICT(paper_id,version) DO UPDATE SET payload=excluded.payload",
        params![paper.paper_id, paper.primary_identity, data],
    )?;
    paper.bibliography = book;
    Ok(true)
}
