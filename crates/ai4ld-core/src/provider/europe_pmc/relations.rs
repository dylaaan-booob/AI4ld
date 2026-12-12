use super::*;
use crate::provider::{
    opencitations::Direction,
    pages::{EmitRelations, Relation, RelationEvidence},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Citation {
    pub seed: String,
    pub page_number: usize,
    pub page_size: u64,
    pub raw: Value,
    pub verification_results: Vec<uuid::Uuid>,
    pub target: Option<TargetKey>,
}

pub(crate) struct Relations {
    seed: String,
    direction: Direction,
    limit: Option<u64>,
}

impl Relations {
    pub(crate) fn new(
        seed: &TargetKey,
        direction: Direction,
        limit: Option<u64>,
    ) -> Result<Self, Failure> {
        let seed = match seed {
            TargetKey::EuropePmc(k) => normalize_europe_pmc(k),
            TargetKey::Pmid(id) => normalize_pmid(id).and_then(|key| match key {
                Identifier::Pmid(s) => Some(Identifier::EuropePmc(format!("MED:{s}"))),
                _ => None,
            }),
            _ => None,
        };
        let Some(Identifier::EuropePmc(seed)) = seed else {
            return Err(Failure::InvalidRequest);
        };
        if !valid_key(&seed) || limit == Some(0) {
            return Err(Failure::InvalidRequest);
        }
        Ok(Self {
            seed,
            direction,
            limit,
        })
    }

    pub(crate) async fn fetch(
        &self,
        client: &Coordinator,
        wait: Wait,
        emit: &mut EmitRelations<'_>,
    ) -> crate::Result<Vec<Group>> {
        let mut group = Group {
            provider: "europe_pmc".into(),
            problems: vec![],
            limited: false,
            relevance_paging_risk: false,
            filter: None,
            observed_at: 0,
            retrieved: 0,
            total: None,
            targets: vec![],
        };
        let size = self.limit.unwrap_or(100).min(100);
        let mut result_page = 0;
        for page_number in 1.. {
            let response = client
                .execute(
                    Request::EuropePmcRelations {
                        key: self.seed.clone(),
                        direction: self.direction,
                        page: page_number,
                        size,
                    },
                    wait.clone(),
                )
                .await;
            group.observed_at = SystemTime::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_millis() as u64;
            let (total, rows) = match response
                .map_err(Problem::Transport)
                .and_then(|r| self.read(r, page_number, size))
            {
                Ok(value) => value,
                Err(p) => {
                    group.problems.push(p);
                    return Ok(vec![group]);
                }
            };
            if group.total.is_some_and(|old| old != total) {
                group.total = None;
                group.problems.push(Problem::TotalChanged);
                break;
            }
            group.total = Some(total);
            let n = rows.len() as u64;
            if n > total - group.retrieved {
                group.problems.push(Problem::TotalExceeded);
                break;
            }
            let take = self.limit.unwrap_or(total) - group.retrieved;
            group.retrieved += n;
            group.limited = self
                .limit
                .is_some_and(|limit| limit < total && group.retrieved >= limit);
            if n == 0 {
                if group.retrieved < total {
                    group.problems.push(Problem::NoProgress);
                }
                break;
            }
            let mut facts: Vec<_> = rows
                .into_iter()
                .take(take as usize)
                .enumerate()
                .map(|(i, raw)| {
                    let target = match record_key(&raw).filter(|_| raw["match"] != "N") {
                        Some(k) => (k != self.seed).then_some(TargetKey::EuropePmc(k)),
                        None => record_doi(&raw).map(TargetKey::Doi),
                    };
                    let problem = if target.is_none() {
                        note(&mut group, Problem::MissingEndpoint);
                        Problem::MissingEndpoint
                    } else {
                        Problem::UnresolvedWork
                    };
                    (
                        Relation {
                            group: 0,
                            page: page_number - 1,
                            index: i as u64,
                            basis: self.direction.operation().into(),
                            direction: match self.direction {
                                Direction::References => "outgoing",
                                Direction::Citations => "incoming",
                            }
                            .into(),
                            problem: Some(problem),
                            result_id: None,
                            native: RelationEvidence::EuropePmc(Citation {
                                seed: self.seed.clone(),
                                page_number,
                                page_size: size,
                                raw,
                                target,
                                verification_results: vec![],
                            }),
                        },
                        None,
                    )
                })
                .collect();
            let mut page = Page {
                group: 0,
                index: page_number - 1,
                total,
                targets: vec![],
                observed_at: group.observed_at,
                rows: vec![],
            };
            emit(&page, &group, &mut facts)?;
            // Keep each OR query within the default 25-record core page.
            for batch in facts.chunks(25) {
                let mut keys = Vec::new();
                for (fact, _) in batch {
                    if let Some(TargetKey::EuropePmc(k)) = target(fact)
                        && !keys.contains(k)
                    {
                        keys.push(k.clone());
                    }
                }
                let rows = if keys.is_empty() {
                    Ok(HashMap::new())
                } else {
                    lookup_keys(client, wait.clone(), &keys).await
                };
                for (fact, _) in batch {
                    let Some(key) = target(fact) else { continue };
                    let mut fact = fact.clone();
                    match key {
                        TargetKey::EuropePmc(k) => {
                            let row = match rows.as_ref().map_err(|e| *e).and_then(|map| {
                                map.get(k)
                                    .ok_or(Problem::UnresolvedWork)?
                                    .as_ref()
                                    .map_err(|e| *e)
                            }) {
                                Ok(row) => {
                                    fact.problem = None;
                                    Some(row)
                                }
                                Err(problem) => {
                                    note(&mut group, problem);
                                    fact.problem = Some(problem);
                                    None
                                }
                            };
                            page.index = result_page;
                            result_page += 1;
                            emit(&page, &group, &mut [(fact, row)])?;
                        }
                        TargetKey::Doi(doi) => {
                            let exact = Exact::by_doi(std::slice::from_ref(doi)).unwrap();
                            let outcomes = exact
                                .fetch_progress(client, wait.clone(), |core, _| {
                                    for row in &core.rows {
                                        page.index = result_page;
                                        result_page += 1;
                                        fact.problem = row.problem;
                                        let mut linked = [(fact.clone(), Some(row))];
                                        emit(&page, &group, &mut linked)?;
                                        [(fact, _)] = linked;
                                    }
                                    Ok(())
                                })
                                .await?;
                            let outcome = &outcomes[0];
                            if outcome.targets[0].status != LookupStatus::Matched {
                                let problem = outcome
                                    .problems
                                    .first()
                                    .copied()
                                    .unwrap_or(Problem::UnresolvedWork);
                                for &issue in &outcome.problems {
                                    note(&mut group, issue);
                                }
                                note(&mut group, problem);
                                fact.problem = Some(problem);
                                emit(&page, &group, &mut [(fact, None)])?;
                            }
                        }
                        _ => unreachable!(),
                    }
                }
            }
            if group.retrieved == total || group.limited {
                break;
            }
            if n < size {
                group.problems.push(Problem::NoProgress);
                break;
            }
        }
        Ok(vec![group])
    }

    fn read(
        &self,
        response: crate::provider::Response,
        page: usize,
        size: u64,
    ) -> Result<(u64, Vec<Value>), Problem> {
        if response.status != 200 {
            return Err(Problem::Transport(Failure::Http(response.status)));
        }
        let mut json: Value =
            serde_json::from_slice(&response.body).map_err(|_| Problem::InvalidResponse)?;
        let req = &json["request"];
        let (source, id) = self.seed.split_once(':').unwrap();
        if req["source"] != source || req["id"] != id {
            return Err(Problem::UnexpectedSeed);
        }
        // REST 6.9 echoes a one-based reference page and a zero-based citation page.
        let (container, field, offset) = match self.direction {
            Direction::References => ("referenceList", "reference", page),
            Direction::Citations => ("citationList", "citation", page - 1),
        };
        if req["offSet"] != offset
            || req["pageSize"] != size
            || ["error", "errors", "errorMessage"]
                .iter()
                .any(|k| !json[k].is_null())
        {
            return Err(Problem::InvalidResponse);
        }
        let total = json["hitCount"].as_u64().ok_or(Problem::InvalidResponse)?;
        let rows = match json[container]
            .get_mut(field)
            .map(Value::take)
            .unwrap_or_default()
        {
            Value::Array(rows) if rows.len() as u64 <= size => rows,
            Value::Null if total == 0 => vec![],
            _ => return Err(Problem::InvalidResponse),
        };
        Ok((total, rows))
    }
}

fn note(group: &mut Group, p: Problem) {
    if !group.problems.contains(&p) {
        group.problems.push(p);
    }
}

fn target(fact: &Relation) -> Option<&TargetKey> {
    let RelationEvidence::EuropePmc(c) = &fact.native else {
        return None;
    };
    c.target.as_ref()
}

async fn lookup_keys(
    client: &Coordinator,
    wait: Wait,
    keys: &[String],
) -> Result<HashMap<String, Result<Row, Problem>>, Problem> {
    let query = keys
        .iter()
        .map(|k| key_query(k))
        .collect::<Vec<_>>()
        .join(" OR ");
    let response = client
        .execute(
            Request::EuropePmcExact {
                query,
                cursor: "*".into(),
            },
            wait,
        )
        .await
        .map_err(Problem::Transport)?;
    let json = core_response(response)?;
    let rows = json["resultList"]["result"].as_array().unwrap();
    if json["hitCount"] != rows.len() {
        return Err(Problem::InvalidResponse);
    }
    let observed_at = SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_millis() as u64;
    let mut verified = HashMap::new();
    for row in rows {
        let key = record_key(row)
            .filter(|key| keys.contains(key))
            .ok_or(Problem::InvalidResponse)?;
        let value = exact_row(
            row,
            &Identifier::EuropePmc(key.clone()),
            observed_at,
            1,
            &mut HashSet::new(),
        );
        verified
            .entry(key)
            .and_modify(|v| *v = Err(Problem::Duplicate))
            .or_insert(value);
    }
    Ok(verified)
}
