//! OpenAlex Works queries. A Work is a discovery clue, not a publication identity.
mod keyword;
pub mod vocabulary;
pub(crate) use keyword::KeywordPlan;
pub use keyword::{Keyword, Scope};
pub(crate) mod cursor;
pub(crate) mod mapping;
use super::{Coordinator, Failure, Request, Wait, pages::*};
use crate::library::{Identifier, LookupStatus, normalize_doi};
use serde_json::Value;
use std::{collections::HashSet, time::SystemTime};

pub struct Exact {
    spellings: super::pages::DoiSpellings,
    single_work: bool,
    works: Vec<String>,
    dois: Vec<String>,
    candidate_source: Option<String>,
}

pub fn work_id(raw: &str) -> Option<String> {
    let text = raw.trim().to_ascii_lowercase();
    let number = text
        .strip_prefix("https://openalex.org/")
        .unwrap_or(&text)
        .strip_prefix('w')?;
    (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then(|| format!("W{number}"))
}

fn doi(raw: &str) -> Option<String> {
    let Identifier::Doi(d) = normalize_doi(raw)? else {
        return None;
    };
    Some(d)
}

pub(super) const MAX_URL: usize = 8190;

fn params(field: &str, targets: &[String], cursor: &str) -> Vec<(String, String)> {
    vec![
        ("filter".into(), format!("{field}:{}", targets.join("|"))),
        ("per_page".into(), "100".into()),
        ("cursor".into(), cursor.into()),
    ]
}

fn batches<'a>(
    field: &'a str,
    mut remaining: &'a [String],
) -> impl Iterator<Item = (&'a [String], bool)> {
    let mut url = reqwest::Url::parse("https://api.openalex.org/works").unwrap();
    url.query_pairs_mut().extend_pairs(params(field, &[], "*"));
    let base = url.as_str().len();
    std::iter::from_fn(move || {
        if remaining.is_empty() {
            return None;
        }
        let mut len = base;
        let mut count = 0;
        for key in remaining.iter().take(100) {
            if key.contains([',', '|', '+', '"', '\\']) {
                break;
            }
            url.query_pairs_mut().clear().append_pair("", key);
            len += url.query().unwrap().len() - 1 + if count > 0 { 3 } else { 0 };
            if len > MAX_URL {
                break;
            }
            count += 1;
        }
        let (targets, tail) = remaining.split_at(count.max(1));
        remaining = tail;
        Some((targets, count == 0))
    })
}

impl Exact {
    pub fn new(works: &[String], dois: &[String]) -> Result<Self, Failure> {
        if works.is_empty() && dois.is_empty() {
            return Err(Failure::InvalidRequest);
        }
        let normalize = |input: &[String], f: fn(&str) -> Option<String>| {
            let mut seen = HashSet::new();
            input
                .iter()
                .map(|s| f(s).ok_or(Failure::InvalidRequest))
                .filter(|id| id.as_ref().is_ok_and(|s| seen.insert(s.clone())) || id.is_err())
                .collect::<Result<Vec<_>, _>>()
        };
        Ok(Self {
            single_work: false,
            spellings: super::pages::DoiSpellings::new(dois),
            works: normalize(works, work_id)?,
            dois: normalize(dois, doi)?,
            candidate_source: None,
        })
    }
    pub(crate) fn for_candidate(mut self, source: Option<String>) -> Self {
        self.candidate_source = source;
        self
    }
    // The single-entity endpoint can recover truncated list fields.
    pub(crate) fn single_work(id: &str) -> Self {
        Self {
            single_work: true,
            spellings: Default::default(),
            candidate_source: None,
            works: vec![id.to_owned()],
            dois: vec![],
        }
    }

    pub fn dois(&self) -> impl Iterator<Item = &String> {
        self.dois.iter()
    }

