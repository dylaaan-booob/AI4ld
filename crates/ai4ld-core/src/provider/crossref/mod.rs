//! Crossref exact DOI queries.
use super::{Coordinator, Failure, Request, Wait};
use crate::library::{Identifier, LookupStatus, Observation, normalize_doi};

use serde_json::Value;
use std::{collections::HashSet, time::SystemTime};

mod mapping;
#[cfg(test)]
mod tests;

pub use super::pages::*;

pub struct Exact {
    spellings: DoiSpellings,
    targets: Vec<String>,
    reverse: bool,
}

fn doi(value: &str) -> Option<String> {
    let Identifier::Doi(value) = normalize_doi(value)? else {
        return None;
    };
    Some(value)
}

impl Exact {
    pub fn new(input: &[String]) -> Result<Self, Failure> {
        let mut seen = HashSet::new();
        let mut targets = vec![];
        for value in input {
            let key = doi(value).ok_or(Failure::InvalidRequest)?;
            if seen.insert(key.clone()) {
                targets.push(key);
            }
        }
        if targets.is_empty() {
            return Err(Failure::InvalidRequest);
        }
        Ok(Self {
            targets,
            spellings: DoiSpellings::new(input),
            reverse: false,
        })
    }

    fn reverse(target: &str) -> Self {
        Self {
            targets: vec![target.to_owned()],
            reverse: true,
            spellings: Default::default(),
        }
    }

    // Bound individual requests, never the total number of targets. Leave room
    // for the cursor and mailto on common 8 KiB request lines.
    pub fn groups(&self) -> impl Iterator<Item = &[String]> {
        let mut remaining = self.targets.as_slice();
        std::iter::from_fn(move || {
            if remaining.is_empty() {
                return None;
            }
            let mut count = 0;
            let mut bytes = 0;
            for target in remaining.iter().take(100) {
                if target.contains([',', '\\', '"']) {
                    break;
                }
                let mut url = reqwest::Url::parse("https://api.crossref.org/works").unwrap();
                url.query_pairs_mut().append_pair("doi", target);
                bytes += url.query().unwrap().len() + 5; // encoded colon and comma instead of '='
                if bytes > 6000 {
                    break;
                }
                count += 1;
            }
            let (group, tail) = remaining.split_at(count.max(1));
            remaining = tail;
            Some(group)
        })
    }

    pub async fn fetch(
        &self,
        client: &Coordinator,
        wait: Wait,
        mut emit: impl FnMut(&Page) -> crate::Result<()>,
    ) -> crate::Result<Vec<Group>> {
        self.fetch_progress(client, wait, |page, _| emit(page))
            .await
    }

