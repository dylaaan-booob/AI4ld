mod routes;
use super::*;
use crate::library::{
    Discovery, Fact, Location, Observation, PdfDiscoveryFacts, PdfPlatform, PublicationType, pdf,
};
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

struct Publisher<'a> {
    target: &'a Identifier,
    doi: Option<&'a str>,
    journal: bool,
    facts: Vec<PdfDiscoveryFacts>,
    landing: Option<(Observation, Location, Url)>,
}

impl<'a> Publisher<'a> {
    fn read(paper: &'a Paper, article: &'a Article) -> Option<Self> {
        let target = target(paper, article)?;
        let journal =
            paper.bibliography.publication_type.as_ref()?.value == PublicationType::Journal;
        let doi = match target {
            Identifier::Doi(id) => Some(
                paper
                    .bibliography
                    .doi_spellings
                    .iter()
                    .find(|raw| crate::library::normalize_doi(raw).as_ref() == Some(target))
                    .map_or(id.as_str(), String::as_str),
            ),
            _ => None,
        };
        let facts: Vec<_> = paper
            .bibliography
            .discovery
            .iter()
            .filter_map(|f| f.pdf_discovery())
            .filter(|f| {
                f.revision.is_none()
                    && (f.target == *target || f.target == article.version)
                    && matches!(f.source.provider.as_str(), "web" | "handle" | "crossref")
            })
            .collect();
        let landing = facts
            .iter()
            .flat_map(|f| f.locations.iter().map(move |l| (f, l)))
            .filter(|(_, l)| l.kind == LinkKind::Landing && l.target.as_ref() == Some(target))
            .filter_map(|(f, l)| {
                let url = Url::parse(&l.url).ok()?;
                (!matches!(url.host_str(), Some("doi.org" | "dx.doi.org"))).then_some((
                    f.source.clone(),
                    l.clone(),
                    url,
                ))
            })
            .max_by_key(|(source, location, _)| {
                (
                    source.provider == "web",
                    source.observed_at,
                    location.field == "resource.primary.URL",
                )
            });
        Some(Self {
            target,
            doi,
            journal,
            facts,
            landing,
        })
    }

    fn entry(
        &self,
        source: &Observation,
        location: &Location,
        (rule, url): routes::Route,
        version: Option<&str>,
    ) -> Candidate {
        let referer = self
            .landing
            .as_ref()
            .filter(|(_, _, url)| url.host_str() != Some("linkinghub.elsevier.com"))
            .map(|(_, loc, _)| loc.url.clone());
        Candidate {
            source: Source::Get(Get {
                url,
                referer,
                ..Default::default()
            }),
            version: version.map(str::to_string),
            evidence: Some(BodyEvidence {
                rule: rule.into(),
                target: self.target.clone(),
                provider: source.provider.clone(),
                observed_at: source.observed_at,
                field: location.field.clone(),
                index: location.index,
                version_of_record: matches!(version, Some("vor" | "publishedVersion")),
            }),
        }
    }

    fn entries(&self) -> Vec<Candidate> {
        let mut entries = vec![];
        if let Some((source, location, article)) = &self.landing
            && let Some(doi) = self.doi
            && let Some(route) = routes::template(article, doi, self.journal)
        {
            entries.push(self.entry(source, location, route, Some("publishedVersion")));
        }
        for fact in &self.facts {
            if fact.source.provider != "crossref" {
                continue;
            }
            for l in &fact.locations {
                if l.kind == LinkKind::Pdf && l.target.as_ref() == Some(self.target) {
                    let version = l
                        .version
                        .as_deref()
                        .filter(|v| !matches!(*v, "unspecified" | "unknown"));
                    entries.push(self.entry(&fact.source, l, ("API02", l.url.clone()), version));
                }
            }
        }
        if let Some((source, location, article)) = &self.landing {
            let id = PdfPlatform::from_url(article.as_str())
                .or_else(|| self.facts.iter().rev().find_map(|f| f.platform.clone()));
            if let Some(id) = id {
                for route in routes::identified(article, &id) {
                    entries.push(self.entry(source, location, route, Some("publishedVersion")));
                }
            }
            if let Some(route) = routes::transform(article)
                && !(route.0 == "R036" && matches!(self.target, Identifier::Pmlr(_)))
            {
                let version = (route.0 != "R036").then_some("publishedVersion");
                entries.push(self.entry(source, location, route, version));
            }
        }
        entries
    }
}

pub(super) fn known(paper: &Paper, article: &Article) -> Vec<Candidate> {
    Publisher::read(paper, article).map_or_else(Vec::new, |p| p.entries())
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
        if !self.handle && Publisher::read(paper, article).is_some_and(|p| p.landing.is_none()) {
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
