//! P5 consumes OpenAlex observations of this publication record only.
use super::*;
use crate::library::{
    Discovery, LookupStatus, LookupTarget, Observation, PublicationPosition, PublicationType,
    WorkAssociation, pdf,
};
use crate::provider::{Request, openalex};
use serde_json::Value;

#[derive(Default)]
pub(super) struct Fallback {
    loaded: bool,
    refresh: Option<String>,
    after_refresh: Vec<Candidate>,
}

impl Fallback {
    pub(super) fn next(
        &mut self,
        library: &Library,
        db: &mut Connection,
        task: &Acquisition,
        paper: &Paper,
        article: &Article,
    ) -> Result<Vec<Candidate>> {
        let Some(target) = article.identity.as_ref() else {
            return Ok(vec![]);
        };
        let key = if article.preprint {
            let Some(id) = paper.preprint_of(&article.version).and_then(|p| {
                p.direct_identifiers
                    .iter()
                    .find(|id| matches!(id,Identifier::Doi(d) if native_doi(target,d)))
            }) else {
                return Ok(vec![]);
            };
            id
        } else {
            target
        };
        let mut result = vec![];
        if !self.loaded {
            self.loaded = true;
            let mut complete = paper.bibliography.coverage.iter().any(|c| {
                c.source.provider == "openalex"
                    && c.lookup.status == LookupStatus::Empty
                    && c.lookup.purpose == "exact"
                    && c.lookup.target == LookupTarget::Direct(key.clone())
            });
            let mut refresh_at = None;
            for fact in paper.bibliography.discovery.iter().rev() {
                let (Some(source), Some(work)) = (&fact.source, &fact.value.openalex) else {
                    continue;
                };
                if source.provider != "openalex"
                    || !matches_work(paper, key, work, fact.value.raw_type.as_deref())
                {
                    continue;
                }
                let index = Self::collect(paper, target, source, &fact.value, None, &mut result);
                refresh_at = refresh_at.or(index);
                complete |= !work.partial_pdf;
            }
            if let Some(index) = refresh_at {
                self.after_refresh = result.split_off(index);
                complete = false;
            }
            if !complete {
                self.refresh = match key {
                    Identifier::Doi(d) => Some(format!("doi:{d}")),
                    Identifier::Pmid(id) => Some(format!("pmid:{id}")),
                    Identifier::Pmcid(id) => Some(format!("pmcid:{id}")),
                    _ => None,
                };
            }
            if !result.is_empty() {
                return Ok(result);
            }
        }
        if let Some(query) = self.refresh.take()
            && let Some(reply) = library.lookup_body(db, task, Request::OpenAlexWork(query))?
            && let Ok(parsed) = openalex::parse(reply, true)
            && let Some(item) = parsed.items.first()
            && let Some(id) = item["id"].as_str().and_then(openalex::work_id)
        {
            let observed = openalex::mapping::work(item, &id, crate::library::search::now(), None);
            if observed.discovery.openalex.as_ref().is_some_and(|work| {
                matches_work(paper, key, work, observed.discovery.raw_type.as_deref())
            }) {
                Self::collect(
                    paper,
                    target,
                    &observed.source,
                    &observed.discovery,
                    Some(item),
                    &mut result,
                );
                if !article.preprint {
                    let value = Discovery {
                        locations: observed.discovery.locations,
                        openalex: observed.discovery.openalex,
                        raw_type: observed.discovery.raw_type,
                        gaps: observed.discovery.gaps,
                        ..Default::default()
                    };
                    library.save_body_facts(
                        db,
                        task,
                        crate::library::Fact {
                            source: Some(observed.source),
                            value,
                        },
                    )?;
                }
            }
        }
        result.append(&mut self.after_refresh);
        Ok(result)
    }

