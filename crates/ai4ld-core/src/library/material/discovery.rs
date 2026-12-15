//! Source eligibility is decided from observations of the selected record.
//! Only the provenance below is durable. The request remains in memory.
pub(super) mod openalex;
pub(super) mod preprint;
mod publisher;
use super::*;
use crate::browser::transfer::{Get, Source};
use crate::library::{
    Identifier, LinkKind, Paper, completion::web::Article, normalize_pmcid, normalize_pmid,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BodyEvidence {
    pub rule: String,
    pub target: Identifier,
    pub provider: String,
    pub observed_at: u64,
    pub field: String,
    pub index: usize,
    pub version_of_record: bool,
}

#[derive(Debug, Default, Clone)]
pub(super) struct ObservedIds {
    pub biomedical: std::collections::HashSet<Identifier>,
    pub platform: Option<crate::library::PdfPlatform>,
}

// Every source, including a direct Core transfer without discovery
// evidence, is scoped to one record. Other records can share its Paper.
pub(super) struct BodyRecord {
    pub(super) paper: Paper,
    pub target: Identifier,
}

impl BodyRecord {
    pub(super) fn current(paper: Paper, article: Article) -> Self {
        let target = article
            .identity
            .unwrap_or_else(|| paper.primary_identity.clone());
        Self { paper, target }
    }

    pub(super) fn agrees(&self, ids: &ObservedIds) -> bool {
        ids.biomedical
            .iter()
            .all(|id| biomedical_agrees(&self.paper, id))
            && ids
                .platform
                .as_ref()
                .is_none_or(|id| publisher::agrees(&self.paper, id))
    }

    pub(super) fn accepts(&self, evidence: Option<&BodyEvidence>, url: &str) -> bool {
        let target = evidence.map_or(&self.target, |e| &e.target);
        match target {
            Identifier::Arxiv(_) | Identifier::Biorxiv(_) | Identifier::Medrxiv(_) => {
                preprint::endpoint(target, url).is_some()
            }
            Identifier::Pmlr(key) => crate::provider::pmlr::pdf_matches(key, url),
            _ => formal(&self.paper, target, url),
        }
    }
}

fn formal(paper: &Paper, target: &Identifier, raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    if host == "openalex.org"
        || host.ends_with(".openalex.org")
        || host == "proceedings.mlr.press"
        || host == "raw.githubusercontent.com" && url.path().starts_with("/mlresearch/")
        || !crate::library::pdf::eligible_copy(target, &url, false)
    {
        return false;
    }
    biomedical_id(&url).is_none_or(|id| biomedical_agrees(paper, &id))
}

fn biomedical_agrees(paper: &Paper, observed: &Identifier) -> bool {
    paper.direct_identifiers.iter().all(|id| {
        // Europe PMC may be the only direct identifier registered for this source.
        let alias = match id {
            Identifier::EuropePmc(key) => match key.split_once(':') {
                Some(("MED", value)) => normalize_pmid(value),
                Some(("PMC", value)) => normalize_pmcid(value),
                _ => None,
            },
            _ => None,
        };
        let known = alias.as_ref().unwrap_or(id);
        if paper.preprint_of(id).is_some() {
            known != observed
        } else {
            !crate::library::incompatible(known, observed)
        }
    })
}

pub(super) fn biomedical_id(url: &reqwest::Url) -> Option<Identifier> {
    let host = url.host_str()?.trim_end_matches('.');
    let path = percent_encoding::percent_decode_str(url.path())
        .decode_utf8_lossy()
        .to_ascii_uppercase();
    let parts: Vec<_> = path.trim_matches('/').split('/').collect();
    match (host, parts.as_slice()) {
        ("pmc.ncbi.nlm.nih.gov", ["ARTICLES", id, ..])
        | ("www.ncbi.nlm.nih.gov" | "ncbi.nlm.nih.gov", ["PMC", "ARTICLES", id, ..]) => {
            normalize_pmcid(id).or_else(|| normalize_pmcid(&format!("PMC{id}")))
        }
        (
            "europepmc.org" | "www.europepmc.org",
            ["ARTICLES", id, ..] | ["ARTICLE", "PMC", id, ..],
        ) => normalize_pmcid(id),
        ("pubmed.ncbi.nlm.nih.gov", [id, ..])
        | ("www.ncbi.nlm.nih.gov" | "ncbi.nlm.nih.gov", ["PUBMED", id, ..])
        | ("europepmc.org" | "www.europepmc.org", ["ARTICLE", "MED", id, ..]) => normalize_pmid(id),
        _ => None,
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AccessEvent {
    pub status: i32,
    pub reason: AccessReason,
    pub result: AccessResult,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessReason {
    ChallengeHeader,
    ChallengePage,
    Login,
    Denied,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessResult {
    Deferred,
    Resumed,
    Stopped,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Attempt {
    #[serde(flatten)]
    pub evidence: BodyEvidence,
    pub origin: String,
    pub status: Option<i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub access: Vec<AccessEvent>,
    pub pdf_accepted: bool,
    pub failure: Option<Error>,
    pub transfer: Transfer,
    pub writer_closed: bool,
    pub bytes: u64,
}

pub(super) struct Candidate {
    pub source: Source,
    pub version: Option<String>,
    pub evidence: Option<BodyEvidence>,
}

impl Library {
    pub(super) fn discover_body(
        &self,
        db: &mut Connection,
        task: &mut Acquisition,
    ) -> Result<Report<Material>> {
        let mut paper =
            crate::library::read_paper(db, task.paper_id).map_err(|e| self.problem(e))?;
        let mut article = task.article.as_deref().unwrap().clone();
        if article.preprint
            && let Some(Identifier::Doi(doi)) = &article.identity
        {
            // A DOI prefix shared by the two servers cannot choose the host.
            // Use the same record-specific evidence as native API completion.
            use crate::provider::rxiv;
            if let Some(server) = paper
                .preprint_of(&article.version)
                .and_then(|p| rxiv::platform(p, doi))
            {
                article.identity = Some(match server {
                    rxiv::Server::Biorxiv => Identifier::Biorxiv(doi.clone()),
                    rxiv::Server::Medrxiv => Identifier::Medrxiv(doi.clone()),
                });
            }
        }
        let mut candidates = if article.preprint {
            preprint::candidates(&paper, &article)
        } else {
            pmlr(&paper, &article)
        };
        candidates.extend(publisher::known(&paper, &article));
        let mut fallback = openalex::Fallback::default();
        candidates.extend(article::stored(&paper, &article));
        let mut queries = publisher::Queries::default();
        let mut refresh = true;
        let mut renewed = false;
        let mut obstacle = None;
        self.transfer_body(
            db,
            task,
            candidates,
            |db, task, session| {
                if refresh {
                    let batch = queries.next(self, db, task, &mut paper, &article)?;
                    if !batch.is_empty() {
                        return Ok(batch);
                    }
                }
                let expired = !refresh && !renewed && session.refresh_web;
                if std::mem::take(&mut refresh) || expired {
                    renewed = expired;
                    let known = publisher::known(&paper, &article)
                        .into_iter()
                        .filter_map(|c| match c.source {
                            Source::Get(get) => Some(get.url),
                            _ => None,
                        })
                        .collect::<std::collections::HashSet<_>>();
                    match article::refresh(self, db, task, session, &mut paper, &article) {
                        Ok(mut batch) => {
                            // New article fields can activate a previously
                            // ineligible template without restarting discovery.
                            batch.extend(publisher::known(&paper, &article).into_iter().filter(|c| {
                                matches!(&c.source, Source::Get(get) if !known.contains(&get.url))
                            }));
                            if expired {
                                batch.retain(|c| matches!(c.source, Source::Get(_)));
                            }
                            if !batch.is_empty() {
                                return Ok(batch);
                            }
                        }
                        Err(error) if error.kind == ErrorKind::AccessConflict => {
                            session.close_article(self)?;
                            obstacle = Some(error);
                        }
                        Err(error) => return Err(error),
                    }
                }
                let batch = fallback.next(self, db, task, &paper, &article, session)?;
                if batch.is_empty()
                    && let Some(error) = obstacle.take()
                {
                    return Err(error);
                }
                Ok(batch)
            },
            |_| {},
        )
    }

    // Keep shared provider flights on the service runtime. A subscriber
    // cancelling its own wait must not abort another acquisition or completion.
    pub(super) fn lookup_body(
        &self,
        db: &Connection,
        task: &Acquisition,
        request: crate::provider::Request,
    ) -> Result<Option<crate::provider::Response>> {
        use crate::provider::{Coordinator, Wait};
        self.check_body_access(db, task)?;
        let Ok(client) = Coordinator::local() else {
            return Ok(None);
        };
        tokio::runtime::Handle::current().block_on(async {
            let wait = Wait::default();
            let stop = wait.cancel.clone();
            let response = client.execute(request, wait);
            tokio::pin!(response);
            loop {
                tokio::select! {
                    reply = &mut response => {
                        self.check_body_access(db, task)?;
                        return Ok(reply.ok());
                    },
                    _ = tokio::time::sleep(std::time::Duration::from_millis(75)) => {
                        if let Err(error) = self.check_body_access(db, task) {
                            stop.cancel();
                            return Err(error);
                        }
                    }
                }
            }
        })
    }
}

// R036. For a confirmed PMLR identity use the publisher's observed files,
// never a filename guessed from its article slug.
fn pmlr(paper: &Paper, article: &Article) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let Some(id @ Identifier::Pmlr(key)) = article.identity.as_ref() else {
        return candidates;
    };
    if article.preprint || !paper.direct_identifiers.contains(id) {
        return candidates;
    }
    for facts in paper
        .bibliography
        .discovery
        .iter()
        .filter_map(|f| f.pdf_discovery())
    {
        if (&facts.target != id && facts.target != article.version) || facts.revision.is_some() {
            continue;
        }
        for location in facts.locations {
            if location.kind != LinkKind::Pdf
                || location.target.as_ref() != Some(id)
                || !crate::provider::pmlr::pdf_matches(key, &location.url)
                || !seen.insert(location.url.clone())
            {
                continue;
            }
            let source = Source::Get(Get {
                url: location.url,
                referer: article.address.clone(),
                ..Default::default()
            });
            candidates.push(Candidate {
                source,
                version: Some("publishedVersion".into()),
                evidence: Some(BodyEvidence {
                    rule: "R036".into(),
                    target: id.clone(),
                    provider: facts.source.provider.clone(),
                    observed_at: facts.source.observed_at,
                    field: location.field,
                    index: location.index,
                    version_of_record: true,
                }),
            });
        }
    }
    candidates
}

// Compare the resource the browser will fetch, without rewriting the
// request or rebuilding signed query parameters.
pub(super) fn resource_key(raw: &str) -> String {
    let raw = raw.split('#').next().unwrap();
    reqwest::Url::parse(raw).map_or_else(|_| raw.to_owned(), Into::into)
}

impl Get {
    pub(super) fn request_key(&self) -> (String, Option<String>, Vec<(String, String)>) {
        (
            resource_key(&self.url),
            self.referer.clone(),
            self.headers.clone(),
        )
    }
}

// A registration names a file, independent of which article supplied its
// Referer. Keep it available for redirects and reader links in later batches.
#[derive(Default)]
pub(super) struct Registrations {
    files: std::collections::HashMap<(Identifier, String), (BodyEvidence, Option<String>)>,
}

impl Registrations {
    fn observe(&mut self, candidate: &Candidate) {
        let (Some(evidence), Source::Get(get)) = (&candidate.evidence, &candidate.source) else {
            return;
        };
        if evidence.rule != "API02"
            || !(evidence.version_of_record
                || matches!(candidate.version.as_deref(), Some("am" | "acceptedVersion")))
        {
            return;
        }
        let key = (evidence.target.clone(), resource_key(&get.url));
        let (known, version) = self
            .files
            .entry(key)
            .or_insert_with(|| (evidence.clone(), candidate.version.clone()));
        // Conflicting explicit registrations prove neither version.
        if known.version_of_record != evidence.version_of_record {
            if !evidence.version_of_record {
                *known = evidence.clone();
            }
            *version = None;
        }
    }

    pub(super) fn apply(
        &self,
        url: &str,
        evidence: &mut BodyEvidence,
        version: &mut Option<String>,
    ) {
        if let Some((registration, value)) = self
            .files
            .get(&(evidence.target.clone(), resource_key(url)))
        {
            *evidence = registration.clone();
            *version = value.clone();
        }
    }
}

// Preserve source order within the direct and deferred groups. A stamp
// link from Meta is still a reader. getPDF.jsp can itself deliver a PDF.
pub(super) fn ordered(
    mut batch: Vec<Candidate>,
    registrations: &mut Registrations,
) -> std::vec::IntoIter<Candidate> {
    // A metadata field can also point at a restricted machine interface.
    // The MIME type alone cannot grant access to that service.
    batch.retain(|candidate| {
        let (Some(evidence), Source::Get(get)) = (&candidate.evidence, &candidate.source) else {
            return true;
        };
        let Ok(url) = reqwest::Url::parse(&get.url) else {
            return false;
        };
        allowed(&url, &evidence.rule)
    });
    for candidate in &batch {
        registrations.observe(candidate);
    }
    batch.sort_by_key(deferred);
    batch.into_iter()
}

pub(super) fn atypon(url: &reqwest::Url) -> bool {
    matches!(
        url.host_str(),
        Some(
            "onlinelibrary.wiley.com"
                | "journals.sagepub.com"
                | "www.tandfonline.com"
                | "www.annualreviews.org"
                | "pubs.aiaa.org"
                | "www.liebertpub.com"
                | "www.worldscientific.com"
                | "epubs.siam.org"
        )
    )
}

pub(super) fn deferred(candidate: &Candidate) -> bool {
    match &candidate.source {
        Source::Native(_) => true,
        Source::Get(get) => reqwest::Url::parse(&get.url).is_ok_and(|u| {
            matches!(
                (u.host_str(), u.path()),
                (Some("ieeexplore.ieee.org"), "/stamp/stamp.jsp")
                    | (Some("academic.oup.com"), "/Citation/Download")
            ) || atypon(&u)
                && (u.path().starts_with("/doi/epdf/") || u.path().starts_with("/doi/pdfplus/"))
        }),
    }
}

pub(super) fn allowed(url: &reqwest::Url, rule: &str) -> bool {
    match url.host_str() {
        Some("api.elsevier.com") => rule == "API06",
        Some("api.wiley.com") => rule == "API07",
        Some("harvest.aps.org") => rule == "API08",
        Some("www.clinicalkey.com") if url.path().starts_with("/service/content/pdf/") => {
            rule == "R026"
        }
        _ => true,
    }
}
