use super::*;
use std::collections::HashSet;

// Show each occurrence immediately. Leave existing candidates' last confirmed
// result alone, and issue no identity or relation index entries for new ones.
pub(super) fn stage(
    db: &Connection,
    summary: &mut Summary,
    result: &mut SearchResult,
    evidence: &Evidence,
) -> rusqlite::Result<()> {
    let keys = if evidence.discovery.wos.is_some() {
        evidence.with_publication(|r| r.identifiers())
    } else {
        vec![Identifier::Doi(evidence.source.record_id.clone())]
    };
    let mut existing = None;
    for key in keys {
        existing = db.query_row(
        "SELECT current_id FROM candidate_identities JOIN candidates USING(session_id,candidate_id)
         WHERE session_id=?1 AND identity=?2",params![summary.session_id,key],|r|r.get(0)
    ).optional()?;
        if existing.is_some() {
            break;
        }
    }
    if let Some(id) = existing {
        result.candidate_id = Some(id);
    } else {
        let id = Uuid::new_v4();
        db.execute(
            "INSERT INTO candidates(candidate_id,current_id,session_id,decision,latest_result)
            VALUES(?1,?1,?2,?3,?4)",
            params![
                id,
                summary.session_id,
                encode(&Decision::Pending)?,
                result.result_id
            ],
        )?;
        result.candidate_id = Some(id);
        result.first = true;
        summary.new_candidates += 1;
    }
    result.pending_identity = true;
    Ok(())
}

