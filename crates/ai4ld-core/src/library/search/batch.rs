use super::*;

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

pub(super) fn pending(db: &Connection, session: Uuid, id: Uuid) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM candidates origin JOIN candidates c ON c.candidate_id=origin.current_id
        JOIN search_results r ON c.latest_result=r.result_id
        WHERE origin.session_id=?1 AND origin.candidate_id=?2 AND json_extract(r.summary,'$.pending_identity'))",
        [session,id],|r|r.get(0))
}

// A Crossref filter or cursor boundary cannot resolve a version claim.
// Recheck all accepted rows against the same live owners in one transaction.
pub(super) fn settle(
    db: &Connection,
    summary: &mut Summary,
    original: &HashMap<Identifier, Uuid>,
) -> rusqlite::Result<HashMap<Uuid, super::super::Paper>> {
    let mut before = HashMap::new();
    let mut items = db
        .prepare(
            "SELECT summary,evidence FROM search_results
        WHERE search_id=?1 AND candidate_id IS NOT NULL ORDER BY rowid",
        )?
        .query_map([summary.search_id], |r| {
            Ok((decode::<SearchResult>(r, 0)?, decode::<Evidence>(r, 1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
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
    for (result, evidence) in &mut items {
        let conflict = revisions::conflict(
            db,
            summary.session_id,
            std::slice::from_ref(evidence),
            Some((summary.search_id, &[])),
        )?;
        remaining.push((result, evidence, conflict));
    }
    // Persist only the indexes that survive classification, never withdrawn links.
    db.execute_batch("ROLLBACK TO crossref_claims; RELEASE crossref_claims")?;
    let mut write =
        db.prepare("UPDATE search_results SET summary=?2,first=?3,paper_id=?4 WHERE result_id=?1")?;
    // A chain can arrive leaf first. Apply live matches before unbound records.
    let mut seek_owner = true;
    while !remaining.is_empty() {
        let count = remaining.len();
        let mut deferred = Vec::new();
        for (result, evidence, conflict) in remaining {
            if seek_owner
                && conflict.is_none()
                && matches!(resolve(db, evidence)?, RecordMatch::Unmatched(_))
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
                result,
                evidence,
                conflict,
            )?;
            result.first = first && result.candidate_id == Some(initial);
            // Keep the original candidate_id column for lookups by a provisional alias.
            write.execute(params![
                result.result_id,
                encode(&result)?,
                result.first,
                result.paper_id
            ])?;
        }
        seek_owner = deferred.len() < count;
        remaining = deferred;
    }
    (summary.matched_papers, summary.distinct_candidates, summary.new_candidates) = db.query_row(
        "SELECT count(DISTINCT paper_id),count(DISTINCT json_extract(summary,'$.candidate_id')),count(*) FILTER (WHERE first)
         FROM search_results WHERE search_id=?1",[summary.search_id], |r|Ok((r.get(0)?,r.get(1)?,r.get::<_,i64>(2)? as u64)))?;
    Ok(before)
}
