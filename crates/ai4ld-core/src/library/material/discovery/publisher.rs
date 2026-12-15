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
    paper: &'a Paper,
    target: &'a Identifier,
    doi: Option<&'a str>,
    journal: bool,
    facts: Vec<PdfDiscoveryFacts>,
    access: crate::provider::publisher::Access<'a>,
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
                    && matches!(
                        f.source.provider.as_str(),
                        "web" | "handle" | "crossref" | "API03" | "API04" | "API09"
                    )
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
            paper,
            target,
            doi,
            journal,
            facts,
            // The current Provider configuration has no publisher API grants.
            access: Default::default(),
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

    // An unrecognised registration may be an old forwarding service.
    // Never let it displace an observed live article.
    fn unresolved(&self) -> bool {
        let Some((source, _, article)) = &self.landing else {
            return true;
        };
        source.provider != "web"
            && !self
                .doi
                .is_some_and(|doi| routes::template(article, doi, true).is_some())
            && !matches!(
                self.host(),
                Some(
                    "www.sciencedirect.com"
                        | "sciencedirect.com"
                        | "www.cell.com"
                        | "ieeexplore.ieee.org"
                        | "academic.oup.com"
                        | "www.jstor.org"
                        | "www.clinicalkey.com"
                        | "www.nature.com"
                        | "www.palgrave-journals.com"
                        | "iopscience.iop.org"
                        | "journals.aps.org"
                        | "ascopubs.org"
                        | "www.ahajournals.org"
                        | "ahajournals.org"
                        | "journals.healio.com"
                        | "journals.uchicago.edu"
                        | "jmlr.org"
                        | "www.jmlr.org"
                        | "proceedings.mlr.press"
                        | "pubs.acs.org"
                        | "www.mdpi.com"
                        | "journals.plos.org"
                )
            )
            && !(self.host() == Some("linkinghub.elsevier.com")
                && PdfPlatform::from_url(article.as_str()).is_some())
    }

    fn crossref_helps(&self) -> bool {
        self.unresolved()
            || matches!(
                self.host(),
                None | Some("www.sciencedirect.com" | "sciencedirect.com" | "www.cell.com")
            )
    }

    fn host(&self) -> Option<&str> {
        self.landing.as_ref()?.2.host_str()
    }

    fn missing_input(&self) -> bool {
        let Some((_, _, article)) = &self.landing else {
            return true;
        };
        match self.host() {
            Some(
                "www.sciencedirect.com"
                | "sciencedirect.com"
                | "www.cell.com"
                | "ieeexplore.ieee.org"
                | "academic.oup.com"
                | "www.jstor.org",
            ) => self
                .platform()
                .is_none_or(|id| routes::identified(article, &id).is_empty()),
            _ => self.unresolved(),
        }
    }

    fn platform(&self) -> Option<PdfPlatform> {
        let (_, _, article) = self.landing.as_ref()?;
        PdfPlatform::from_url(article.as_str()).or_else(|| {
            self.facts
                .iter()
                .rev()
                .filter_map(|f| f.platform.clone())
                .find(|id| !routes::identified(article, id).is_empty())
        })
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
            let rule = match fact.source.provider.as_str() {
                "crossref" => "API02",
                "API03" => "API03",
                "API04" => "API04",
                "API09" => "API09",
                _ => continue,
            };
            for l in &fact.locations {
                if l.kind == LinkKind::Pdf && l.target.as_ref() == Some(self.target) {
                    let version = l
                        .version
                        .as_deref()
                        .filter(|v| !matches!(*v, "unspecified" | "unknown"));
                    entries.push(self.entry(&fact.source, l, (rule, l.url.clone()), version));
                }
            }
        }
        if let Some((source, location, article)) = &self.landing {
            if let Some(id) = self.platform() {
                for route in routes::identified(article, &id) {
                    let mut entry = self.entry(source, location, route, Some("publishedVersion"));
                    // The article confirms the platform. The identifier can
                    // have come from another observation of this same record.
                    if PdfPlatform::from_url(article.as_str()).is_none()
                        && let Some((source, index)) = self
                            .paper
                            .bibliography
                            .discovery
                            .iter()
                            .rev()
                            .find_map(|f| {
                                let source = f.source.as_ref()?;
                                if source.provider != "crossref"
                                    || crate::library::normalize_doi(&source.record_id).as_ref()
                                        != Some(self.target)
                                {
                                    return None;
                                }
                                let (index, _) = f
                                    .value
                                    .alternative_ids
                                    .iter()
                                    .find(|(_, value)| value == &id)?;
                                Some((source, *index))
                            })
                        && let Some(evidence) = &mut entry.evidence
                    {
                        evidence.provider = source.provider.clone();
                        evidence.observed_at = source.observed_at;
                        evidence.field = "alternative-id".into();
                        evidence.index = index;
                    }
                    entries.push(entry);
                }
            }
            if let Some(route) = routes::transform(article)
                && !(route.0 == "R036" && matches!(self.target, Identifier::Pmlr(_)))
            {
                if route.0 == "R036" {
                    // The registered landing supplies both the volume and the
                    // slug. A DOI alone cannot authorize arbitrary PMLR files.
                    if let Some(key) = crate::library::pmlr::lookup(article.as_str()) {
                        let mut entry = self.entry(source, location, route, None);
                        entry.evidence.as_mut().unwrap().target = key;
                        entries.push(entry);
                    }
                } else {
                    entries.push(self.entry(source, location, route, Some("publishedVersion")));
                }
            }
            if let Some((rule, get)) = self.access.file(
                self.host().unwrap_or_default(),
                self.doi,
                self.platform().as_ref(),
            ) {
                let mut entry = self.entry(
                    source,
                    location,
                    (rule, get.url.clone()),
                    (rule != "R019").then_some("publishedVersion"),
                );
                entry.source = Source::Get(get);
                if rule == "R019" {
                    entries.insert(1, entry)
                } else {
                    entries.push(entry)
                }
            }
        }
        entries
    }
}