    pub async fn fetch_progress(
        &self,
        client: &Coordinator,
        wait: Wait,
        mut emit: impl FnMut(&Page, &Group) -> crate::Result<()>,
    ) -> crate::Result<Vec<Group>> {
        let mut groups = vec![];
        for (field, values) in [("ids.openalex", &self.works), ("doi", &self.dois)] {
            for (targets, single) in batches(field, values) {
                let single = single || self.single_work;
                let mut group = Group {
                    limited: false,
                    relevance_paging_risk: false,
                    filter: None,
                    provider: "openalex".into(),
                    problems: vec![],
                    observed_at: 0,
                    total: None,
                    retrieved: 0,
                    targets: targets
                        .iter()
                        .map(|id| Target {
                            key: if field == "doi" {
                                TargetKey::Doi(id.clone())
                            } else {
                                TargetKey::WorkId(id.clone())
                            },
                            status: LookupStatus::Partial,
                            location_matches: vec![],
                        })
                        .collect(),
                };

                let mut cursors = HashSet::new();
                let mut cursor = "*".to_owned();
                let mut seen = HashSet::new();
                loop {
                    let index = cursors.len();
                    cursors.insert(cursor.clone());
                    let request = if single {
                        Request::OpenAlexWork(if field == "doi" {
                            format!("doi:{}", targets[0])
                        } else {
                            targets[0].clone()
                        })
                    } else {
                        Request::OpenAlexWorks(params(field, targets, &cursor))
                    };
                    let response = client.execute(request, wait.clone()).await;
                    let observed_at = SystemTime::UNIX_EPOCH
                        .elapsed()
                        .unwrap_or_default()
                        .as_millis() as u64;

                    group.observed_at = observed_at;
                    let batch = match response
                        .map_err(Problem::Transport)
                        .and_then(|r| parse(r, single))
                    {
                        Ok(batch) => batch,
                        Err(problem) => {
                            group.problems.push(problem);
                            break;
                        }
                    };
                    let total = batch.total;
                    let initial = seen.len();
                    let stop = if *group.total.get_or_insert(total) != total {
                        Some(Problem::TotalChanged)
                    } else if group.retrieved + batch.items.len() as u64 > total {
                        Some(Problem::TotalExceeded)
                    } else if batch.timed_out {
                        Some(Problem::TimedOut)
                    } else {
                        None
                    };
                    group.retrieved += batch.items.len() as u64;
                    if let Some(problem) = stop {
                        group.problems.push(problem)
                    }
                    let rows = batch
                        .items
                        .iter()
                        .map(|item| {
                            self.spellings.attach(verify(
                                item,
                                &mut group,
                                &mut seen,
                                self.candidate_source.as_deref(),
                            ))
                        })
                        .collect();
                    emit(
                        &Page {
                            group: groups.len(),
                            index,
                            total,
                            targets: targets.to_vec(),
                            observed_at,
                            rows,
                        },
                        &group,
                    )?;
                    if stop.is_some() || group.retrieved == total {
                        break;
                    }
                    let Some(next) = batch.next.filter(|c| {
                        seen.len() > initial && !c.trim().is_empty() && !cursors.contains(c)
                    }) else {
                        group.problems.push(Problem::NoProgress);
                        break;
                    };
                    cursor = next;
                }
                for target in &mut group.targets {
                    if target.status != LookupStatus::Matched {
                        target.status = if group
                            .problems
                            .contains(&Problem::Transport(Failure::Cancelled))
                        {
                            LookupStatus::Cancelled
                        } else if target.location_matches.is_empty()
                            && group.problems.iter().all(|p| *p == Problem::LocationOnly)
                        {
                            LookupStatus::Empty
                        } else if group.total.is_some() {
                            LookupStatus::Partial
                        } else {
                            LookupStatus::Failed
                        };
                    }
                }
                groups.push(group);
            }
        }
        Ok(groups)
    }
}

#[cfg(test)]
mod tests;

pub(crate) struct Works {
    pub items: Vec<Value>,
    pub total: u64,
    pub next: Option<String>,
    pub timed_out: bool,
}

pub(crate) fn parse(response: super::Response, single: bool) -> Result<Works, Problem> {
    if response.status != 200 {
        return Err(Problem::Transport(Failure::Http(response.status)));
    }
    let mut data: Value =
        serde_json::from_slice(&response.body).map_err(|_| Problem::InvalidResponse)?;
    if single {
        return Ok(Works {
            items: vec![data],
            total: 1,
            next: None,
            timed_out: false,
        });
    }
    let count = data["meta"]["count"]
        .as_u64()
        .ok_or(Problem::InvalidResponse)?;
    let Value::Array(rows) = data["results"].take() else {
        return Err(Problem::InvalidResponse);
    };
    Ok(Works {
        items: rows,
        total: count,
        next: data["meta"]["next_cursor"].as_str().map(str::to_owned),
        timed_out: data["meta"]["timed_out"] == true,
    })
}

