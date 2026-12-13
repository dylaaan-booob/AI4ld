use super::{
    Connection, Identifier, LazyLock, Paper, Publication, Regex, Uuid, normalize_doi,
    normalize_europe_pmc, params,
};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy)]
pub enum NativePreprint<'a> {
    Arxiv(&'a str),
    /// Only the native versionList on a PPR record supplies sibling identities.
    EuropePmc {
        versions: &'a [PprVersion<'a>],
    },
    Biorxiv {
        version: Option<&'a str>,
    },
    Medrxiv {
        version: Option<&'a str>,
    },
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preprint {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "super::Bibliography::is_empty")]
    pub bibliography: Box<super::Bibliography>,
    pub primary_identity: Identifier,
    pub direct_identifiers: Vec<Identifier>,
    pub revisions: Vec<Revision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bibliography_revision: Option<Revision>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arxiv_claims: Vec<super::ArxivClaim>,
    pub published_dois: Vec<Identifier>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub published_ids: Vec<Identifier>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    pub record: Identifier,
    /// Omitted when the provider identifies the release without a number.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// Observed on the record itself, never inferred from another DOI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doi: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct PprVersion<'a> {
    pub key: &'a str,
    pub number: Option<u64>,
}

pub(super) fn is_ppr(id: &Identifier) -> bool {
    matches!(id, Identifier::EuropePmc(key) if key.starts_with("PPR:"))
}

fn europe_pmc(key: &str, versions: &[PprVersion<'_>]) -> Option<Preprint> {
    let record = normalize_europe_pmc(key).filter(is_ppr)?;
    let mut evidence = Preprint::new(record, None);
    for version in versions {
        let Some(record) = normalize_europe_pmc(version.key).filter(is_ppr) else {
            continue;
        };
        if !evidence.direct_identifiers.contains(&record) {
            evidence.direct_identifiers.push(record.clone());
        }
        if let Some(number) = version.number.filter(|n| *n > 0) {
            let revision = Revision {
                doi: None,
                record,
                version: format!("v{number}"),
            };
            if !evidence.revisions.contains(&revision) {
                evidence.revisions.push(revision);
            }
        }
    }
    Some(evidence)
}

impl Publication<'_> {
    pub(super) fn preprint_evidence(self) -> Option<Preprint> {
        let mut evidence = match self.preprint {
            Some(NativePreprint::Arxiv(id)) => {
                let mut native = arxiv(id)?;
                native.arxiv_claims = self.arxiv_claims.to_vec();
                native
            }
            Some(NativePreprint::Biorxiv { version }) => {
                rxiv(Identifier::Biorxiv, self.doi?, version)?
            }
            Some(NativePreprint::Medrxiv { version }) => {
                rxiv(Identifier::Medrxiv, self.doi?, version)?
            }
            Some(NativePreprint::EuropePmc { versions }) => europe_pmc(self.europe_pmc?, versions)?,
            None => self
                .doi
                .and_then(normalize_doi)
                .and_then(|doi| datacite(&doi))
                .or_else(|| europe_pmc(self.europe_pmc?, &[]))
                .or_else(|| {
                    if self.metadata.publication_type != Some(super::PublicationType::Preprint) {
                        return None;
                    }
                    let id = self
                        .doi
                        .and_then(normalize_doi)
                        .or_else(|| self.other_identifiers().next())?;
                    Some(Preprint::new(id, None))
                })?,
        };
        if (matches!(self.preprint, Some(NativePreprint::Arxiv(_)))
            || is_ppr(&evidence.primary_identity))
            && let Some(doi) = self.doi.and_then(normalize_doi)
        {
            if let Some(arxiv) = datacite(&doi) {
                extend(&mut evidence.direct_identifiers, arxiv.direct_identifiers);
                extend(&mut evidence.revisions, arxiv.revisions);
            } else {
                evidence.direct_identifiers.push(doi);
            }
        }
        extend(&mut evidence.direct_identifiers, self.other_identifiers());
        (evidence.published_dois, evidence.published_ids) = self
            .published_targets(&evidence.direct_identifiers)
            .into_iter()
            .partition(|id| matches!(id, Identifier::Doi(_)));
        Some(evidence)
    }

    pub(super) fn revision_number(self) -> Option<String> {
        let source = self.source?;
        ((source.provider == "crossref"
            || matches!(self.preprint, Some(NativePreprint::EuropePmc { .. })))
            && self.metadata.publication_type == Some(super::PublicationType::Preprint))
        .then(|| version(self.metadata.discovery?.version.as_deref()?))?
    }

    pub(super) fn revision_targets(self) -> Vec<Identifier> {
        let Some(doi) = self.doi.and_then(normalize_doi) else {
            return vec![];
        };
        if self.metadata.publication_type != Some(super::PublicationType::Preprint) {
            return vec![];
        }
        self.metadata
            .relations
            .iter()
            .filter_map(|r| {
                let (source, target) = r.revision(self.source?)?;
                (source == doi).then_some(target)
            })
            .collect()
    }

    pub(super) fn published_targets(self, ids: &[Identifier]) -> Vec<Identifier> {
        let mut targets = vec![];
        for doi in self
            .published_dois
            .iter()
            .filter_map(|key| normalize_doi(key))
        {
            if datacite(&doi).is_none() && !ids.contains(&doi) && !targets.contains(&doi) {
                targets.push(doi);
            }
        }
        for link in self.metadata.relations {
            if link.kind.eq_ignore_ascii_case("PreprintOf")
                && let Some(id) = match link.namespace.as_str() {
                    "pmid" => super::normalize_pmid(&link.target),
                    "pmcid" => super::normalize_pmcid(&link.target),
                    _ => None,
                }
                && !targets.contains(&id)
            {
                targets.push(id);
            }
        }
        targets
    }
}