    pub(crate) async fn fetch_progress(
        &self,
        client: &Coordinator,
        wait: Wait,
        mut emit: impl FnMut(&Page, &Group) -> crate::Result<()>,
    ) -> crate::Result<Vec<Group>> {
        let mut groups = vec![];
        for (group, targets) in self.groups().enumerate() {
            let mut result = Group {
                limited: false,
                relevance_paging_risk: false,
                filter: None,
                provider: "crossref".into(),
                problems: vec![],
                observed_at: 0,
                total: None,
                retrieved: 0,
                targets: targets
                    .iter()
                    .map(|doi| Target {
                        key: TargetKey::Doi(doi.clone()),
                        status: LookupStatus::Partial,
                        location_matches: vec![],
                    })
                    .collect(),
            };
            let mut seen = HashSet::new();
            let canonical = doi(&targets[0]).expect("validated DOI");
            let single = !self.reverse && targets.len() == 1;
            let mut cursor = "*".to_owned();
            let mut index = 0;
            let mut cursors = HashSet::from([cursor.clone()]);
            loop {
                let request = if self.reverse {
                    // A Paper has at most one formal DOI. Never split a DOI
                    // containing a native filter delimiter into other filters.
                    if targets[0].contains([',', '\\', '"']) {
                        result
                            .problems
                            .push(Problem::Transport(Failure::InvalidRequest));
                        break;
                    }
                    Request::CrossrefWorks(vec![
                        (
                            "filter".into(),
                            format!(
                                "relation.type:is-preprint-of,relation.object:{}",
                                targets[0]
                            ),
                        ),
                        ("rows".into(), "100".into()),
                        ("cursor".into(), cursor.clone()),
                    ])
                } else if single {
                    Request::CrossrefDoi(targets[0].clone())
                } else {
                    Request::CrossrefWorks(vec![
                        (
                            "filter".into(),
                            targets
                                .iter()
                                .map(|t| format!("doi:{t}"))
                                .collect::<Vec<_>>()
                                .join(","),
                        ),
                        ("rows".into(), targets.len().to_string()),
                        ("cursor".into(), cursor.clone()),
                    ])
                };
                let response = client.execute(request, wait.clone()).await;
                result.observed_at = SystemTime::UNIX_EPOCH
                    .elapsed()
                    .unwrap_or_default()
                    .as_millis() as u64;
                let (items, total, next) = match response
                    .map_err(Problem::Transport)
                    .and_then(|r| parse(r, single))
                {
                    Ok(parsed) => parsed,
                    Err(problem) => {
                        result.problems.push(problem);
                        break;
                    }
                };
                if *result.total.get_or_insert(total) != total {
                    result.problems.push(Problem::TotalChanged);
                    break;
                }
                result.retrieved += items.len() as u64;
                if result.retrieved > total {
                    result.problems.push(Problem::TotalExceeded);
                    break;
                }
                if items.is_empty() && result.retrieved < total {
                    result.problems.push(Problem::NoProgress);
                    break;
                }
                let before = seen.len();
                let rows: Vec<_> = items
                    .iter()
                    .map(|item| {
                        if self.reverse {
                            result.verify_reverse(item, &canonical, &mut seen)
                        } else {
                            self.spellings.attach(result.verify(item))
                        }
                    })
                    .collect();
                let progress = seen.len() > before || rows.iter().any(|r| r.evidence.is_some());
                emit(
                    &Page {
                        group,
                        index,
                        total,
                        observed_at: result.observed_at,
                        targets: targets.to_vec(),
                        rows,
                    },
                    &result,
                )?;
                if result.retrieved == total {
                    break;
                }
                if wait.cancel.is_cancelled() {
                    result.problems.push(Problem::Transport(Failure::Cancelled));
                    break;
                }
                let Some(next) =
                    next.filter(|c| progress && !c.trim().is_empty() && cursors.insert(c.clone()))
                else {
                    result.problems.push(Problem::NoProgress);
                    break;
                };
                cursor = next;
                index += 1;
            }
            for t in &mut result.targets {
                if t.status != LookupStatus::Matched
                    || (self.reverse && !result.problems.is_empty())
                {
                    t.status = if result.problems.is_empty() {
                        LookupStatus::Empty
                    } else if result
                        .problems
                        .contains(&Problem::Transport(Failure::Cancelled))
                    {
                        LookupStatus::Cancelled
                    } else if result.total.is_some() {
                        LookupStatus::Partial
                    } else {
                        LookupStatus::Failed
                    };
                }
            }
            groups.push(result);
        }
        Ok(groups)
    }
}

/// Each spelling has its own pagination. Only the combined probe establishes coverage.
pub(crate) async fn reverse(
    key: &str,
    originals: impl Iterator<Item = &String>,
    client: &Coordinator,
    wait: Wait,
    mut emit: impl FnMut(&Page) -> crate::Result<()>,
) -> crate::Result<Vec<Group>> {
    let mut spellings = vec![];
    for spelling in originals
        .filter_map(|s| crate::library::doi_spelling(s))
        .filter(|s| doi(s).as_deref() == Some(key))
        .map(str::to_owned)
        .chain([key.to_uppercase(), key.to_lowercase()])
    {
        if !spellings.contains(&spelling) {
            spellings.push(spelling);
        }
    }
    let mut combined: Option<Group> = None;
    for spelling in spellings {
        let mut part = Exact::reverse(&spelling)
            .fetch(client, wait.clone(), &mut emit)
            .await?
            .remove(0);
        let cancelled = part.targets[0].status == LookupStatus::Cancelled;
        if let Some(all) = &mut combined {
            all.observed_at = part.observed_at;
            all.total = None;
            all.retrieved += part.retrieved;
            all.problems.append(&mut part.problems);
            let status = &mut all.targets[0].status;
            *status = match (*status, part.targets[0].status) {
                (_, LookupStatus::Cancelled) => LookupStatus::Cancelled,
                (LookupStatus::Failed, LookupStatus::Failed) => LookupStatus::Failed,
                _ if !all.problems.is_empty() => LookupStatus::Partial,
                (LookupStatus::Empty, LookupStatus::Empty) => LookupStatus::Empty,
                _ => LookupStatus::Matched,
            };
        } else {
            part.targets[0].key = TargetKey::Doi(key.into());
            combined = Some(part);
        }
        if cancelled {
            break;
        }
    }
    Ok(vec![combined.expect("at least one spelling")])
}