// The latest confirmed occurrence of an older candidate deliberately stays
// visible while a batch is running. Its staged rows still need checking on loss.
pub(super) fn pending(
    db: &Connection,
    session: Uuid,
    id: Uuid,
) -> rusqlite::Result<Vec<(Uuid, Uuid, bool)>> {
    db.prepare(
        "SELECT r.search_id,r.candidate_id,r.result_id=c.latest_result
        FROM candidates origin JOIN candidates c ON c.candidate_id=origin.current_id
        JOIN candidates alias ON alias.current_id=c.candidate_id
        JOIN search_results r ON r.candidate_id=alias.candidate_id
        WHERE origin.session_id=?1 AND origin.candidate_id=?2
        AND json_extract(r.summary,'$.pending_identity') ORDER BY r.rowid",
    )?
    .query_map([session, id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
    .collect()
}

// Only an explicit Select can make evidence from an abandoned batch available
// for admission. Other groups keep their original candidates and decisions.
pub(super) fn recheck(db: &Connection, search: Search, id: Uuid) -> rusqlite::Result<()> {
    let session = search.summary.session_id;
    let mut items = pending_rows(db, search.summary.search_id)?;
    let mut keys = HashSet::new();
    let mut selected = HashSet::from([id]);
    let edges = items
        .iter()
        .map(|(_, e)| {
            if e.discovery.wos.is_some() {
                Ok(e.with_publication(|r| r.identifiers())
                    .into_iter()
                    .collect())
            } else {
                revisions::connected(db, session, e)
            }
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    loop {
        let size = keys.len();
        for ((result, _), edge) in items.iter().zip(&edges) {
            let candidate = result.candidate_id.unwrap();
            if selected.contains(&candidate) || edge.iter().any(|k| keys.contains(k)) {
                selected.insert(candidate);
                keys.extend(edge.iter().cloned());
            }
        }
        if size == keys.len() {
            break;
        }
    }
    items.retain(|(r, _)| selected.contains(&r.candidate_id.unwrap()));
    let mut missing: HashSet<_> = match search.query {
        Query::CrossrefExact { doi } => doi
            .iter()
            .filter_map(|d| super::super::normalize_doi(d))
            .collect(),
        Query::WosKeyword(_) => HashSet::new(),
        _ => unreachable!(),
    };
    for target in search.groups.iter().flat_map(|g| &g.targets) {
        if target.status == super::super::LookupStatus::Matched
            && let pages::TargetKey::Doi(key) = &target.key
        {
            missing.remove(&Identifier::Doi(key.clone()));
        }
    }
    for (mut result, evidence, conflict) in check(db, &search.summary, items, &missing)? {
        if let Some(conflict) = conflict {
            result.conflict = Some(conflict);
            if result.can_bind(&evidence) {
                revisions::index(db, session, result.candidate_id.unwrap(), &evidence, true)?;
            }
            db.execute(
                "UPDATE search_results SET summary=?2 WHERE result_id=?1",
                params![result.result_id, encode(&result)?],
            )?;
            continue;
        }
        let wos = evidence.discovery.wos.is_some();
        let ids = if wos {
            result.wos_identifiers.clone()
        } else {
            evidence.with_publication(|r| r.identifiers())
        };
        let (candidate, _, conflict) = discover(
            db,
            session,
            result.result_id,
            &ids,
            None,
            Some(&evidence),
            if wos && result.first {
                result.candidate_id
            } else {
                None
            },
        )?;
        if wos {
            result.conflict = conflict;
            result.first &= result.candidate_id == Some(candidate);
            result.candidate_id = Some(candidate);
            db.execute(
                "UPDATE search_results SET summary=?2,first=?3 WHERE result_id=?1",
                params![result.result_id, encode(&result)?, result.first],
            )?;
        }
        revisions::index(db, session, candidate, &evidence, false)?;
    }
    revisions::retire(db, search.summary.search_id)
}

fn pending_rows(db: &Connection, search: Uuid) -> rusqlite::Result<Vec<(SearchResult, Evidence)>> {
    db.prepare(
        "SELECT summary,evidence FROM search_results
        WHERE search_id=?1 AND json_extract(summary,'$.pending_identity') ORDER BY rowid",
    )?
    .query_map([search], |r| {
        Ok((decode::<SearchResult>(r, 0)?, decode::<Evidence>(r, 1)?))
    })?
    .collect()
}

type Checked = (SearchResult, Evidence, Option<IdentityConflict>);
fn check(
    db: &Connection,
    summary: &Summary,
    mut items: Vec<(SearchResult, Evidence)>,
    missing: &HashSet<Identifier>,
) -> rusqlite::Result<Vec<Checked>> {
    if summary.wos.is_some() {
        let mut bindings = wos_bindings(db, summary, &items)?;
        return Ok(items
            .into_iter()
            .enumerate()
            .map(|(i, (mut result, evidence))| {
                result.pending_identity = false;
                let conflict = match bindings.remove(&i).unwrap() {
                    Ok(ids) => {
                        result.wos_identifiers = ids;
                        None
                    }
                    Err(c) => Some(c),
                };
                (result, evidence, conflict)
            })
            .collect());
    }
    // Make all edges visible to conflict checks before accepting any of them.
    // Only classify can make a disputed declaration eligible for merging.
    for (result, evidence) in &mut items {
        let initial = result.candidate_id.unwrap();
        if result.first {
            let key = Identifier::Doi(evidence.source.record_id.clone());
            if db.execute(
                "INSERT OR IGNORE INTO candidate_identities VALUES(?1,?2,?3)",
                params![summary.session_id, key, initial],
            )? == 0
            {
                let other = db.query_row("SELECT current_id FROM candidate_identities JOIN candidates USING(session_id,candidate_id)
                    WHERE session_id=?1 AND identity=?2",params![summary.session_id,key],|r|r.get(0))?;
                screening::merge(db, initial, other)?;
            }
        }
        result.pending_identity = false;
        db.execute(
            "UPDATE search_results SET summary=?2 WHERE result_id=?1",
            params![result.result_id, encode(result)?],
        )?;
    }
    db.execute_batch("SAVEPOINT crossref_claims")?;
    for (result, evidence) in &items {
        revisions::index(
            db,
            summary.session_id,
            result.candidate_id.unwrap(),
            evidence,
            true,
        )?;
    }
    let mut remaining = Vec::new();
    for (result, evidence) in items {
        let conflict = revisions::conflict(
            db,
            summary.session_id,
            std::slice::from_ref(&evidence),
            Some(revisions::Response {
                search: summary.search_id,
                page: &[],
                missing,
            }),
        )?;
        remaining.push((result, evidence, conflict));
    }
    // Persist only the indexes that survive classification, never withdrawn links.
    db.execute_batch("ROLLBACK TO crossref_claims; RELEASE crossref_claims")?;
    Ok(remaining)
}

// A Crossref filter or cursor boundary cannot resolve a version claim.
// Recheck all accepted rows against the same live owners in one transaction.
pub(super) fn settle(
    db: &Connection,
    summary: &mut Summary,
    original: &HashMap<Identifier, Uuid>,
    groups: &[pages::Group],
) -> rusqlite::Result<HashMap<Uuid, super::super::Paper>> {
    let mut before = HashMap::new();
    let missing = groups
        .iter()
        .flat_map(|group| &group.targets)
        .filter(|t| {
            !matches!(
                t.status,
                super::super::LookupStatus::Matched | super::super::LookupStatus::Empty
            )
        })
        .filter_map(|t| match &t.key {
            pages::TargetKey::Doi(doi) => Some(Identifier::Doi(doi.clone())),
            _ => None,
        })
        .collect();
    let items = pending_rows(db, summary.search_id)?;
    let mut remaining = check(db, summary, items, &missing)?;
    let mut classified = Vec::with_capacity(remaining.len());
    // A chain can arrive leaf first. Apply live matches before unbound records.
    let mut seek_owner = true;
    while !remaining.is_empty() {
        let count = remaining.len();
        let mut deferred = Vec::new();
        for (mut result, evidence, conflict) in remaining {
            if seek_owner
                && conflict.is_none()
                && matches!(resolve(db, &evidence)?, RecordMatch::Unmatched(_))
            {
                deferred.push((result, evidence, conflict));
                continue;
            }
            let initial = result.candidate_id.unwrap();
            let first = result.first;
            classify(
                db,
                summary,
                original,
                &mut before,
                &mut result,
                &evidence,
                conflict,
            )?;
            if evidence.discovery.wos.is_some() {
                let candidate = result.candidate_id.unwrap();
                // A disputed link to a prior candidate must stay separate.
                if !first && result.conflict.is_some() {
                    db.execute(
                        "UPDATE search_results SET candidate_id=?2 WHERE result_id=?1",
                        params![result.result_id, candidate],
                    )?;
                    classified.push((candidate, true, result));
                    continue;
                }
            }
            classified.push((initial, first, result));
        }
        seek_owner = deferred.len() < count;
        remaining = deferred;
    }
    // The oldest candidate survives a merge. Only its original first
    // occurrence can be new here, even if a later row joined the chain.
    // Keep the original candidate_id column for lookups by a provisional alias.
    let mut current = db.prepare("SELECT current_id FROM candidates WHERE candidate_id=?1")?;
    let mut write =
        db.prepare("UPDATE search_results SET summary=?2,first=?3,paper_id=?4 WHERE result_id=?1")?;
    for (initial, first, mut result) in classified {
        let id = current.query_row([initial], |r| r.get(0))?;
        result.candidate_id = Some(id);
        result.first = first && id == initial;
        write.execute(params![
            result.result_id,
            encode(&result)?,
            result.first,
            result.paper_id
        ])?;
    }
    (summary.matched_papers, summary.distinct_candidates, summary.new_candidates) = db.query_row(
        "SELECT count(DISTINCT paper_id),count(DISTINCT json_extract(summary,'$.candidate_id')),count(*) FILTER (WHERE first)
         FROM search_results WHERE search_id=?1",[summary.search_id], |r|Ok((r.get(0)?,r.get(1)?,r.get::<_,i64>(2)? as u64)))?;
    Ok(before)
}

// Check every connected set of direct identifiers against the same owners
// before any of its occurrences can supplement an existing publication.
type Binding = std::result::Result<Vec<Identifier>, IdentityConflict>;

fn wos_bindings(
    db: &Connection,
    summary: &Summary,
    rows: &[(SearchResult, Evidence)],
) -> rusqlite::Result<HashMap<usize, Binding>> {
    let session = summary.session_id;
    let withdrawn = revisions::withdrawn(db, summary.search_id)?;
    let mut adjacency: HashMap<Identifier, Vec<usize>> = HashMap::new();
    let mut keys = HashMap::new();
    for (i, (_, e)) in rows.iter().enumerate() {
        let ids = e.with_publication(|r| r.identifiers());
        for id in &ids {
            adjacency.entry(id.clone()).or_default().push(i);
        }
        keys.insert(i, ids);
    }
    let mut candidates = db.prepare(
        "SELECT current_id FROM candidate_identities JOIN candidates USING(candidate_id,session_id)
        WHERE session_id=?1 AND identity=?2",
    )?;
    let mut bindings = HashMap::new();
    for i in 0..rows.len() {
        if !keys.contains_key(&i) {
            continue;
        }
        let mut pending = vec![i];
        let mut members = vec![];
        let mut ids = vec![];
        while let Some(j) = pending.pop() {
            let Some(neighbors) = keys.remove(&j) else {
                continue;
            };
            members.push(j);
            for key in neighbors {
                if let Some(adjacent) = adjacency.remove(&key) {
                    pending.extend(adjacent);
                    ids.push(key);
                }
            }
        }
        let conflict = if super::super::inconsistent(&ids) {
            Some(IdentityConflict {
                reason: super::super::ConflictReason::IncompatibleIdentifier,
                owners: ids
                    .iter()
                    .map(|key| Ok((key.clone(), super::super::owner(db, key)?)))
                    .collect::<rusqlite::Result<_>>()?,
            })
        } else {
            let mut existing = HashSet::new();
            for key in &ids {
                if let Some(candidate) = candidates
                    .query_row(params![session, key], |r| r.get::<_, Uuid>(0))
                    .optional()?
                {
                    existing.insert(candidate);
                }
            }
            let mut observations = members
                .iter()
                .map(|&j| rows[j].1.clone())
                .collect::<Vec<_>>();
            for candidate in existing {
                observations.extend(screening::evidence(db, candidate)?);
            }
            if let Some(issue) = revisions::withdrawn_conflict(db, &observations, &withdrawn)? {
                Some(issue)
            } else {
                match screening::resolve_set(db, &observations)? {
                    RecordMatch::Conflict(c) => Some(c),
                    _ => None,
                }
            }
        };
        let binding = match conflict {
            Some(c) => Err(c),
            None => Ok(ids),
        };
        for j in members {
            bindings.insert(j, binding.clone());
        }
    }
    Ok(bindings)
}

pub(super) async fn export(
    library: &Library,
    db: &Connection,
    summary: &mut Summary,
    q: wos::KeywordPlan,
    original: &HashMap<Identifier, Uuid>,
    wait: &Wait,
) -> Result<Vec<pages::Group>> {
    let Some(native) = q.native else {
        return Ok(vec![]);
    };
    let mut report = summary.wos.clone().unwrap();
    let mut group = pages::Group {
        provider: "wos".into(),
        total: None,
        retrieved: 0,
        observed_at: 0,
        limited: false,
        targets: vec![],
        filter: None,
        problems: vec![],
        relevance_paging_risk: false,
    };
    let mut store_error = None;
    let mut commit = |report: &mut wos::Report, file: Option<wos::records::Export>| {
        let save = || -> Result<Option<pages::Problem>> {
            let tx =
                rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
                    .map_err(|e| library.problem(e))?;
            library.read_summary(&tx, summary.search_id)?;
            if let Some(file) = file {
                group.observed_at = now();
                group.total = Some(file.total);
                group.limited = q.limit.is_some_and(|n| n < file.total);
                let index = report.batches.len();
                let (rows, retrieved, problem) =
                    match wos::records::parse_batch(&file.bytes, file.first, file.last) {
                        Ok(batch) => (
                            batch.rows(&q.issn, group.observed_at),
                            file.last - file.first + 1,
                            None,
                        ),
                        Err(error) => (
                            vec![],
                            error.closed,
                            Some(pages::Problem::WosExport(error.problem)),
                        ),
                    };
                group.retrieved += retrieved;
                report.batches.push(wos::Batch {
                    range: report.batch.clone().unwrap(),
                    retrieved,
                    valid: rows
                        .iter()
                        .filter(|r| r.problem.is_none() && r.evidence.is_some())
                        .count() as u64,
                    problem,
                });
                if let Some(reason) = problem {
                    return Ok(Some(reason));
                }
                let page = pages::Page {
                    group: 0,
                    index,
                    total: file.total,
                    observed_at: group.observed_at,
                    targets: vec![],
                    rows,
                };
                save_page(&tx, summary, &page, original, &mut [], None, true)
                    .map_err(|e| library.problem(e))?;
                save_group(&tx, summary.search_id, 0, &group).map_err(|e| library.problem(e))?;
            }
            summary.wos = Some(report.clone());
            library.update_summary(&tx, summary)?;
            tx.commit().map_err(|e| library.problem(e))?;
            Ok(None)
        };
        match save() {
            Ok(None) => Ok(()),
            Ok(Some(problem)) => Err(problem),
            Err(error) => {
                store_error = Some(error);
                Err(pages::Problem::IncompleteWork)
            }
        }
    };
    let outcome = if let Some(file) = q.export {
        report.total = Some(file.total);
        report.batch = Some(wos::Range {
            first: file.first,
            last: file.last,
            capacity: file.last,
        });
        commit(&mut report, Some(file))
    } else {
        wos::query::search(&native, wait, &mut report, commit).await
    };
    if let Some(error) = store_error {
        return Err(error);
    }
    group.total = report.total;
    if let Err(problem) = outcome {
        group.problems.push(problem);
        if let Some(range) = &report.batch
            && report
                .batches
                .last()
                .is_none_or(|b| b.range.first != range.first)
        {
            report.batches.push(wos::Batch {
                range: range.clone(),
                retrieved: 0,
                valid: 0,
                problem: Some(problem),
            });
        }
    }
    report.intervention = None;
    summary.wos = Some(report);
    Ok(vec![group])
}