pub(super) fn datacite(doi: &Identifier) -> Option<Preprint> {
    let Identifier::Doi(value) = doi else {
        return None;
    };
    let mut suffix = value.strip_prefix("10.48550/arxiv.")?.to_owned();
    // DOI case folding also lowercases the subject code in legacy identifiers.
    if let Some((archive, _)) = suffix.split_once('/') {
        let end = archive.len();
        if let Some(dot) = archive.find('.') {
            suffix[dot + 1..end].make_ascii_uppercase();
        }
    }
    let mut evidence = arxiv(&suffix)?;
    let Identifier::Arxiv(id) = &evidence.primary_identity else {
        return None;
    };
    evidence.direct_identifiers.push(Identifier::Doi(
        format!("10.48550/arxiv.{id}").to_ascii_lowercase(),
    ));
    Some(evidence)
}

pub(super) fn lookup_doi(key: &str) -> Option<Identifier> {
    let doi = normalize_doi(key)?;
    Some(datacite(&doi).map_or(doi, |p| p.primary_identity))
}

pub(crate) fn arxiv_id(raw: &str) -> Option<(&str, Option<u32>)> {
    static ARXIV: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:(?i-u:arxiv):|https?://arxiv\.org/abs/)?",
            r"([0-9]{4}\.[0-9]{4,5}|[a-z-]+(?:\.[A-Z]{2})?/[0-9]{7})",
            r"(v[1-9][0-9]*)?$"
        ))
        .unwrap()
    });
    let parts = ARXIV.captures(raw.trim())?;
    Some((
        parts.get(1)?.as_str(),
        parts
            .get(2)
            .map(|v| v.as_str()[1..].parse())
            .transpose()
            .ok()?,
    ))
}

pub(super) fn arxiv(raw: &str) -> Option<Preprint> {
    let (id, revision) = arxiv_id(raw)?;
    Some(Preprint::new(
        Identifier::Arxiv(id.to_owned()),
        revision.map(|v| format!("v{v}")),
    ))
}

pub(crate) fn rxiv(
    platform: fn(String) -> Identifier,
    raw: &str,
    version: Option<&str>,
) -> Option<Preprint> {
    static RXIV: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(10\.(?:1101|64898)/[a-z0-9][a-z0-9.-]*?)(v[0-9]+)?$").unwrap()
    });
    let Identifier::Doi(doi) = normalize_doi(raw)? else {
        return None;
    };
    let parts = RXIV.captures(&doi)?;
    let suffix = parts.get(2).map(|v| v.as_str());
    let version = version.map(|v| v.strip_prefix('v').unwrap_or(v));
    if let Some(v) = version
        && (!v.bytes().all(|b| b.is_ascii_digit()) || v.is_empty() || v.starts_with('0'))
    {
        return None;
    }
    let revision = version.map(|v| format!("v{v}"));
    if let Some(v) = suffix
        && (v.starts_with("v0") || revision.as_deref().is_some_and(|r| r != v))
    {
        return None;
    }
    let mut evidence = Preprint::new(
        platform(parts[1].to_owned()),
        revision.or_else(|| suffix.map(str::to_owned)),
    );
    evidence
        .direct_identifiers
        .push(Identifier::Doi(parts[1].to_owned()));
    Some(evidence)
}

