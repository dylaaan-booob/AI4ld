//! P5 consumes OpenAlex observations of this publication record only.
use super::*;
use crate::library::{Discovery, PublicationPosition, PublicationType, pdf};
use std::collections::HashSet;

pub(super) fn known(paper: &Paper, article: &Article) -> Vec<Candidate> {
    let mut result = vec![];
    let Some(target @ Identifier::Doi(doi)) = &article.identity else {
        return result;
    };
    let mut seen = HashSet::new();
    let kind = paper
        .bibliography
        .publication_type
        .as_ref()
        .map(|v| v.value);
    for fact in paper.bibliography.discovery.iter().rev() {
        let (Some(source), Some(work)) = (&fact.source, &fact.value.openalex) else {
            continue;
        };
        if source.provider != "openalex" || article.preprint || work.top_doi.as_ref() != Some(doi) {
            continue;
        }
        let competing = work
            .positions
            .iter()
            .any(|p| p.doi.as_ref().is_some_and(|d| d != doi) && !draft(p));
        let mut add = |pos: &PublicationPosition,
                       landing: Option<&str>,
                       raw: Option<&str>,
                       field: &str,
                       index| {
            let Some(url) = raw else { return };
            if draft(pos)
                || pos.invalid_doi
                || (competing && pos.doi.is_none())
                || matches!(
                    pos.raw_type.as_deref(),
                    Some("dataset" | "book" | "supplementary-material")
                )
                || landing.is_some_and(|url| !formal(target, url))
                || pos.doi.as_ref().is_some_and(|d| d != doi)
                || !pos.conflicting_dois.is_empty()
                || matches!(
                    (kind, pos.source_type.as_deref()),
                    (Some(PublicationType::Journal), Some("conference"))
                        | (Some(PublicationType::Conference), Some("journal"))
                )
                || !formal(target, url)
                || !seen.insert(url.to_owned())
            {
                return;
            }
            let published = pos.version.as_deref() == Some("publishedVersion")
                && pos.doi.as_ref() == Some(doi)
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
                best.pdf_url.as_deref(),
                "best_oa_location.pdf_url",
                0,
            );
        }
        for (index, pos) in work.positions.iter().enumerate() {
            add(
                pos,
                location(&fact.value, index, LinkKind::Landing),
                location(&fact.value, index, LinkKind::Pdf),
                "locations.pdf_url",
                index,
            );
        }
    }
    result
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