// An opaque entry can reach a publisher identifier for the first time
// after a redirect. Use the same record evidence that selects its routes.
pub(super) fn agrees(paper: &Paper, observed: &PdfPlatform) -> bool {
    Publisher::read(paper, &Article::current(paper))
        .and_then(|publisher| publisher.platform())
        .is_none_or(|known| {
            std::mem::discriminant(&known) != std::mem::discriminant(observed) || known == *observed
        })
}

pub(super) fn known(paper: &Paper, article: &Article) -> Vec<Candidate> {
    Publisher::read(paper, article).map_or_else(Vec::new, |p| p.entries())
}

#[derive(Default)]
pub(super) struct Queries {
    handle: bool,
    crossref: bool,
    publisher: bool,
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
        loop {
            let Some(route) = Publisher::read(paper, article) else {
                return Ok(vec![]);
            };
            let missing = route.missing_input();
            let cached = route
                .facts
                .iter()
                .rev()
                .find(|f| f.source.provider == "crossref");
            let refresh =
                cached.is_some_and(|f| f.limitations.iter().any(|s| s == "refresh_crossref"));
            let empty = paper.bibliography.coverage.iter().any(|c| {
                c.source.provider == "crossref"
                    && c.lookup.purpose == "exact"
                    && c.lookup.status == crate::library::LookupStatus::Empty
                    && c.lookup.target == crate::library::LookupTarget::Direct(id.clone())
            });
            let (request, provider) = if !self.handle && missing {
                self.handle = true;
                (Request::DoiHandle(doi.clone()), "handle")
            } else if !self.crossref
                && (refresh
                    || missing
                        && route.crossref_helps()
                        && !empty
                        && cached.is_none_or(|f| {
                            matches!(
                                f.coverage,
                                crate::library::PdfCoverage::Partial
                                    | crate::library::PdfCoverage::Failed
                            )
                        }))
            {
                self.crossref = true;
                (Request::CrossrefDoi(doi.clone()), "crossref")
            } else if !self.publisher
                && (missing
                    || route.host() == Some("link.springer.com")
                        && !route
                            .facts
                            .iter()
                            .any(|f| f.source.provider == "API09" && !f.locations.is_empty()))
                && let Some(lookup) = route
                    .host()
                    .and_then(|host| route.access.metadata(host, doi))
            {
                self.publisher = true;
                let Some(facts) = library
                    .lookup_body(db, task, Request::Publisher(lookup.clone()))?
                    .and_then(|reply| lookup.observation(reply))
                else {
                    continue;
                };
                let mut stable = facts.clone();
                stable
                    .locations
                    .retain(|l| crate::provider::stable_url(&l.url).is_some());
                if stable.locations.len() != facts.locations.len() {
                    stable.coverage = crate::library::PdfCoverage::Partial;
                    stable.limitations.push("refresh_publisher".into());
                }
                let observation = |facts: PdfDiscoveryFacts| Fact {
                    source: Some(facts.source.clone()),
                    value: Discovery {
                        pdf: Some(Box::new(facts)),
                        ..Default::default()
                    },
                };
                library.save_body_facts(db, task, observation(stable))?;
                paper.bibliography.discovery.push(observation(facts));
                return Ok(known(paper, article));
            } else {
                return Ok(vec![]);
            };
            let Some(reply) = library.lookup_body(db, task, request)? else {
                continue;
            };
            let (value, temporary) = if provider == "handle" {
                let Some(observation) = registration(reply, id) else {
                    continue;
                };
                (observation, vec![])
            } else {
                let Some(observation) = crate::provider::crossref::pdf_observation(reply, doi)
                else {
                    continue;
                };
                observation
            };
            let prior = route
                .entries()
                .into_iter()
                .filter_map(|candidate| match candidate.source {
                    Source::Get(g) => Some(g.url),
                    _ => None,
                })
                .collect::<std::collections::HashSet<_>>();
            let source = Observation {
                provider: provider.into(),
                record_id: doi.clone(),
                observed_at: crate::library::search::now(),
            };
            let fact = Fact {
                source: Some(source.clone()),
                value,
            };
            library.save_body_facts(db, task, fact.clone())?;
            paper.bibliography.discovery.push(fact);
            let Some(mut resolved) = Publisher::read(paper, article) else {
                return Ok(vec![]);
            };
            if let Some(latest) = resolved.facts.last_mut() {
                latest.locations.extend(temporary.into_iter().filter(|l| {
                    PdfPlatform::from_url(&l.url)
                        .is_none_or(|id| latest.platform.as_ref().is_none_or(|p| *p == id))
                }));
                latest.locations.sort_by_key(|l| l.index);
            }
            let mut batch = resolved.entries();
            batch.retain(|c| matches!(&c.source,Source::Get(g) if !prior.contains(&g.url)));
            if !batch.is_empty() {
                return Ok(batch);
            }
        }
    }
}

fn registration(reply: crate::provider::Response, id: &Identifier) -> Option<Discovery> {
    if reply.status != 200 {
        return None;
    }
    let value = serde_json::from_slice::<serde_json::Value>(&reply.body).ok()?;
    if let Some(handle) = value["handle"].as_str()
        && crate::library::normalize_doi(handle).as_ref() != Some(id)
    {
        return None;
    }
    let (index, url) =
        value["values"]
            .as_array()?
            .iter()
            .enumerate()
            .find_map(|(index, row)| {
                let raw = row["data"]["value"].as_str()?;
                (row["type"] == "URL" && pdf::suitable(id, raw, false)).then_some((index, raw))
            })?;
    let location = Location {
        target: Some(id.clone()),
        field: "values.URL".into(),
        index,
        kind: LinkKind::Landing,
        url: url.to_owned(),
        version: None,
    };
    Some(Discovery {
        locations: vec![location],
        ..Default::default()
    })
}
