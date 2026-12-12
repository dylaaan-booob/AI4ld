use super::{
    Connection, Identifier, LazyLock, Paper, Publication, Regex, Uuid, normalize_doi,
    normalize_europe_pmc, params,
};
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
    pub version: String,
    /// Observed on the PPR record itself, never inferred from another DOI.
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

impl Preprint {
    /// A second DOI needs two different, numbered PPR members of this
    /// native family. Each accession must attest its own DOI.
    pub(super) fn distinct_revision(
        &self,
        prior: &Identifier,
        claim: &Identifier,
        record: Publication<'_>,
    ) -> bool {
        // A later non-native lookup need not repeat the native version
        // list for DOI aliases already attested on two different revisions.
        if record.preprint.is_none()
            && let (Identifier::Doi(old), Identifier::Doi(new)) = (prior, claim)
        {
            return self.revisions.iter().any(|a| {
                a.doi.as_ref() == Some(old)
                    && self.revisions.iter().any(|b| {
                        b.doi.as_ref() == Some(new)
                            && a.record != b.record
                            && a.version != b.version
                    })
            });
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
    let saved = paper
        .preprints
        .iter_mut()
        .find(|p| p.direct_identifiers.iter().any(|id| ids.contains(id)));
    let (saved, mut changed) = if let Some(saved) = saved {
        let mut changed = extend(&mut saved.direct_identifiers, ids.iter().cloned());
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
            let revision = saved.revisions.iter_mut().find(|v|
                matches!(&v.record, Identifier::EuropePmc(k) if Some(k.as_str())==record.europe_pmc));
            if let Some(v) = revision.as_deref()
                && v.doi.is_none()
                && let Some(Identifier::Doi(doi)) = record.doi.and_then(normalize_doi)
            {
                if let Some(current) = &mut saved.bibliography_revision
                    && current.record == v.record
                {
                    current.doi = Some(doi.clone());
                }
                let v = revision.unwrap();
                v.doi = Some(doi);
                changed = true;
                Some(v.clone())
            } else {
                revision.cloned()
            }
        }
        Some(NativePreprint::Arxiv(id)) => arxiv_id(id).and_then(|(id, v)| {
            Some(Revision {
                doi: None,
                record: Identifier::Arxiv(id.to_owned()),
                version: format!("v{}", v?),
            })
        }),
        _ => rxiv_revision,
    };
    let has_book = record.title.is_some_and(|s| !s.trim().is_empty())
        || !record.authors.is_empty()
        || record.metadata.abstract_text.is_some();
    if let Some(new) = &revision
        && has_book
        && saved.bibliography_revision.as_ref().is_none_or(|old| {
            (old.record == new.record || (is_ppr(&old.record) && is_ppr(&new.record)))
                && (old.version.len(), &old.version) < (new.version.len(), &new.version)
        })
    {
        saved.bibliography_revision = revision.clone();
        saved.title = None;
        let prior = std::mem::take(&mut *saved.bibliography);
        *saved.bibliography = super::Bibliography {
            discovery: prior.discovery,
            dates: prior.dates,
            coverage: prior.coverage,
            relations: prior.relations,
            doi_spellings: prior.doi_spellings,
            citation_counts: prior.citation_counts,
            ..Default::default()
        };
        changed = true;
    }
    let current = saved.bibliography_revision.is_none()
        || revision == saved.bibliography_revision
        || (revision.is_none() && record.source.is_none());
    if current && saved.title.is_none() {
        saved.title = record
            .title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        changed |= saved.title.is_some();
    }
    let before = saved.bibliography.clone();
    saved.bibliography.merge(
        saved.title.as_deref().unwrap_or_default(),
        &saved.primary_identity,
        record,
        current,
    );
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