fn version(raw: &str) -> Option<String> {
    let n = raw.strip_prefix('v').unwrap_or(raw).parse::<u32>().ok()?;
    (n > 0).then(|| format!("v{n}"))
}

impl super::Relation {
    fn revision(&self, source: &super::Observation) -> Option<(Identifier, Identifier)> {
        if source.provider != "crossref"
            || self.namespace != "doi"
            || !matches!(self.kind.as_str(), "is-version-of" | "has-version")
        {
            return None;
        }
        let source = normalize_doi(&source.record_id)?;
        let target = normalize_doi(&self.target)?;
        (source != target).then_some((source, target))
    }
}

impl Preprint {
    pub(crate) fn revision_links(&self) -> impl Iterator<Item = (Identifier, Identifier)> + '_ {
        self.revision_facts()
            .map(|(source, target, _)| (source, target))
    }

    fn revision_facts(
        &self,
    ) -> impl Iterator<Item = (Identifier, Identifier, &super::Fact<super::Relation>)> {
        self.bibliography.relations.iter().filter_map(|r| {
            let (source, target) = r.value.revision(r.source.as_ref()?)?;
            self.direct_identifiers
                .contains(&source)
                .then_some((source, target, r))
        })
    }

    pub(super) fn linked_revision(&self, ids: &[Identifier], record: Publication<'_>) -> bool {
        record.metadata.publication_type == Some(super::PublicationType::Preprint)
            && (record
                .revision_targets()
                .iter()
                .any(|target| self.direct_identifiers.contains(target))
                || self
                    .revision_links()
                    .any(|(_, target)| ids.contains(&target)))
    }

    pub(super) fn matches(&self, ids: &[Identifier], record: Publication<'_>) -> bool {
        self.direct_identifiers.iter().any(|k| ids.contains(k)) || self.linked_revision(ids, record)
    }

    // A later declaration can identify two of the drafts already sharing a
    // publication. Keep the first draft's identity and its position in the Paper.
    fn absorb(
        &mut self,
        db: &Connection,
        id: Uuid,
        mut other: Preprint,
        record: Publication<'_>,
    ) -> rusqlite::Result<()> {
        let other_doi = other.direct_identifiers.iter().find_map(|id| match id {
            Identifier::Doi(key) => Some(key.clone()),
            _ => None,
        });
        extend(&mut self.direct_identifiers, other.direct_identifiers);
        extend(&mut self.revisions, other.revisions);
        extend(&mut self.published_dois, other.published_dois);
        extend(&mut self.published_ids, other.published_ids);
        extend(&mut self.arxiv_claims, other.arxiv_claims);
        let prior = &mut self.bibliography;
        let book = &mut other.bibliography;
        extend(
            &mut prior.publication_sources,
            std::mem::take(&mut book.publication_sources),
        );
        extend(&mut prior.discovery, std::mem::take(&mut book.discovery));
        extend(&mut prior.relations, std::mem::take(&mut book.relations));
        extend(
            &mut prior.doi_spellings,
            std::mem::take(&mut book.doi_spellings),
        );
        for mut date in std::mem::take(&mut book.dates) {
            date.version = self.primary_identity.clone();
            prior.dates.push(date);
        }
        for coverage in std::mem::take(&mut book.coverage) {
            prior.retain_coverage(coverage);
        }
        for (provider, count) in std::mem::take(&mut book.citation_counts) {
            if prior
                .citation_counts
                .get(&provider)
                .is_none_or(|old| old.source.observed_at < count.source.observed_at)
            {
                prior.citation_counts.insert(provider, count);
            }
        }
        self.doi_revision(record);
        let current = other.bibliography_revision.or_else(|| {
            let doi = other_doi?;
            self.revisions
                .iter()
                .find(|v| v.doi.as_ref() == Some(&doi))
                .cloned()
        });
        if let Some(revision) = current
            && other.title.is_some()
        {
            if self
                .bibliography_revision
                .as_ref()
                .is_none_or(|old| self.newer(old, &revision))
            {
                self.title = other.title;
                self.bibliography_revision = Some(revision);
                self.replace_book(*other.bibliography);
            } else if let Some(doi) = self.pending_doi(&revision) {
                retain_fields(db, id, doi, other.title.as_deref(), &other.bibliography)?;
            }
        }
        Ok(())
    }

    fn replace_book(&mut self, book: super::Bibliography) {
        let prior = std::mem::take(&mut *self.bibliography);
        *self.bibliography = super::Bibliography {
            publication_sources: prior.publication_sources,
            discovery: prior.discovery,
            dates: prior.dates,
            coverage: prior.coverage,
            relations: prior.relations,
            doi_spellings: prior.doi_spellings,
            citation_counts: prior.citation_counts,
            ..book
        };
    }

    pub(super) fn competing_ppr_keys(&self, other: &Self) -> bool {
        self.revisions
            .iter()
            .filter(|v| is_ppr(&v.record))
            .any(|v| {
                other.revisions.iter().any(|w| {
                    is_ppr(&w.record) && (v.record == w.record) != (v.version == w.version)
                })
            })
    }

    pub(super) fn numbered_dois(&self) -> impl Iterator<Item = (&str, String)> {
        let native = self.revisions.iter().filter_map(|r| {
            if r.version.is_empty() {
                return None;
            }
            Some((r.doi.as_deref()?, r.version.clone()))
        });
        native.chain(self.bibliography.discovery.iter().filter_map(|fact| {
            let source = fact.source.as_ref()?;
            if source.provider != "crossref" {
                return None;
            }
            Some((
                source.record_id.as_str(),
                version(fact.value.version.as_deref()?)?,
            ))
        }))
    }

    // A single DOI can describe an entire preprint (e.g. bioRxiv).
    // Only distinct, verified releases give a DOI revision scope.
    fn doi_revision(&mut self, record: Publication<'_>) -> Option<Revision> {
        let Identifier::Doi(doi) = record.doi.and_then(normalize_doi)? else {
            return None;
        };
        let mut dois = self
            .direct_identifiers
            .iter()
            .filter_map(|id| match id {
                Identifier::Doi(d) => Some(d),
                _ => None,
            })
            .peekable();
        let first = dois.next()?;
        dois.peek()?;
        for key in std::iter::once(first).chain(dois) {
            let number = record
                .source
                .filter(|s| s.provider == "crossref" && s.record_id == *key)
                .and_then(|_| record.revision_number())
                .or_else(|| {
                    self.bibliography.discovery.iter().find_map(|f| {
                        let s = f.source.as_ref()?;
                        if s.provider == "crossref" && s.record_id == *key {
                            version(f.value.version.as_deref()?)
                        } else {
                            None
                        }
                    })
                });
            if let Some(rev) = self
                .revisions
                .iter_mut()
                .find(|v| v.doi.as_ref() == Some(key))
            {
                if rev.version.is_empty()
                    && let Some(version) = number
                {
                    rev.version = version;
                    if self
                        .bibliography_revision
                        .as_ref()
                        .is_some_and(|r| r.doi == rev.doi)
                    {
                        self.bibliography_revision = Some(rev.clone());
                    }
                }
            } else {
                self.revisions.push(Revision {
                    record: Identifier::Doi(key.clone()),
                    version: number.unwrap_or_default(),
                    doi: Some(key.clone()),
                });
            }
        }
        if self.bibliography_revision.is_none() && self.title.is_some() {
            self.bibliography_revision = self
                .revisions
                .iter()
                .find(|v| v.doi.as_ref() == Some(first))
                .cloned();
        }
        self.revisions
            .iter()
            .find(|v| v.doi.as_ref() == Some(&doi))
            .cloned()
    }

    fn newer(&self, old: &Revision, new: &Revision) -> bool {
        if !old.version.is_empty() && !new.version.is_empty() {
            return (old.record == new.record
                || (is_ppr(&old.record) && is_ppr(&new.record))
                || (old.doi.is_some() && new.doi.is_some()))
                && (old.version.len(), &old.version) < (new.version.len(), &new.version);
        }
        let (Some(prior), Some(next)) = (&old.doi, &new.doi) else {
            return false;
        };
        if prior == next || new.version == "v1" {
            return false;
        }
        let posted = |source: &super::Observation,
                      e: &super::PublicationEvent,
                      revision: &Revision| {
            if e.kind != super::EventKind::Posted || !e.native || !e.date.valid() {
                return false;
            }
            match source.provider.as_str() {
                "crossref" => revision.doi.as_ref() == Some(&source.record_id),
                "europe_pmc" => {
                    matches!(&revision.record,Identifier::EuropePmc(key) if key==&source.record_id)
                        && (e.label == "firstPublicationDate"
                            || e.revision
                                .is_some_and(|n| revision.version == format!("v{n}")))
                }
                _ => false,
            }
        };
        let dates = |revision: &Revision| {
            self.bibliography
                .dates
                .iter()
                .filter(|f| posted(&f.source, &f.event, revision))
                .map(|f| f.event.date)
                .collect::<Vec<_>>()
        };
        let previous = dates(old);
        let incoming = dates(new);
        !previous.is_empty()
            && !incoming.is_empty()
            && previous
                .iter()
                .all(|a| incoming.iter().all(|&b| a.precedes(b)))
    }

    fn pending_doi<'a>(&self, new: &'a Revision) -> Option<&'a str> {
        let old = self.bibliography_revision.as_ref()?;
        let doi = new.doi.as_deref()?;
        (old.doi.as_deref()? != doi && !self.newer(new, old)).then_some(doi)
    }

    // Re-evaluate previously seen, unordered releases even when the new
    // observation only supplies a number or date for the current book.
    fn reconsider(&mut self, db: &Connection, id: Uuid) -> rusqlite::Result<bool> {
        if !self
            .bibliography_revision
            .as_ref()
            .is_some_and(|r| r.doi.is_some())
        {
            return Ok(false);
        }
        let mut changed = false;
        let mut stmt = db.prepare(
            "SELECT doi,title,fields FROM pending_revision_fields WHERE paper_id=?1 ORDER BY rowid",
        )?;
        let pending = stmt
            .query_map([id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get(1)?,
                    super::search::decode(r, 2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (doi, title, fields) in pending {
            let Some(new) = self.revisions.iter().find(|r| r.doi.as_ref() == Some(&doi)) else {
                continue;
            };
            let Some(old) = self.bibliography_revision.as_ref() else {
                continue;
            };
            if self.newer(old, new) {
                self.bibliography_revision = Some(new.clone());
                self.title = title;
                self.replace_book(fields);
                changed = true;
            } else if !self.newer(new, old) {
                continue;
            }
            db.execute(
                "DELETE FROM pending_revision_fields WHERE paper_id=?1 AND doi=?2",
                params![id, doi],
            )?;
        }
        Ok(changed)
    }

    // If Crossref already established both releases, two native records can
    // confirm their own distinct numbers without listing one another.
    pub(super) fn distinct_ppr(&self, prior: &Identifier, record: Publication<'_>) -> bool {
        let (Some(Identifier::Doi(doi)), Some(number)) =
            (record.doi.and_then(normalize_doi), record.revision_number())
        else {
            return false;
        };
        self.revisions.iter().any(|v| {
            &v.record == prior
                && !v.version.is_empty()
                && v.version != number
                && v.doi.as_ref().is_some_and(|d| d != &doi)
        }) && self
            .revisions
            .iter()
            .any(|v| matches!(&v.record, Identifier::Doi(d) if d == &doi))
    }

    /// Already verified DOI aliases survive later lookups. To establish a
    /// new alias via PPR, each numbered accession must attest its own DOI.
    pub(super) fn distinct_revision(
        &self,
        prior: &Identifier,
        claim: &Identifier,
        record: Publication<'_>,
    ) -> bool {
        if let (Identifier::Doi(old), Identifier::Doi(new)) = (prior, claim)
            && self.revisions.iter().any(|a| {
                a.doi.as_ref() == Some(old)
                    && self.revisions.iter().any(|b| {
                        b.doi.as_ref() == Some(new)
                            && a.record != b.record
                            && (a.version.is_empty()
                                || b.version.is_empty()
                                || a.version != b.version)
                    })
            })
        {
            return true;
        }
        let (
            Identifier::Doi(old),
            Identifier::Doi(_),
            Some(NativePreprint::EuropePmc { versions }),
            Some(key),
        ) = (prior, claim, record.preprint, record.europe_pmc)
        else {
            return false;
        };
        let Some(current) = normalize_europe_pmc(key).filter(is_ppr) else {
            return false;
        };
        let Some(n) = self
            .revisions
            .iter()
            .find(|v| v.record == current)
            .map(|v| v.version.clone())
            .or_else(|| {
                versions
                    .iter()
                    .find(|v| v.key == key)?
                    .number
                    .filter(|n| *n > 0)
                    .map(|n| format!("v{n}"))
            })
        else {
            return false;
        };
        self.revisions
            .iter()
            .filter(|v| v.doi.as_ref() == Some(old))
            .any(|v| {
                v.record != current
                    && v.version != n
                    && (self.direct_identifiers.contains(&current)
                        || versions.iter().any(|other| {
                            normalize_europe_pmc(other.key).as_ref() == Some(&v.record)
                        }))
            })
    }

    fn new(primary_identity: Identifier, version: Option<String>) -> Self {
        Self {
            title: None,
            bibliography: Box::default(),
            direct_identifiers: vec![primary_identity.clone()],
            bibliography_revision: None,
            revisions: version
                .map(|version| Revision {
                    doi: None,
                    record: primary_identity.clone(),
                    version,
                })
                .into_iter()
                .collect(),
            published_dois: vec![],
            published_ids: vec![],
            arxiv_claims: vec![],
            primary_identity,
        }
    }

    pub(super) fn declarations(&self) -> impl Iterator<Item = &Identifier> {
        self.published_dois.iter().chain(&self.published_ids)
    }

    pub(super) fn save(&self, db: &Connection, id: Uuid) -> rusqlite::Result<()> {
        for (source, target, fact) in self.revision_facts() {
            db.execute(
                "INSERT OR IGNORE INTO revision_links(paper_id,source,target,evidence)
                 VALUES (?1,?2,?3,?4)",
                params![id, source, target, super::search::encode(fact)?],
            )?;
        }
        for target in self.declarations() {
            if self.published_dois.is_empty()
                || !self
                    .published_ids
                    .iter()
                    .any(|id| matches!(id, Identifier::Pmid(_)))
            {
                super::search::publication::clue(
                    db,
                    Some(id),
                    None,
                    self.title.as_deref(),
                    &self.primary_identity,
                    target,
                )?;
            }
            db.execute("INSERT OR IGNORE INTO version_targets(target,paper_id,source,toward_preprint) VALUES (?1,?2,?3,0)", params![target,id,self.primary_identity])?;
        }
        let evidence = serde_json::to_string(self)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        db.execute(
            "INSERT INTO preprints (paper_id,primary_identity,evidence) VALUES (?1,?2,?3)
            ON CONFLICT(paper_id,primary_identity) DO UPDATE SET evidence=excluded.evidence",
            params![id, self.primary_identity, evidence],
        )?;
        Ok(())
    }
}

// Only compare numbers within a proven revision group, never across
// independent preprints sharing a publication.
pub(super) fn conflicting_revisions(
    saved: &[&Preprint],
    incoming: Option<&Preprint>,
    record: Publication<'_>,
) -> bool {
    if saved.len() > 1 {
        let Some(new) = incoming else {
            return true;
        };
        let linked = saved
            .iter()
            .any(|p| p.linked_revision(&new.direct_identifiers, record));
        // Native lists must identify each previous draft by a numbered
        // accession or the current revision's own DOI. resolve() also checks
        // every distinct DOI against its owner's accession.
        if !linked
            && (!is_ppr(&new.primary_identity)
                || !new
                    .revisions
                    .iter()
                    .any(|v| v.record == new.primary_identity)
                || saved.iter().any(|p| {
                    !new.revisions
                        .iter()
                        .any(|v| p.direct_identifiers.contains(&v.record))
                        && !new.direct_identifiers.iter().any(|id| {
                            matches!(id, Identifier::Doi(_)) && p.direct_identifiers.contains(id)
                        })
                }))
        {
            return true;
        }
    }
    for (index, old) in saved.iter().enumerate() {
        if saved[..index].iter().any(|other| {
            old.competing_ppr_keys(other)
                || old.direct_identifiers.iter().any(|a| {
                    !matches!(a, Identifier::Doi(_))
                        && other
                            .direct_identifiers
                            .iter()
                            .any(|b| super::incompatible(a, b))
                })
        }) {
            return true;
        }
    }
    if let Some(new) = incoming
        && (new.competing_ppr_keys(new) || saved.iter().any(|old| old.competing_ppr_keys(new)))
    {
        return true;
    }
    let known = record
        .europe_pmc
        .and_then(normalize_europe_pmc)
        .filter(is_ppr)
        .and_then(|key| {
            saved
                .iter()
                .flat_map(|p| &p.revisions)
                .find(|r| r.record == key)
        });
    let doi = record.doi.and_then(normalize_doi);
    if let Some(Identifier::Doi(key)) = &doi
        && known
            .and_then(|v| v.doi.as_ref())
            .is_some_and(|old| old != key)
    {
        return true;
    }
    // One DOI can cover an entire preprint, e.g. bioRxiv.
    let mut dois = saved
        .iter()
        .flat_map(|p| &p.direct_identifiers)
        .chain(&doi)
        .filter(|k| matches!(k, Identifier::Doi(_)));
    let Some(first) = dois.next() else {
        return false;
    };
    if !dois.any(|k| k != first) {
        return false;
    }
    let number = record
        .revision_number()
        .or_else(|| known.map(|v| v.version.clone()));
    let claim = match (&doi, number) {
        (Some(Identifier::Doi(key)), Some(n)) => Some((key.as_str(), n)),
        _ => None,
    };
    let mut numbers = std::collections::HashMap::new();
    let mut releases = std::collections::HashMap::new();
    saved
        .iter()
        .flat_map(|p| p.numbered_dois())
        .chain(claim)
        .any(|(doi, n)| {
            numbers
                .insert(doi, n.clone())
                .is_some_and(|prior| prior != n)
                || releases.insert(n, doi).is_some_and(|prior| prior != doi)
        })
}

pub(super) fn read(db: &Connection, id: Uuid) -> rusqlite::Result<Vec<Preprint>> {
    db.prepare("SELECT evidence FROM preprints WHERE paper_id=?1 ORDER BY rowid")?
        .query_map([id], |row| {
            serde_json::from_str(row.get_ref(0)?.as_str()?).map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    0,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })
        })?
        .collect()
}