    fn collect(
        paper: &Paper,
        target: &Identifier,
        source: &Observation,
        discovery: &Discovery,
        raw: Option<&Value>,
        result: &mut Vec<Candidate>,
    ) -> Option<usize> {
        let work = discovery.openalex.as_ref()?;
        let mut refresh_at = None;
        let kind = paper
            .bibliography
            .publication_type
            .as_ref()
            .map(|v| v.value);
        let doi = match target {
            Identifier::Doi(id) => Some(id),
            _ => None,
        };
        let competing = work
            .positions
            .iter()
            .any(|p| p.doi.as_ref().is_some_and(|d| Some(d) != doi) && !draft(p));
        // A Work-level match only admits an unattributed repository copy when
        // no other publication position could own it.
        let mut add = |pos: &PublicationPosition,
                       landing: Option<&str>,
                       raw: Option<&str>,
                       field: &str,
                       index| {
            if pos.invalid_doi
                || !pos.conflicting_dois.is_empty()
                || matches!(
                    pos.raw_type.as_deref(),
                    Some("dataset" | "book" | "supplementary-material")
                )
            {
                return;
            }
            if paper.is_preprint() {
                if pos.doi.as_ref().is_some_and(|d| !native_doi(target, d))
                    || matches!(pos.source_type.as_deref(), Some("conference" | "journal"))
                    || matches!(
                        pos.version.as_deref(),
                        Some("acceptedVersion" | "publishedVersion")
                    )
                    || matches!(
                        pos.raw_type.as_deref(),
                        Some("journal-article" | "proceedings-article")
                    )
                    || raw.is_some_and(|url| preprint::endpoint(target, url).is_none())
                {
                    return;
                }
            } else if draft(pos)
                || (competing && pos.doi.is_none())
                || landing.is_some_and(|url| !formal(target, url))
                || pos.doi.as_ref().is_some_and(|d| Some(d) != doi)
                || role_conflict(kind, pos.source_type.as_deref())
                || role_conflict(kind, pos.raw_type.as_deref())
                || raw.is_some_and(|url| !formal(target, url))
            {
                return;
            }
            let Some(url) = raw else {
                if pos.refresh_pdf {
                    refresh_at.get_or_insert(result.len());
                }
                return;
            };
            let published = pos.version.as_deref() == Some("publishedVersion")
                && pos.doi.is_some()
                && pos.doi.as_ref() == doi
                && matches!(pos.source_type.as_deref(), Some("journal" | "conference"));
            let version = match pos.version.as_deref() {
                Some("acceptedVersion") => Some("acceptedVersion".to_owned()),
                _ if published => Some("publishedVersion".to_owned()),
                _ => None,
            };
            result.push(Candidate {
                source: Source::Get(Get {
                    url: url.to_owned(),
                    ..Default::default()
                }),
                version,
                evidence: Some(BodyEvidence {
                    rule: "OPENALEX".into(),
                    target: target.clone(),
                    provider: source.provider.clone(),
                    observed_at: source.observed_at,
                    field: field.into(),
                    index,
                    version_of_record: published,
                }),
            });
        };
        if let Some(best) = &work.best_oa_location {
            add(
                &best.position,
                best.landing_page_url.as_deref(),
                raw.and_then(|item| item["best_oa_location"]["pdf_url"].as_str())
                    .or(best.pdf_url.as_deref()),
                "best_oa_location.pdf_url",
                0,
            );
        }
        for (index, pos) in work.positions.iter().enumerate() {
            add(
                pos,
                location(discovery, index, LinkKind::Landing),
                raw.and_then(|item| item["locations"][index]["pdf_url"].as_str())
                    .or_else(|| location(discovery, index, LinkKind::Pdf)),
                "locations.pdf_url",
                index,
            );
        }
        refresh_at
    }
}

fn role_conflict(kind: Option<PublicationType>, role: Option<&str>) -> bool {
    matches!(
        role,
        Some(
            "preprint"
                | "posted-content"
                | "dataset"
                | "book"
                | "book-chapter"
                | "supplementary-material"
        )
    ) || matches!(
        (kind, role),
        (
            Some(PublicationType::Journal),
            Some("conference" | "proceedings-article")
        ) | (
            Some(PublicationType::Conference),
            Some("journal" | "journal-article")
        )
    )
}

fn matches_work(
    paper: &Paper,
    target: &Identifier,
    work: &WorkAssociation,
    raw_type: Option<&str>,
) -> bool {
    let selected = work.selected.and_then(|i| work.positions.get(i));
    if let Some(record) = paper.preprint_of(target) {
        let Identifier::Doi(doi) = target else {
            return false;
        };
        return record.primary_identity == paper.primary_identity
            && (work.top_doi.as_ref() == Some(doi)
                || work.positions.iter().any(|p| {
                    p.doi.as_ref() == Some(doi) && p.conflicting_dois.is_empty() && draft(p)
                }));
    }
    let kind = paper
        .bibliography
        .publication_type
        .as_ref()
        .map(|v| v.value);
    if role_conflict(kind, raw_type)
        || selected.is_some_and(|p| {
            draft(p)
                || role_conflict(kind, p.source_type.as_deref())
                || role_conflict(kind, p.raw_type.as_deref())
        })
        || work
            .unindexed_primary
            .as_ref()
            .is_some_and(|p| role_conflict(kind, p.source_type.as_deref()))
    {
        return false;
    }
    let mut matched = false;
    for id in paper
        .direct_identifiers
        .iter()
        .filter(|id| paper.preprint_of(id).is_none())
    {
        let (expected, reported) = match id {
            Identifier::Doi(id) => (id, work.top_doi.as_ref()),
            Identifier::Pmid(id) => (id, work.pmid.as_ref()),
            Identifier::Pmcid(id) => (id, work.pmcid.as_ref()),
            _ => continue,
        };
        if let Some(actual) = reported {
            if actual != expected {
                return false;
            }
            matched = true;
        }
    }
    matched
}

fn location(discovery: &Discovery, index: usize, kind: LinkKind) -> Option<&str> {
    discovery
        .locations
        .iter()
        .find(|l| l.index == index && l.kind == kind)
        .map(|l| l.url.as_str())
}

fn draft(position: &PublicationPosition) -> bool {
    position.version.as_deref() == Some("submittedVersion")
        || matches!(
            position.raw_type.as_deref(),
            Some("preprint" | "posted-content")
        )
        || position.preprint_repository
        || crate::provider::openalex::mapping::known_preprint_platform(position)
        || position
            .doi
            .as_deref()
            .is_some_and(|d| d.starts_with("10.48550/arxiv."))
}

pub(super) fn formal(target: &Identifier, raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    if host == "openalex.org"
        || host.ends_with(".openalex.org")
        || matches!(host, "europepmc.org" | "www.europepmc.org")
            && url.path().to_ascii_uppercase().starts_with("/ARTICLE/PPR")
    {
        return false;
    }
    pdf::eligible(target, raw, false)
}

fn native_doi(target: &Identifier, doi: &str) -> bool {
    match target {
        Identifier::Arxiv(id) => doi
            .strip_prefix("10.48550/arxiv.")
            .is_some_and(|d| d.eq_ignore_ascii_case(id)),
        Identifier::Biorxiv(id) | Identifier::Medrxiv(id) => id == doi,
        _ => false,
    }
}
