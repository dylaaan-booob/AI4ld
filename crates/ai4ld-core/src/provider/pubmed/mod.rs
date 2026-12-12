use super::{Client, Failure};

#[derive(Clone, Debug)]
pub enum Utility {
    Link {
        seed: String,
        name: &'static str,
    },
    Fetch(String),
    Summary(String),
    Doi(String),
    Search {
        term: String,
        maximum: u64,
    },
    History {
        environment: String,
        key: String,
        offset: usize,
        size: usize,
    },
}

impl Utility {
    pub(super) fn build(
        &self,
        client: &Client,
        key: Option<&str>,
    ) -> Result<reqwest::Request, Failure> {
        let (utility, format, param, value) = match self {
            Self::Summary(ids) => ("esummary", "json", "id", ids),
            Self::Doi(doi) => ("esearch", "json", "term", &format!("\"{doi}\"[aid]")),
            Self::Search { term, .. } => ("esearch", "json", "term", term),
            Self::History { environment, .. } => ("efetch", "xml", "WebEnv", environment),
            Self::Link { seed, .. } => ("elink", "xml", "id", seed),
            Self::Fetch(ids) => ("efetch", "xml", "id", ids),
        };
        let endpoint = format!("https://eutils.ncbi.nlm.nih.gov/entrez/eutils/{utility}.fcgi");
        let mut form = form_urlencoded::Serializer::new(String::new());
        form.append_pair("db", "pubmed")
            .append_pair("retmode", format)
            .append_pair(param, value);
        if matches!(self, Self::Doi(_)) {
            form.append_pair("retmax", "9999")
                .append_pair("retstart", "0");
        }
        match self {
            Self::Link { name, .. } => {
                form.append_pair("dbfrom", "pubmed")
                    .append_pair("linkname", name);
            }
            Self::Search { maximum, .. } => {
                form.append_pair("usehistory", "y")
                    .append_pair("retstart", "0")
                    .append_pair("retmax", &maximum.to_string());
            }
            Self::History {
                key, offset, size, ..
            } => {
                form.append_pair("query_key", key)
                    .append_pair("retstart", &offset.to_string())
                    .append_pair("retmax", &size.to_string());
            }
            _ => (),
        }
        if let Some(key) = key {
            form.append_pair("api_key", key);
        }
        let body = form.finish();
        let builder = if key.is_some() || body.len() > 1800 {
            client
                .post(endpoint)
                .header("content-type", "application/x-www-form-urlencoded")
                .body(body)
        } else {
            client.get(format!("{endpoint}?{body}"))
        };
        builder.build().map_err(|_| Failure::InvalidRequest)
    }
}

use super::{Coordinator, Request, Wait, pages::*};
use crate::library::*;
use std::time::SystemTime;
mod article;
mod relations;
pub(crate) use relations::Relations;
mod keyword;
pub use keyword::Keyword;
pub(crate) use keyword::KeywordPlan;
mod doi;
pub(crate) use doi::target as doi_target;

fn now() -> u64 {
    SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_millis() as u64
}
fn matched(key: Identifier, purpose: &str) -> Lookup {
    Lookup {
        target: LookupTarget::Direct(key),
        purpose: purpose.into(),
        status: LookupStatus::Matched,
    }
}
fn record(id: &str, observed_at: u64) -> Evidence {
    let target = Identifier::Pmid(id.into());
    Evidence {
        source: Observation {
            provider: "pubmed".into(),
            record_id: id.into(),
            observed_at,
        },
        title: None,
        doi: None,
        publication_type: None,
        authors: vec![],
        keywords: vec![],
        dates: vec![],
        source_id: None,
        source_name: None,
        abstract_text: None,
        issns: vec![],
        volume: None,
        issue: None,
        pages: None,
        article_number: None,
        citation_count: None,
        relations: vec![],
        published_dois: vec![],
        has_preprints: vec![],
        linked_preprints: vec![],
        discovery: Discovery {
            pmid: Some(id.into()),
            locations: vec![Location {
                target: Some(target.clone()),
                field: "PMID".into(),
                index: 0,
                kind: LinkKind::Landing,
                url: format!("https://pubmed.ncbi.nlm.nih.gov/{id}/"),
                version: None,
            }],
            ..Discovery::default()
        },
        lookups: vec![matched(target, "summary")],
    }
}
fn identity(record: &mut Evidence, kind: &str, value: &str) -> Option<()> {
    let (slot, key) = match kind {
        "pubmed" => return (value == record.source.record_id).then_some(()),
        "doi" => {
            let Identifier::Doi(key) = normalize_doi(value)? else {
                return None;
            };
            record.discovery.observe_doi(value, &key);
            (&mut record.doi, key)
        }
        "pmc" => {
            let Identifier::Pmcid(key) = normalize_pmcid(value)? else {
                return None;
            };
            (&mut record.discovery.pmcid, key)
        }
        _ => return Some(()),
    };
    if slot.as_ref().is_some_and(|id| id != &key) {
        return None;
    }
    *slot = Some(key);
    Some(())
}

