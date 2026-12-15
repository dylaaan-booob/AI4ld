//! The same article evidence is shared by Web Completion and acquisition.
//! Request context belongs only to the current material task.
use super::{discovery::Candidate, *};
use crate::{
    browser::transfer::{Get, Source},
    library::{LinkKind, Paper, completion::web::Article},
};

pub(super) fn stored(paper: &Paper, article: &Article) -> Vec<Candidate> {
    if article.preprint {
        return vec![];
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for facts in paper
        .bibliography
        .discovery
        .iter()
        .rev()
        .filter_map(|f| f.value.pdf.as_deref())
        .filter(|facts| {
            facts.source.provider == "web"
                && facts.target == article.version
                && facts.revision == article.revision
        })
    {
        let referer = facts
            .locations
            .iter()
            .find(|l| l.kind == LinkKind::Landing)
            .map(|l| l.url.clone());
        for loc in &facts.locations {
            if loc.kind != LinkKind::Pdf
                || loc.target != article.identity
                || !seen.insert(loc.url.clone())
            {
                continue;
            }
            let evidence = BodyEvidence {
                rule: match loc.field.as_str() {
                    "citation_pdf_url" | "fulltext_pdf_url" => "P3",
                    _ => "P4",
                }
                .into(),
                target: article.identity.clone().unwrap(),
                provider: facts.source.provider.clone(),
                observed_at: facts.source.observed_at,
                field: loc.field.clone(),
                index: loc.index,
                version_of_record: false,
            };
            if evidence.accepts(&loc.url) {
                out.push(Candidate {
                    source: Source::Get(Get {
                        url: loc.url.clone(),
                        referer: referer.clone(),
                        ..Default::default()
                    }),
                    version: None,
                    evidence: Some(evidence),
                });
            }
        }
    }
    out.sort_by_key(
        |candidate| match candidate.evidence.as_ref().unwrap().field.as_str() {
            "citation_pdf_url" => 0,
            "fulltext_pdf_url" => 1,
            _ => 2,
        },
    );
    out
}