fn parse(
    response: super::Response,
    single: bool,
) -> Result<(Vec<Value>, u64, Option<String>), Problem> {
    use Problem::InvalidResponse;
    if single && response.status == 404 && response.body.as_ref() == b"Resource not found." {
        return Ok((vec![], 0, None));
    }
    if response.status != 200 {
        return Err(Problem::Transport(Failure::Http(response.status)));
    }
    let mut body = serde_json::from_slice::<Value>(&response.body).map_err(|_| InvalidResponse)?;
    if body["status"] != "ok"
        || body["message-type"] != if single { "work" } else { "work-list" }
        || !body["message"].is_object()
    {
        return Err(InvalidResponse);
    }
    let message = &mut body["message"];
    if single {
        return Ok((vec![message.take()], 1, None));
    }
    let total = message["total-results"].as_u64().ok_or(InvalidResponse)?;
    let Value::Array(rows) = message["items"].take() else {
        return Err(InvalidResponse);
    };
    Ok((
        rows,
        total,
        message["next-cursor"].as_str().map(str::to_owned),
    ))
}

impl Group {
    fn verify_reverse(&mut self, item: &Value, target: &str, seen: &mut HashSet<String>) -> Row {
        let identity = item["DOI"].as_str().and_then(doi);
        let mut row = Row {
            work_id: None,
            doi: identity.clone(),
            problem: None,
            evidence: None,
        };
        let problem = match identity {
            None => Problem::MissingDoi,
            Some(key) if !seen.insert(key.clone()) => Problem::Duplicate,
            Some(key) => {
                let mut record = mapping::work(
                    item,
                    Observation {
                        provider: "crossref".into(),
                        record_id: key,
                        observed_at: self.observed_at,
                    },
                );
                record.lookups.clear();
                if record.publication_type == Some(crate::library::PublicationType::Preprint)
                    && record.published_dois.iter().any(|id| id == target)
                {
                    self.targets[0].status = LookupStatus::Matched;
                    row.evidence = Some(record);
                    return row;
                }
                Problem::UnexpectedDoi
            }
        };
        if !self.problems.contains(&problem) {
            self.problems.push(problem);
        }
        row.problem = Some(problem);
        row
    }

    fn verify(&mut self, item: &Value) -> Row {
        let identity = item["DOI"].as_str().and_then(doi);
        let mut evidence = None;
        let problem = match identity.as_ref() {
            None => Some(Problem::MissingDoi),
            Some(key) => match self
                .targets
                .iter_mut()
                .find(|t| matches!(&t.key,TargetKey::Doi(doi) if key==doi))
            {
                None => Some(Problem::UnexpectedDoi),
                Some(t) if t.status == LookupStatus::Matched => Some(Problem::Duplicate),
                Some(t) => {
                    t.status = LookupStatus::Matched;
                    let source = Observation {
                        provider: "crossref".into(),
                        record_id: key.clone(),
                        observed_at: self.observed_at,
                    };
                    evidence = Some(mapping::work(item, source));
                    None
                }
            },
        };
        if let Some(p) = problem
            && !self.problems.contains(&p)
        {
            self.problems.push(p);
        }
        Row {
            work_id: None,
            doi: identity,
            evidence,
            problem,
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) mod revisions;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn revision_sample(app: &std::path::Path, session: uuid::Uuid, later: bool) -> uuid::Uuid {
    let work = if later {
        revisions::late()
    } else {
        revisions::early()
    };
    let query = crate::library::search::Query::CrossrefExact {
        doi: vec![work["DOI"].as_str().unwrap().to_string()],
    };
    let body = serde_json::json!({"status":"ok","message-type":"work","message":work});
    let done =
        super::delayed_sample(app, session, query, body.to_string().as_bytes(), || {}).unwrap();
    assert_eq!(done.valid, 1);
    done.search_id
}

/// The same DOI and response checks as a single-work search. Only the
/// first value can be saved. Expiring links belong to this request.
pub(crate) fn pdf_observation(
    reply: super::Response,
    target: &str,
) -> Option<(crate::library::Discovery, Vec<crate::library::Location>)> {
    let (rows, _, _) = parse(reply, true).ok()?;
    let item = rows.first()?;
    if doi(item["DOI"].as_str()?)? != target
        || matches!(item["type"].as_str(),Some(kind) if !matches!(kind,"journal-article"|"proceedings-article"))
    {
        return None;
    }
    let mut temporary = vec![];
    let facts = mapping::pdf_observation(item, target, &mut temporary);
    Some((facts, temporary))
}