impl Utility {
    async fn execute(self, client: &Coordinator, wait: Wait) -> Result<bytes::Bytes, Problem> {
        let reply = client
            .execute(Request::Pubmed(self), wait)
            .await
            .map_err(Problem::Transport)?;
        if reply.status != 200 {
            return Err(Problem::Transport(Failure::Http(reply.status)));
        }
        Ok(reply.body)
    }
}
pub(crate) struct Exact {
    pmids: Vec<String>,
    dois: Vec<String>,
    spellings: DoiSpellings,
    summary: bool,
}

pub(crate) fn pmid(raw: &str) -> Option<Identifier> {
    normalize_pmid(raw.trim().strip_prefix("pmid:").unwrap_or(raw))
        .filter(|id| matches!(id,Identifier::Pmid(key) if !key.starts_with('0')))
}
impl Exact {
    pub(crate) fn new(input: &[String], doi: &[String]) -> Result<Self, Failure> {
        let mut pmids = Vec::new();
        for raw in input {
            let Some(Identifier::Pmid(id)) = pmid(raw) else {
                return Err(Failure::InvalidRequest);
            };
            if !pmids.contains(&id) {
                pmids.push(id)
            }
        }
        let mut dois = vec![];
        for raw in doi {
            let Some(Identifier::Doi(key)) = doi::target(raw) else {
                return Err(Failure::InvalidRequest);
            };
            if !dois.contains(&key) {
                dois.push(key)
            }
        }
        if pmids.is_empty() && dois.is_empty() {
            return Err(Failure::InvalidRequest);
        }
        Ok(Self {
            pmids,
            dois,
            spellings: DoiSpellings::new(doi),
            summary: false,
        })
    }
    pub(crate) fn probe(key: &LookupTarget, purpose: &str) -> Result<Self, Failure> {
        match key {
            LookupTarget::Direct(Identifier::Doi(key)) => Self::new(&[], std::slice::from_ref(key)),
            LookupTarget::Direct(Identifier::Pmid(key)) => {
                let mut query = Self::new(std::slice::from_ref(key), &[])?;
                query.summary = purpose == "summary";
                Ok(query)
            }
            _ => Err(Failure::InvalidRequest),
        }
    }
    pub(crate) fn identities(&self) -> impl Iterator<Item = Identifier> + '_ {
        self.pmids
            .iter()
            .cloned()
            .map(Identifier::Pmid)
            .chain(self.dois.iter().cloned().map(Identifier::Doi))
    }
    pub(crate) async fn fetch_progress(
        &self,
        client: &Coordinator,
        wait: Wait,
        mut emit: impl FnMut(&Page, &Group) -> crate::Result<()>,
    ) -> crate::Result<Vec<Group>> {
        let mut groups = vec![];
        for ids in self.pmids.chunks(100) {
            let utility = if self.summary {
                Utility::Summary(ids.join(","))
            } else {
                Utility::Fetch(ids.join(","))
            };
            let result = utility.execute(client, wait.clone()).await;
            let observed_at = now();
            let records = result.and_then(|body| {
                if self.summary {
                    doi::summaries(&body, ids, observed_at).map(|rows| {
                        rows.into_iter()
                            .map(|r| (Some(r.source.record_id.clone()), Some(r)))
                            .collect()
                    })
                } else {
                    article::parse(&body, observed_at)
                }
            });
            let mut group = Group {
                provider: "pubmed".into(),
                filter: None,
                limited: false,
                relevance_paging_risk: false,
                total: None,
                retrieved: 0,
                targets: vec![],
                observed_at,
                problems: vec![],
            };
            let rows = verify_batch(records, ids, &mut group, Batch::Exact);
            emit(
                &Page {
                    group: groups.len(),
                    index: 0,
                    total: group.retrieved,
                    targets: ids.to_vec(),
                    observed_at,
                    rows,
                },
                &group,
            )?;
            groups.push(group);
        }
        for key in &self.dois {
            let mut group = Group {
                provider: "pubmed".into(),
                filter: Some(format!("\"{key}\"[aid]")),
                limited: false,
                relevance_paging_risk: false,
                total: None,
                retrieved: 0,
                targets: vec![],
                observed_at: 0,
                problems: vec![],
            };
            let result = doi::confirm(key, client, wait.clone(), &mut group).await;
            group.observed_at = now();
            let mut rows = vec![];
            let status = match result {
                Ok(Some(e)) => {
                    rows.push(self.spellings.attach(Row {
                        work_id: None,
                        problem: None,
                        doi: e.doi.clone(),
                        evidence: Some(e),
                    }));
                    LookupStatus::Matched
                }
                Ok(None) => LookupStatus::Empty,
                Err(problem) => {
                    group.problems.push(problem);
                    if problem == Problem::Transport(Failure::Cancelled) {
                        LookupStatus::Cancelled
                    } else {
                        LookupStatus::Failed
                    }
                }
            };
            group.targets.push(Target {
                key: TargetKey::Doi(key.clone()),
                status,
                location_matches: vec![],
            });
            emit(
                &Page {
                    group: groups.len(),
                    index: 0,
                    total: group.retrieved,
                    targets: vec![key.clone()],
                    observed_at: group.observed_at,
                    rows,
                },
                &group,
            )?;
            groups.push(group);
        }
        Ok(groups)
    }
}

