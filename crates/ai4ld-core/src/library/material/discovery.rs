//! Source eligibility is decided from observations of the selected record.
//! Only the provenance below is durable. The request remains in memory.
pub(super) mod preprint;
use super::*;
use crate::browser::transfer::{Get, Source};
use crate::library::{Identifier, LinkKind, Paper, completion::web::Article};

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

impl BodyEvidence {
    pub(super) fn accepts(&self, url: &str) -> bool {
        if matches!(
            self.target,
            Identifier::Arxiv(_) | Identifier::Biorxiv(_) | Identifier::Medrxiv(_)
        ) {
            return preprint::endpoint(&self.target, url).is_some();
        }
        matches!(&self.target, Identifier::Pmlr(key) if crate::provider::pmlr::pdf_matches(key,url))
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Attempt {
    #[serde(flatten)]
    pub evidence: BodyEvidence,
    pub origin: String,
    pub status: Option<i32>,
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
        let paper = crate::library::read_paper(db, task.paper_id).map_err(|e| self.problem(e))?;
        let article = task.article.as_ref().unwrap();
        let candidates = if article.preprint {
            preprint::candidates(&paper, article)
        } else {
            pmlr(&paper, article)
        };
        if candidates.is_empty() {
            return Err(Error::new(
                ErrorKind::NoBodySource,
                "未找到适用的正文来源",
                &self.path,
            ));
        }
        self.transfer_body(db, task, candidates, |_| {})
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
