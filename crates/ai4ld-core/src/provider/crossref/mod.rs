//! Crossref exact DOI queries.
use super::{Coordinator, Failure, Request, Wait};
use crate::library::{Evidence, Identifier, LookupStatus, Observation, normalize_doi};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashSet, time::SystemTime};

mod mapping;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Page {
    pub group: usize,
    pub index: usize,
    pub total: u64,
    pub targets: Vec<String>,
    pub observed_at: u64,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Row {
    pub problem: Option<Problem>,
    pub doi: Option<String>,
    pub evidence: Option<Evidence>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Group {
    pub problems: Vec<Problem>,
    pub observed_at: u64,
    pub total: Option<u64>,
    pub retrieved: u64,
    pub targets: Vec<Target>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Target {
    pub doi: String,
    pub status: LookupStatus,
}

pub struct Exact(Vec<String>);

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
        Ok(Self(targets))
    }

    // Bound individual requests, never the total number of targets. Leave room
    // for the cursor and mailto on common 8 KiB request lines.
    pub fn groups(&self) -> impl Iterator<Item = &[String]> {
        let mut remaining = self.0.as_slice();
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
                problems: vec![],
                observed_at: 0,
                total: None,
                retrieved: 0,
                targets: targets
                    .iter()
                    .map(|doi| Target {
                        doi: doi.clone(),
                        status: LookupStatus::Partial,
                    })
                    .collect(),
            };
            let mut cursor = "*".to_owned();
            let mut index = 0;
            let mut cursors = HashSet::from([cursor.clone()]);
            loop {
                let request = if targets.len() == 1 {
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
                    .and_then(|r| parse(r, targets.len() == 1))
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
                let rows: Vec<_> = items.iter().map(|item| result.verify(item)).collect();
                let progress = rows.iter().any(|r| r.evidence.is_some());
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
                if t.status != LookupStatus::Matched {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    Transport(Failure),
    InvalidResponse,
    TotalChanged,
    TotalExceeded,
    NoProgress,
    Duplicate,
    UnexpectedDoi,
    MissingDoi,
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
    fn verify(&mut self, item: &Value) -> Row {
        let identity = item["DOI"].as_str().and_then(doi);
        let mut evidence = None;
        let problem = match identity.as_ref() {
            None => Some(Problem::MissingDoi),
            Some(key) => match self.targets.iter_mut().find(|t| &t.doi == key) {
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
            doi: identity,
            evidence,
            problem,
        }
    }
}

impl Group {
    /// Proofs of absence have a query target but no returned publication.
    pub fn empty_coverage(&self) -> impl Iterator<Item = crate::library::Coverage> + '_ {
        use crate::library::{Coverage, Lookup, LookupTarget};
        self.targets
            .iter()
            .filter(|t| t.status == LookupStatus::Empty)
            .map(|t| Coverage {
                source: Observation {
                    provider: "crossref".into(),
                    record_id: t.doi.clone(),
                    observed_at: self.observed_at,
                },
                lookup: Lookup {
                    target: LookupTarget::Direct(Identifier::Doi(t.doi.clone())),
                    purpose: "exact".into(),
                    status: t.status,
                },
            })
    }
}