enum Batch<'a> {
    Exact,
    Keyword(&'a [String]),
    Relations,
}

fn verify_batch(
    records: Result<Vec<article::ArticleRow>, Problem>,
    ids: &[String],
    group: &mut Group,
    batch: Batch<'_>,
) -> Vec<Row> {
    let mut rows = vec![];
    let mut verified = std::collections::HashMap::new();
    let failure = records.as_ref().err().copied();
    match records {
        Ok(records) => {
            group.retrieved += match batch {
                Batch::Keyword(_) => ids.len() as u64,
                Batch::Exact => records.len() as u64,
                Batch::Relations => 0,
            };
            for (key, evidence) in records {
                let Some(key) = key.filter(|k| ids.contains(k)) else {
                    group.problems.push(Problem::UnexpectedPmid);
                    continue;
                };
                match verified.entry(key) {
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(evidence.ok_or(Problem::InvalidResponse));
                    }
                    std::collections::hash_map::Entry::Occupied(mut slot) => {
                        let _ = slot.insert(Err(Problem::Duplicate));
                    }
                }
            }
        }
        Err(error) => group.problems.push(error),
    }
    // Resolve the entire batch before the first potential Library write.
    let mut owner = std::collections::HashMap::new();
    let mut disputed = std::collections::HashSet::new();
    for (pmid, row) in &verified {
        if let Ok(e) = row {
            for alias in e.doi.iter().chain(&e.discovery.pmcid) {
                if let Some(other) = owner.insert(alias, pmid) {
                    disputed.insert(other.clone());
                    disputed.insert(pmid.clone());
                }
            }
        }
    }
    for pmid in disputed {
        verified.insert(pmid, Err(Problem::ConflictingArticleIds));
    }
    for id in ids {
        let row = verified
            .remove(id)
            .unwrap_or(Err(failure.unwrap_or(Problem::MissingPmid)))
            .and_then(|e| {
                if let Batch::Keyword(scope) = batch
                    && (e.publication_type != Some(PublicationType::Journal)
                        || !e.issns.iter().any(|s| scope.contains(s)))
                {
                    return Err(Problem::OutOfScope);
                }
                Ok(e)
            });
        if !matches!(batch, Batch::Exact)
            && let Err(problem) = &row
        {
            rows.push(Row {
                work_id: None,
                doi: None,
                evidence: None,
                problem: Some(*problem),
            });
        }
        let status = match row {
            Ok(evidence) => {
                rows.push(Row {
                    work_id: None,
                    problem: None,
                    doi: evidence.doi.clone(),
                    evidence: Some(evidence),
                });
                LookupStatus::Matched
            }
            Err(Problem::Transport(Failure::Cancelled)) => LookupStatus::Cancelled,
            Err(problem) => {
                if !group.problems.contains(&problem) {
                    group.problems.push(problem)
                }
                LookupStatus::Failed
            }
        };
        if !matches!(batch, Batch::Relations) {
            group.targets.push(Target {
                key: TargetKey::Pmid(id.clone()),
                status,
                location_matches: vec![],
            });
        }
    }
    rows
}

fn document<'a>(body: &'a [u8], name: &'static str) -> Result<roxmltree::Document<'a>, Problem> {
    use roxmltree::{Document, Node};
    let xml = std::str::from_utf8(body).map_err(|_| Problem::InvalidResponse)?;
    let doc = Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(|_| Problem::InvalidResponse)?;
    let root = doc.root_element();
    if !root.has_tag_name(name) {
        return Err(Problem::InvalidResponse);
    }
    for node in root.descendants().filter(Node::is_element) {
        match node.tag_name().name().to_ascii_lowercase().as_str() {
            "error" | "errorlist" => return Err(Problem::EntrezError),
            "warning" | "warninglist" => return Err(Problem::EntrezWarning),
            _ => (),
        }
    }
    Ok(doc)
}
