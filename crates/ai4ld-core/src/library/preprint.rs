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
        doi: &'a str,
        version: Option<&'a str>,
    },
    Medrxiv {
        doi: &'a str,
        version: Option<&'a str>,
    },
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preprint {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "super::Bibliography::is_empty")]
    pub bibliography: Box<super::Bibliography>,
    pub family: Identifier,
    pub direct_identifiers: Vec<Identifier>,
    pub revisions: Vec<Revision>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arxiv_claims: Vec<super::ArxivClaim>,
    pub published_dois: Vec<Identifier>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    pub record: Identifier,
    pub version: String,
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
    let family = normalize_europe_pmc(key).filter(is_ppr)?;
    let mut evidence = Preprint::new(family, None);
    for version in versions {
        let Some(record) = normalize_europe_pmc(version.key).filter(is_ppr) else {
            continue;
        };
        if !evidence.direct_identifiers.contains(&record) {
            evidence.direct_identifiers.push(record.clone());
        }
        if let Some(number) = version.number.filter(|n| *n > 0) {
            let revision = Revision {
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
                if let Some(doi) = self.doi.and_then(normalize_doi) {
                    if let Some(own) = datacite(&doi) {
                        extend(&mut native.direct_identifiers, own.direct_identifiers);
                        extend(&mut native.revisions, own.revisions);
                    } else {
                        // An arXiv Atom entry may name its journal publication here.
                        native.published_dois.push(doi);
                    }
                }
                native
            }
            Some(NativePreprint::Biorxiv { doi, version }) => {
                rxiv(Identifier::Biorxiv, doi, version)?
            }
            Some(NativePreprint::Medrxiv { doi, version }) => {
                rxiv(Identifier::Medrxiv, doi, version)?
            }
            Some(NativePreprint::EuropePmc { versions }) => europe_pmc(self.europe_pmc?, versions)?,
            None => self
                .doi
                .and_then(normalize_doi)
                .and_then(|doi| datacite(&doi))
                .or_else(|| europe_pmc(self.europe_pmc?, &[]))?,
        };
        if is_ppr(&evidence.family)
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
        extend(
            &mut evidence.published_dois,
            self.published_target(&evidence.direct_identifiers),
        );
        Some(evidence)
    }

    pub(super) fn published_target(self, ids: &[Identifier]) -> Option<Identifier> {
        let doi = normalize_doi(self.published_doi?)?;
        (datacite(&doi).is_none() && !ids.contains(&doi)).then_some(doi)
    }
}

fn datacite(doi: &Identifier) -> Option<Preprint> {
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
    let Identifier::Arxiv(id) = &evidence.family else {
        return None;
    };
    evidence.direct_identifiers.push(Identifier::Doi(
        format!("10.48550/arxiv.{id}").to_ascii_lowercase(),
    ));
    Some(evidence)
}

pub(super) fn lookup_doi(key: &str) -> Option<Identifier> {
    let doi = normalize_doi(key)?;
    Some(datacite(&doi).map_or(doi, |p| p.family))
}

pub(super) fn arxiv(raw: &str) -> Option<Preprint> {
    static ARXIV: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:https?://arxiv\.org/abs/)?",
            r"([0-9]{4}\.[0-9]{4,5}|[a-z-]+(?:\.[A-Z]{2})?/[0-9]{7})",
            r"(v[1-9][0-9]*)?$"
        ))
        .unwrap()
    });
    let parts = ARXIV.captures(raw.trim())?;
    Some(Preprint::new(
        Identifier::Arxiv(parts[1].to_owned()),
        parts.get(2).map(|v| v.as_str().to_owned()),
    ))
}

pub(super) fn rxiv(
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
    fn new(family: Identifier, version: Option<String>) -> Self {
        Self {
            title: None,
            bibliography: Box::default(),
            direct_identifiers: vec![family.clone()],
            revisions: version
                .map(|version| Revision {
                    record: family.clone(),
                    version,
                })
                .into_iter()
                .collect(),
            published_dois: vec![],
            arxiv_claims: vec![],
            family,
        }
    }

    pub(super) fn save(&self, db: &Connection, id: Uuid) -> rusqlite::Result<()> {
        for target in &self.published_dois {
            db.execute("INSERT OR IGNORE INTO version_targets(target,paper_id,source,toward_preprint) VALUES (?1,?2,?3,0)", params![target,id,self.family])?;
        }
        let evidence = serde_json::to_string(self)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        db.execute(
            "INSERT INTO preprints (paper_id,family,evidence) VALUES (?1,?2,?3)
            ON CONFLICT(paper_id,family) DO UPDATE SET evidence=excluded.evidence",
            params![id, self.family, evidence],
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
    let archived = !paper.is_preprint();
    let incoming = record.preprint_evidence();
    let saved = paper
        .preprints
        .iter_mut()
        .find(|p| p.direct_identifiers.iter().any(|id| ids.contains(id)));
    let (saved, mut changed) = if let Some(saved) = saved {
        let mut changed = extend(&mut saved.direct_identifiers, ids.iter().cloned());
        if let Some(incoming) = incoming {
            changed |= extend(&mut saved.revisions, incoming.revisions)
                | extend(&mut saved.arxiv_claims, incoming.arxiv_claims)
                | extend(&mut saved.published_dois, incoming.published_dois);
        } else {
            changed |= extend(&mut saved.published_dois, record.published_target(ids));
        }
        (saved, changed)
    } else {
        let mut family = incoming.expect("new native family");
        if !archived {
            extend(
                &mut family.direct_identifiers,
                paper.direct_identifiers.iter().cloned(),
            );
        }
        (paper.preprints.push_mut(family), true)
    };
    if archived {
        if saved.title.is_none() {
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
            &saved.family,
            record,
        );
        changed |= saved.bibliography != before;
    }
    if changed {
        saved.save(db, paper.paper_id)?;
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
