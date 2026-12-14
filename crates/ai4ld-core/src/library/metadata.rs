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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asserted_by: Option<String>,
    pub kind: String,
    pub namespace: String,
    pub target: String,
}

impl Relation {
    pub(super) fn preprint_of(target: &Identifier) -> Option<Self> {
        let (namespace, value) = match target {
            Identifier::Pmid(value) => ("pmid", value),
            Identifier::Pmcid(value) => ("pmcid", value),
            _ => return None,
        };
        Some(Self {
            asserted_by: None,
            kind: "PreprintOf".into(),
            namespace: namespace.into(),
            target: value.clone(),
        })
    }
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
    /// A source lookup, independent of all article identities.
    Issn(String),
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
    pub(crate) fn parse_month(value: &str) -> Option<u8> {
        value.parse().ok().or_else(|| {
            [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ]
            .iter()
            .position(|v| value.eq_ignore_ascii_case(v))
            .map(|i| i as u8 + 1)
        })
    }

    pub(crate) fn valid(self) -> bool {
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
    pub issns: &'a [&'a str],
    pub discovery: Option<&'a super::Discovery>,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub publication_sources: Vec<Fact<super::PublicationSource>>,
    /// Computed from the current evidence on a Library read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_attribution: Option<super::SourceAttribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doi_spellings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub discovery: Vec<Fact<super::Discovery>>,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issns: Vec<Fact<String>>,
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

fn observe<T: PartialEq + Clone>(
    facts: &mut Vec<Fact<T>>,
    value: &T,
    source: Option<&Observation>,
) {
    if !facts.iter().any(|saved| {
        saved.value == *value
            && saved.source.as_ref().map(|o| (&o.provider, &o.record_id))
                == source.map(|o| (&o.provider, &o.record_id))
    }) {
        facts.push(Fact {
            value: value.clone(),
            source: source.cloned(),
        });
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
    pub(super) fn journal_numbers(&self) -> Vec<(String, String)> {
        use super::{IssnRole, SourceKind};
        let mut numbers = Vec::new();
        if self.competing_sources() {
            return numbers;
        }
        for fact in &self.publication_sources {
            let venue = &fact.value;
            if venue.kind == SourceKind::Journal
                && fact
                    .source
                    .as_ref()
                    .is_some_and(|o| o.provider == "openalex")
                && venue
                    .location
                    .as_ref()
                    .is_some_and(|p| p.primary && p.source_type.as_deref() == Some("journal"))
                && let Some(id) = &venue.source_id
            {
                for n in &venue.issns {
                    if n.role != IssnRole::Linking
                        && let Some(value) = super::normalize_issn(&n.value)
                    {
                        numbers.push((id.clone(), value));
                    }
                }
            }
        }
        numbers
    }

    fn competing_sources(&self) -> bool {
        let mut ids = self
            .publication_sources
            .iter()
            .filter_map(|fact| fact.value.source_id.as_ref());
        let first = self
            .source_id
            .as_ref()
            .map(|old| &old.value)
            .or_else(|| ids.next());
        first.is_some_and(|old| ids.any(|id| id != old))
    }

    fn compatible_venue(&self, record: Publication<'_>) -> bool {
        if self.source_id.is_none() && self.competing_sources() {
            return false;
        }
        let mut shared_id = false;
        if let Some(old) = &self.source_id {
            if let Some(new) = text(record.source_id) {
                if old.value != new {
                    return false;
                }
                shared_id = true;
            } else if self.competing_sources() {
                // An ISSN-only observation cannot disambiguate competing sources.
                return false;
            }
        }
        if self.issn.is_some() && text(record.issn).is_some() {
            let supplied = record
                .issn
                .into_iter()
                .chain(record.metadata.issns.iter().copied());
            if !self
                .issn
                .iter()
                .chain(&self.issns)
                .any(|old| supplied.clone().any(|new| new.trim() == old.value))
            {
                return false;
            }
        }
        shared_id
            || match (&self.source_name, text(record.metadata.source_name)) {
                (Some(old), Some(new)) => old.value.eq_ignore_ascii_case(new),
                _ => true,
            }
    }
    fn compatible_imprint(&self, record: Publication<'_>) -> bool {
        use super::{IssnRole, SourceNumber};
        let meta = record.metadata;
        let Some(discovery) = meta.discovery else {
            return true;
        };
        let fields = [
            (&self.volume, meta.volume),
            (&self.issue, meta.issue),
            (&self.pages, meta.pages),
            (&self.article_number, meta.article_number),
        ];
        if fields
            .iter()
            .any(|(old, new)| matches!((old,text(*new)), (Some(value),Some(s)) if value.value != s))
        {
            return false;
        }
        let carrier = |n: &&SourceNumber| matches!(n.role, IssnRole::Print | IssnRole::Electronic);
        let mut incoming = discovery.issn_roles.iter().filter(carrier).peekable();
        if incoming.peek().is_none() {
            return true;
        }
        // Only an observation that actually supplied the current imprint can
        // constrain later additions. Another edition stays in the evidence.
        self.publication_sources
            .iter()
            .filter(|fact| {
                fields
                    .iter()
                    .any(|(f, _)| f.as_ref().is_some_and(|v| v.source == fact.source))
            })
            .all(|fact| {
                let mut saved = fact.value.issns.iter().filter(carrier).peekable();
                saved.peek().is_none() || saved.any(|n| incoming.clone().any(|m| m == n))
            })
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
                LookupTarget::Issn(_) => false,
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
            self.retain_coverage(Coverage {
                lookup: lookup.clone(),
                source: source.clone(),
            });
        }
    }

    pub(super) fn retain_coverage(&mut self, completed: Coverage) -> bool {
        let old = self.coverage.iter_mut().find(|c| {
            c.source.provider == completed.source.provider
                && c.lookup.target == completed.lookup.target
                && c.lookup.purpose == completed.lookup.purpose
        });
        match old {
            Some(old) if completed.source.observed_at > old.source.observed_at => *old = completed,
            None => self.coverage.push(completed),
            _ => return false,
        }
        true
    }

    pub(super) fn merge_observation(&mut self, version: &Identifier, record: Publication<'_>) {
        let source = record.source;
        // A bare re-selection is not another Provider observation.
        if let Some(raw) = record.doi.and_then(super::doi_spelling)
            && (source.is_some()
                || !self
                    .doi_spellings
                    .iter()
                    .any(|saved| super::normalize_doi(saved) == super::normalize_doi(raw)))
        {
            let observed = record
                .metadata
                .discovery
                .map(|d| d.doi_spellings.as_slice())
                .unwrap_or_default();
            for spelling in observed
                .iter()
                .map(String::as_str)
                .chain(observed.is_empty().then_some(raw))
            {
                if !self.doi_spellings.iter().any(|s| s == spelling) {
                    self.doi_spellings.push(spelling.to_owned());
                }
            }
        }
        let meta = record.metadata;
        if let Some(source) = source {
            for event in meta.dates.iter().filter(|event| event.date.valid()) {
                if let Some(saved) = self.dates.iter_mut().find(|d| {
                    d.version == *version
                        && d.event == *event
                        && d.source.provider == source.provider
                        && d.source.record_id == source.record_id
                }) {
                    // Only native revision dates use observation time to resolve
                    // corrections. Repeated ordinary publication facts are idempotent.
                    if event.native && matches!(event.kind, EventKind::Posted | EventKind::Revised)
                    {
                        saved.source.observed_at = saved.source.observed_at.max(source.observed_at);
                    }
                } else {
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
        if let Some(venue) = record.publication_source() {
            observe(&mut self.publication_sources, &venue, source);
        }
        if let Some(discovery) = meta.discovery {
            for venue in &discovery.competing_locations {
                observe(&mut self.publication_sources, venue, source);
            }
            if let Some(position) = discovery.verified_location.as_ref() {
                observe(
                    &mut self.publication_sources,
                    &position.value,
                    position.source.as_ref(),
                );
                let mut native = discovery.clone();
                native.verified_location = None;
                observe(&mut self.discovery, &native, source);
            } else {
                observe(&mut self.discovery, discovery, source);
            }
        }

        union(
            &mut self.has_preprints,
            record.preprint_targets().into_iter(),
            source,
        );
        for relation in meta.relations {
            if matches!(relation.kind.as_str(), "is-version-of" | "has-version") {
                observe(&mut self.relations, relation, source);
            } else {
                union(
                    &mut self.relations,
                    std::iter::once(relation.clone()),
                    source,
                );
            }
        }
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
    }

    pub(super) fn merge_book(&mut self, title: &str, record: Publication<'_>) {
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
        union(&mut self.keywords, terms(meta.keywords), source);
        union(&mut self.subjects, terms(meta.subjects), source);
        // A competing Source ID can arrive *after* a number-only supplement.
        // Keep its observation, but withdraw the now disputed journal fields.
        if self.competing_sources()
            && self
                .publication_type
                .as_ref()
                .is_some_and(|kind| kind.value == PublicationType::Journal)
        {
            for field in [
                &mut self.volume,
                &mut self.issue,
                &mut self.pages,
                &mut self.article_number,
            ] {
                if field.as_ref().is_some_and(|saved| {
                    self.publication_sources
                        .iter()
                        .any(|fact| fact.source == saved.source && fact.value.source_id.is_none())
                }) {
                    *field = None;
                }
            }
        }
        if self.compatible_venue(record) {
            if let Some(value) = meta.publication_type {
                self.publication_type.get_or_insert_with(|| Fact {
                    value,
                    source: source.cloned(),
                });
            }
            fill(&mut self.issn, record.issn, source);
            union(&mut self.issns, terms(meta.issns), source);
            fill(&mut self.source_id, record.source_id, source);
            if let Some(position) = meta.discovery.and_then(|d| d.verified_location.as_ref()) {
                fill(
                    &mut self.source_id,
                    position.value.source_id.as_deref(),
                    position.source.as_ref(),
                );
            }
            fill(&mut self.source_name, meta.source_name, source);
            if self.compatible_imprint(record) {
                fill(&mut self.volume, meta.volume, source);
                fill(&mut self.issue, meta.issue, source);
                fill(&mut self.pages, meta.pages, source);
                fill(&mut self.article_number, meta.article_number, source);
            }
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
    book.merge_observation(&paper.primary_identity, record);
    book.merge_book(&paper.title, record);
    if paper.bibliography == book {
        return Ok(false);
    }
    if !paper.has_pmlr_identity() && record.pmlr_identity().is_none() {
        for target in record.preprint_targets() {
            db.execute("INSERT OR IGNORE INTO version_targets(target,paper_id,source,toward_preprint) VALUES (?1,?2,?3,1)",params![target,paper.paper_id,paper.primary_identity])?;
        }
    }
    paper.bibliography = book;
    save(db, paper)?;
    Ok(true)
}

fn save(db: &Connection, paper: &Paper) -> rusqlite::Result<()> {
    let data = serde_json::to_string(&paper.bibliography)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    db.execute(
        "INSERT INTO bibliographies(paper_id,version,payload) VALUES (?1,?2,?3)
         ON CONFLICT(paper_id,version) DO UPDATE SET payload=excluded.payload",
        params![paper.paper_id, paper.primary_identity, data],
    )?;
    Ok(())
}

impl super::Library {
    /// Apply a confirmed empty lookup to the current owner of the same direct
    /// identity. No record, alias, version relation or title is synthesized.
    pub fn record_empty(&self, target: Uuid, empty: &Coverage) -> crate::Result<super::Admission> {
        use rusqlite::{OpenFlags, TransactionBehavior};
        let mut db = self
            .open_existing(OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_paper(target))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let paper = super::read_paper(&tx, target)
            .optional()
            .map_err(|e| self.problem(e))?
            .ok_or_else(|| self.missing_paper(target))?;
        let result = apply_empty(&tx, paper, empty).map_err(|e| self.problem(e))?;
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(result)
    }
}

pub(super) fn apply_empty(
    db: &Connection,
    paper: Paper,
    empty: &Coverage,
) -> rusqlite::Result<super::Admission> {
    use super::{Admission, ConflictReason, IdentityConflict};
    let LookupTarget::Direct(key) = &empty.lookup.target else {
        return Ok(Admission::InsufficientEvidence);
    };
    if empty.lookup.status != LookupStatus::Empty || empty.lookup.purpose.trim().is_empty() {
        return Ok(Admission::InsufficientEvidence);
    }
    if !paper.direct_identifiers.contains(key) {
        return Ok(Admission::Conflict(IdentityConflict {
            reason: ConflictReason::TargetMismatch,
            owners: vec![(key.clone(), super::owner(db, key)?)],
        }));
    }
    record_coverage(db, paper, [key], empty)
}

/// The caller has verified each target in this transaction. Multiple drafts
/// can name the same formal record, even when the lookup finds no article.
pub(super) fn record_coverage<'a>(
    db: &Connection,
    mut paper: Paper,
    versions: impl IntoIterator<Item = &'a Identifier>,
    coverage: &Coverage,
) -> rusqlite::Result<super::Admission> {
    use super::Admission;
    let mut changed = false;
    for key in versions {
        if let Some(draft) = paper
            .preprints
            .iter_mut()
            .find(|d| d.direct_identifiers.contains(key))
        {
            if draft.bibliography.retain_coverage(coverage.clone()) {
                draft.save(db, paper.paper_id)?;
                if draft.primary_identity == paper.primary_identity {
                    paper.bibliography = draft.bibliography.clone();
                }
                changed = true;
            }
        } else if paper.bibliography.retain_coverage(coverage.clone()) {
            save(db, &paper)?;
            changed = true;
        }
    }
    if !changed {
        return Ok(Admission::Reused(paper));
    }
    db.execute(
        "UPDATE papers SET revision=?1 WHERE paper_id=?2",
        params![Uuid::new_v4(), paper.paper_id],
    )?;
    Ok(Admission::Supplemented {
        paper,
        added: vec![],
    })
}