fn verify(
    item: &Value,
    group: &mut Group,
    seen: &mut HashSet<String>,
    candidate_source: Option<&str>,
) -> Row {
    use crate::library::{Lookup, LookupTarget};
    let work = item["id"].as_str().and_then(work_id);
    let top = item["doi"].as_str().and_then(doi);
    let mut row = Row {
        work_id: work.clone(),
        doi: top.clone(),
        problem: None,
        evidence: None,
    };

    let invalid = |group: &mut Group, problem| {
        if !group.problems.contains(&problem) {
            group.problems.push(problem)
        }
        Row {
            work_id: work.clone(),
            problem: Some(problem),
            doi: top.clone(),
            evidence: None,
        }
    };
    let Some(work) = &work else {
        return invalid(group, Problem::MissingWork);
    };
    if !seen.insert(work.clone()) {
        return invalid(group, Problem::Duplicate);
    }
    let primary = mapping::work(item, work, group.observed_at, None);
    let mut direct = None;
    let mut linked = false;
    let mut location = None;
    let claims = item["locations"]
        .as_array()
        .into_iter()
        .flatten()
        .map(mapping::doi_claims)
        .collect::<Vec<_>>();
    for t in &mut group.targets {
        match &t.key {
            TargetKey::WorkId(w) if work == w => direct = Some(t),
            TargetKey::Doi(d) if Some(d) == top.as_ref() => direct = Some(t),
            TargetKey::Doi(d) => {
                for (index, position) in claims.iter().enumerate() {
                    if position.contains(d) {
                        // Even a disputed association rules out confirmed absence.
                        if position.len() == 1 {
                            location.get_or_insert(index);
                        }
                        t.location_matches.push(LocationMatch {
                            work_id: work.clone(),
                            index,
                        });
                        if primary.preprint_position(d).is_some() {
                            linked = true;
                        } else if !group.problems.contains(&Problem::LocationOnly) {
                            group.problems.push(Problem::LocationOnly)
                        }
                    }
                }
            }
            _ => (),
        }
    }
    let selected = if let Some(source) = candidate_source {
        item["locations"].as_array().and_then(|positions| {
            positions.iter().position(|value| {
                let p = mapping::position(value);
                p.source_id.as_deref() == Some(source)
                    && p.doi.is_some()
                    && p.version.as_deref() != Some("submittedVersion")
            })
        })
    } else if direct.is_some() || linked {
        None
    } else {
        location
    };
    if direct.is_none() && !linked && selected.is_none() {
        return invalid(group, Problem::UnexpectedWork);
    }
    let mut evidence = match selected {
        Some(i) => mapping::work(item, work, group.observed_at, Some(i)),
        None => primary,
    };
    // The preferred DOI and primary location may come from different
    // publications. A DOI lookup must never update the other publication.
    if let Some(TargetKey::Doi(target)) = direct.as_ref().map(|t| &t.key)
        && evidence.doi.as_ref() != Some(target)
    {
        let index = evidence.discovery.openalex.as_ref().and_then(|a| {
            a.positions
                .iter()
                .position(|p| p.doi.as_ref() == Some(target))
        });
        if let Some(i) = index {
            evidence = mapping::work(item, work, group.observed_at, Some(i));
        } else {
            evidence.doi = None;
            evidence.lookups.clear();
        }
    }
    if let Some(problem) = group.problems.iter().find(|p| {
        matches!(
            p,
            Problem::TimedOut | Problem::TotalExceeded | Problem::TotalChanged
        )
    }) {
        row.problem = Some(*problem);
        evidence.lookups.clear();
    } else if direct.is_some() || linked {
        let matched = |target: &mut Target, record: &mut crate::library::Evidence| {
            target.status = LookupStatus::Matched;
            if let TargetKey::Doi(doi) = &target.key {
                record.lookups.push(Lookup {
                    target: LookupTarget::Direct(Identifier::Doi(doi.clone())),
                    purpose: "exact".into(),
                    status: LookupStatus::Matched,
                });
            }
        };
        if evidence.lookups.is_empty() {
            group.problems.push(Problem::IncompleteWork);
            row.problem = Some(Problem::IncompleteWork);
        } else if let Some(target) = direct {
            matched(target, &mut evidence);
        }
        // A truncated Work still proves an explicit DOI-position match.
        for draft in &mut evidence.linked_preprints {
            for target in &mut group.targets {
                if matches!(&target.key,TargetKey::Doi(d) if draft.doi.as_ref()==Some(d)) {
                    matched(target, draft);
                }
            }
        }
    } else {
        row.problem = Some(Problem::LocationOnly);
        evidence.lookups.clear();
    }
    row.doi = evidence.doi.clone();
    row.evidence = Some(evidence);
    row
}

mod relations;
pub(crate) use relations::Relations;
pub use relations::{Citation, Endpoints};

mod sources;
pub(crate) use sources::fetch_sources;
mod aggregate;
pub(crate) use aggregate::count;
pub use aggregate::{Aggregate, RequestCount};

mod grouping;
pub(crate) use grouping::Walk;
pub use grouping::{Bucket, GroupPage, Grouping};
