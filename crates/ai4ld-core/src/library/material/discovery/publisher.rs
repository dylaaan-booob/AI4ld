use super::*;
use crate::library::{Discovery, Fact, Location, Observation, PublicationType, pdf};
use crate::provider::Request;
use reqwest::Url;

fn target<'a>(paper: &Paper, article: &'a Article) -> Option<&'a Identifier> {
    if article.preprint
        || !matches!(
            paper.bibliography.publication_type.as_ref()?.value,
            PublicationType::Journal | PublicationType::Conference
        )
    {
        return None;
    }
    article.identity.as_ref()
}

fn landing(paper: &Paper, target: &Identifier) -> Option<(Observation, Location)> {
    paper
        .bibliography
        .discovery
        .iter()
        .rev()
        .filter_map(|f| f.pdf_discovery())
        .filter(|f| {
            f.target == *target
                && matches!(f.source.provider.as_str(), "web" | "handle" | "crossref")
        })
        .find_map(|f| {
            f.locations
                .into_iter()
                .find(|l| {
                    l.kind == LinkKind::Landing
                        && Url::parse(&l.url)
                            .is_ok_and(|u| !matches!(u.host_str(), Some("doi.org" | "dx.doi.org")))
                })
                .map(|l| (f.source, l))
        })
}

pub(super) fn known(paper: &Paper, article: &Article) -> Vec<Candidate> {
    let Some(id @ Identifier::Doi(doi)) = target(paper, article) else {
        return vec![];
    };
    let Some((source, location)) = landing(paper, id) else {
        return vec![];
    };
    let url = Url::parse(&location.url).unwrap();
    if url.host_str() != Some("journals.sagepub.com") {
        return vec![];
    }
    let mut pdf = Url::parse("https://journals.sagepub.com").unwrap();
    pdf.set_path(&format!("/doi/pdf/{doi}"));
    vec![Candidate {
        source: Source::Get(Get {
            url: pdf.into(),
            referer: Some(location.url),
            ..Default::default()
        }),
        version: Some("publishedVersion".into()),
        evidence: Some(BodyEvidence {
            rule: "R005".into(),
            target: id.clone(),
            provider: source.provider,
            observed_at: source.observed_at,
            field: location.field,
            index: location.index,
            version_of_record: true,
        }),
    }]
}

#[derive(Default)]
pub(super) struct Queries {
    handle: bool,
}

impl Queries {
    pub(super) fn next(
        &mut self,
        library: &Library,
        db: &mut Connection,
        task: &Acquisition,
        paper: &mut Paper,
        article: &Article,
    ) -> Result<Vec<Candidate>> {
        let Some(id @ Identifier::Doi(doi)) = target(paper, article) else {
            return Ok(vec![]);
        };
        if !self.handle && landing(paper, id).is_none() {
            self.handle = true;
            if let Some(reply) = library.lookup_body(db, task, Request::DoiHandle(doi.clone()))?
                && reply.status == 200
                && let Ok(value) = serde_json::from_slice::<serde_json::Value>(&reply.body)
                && let Some(rows) = value["values"].as_array()
                && let Some((index, url)) = rows.iter().enumerate().find_map(|(index, row)| {
                    let raw = row["data"]["value"].as_str()?;
                    (row["type"] == "URL" && pdf::suitable(id, raw, false)).then_some((index, raw))
                })
            {
                let source = Observation {
                    provider: "handle".into(),
                    record_id: doi.clone(),
                    observed_at: crate::library::search::now(),
                };
                let location = Location {
                    target: Some(id.clone()),
                    field: "values.URL".into(),
                    index,
                    kind: LinkKind::Landing,
                    url: url.to_owned(),
                    version: None,
                };
                paper.bibliography.discovery.push(Fact {
                    source: Some(source),
                    value: Discovery {
                        locations: vec![location],
                        ..Default::default()
                    },
                });
                return Ok(known(paper, article));
            }
        }
        Ok(vec![])
    }
}
