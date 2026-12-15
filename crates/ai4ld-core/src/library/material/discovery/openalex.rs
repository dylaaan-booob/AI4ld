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
        let mut add = |pos: &PublicationPosition, raw: Option<&str>, field: &str, index| {
            let Some(url) = raw else { return };
            if pos.doi.as_ref().is_some_and(|d| d != doi)
                || !pos.conflicting_dois.is_empty()
                || matches!(
                    (kind, pos.source_type.as_deref()),
                    (Some(PublicationType::Journal), Some("conference"))
                        | (Some(PublicationType::Conference), Some("journal"))
                )
                || pos.version.as_deref() == Some("submittedVersion")
                || !pdf::eligible(target, url, false)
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
                best.pdf_url.as_deref(),
                "best_oa_location.pdf_url",
                0,
            );
        }
        for (index, pos) in work.positions.iter().enumerate() {
            add(
                pos,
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