// Only unresolved releases need their own descriptive fields. Dates, links,
// discovery and coverage stay on the preprint and are never copied here.
fn retain_fields(
    db: &Connection,
    id: Uuid,
    doi: &str,
    title: Option<&str>,
    fields: &super::Bibliography,
) -> rusqlite::Result<bool> {
    Ok(db.execute(
        "INSERT INTO pending_revision_fields VALUES(?1,?2,?3,?4)
         ON CONFLICT(paper_id,doi) DO UPDATE SET title=excluded.title,fields=excluded.fields
         WHERE title IS NOT excluded.title OR fields<>excluded.fields",
        params![id, doi, title, super::search::encode(fields)?],
    )? > 0)
}

pub(super) fn supplement(
    db: &Connection,
    paper: &mut Paper,
    ids: &[Identifier],
    record: Publication<'_>,
) -> rusqlite::Result<bool> {
    let incoming = record.preprint_evidence();
    let rxiv_revision = incoming
        .as_ref()
        .and_then(|r| r.revisions.first())
        .filter(|r| matches!(r.record, Identifier::Biorxiv(_) | Identifier::Medrxiv(_)))
        .cloned();
    let first = paper.preprints.iter().position(|p| p.matches(ids, record));
    let (saved, mut changed) = if let Some(first) = first {
        let mut changed = false;
        let mut index = first + 1;
        while index < paper.preprints.len() {
            if paper.preprints[index].matches(ids, record) {
                let other = paper.preprints.remove(index);
                db.execute(
                    "DELETE FROM preprints WHERE paper_id=?1 AND primary_identity=?2",
                    params![paper.paper_id, other.primary_identity],
                )?;
                paper.preprints[first].absorb(db, paper.paper_id, other, record)?;
                changed = true;
            } else {
                index += 1;
            }
        }
        let saved = &mut paper.preprints[first];
        changed |= extend(&mut saved.direct_identifiers, ids.iter().cloned());
        if let Some(incoming) = incoming {
            for revision in incoming.revisions {
                if !saved
                    .revisions
                    .iter()
                    .any(|v| v.record == revision.record && v.version == revision.version)
                {
                    saved.revisions.push(revision);
                    changed = true;
                }
            }
            changed |= extend(&mut saved.arxiv_claims, incoming.arxiv_claims)
                | extend(&mut saved.published_dois, incoming.published_dois)
                | extend(&mut saved.published_ids, incoming.published_ids);
        } else {
            for target in record.published_targets(ids) {
                let claims = if matches!(target, Identifier::Doi(_)) {
                    &mut saved.published_dois
                } else {
                    &mut saved.published_ids
                };
                changed |= extend(claims, [target]);
            }
        }
        (saved, changed)
    } else {
        let mut draft = incoming.expect("new preprint record");
        // A direct hit on an untyped record confirms its stage without
        // changing its primary identity or losing earlier observations.
        if ids.iter().any(|id| paper.direct_identifiers.contains(id)) {
            draft.primary_identity = paper.primary_identity.clone();
            draft.title = Some(paper.title.clone());
            draft.bibliography = std::mem::take(&mut paper.bibliography);
            draft.direct_identifiers = paper.direct_identifiers.clone();
            extend(&mut draft.direct_identifiers, ids.iter().cloned());
            db.execute(
                "DELETE FROM bibliographies WHERE paper_id=?1 AND version=?2",
                params![paper.paper_id, paper.primary_identity],
            )?;
        }
        (paper.preprints.push_mut(draft), true)
    };
    // Only a native record with bibliographic content can advance the
    // book. A higher number in a link or a version list is history only.
    let revision = match record.preprint {
        Some(NativePreprint::EuropePmc { .. }) => {
            // If another DOI was known first, anchor its book before
            // comparing the incoming revision, regardless of arrival order.
            let prior = saved.doi_revision(record);
            let key = record.europe_pmc.and_then(normalize_europe_pmc);
            let native = saved
                .revisions
                .iter_mut()
                .find(|v| Some(&v.record) == key.as_ref());
            if let Some(v) = native {
                if v.doi.is_none()
                    && let Some(Identifier::Doi(doi)) = record.doi.and_then(normalize_doi)
                {
                    v.doi = Some(doi.clone());
                    let revision = v.clone();
                    saved
                        .revisions
                        .retain(|r| !matches!(&r.record, Identifier::Doi(key) if key == &doi));
                    if saved.bibliography_revision.as_ref().map_or_else(
                        || {
                            saved
                                .bibliography
                                .title_source
                                .as_ref()
                                .is_some_and(|s| s.provider == "crossref" && s.record_id == doi)
                        },
                        |current| current.record == revision.record || current.doi == revision.doi,
                    ) {
                        saved.bibliography_revision = Some(revision.clone());
                    }
                    changed = true;
                    Some(revision)
                } else {
                    Some(v.clone())
                }
            } else {
                prior
            }
        }
        Some(NativePreprint::Arxiv(id)) => arxiv_id(id).and_then(|(id, v)| {
            Some(Revision {
                doi: None,
                record: Identifier::Arxiv(id.to_owned()),
                version: format!("v{}", v?),
            })
        }),
        _ => rxiv_revision.or_else(|| saved.doi_revision(record)),
    };
    let before = saved.bibliography.clone();
    saved
        .bibliography
        .merge_observation(&saved.primary_identity, record);
    changed |= saved.reconsider(db, paper.paper_id)?;
    let has_book = record.title.is_some_and(|s| !s.trim().is_empty())
        || !record.authors.is_empty()
        || record.metadata.abstract_text.is_some();
    if let Some(new) = &revision
        && has_book
        && saved
            .bibliography_revision
            .as_ref()
            .is_none_or(|old| saved.newer(old, new))
    {
        saved.bibliography_revision = revision.clone();
        saved.title = None;
        saved.replace_book(Default::default());
        changed = true;
    }
    let current = saved.bibliography_revision.is_none()
        || revision == saved.bibliography_revision
        || (revision.is_none() && record.source.is_none());
    let title = record.title.map(str::trim).filter(|s| !s.is_empty());
    if current {
        if saved.title.is_none() {
            saved.title = title.map(str::to_owned);
            changed |= saved.title.is_some();
        }
        saved
            .bibliography
            .merge_book(saved.title.as_deref().unwrap_or_default(), record);
    } else if has_book && let Some(doi) = revision.as_ref().and_then(|new| saved.pending_doi(new)) {
        let (first, mut fields): (Option<String>, super::Bibliography) = db
            .query_row(
                "SELECT title,fields FROM pending_revision_fields WHERE paper_id=?1 AND doi=?2",
                params![paper.paper_id, doi],
                |r| Ok((r.get(0)?, super::search::decode(r, 1)?)),
            )
            .optional()?
            .unwrap_or_default();
        let title = first.as_deref().or(title);
        fields.merge_book(title.unwrap_or_default(), record);
        changed |= retain_fields(db, paper.paper_id, doi, title, &fields)?;
    }
    changed |= saved.bibliography != before;
    if changed {
        saved.save(db, paper.paper_id)?;
        if paper.primary_identity == saved.primary_identity {
            paper.bibliography = saved.bibliography.clone();
            let title = saved.title.as_deref().unwrap_or_default();
            if paper.title != title {
                paper.title = title.to_owned();
                db.execute(
                    "UPDATE papers SET title=?1 WHERE paper_id=?2",
                    params![title, paper.paper_id],
                )?;
            }
        }
    }
    Ok(changed)
}

fn extend<T: PartialEq>(existing: &mut Vec<T>, incoming: impl IntoIterator<Item = T>) -> bool {
    let before = existing.len();
    for item in incoming {
        if !existing.contains(&item) {
            existing.push(item);
        }
    }
    existing.len() != before
}
