use super::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Citation {
    Cites,
    RawReferences,
    ReferencedWorks,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Endpoints {
    pub seed_work_id: String,
    pub seed_doi: Option<String>,
    pub work_id: Option<String>,
    pub doi: Option<String>,
    pub raw_reference_string: Option<String>,
    pub raw_doi: Option<String>,
}

pub(crate) struct Relations {
    seed: TargetKey,
    direction: Option<Citation>,
    limit: Option<u64>,
}

impl Relations {
    pub(crate) fn new(
        seed: &TargetKey,
        direction: Option<Citation>,
        limit: Option<u64>,
    ) -> Result<Self, Failure> {
        if limit == Some(0) {
            return Err(Failure::InvalidRequest);
        }
        let seed = match seed {
            TargetKey::Pmid(_)
            | TargetKey::EuropePmc(_)
            | TargetKey::Pmlr(_)
            | TargetKey::Arxiv(_) => None,
            TargetKey::Doi(s) => doi(s).map(TargetKey::Doi),
            TargetKey::WorkId(s) => work_id(s).map(TargetKey::WorkId),
        }
        .ok_or(Failure::InvalidRequest)?;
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
        let target = match &self.seed {
            TargetKey::Pmid(_)
            | TargetKey::EuropePmc(_)
            | TargetKey::Pmlr(_)
            | TargetKey::Arxiv(_) => unreachable!(),
            TargetKey::WorkId(id) => id.to_owned(),
            TargetKey::Doi(d) => format!("doi:{d}"),
        };
        let response = client
            .execute(Request::OpenAlexWork(target), wait.clone())
            .await;
        let seed = response
            .map_err(Problem::Transport)
            .and_then(|r| parse(r, true))
            .and_then(|works| {
                let work = works.items.into_iter().next().unwrap();
                let id = work["id"]
                    .as_str()
                    .and_then(work_id)
                    .ok_or(Problem::MissingWork)?;
                let top = work["doi"].as_str().and_then(doi);
                match &self.seed {
                    TargetKey::WorkId(w) if *w != id => Err(Problem::UnexpectedWork),
                    TargetKey::Doi(d) if top.as_ref() != Some(d) => {
                        let evidence = mapping::work(&work, &id, 0, None);
                        let index = evidence
                            .preprint_position(d)
                            .ok_or(Problem::UnexpectedDoi)?;
                        Ok((id, top, work, Some(index)))
                    }
                    _ => Ok((id, top, work, None)),
                }
            });
        let (id, top, work, seed_position) = match seed {
            Ok(s) => s,
            Err(problem) => return Ok(vec![empty_group(Some(problem))]),
        };
        let seed_target = || Target {
            key: TargetKey::WorkId(id.clone()),
            status: LookupStatus::Matched,
            location_matches: seed_position
                .map(|index| LocationMatch {
                    work_id: id.clone(),
                    index,
                })
                .into_iter()
                .collect(),
        };
        let verified_group = |problem| {
            let mut group = empty_group(problem);
            group.targets.push(seed_target());
            group
        };
        match self.direction {
            Some(Citation::ReferencedWorks) | None => {
                let (basis, direction) = if self.direction.is_some() {
                    ("referenced_works", "outgoing")
                } else {
                    ("related_works", "related")
                };
                let Some(items) = work[basis].as_array() else {
                    return Ok(vec![verified_group(Some(Problem::InvalidResponse))]);
                };
                let total = items.len() as u64;
                let mut group = verified_group(None);
                group.total = Some(total);
                group.retrieved = self.limit.unwrap_or(total).min(total);
                group.limited = group.retrieved < total;
                if self.direction.is_some()
                    && (work["referenced_works_count"]
                        .as_u64()
                        .is_some_and(|n| n != total)
                        || total >= 5000)
                {
                    group.problems.push(Problem::PossiblyTruncated);
                }
                let mut relations: Vec<_> = items
                    .iter()
                    .take(group.retrieved as usize)
                    .enumerate()
                    .map(|(i, entry)| {
                        let work_id = entry.as_str().and_then(work_id);
                        if work_id.is_none() && !group.problems.contains(&Problem::MissingWork) {
                            group.problems.push(Problem::MissingWork);
                        }
                        (
                            Relation {
                                group: 0,
                                page: 0,
                                index: i as u64,
                                direction: direction.into(),
                                basis: basis.into(),
                                problem: Some(if work_id.is_some() {
                                    Problem::UnresolvedWork
                                } else {
                                    Problem::MissingWork
                                }),
                                result_id: None,
                                native: RelationEvidence::OpenAlex(Endpoints {
                                    seed_work_id: id.clone(),
                                    seed_doi: top.clone(),
                                    work_id,
                                    doi: None,
                                    raw_reference_string: None,
                                    raw_doi: None,
                                }),
                            },
                            None,
                        )
                    })
                    .collect();
                let mut page = Page {
                    group: 0,
                    index: 0,
                    total,
                    targets: vec![],
                    observed_at: group.observed_at,
                    rows: vec![],
                };
                // Publish every slot first. Resolution can be interrupted or fail independently.
                emit(&page, &group, &mut relations)?;
                for (index, batch) in relations.chunks_mut(100).enumerate() {
                    let ids: Vec<_> = batch
                        .iter()
                        .filter_map(|(r, _)| match &r.native {
                            RelationEvidence::OpenAlex(e) => e.work_id.clone(),
                            _ => None,
                        })
                        .collect();
                    if ids.is_empty() {
                        continue;
                    }
                    let exact = Exact::new(&ids, &[]).unwrap();
                    let mut resolved = std::collections::HashMap::new();
                    let outcomes = exact
                        .fetch_progress(client, wait.clone(), |result, _| {
                            for row in &result.rows {
                                if let Some(id) = &row.work_id
                                    && row.evidence.is_some()
                                {
                                    resolved.insert(id.clone(), row.clone());
                                }
                            }
                            Ok(())
                        })
                        .await?;
                    let mut missing = std::collections::HashMap::new();
                    for outcome in outcomes {
                        for p in &outcome.problems {
                            if !group.problems.contains(p) {
                                group.problems.push(*p);
                            }
                        }
                        for target in outcome.targets {
                            if let TargetKey::WorkId(w) = &target.key
                                && !resolved.contains_key(w)
                            {
                                missing.insert(
                                    w.clone(),
                                    outcome
                                        .problems
                                        .first()
                                        .copied()
                                        .unwrap_or(Problem::UnresolvedWork),
                                );
                            }
                            group.targets.push(target);
                        }
                    }
                    page.index = index;
                    let mut linked = Vec::new();
                    for (relation, _) in batch {
                        let RelationEvidence::OpenAlex(endpoint) = &mut relation.native else {
                            continue;
                        };
                        let Some(w) = &endpoint.work_id else {
                            continue;
                        };
                        let row = resolved.get(w);
                        if let Some(row) = row {
                            endpoint.doi = row.doi.clone();
                            relation.problem = row.problem;
                        } else {
                            relation.problem = missing.get(w).copied();
                            if missing.get(w) == Some(&Problem::UnresolvedWork)
                                && !group.problems.contains(&Problem::UnresolvedWork)
                            {
                                group.problems.push(Problem::UnresolvedWork);
                            }
                        }
                        linked.push((relation.clone(), row));
                    }
                    emit(&page, &group, &mut linked)?;
                }
                Ok(vec![group])
            }
            Some(Citation::RawReferences) => {
                let response = client
                    .execute(Request::OpenAlexReferences(id.clone()), wait)
                    .await;
                let items = response
                    .map_err(Problem::Transport)
                    .and_then(|r| parse(r, true))
                    .and_then(|mut raw| match raw.items[0]["references"].take() {
                        Value::Array(entries) => Ok(entries),
                        _ => Err(Problem::InvalidResponse),
                    });
                let items = match items {
                    Ok(items) => items,
                    Err(p) => return Ok(vec![verified_group(Some(p))]),
                };
                let total = items.len() as u64;
                let mut group = verified_group(None);
                group.total = Some(total);
                group.retrieved = self.limit.unwrap_or(total).min(total);
                group.limited = group.retrieved < total;
                let mut relations: Vec<_> = items
                    .into_iter()
                    .take(group.retrieved as usize)
                    .enumerate()
                    .map(|(i, entry)| {
                        let work_id = entry["work_id"].as_str().and_then(work_id);
                        let problem = if !entry.is_object()
                            || (!entry["work_id"].is_null() && work_id.is_none())
                        {
                            if !group.problems.contains(&Problem::InvalidResponse) {
                                group.problems.push(Problem::InvalidResponse);
                            }
                            Some(Problem::InvalidResponse)
                        } else {
                            work_id.is_none().then_some(Problem::MissingWork)
                        };
                        (
                            Relation {
                                group: 0,
                                page: 0,
                                index: i as u64,
                                direction: "outgoing".into(),
                                basis: "raw_references".into(),
                                problem,
                                result_id: None,
                                native: RelationEvidence::OpenAlex(Endpoints {
                                    seed_work_id: id.clone(),
                                    seed_doi: top.clone(),
                                    work_id,
                                    doi: None,
                                    raw_reference_string: entry["raw_reference_string"]
                                        .as_str()
                                        .map(str::to_owned),
                                    raw_doi: entry["raw_doi"].as_str().map(str::to_owned),
                                }),
                            },
                            None,
                        )
                    })
                    .collect();
                emit(
                    &Page {
                        group: 0,
                        index: 0,
                        total,
                        targets: vec![],
                        observed_at: group.observed_at,
                        rows: vec![],
                    },
                    &group,
                    &mut relations,
                )?;
                Ok(vec![group])
            }
            Some(Citation::Cites) => {
                let params = vec![
                    ("filter".into(), format!("cites:{id}")),
                    ("corpus".into(), "core".into()),
                ];
                let mut group = cursor::fetch(
                    client,
                    wait,
                    params,
                    0,
                    self.limit,
                    |item, work, at| {
                        let evidence = mapping::work(item, work, at, None);
                        Row {
                            work_id: Some(work.into()),
                            doi: evidence.doi.clone(),
                            problem: evidence
                                .lookups
                                .is_empty()
                                .then_some(Problem::IncompleteWork),
                            evidence: Some(evidence),
                        }
                    },
                    |page, group| {
                        let offset = group.retrieved - page.rows.len() as u64;
                        let mut relations: Vec<_> = page
                            .rows
                            .iter()
                            .enumerate()
                            .map(|(i, row)| {
                                (
                                    Relation {
                                        group: page.group,
                                        page: page.index,
                                        index: offset + i as u64,
                                        direction: "incoming".into(),
                                        basis: "cites".into(),
                                        problem: row.problem,
                                        result_id: None,
                                        native: RelationEvidence::OpenAlex(Endpoints {
                                            seed_work_id: id.clone(),
                                            seed_doi: top.clone(),
                                            work_id: row.work_id.clone(),
                                            doi: row.doi.clone(),
                                            raw_reference_string: None,
                                            raw_doi: None,
                                        }),
                                    },
                                    Some(row),
                                )
                            })
                            .collect();
                        emit(page, group, &mut relations)
                    },
                )
                .await?;
                group.targets.push(seed_target());
                Ok(vec![group])
            }
        }
    }
}

fn empty_group(problem: Option<Problem>) -> Group {
    Group {
        provider: "openalex".into(),
        problems: problem.into_iter().collect(),
        observed_at: SystemTime::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_millis() as u64,
        total: None,
        retrieved: 0,
        limited: false,
        filter: None,
        relevance_paging_risk: false,
        targets: vec![],
    }
}
