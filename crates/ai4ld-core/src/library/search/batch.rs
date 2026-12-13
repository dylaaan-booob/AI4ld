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
    let key = Identifier::Doi(evidence.source.record_id.clone());
    let existing = db.query_row(
        "SELECT current_id FROM candidate_identities JOIN candidates USING(session_id,candidate_id)
         WHERE session_id=?1 AND identity=?2",params![summary.session_id,key],|r|r.get(0)
    ).optional()?;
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
        .map(|(_, e)| revisions::connected(db, session, e))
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
        let ids = evidence.with_publication(|r| r.identifiers());
        let (candidate, _, _) = discover(
            db,
            session,
            result.result_id,
            &ids,
            None,
            Some(&evidence),
            None,
        )?;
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

pub(super) fn wos_bindings(
    db: &Connection,
    session: Uuid,
    rows: &[pages::Row],
) -> rusqlite::Result<HashMap<usize, Binding>> {
    let mut adjacency: HashMap<Identifier, Vec<usize>> = HashMap::new();
    let mut keys = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        if let Some(e) = &row.evidence
            && row.problem.is_none()
        {
            let ids = e.with_publication(|r| r.identifiers());
            for id in &ids {
                adjacency.entry(id.clone()).or_default().push(i);
            }
            keys.insert(i, ids);
        }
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
                .map(|&j| rows[j].evidence.clone().unwrap())
                .collect::<Vec<_>>();
            for candidate in existing {
                observations.extend(screening::evidence(db, candidate)?);
            }
            match screening::resolve_set(db, &observations)? {
                RecordMatch::Conflict(c) => Some(c),
                _ => None,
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
