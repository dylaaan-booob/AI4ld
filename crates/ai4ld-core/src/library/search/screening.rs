use super::*;
use crate::{
    Report,
    library::{self, Admission, completion},
};
use std::collections::HashSet;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pending,
    Excluded,
    NotFound,
    Created,
    Reused,
    Supplemented,
    Promoted,
    Conflict(IdentityConflict),
    InsufficientEvidence,
}

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub requested_ids: Vec<Uuid>,
    pub candidate_id: Option<Uuid>,
    pub outcome: Outcome,
    pub paper_id: Option<Uuid>,
    pub completion_id: Option<Uuid>,
    pub delivery: Option<completion::Delivery>,
}

#[derive(Debug, Serialize)]
pub struct DecisionRecord {
    pub candidate_id: Uuid,
    pub requested_id: Uuid,
    pub result_id: Uuid,
    pub decided_at_ms: i64,
    pub decision: Decision,
    pub paper_id: Option<Uuid>,
    pub paper_exists: bool,
}

impl Library {
    pub async fn screen(
        &self,
        session: Uuid,
        decision: Decision,
        requested: &[Uuid],
    ) -> Result<Report<Vec<Receipt>>> {
        self.session(session)?;
        let mut db = self
            .open_existing(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_session(session))?;
        let mut warnings = vec![];
        let mut seen = HashSet::new();
        let mut value: Vec<Receipt> = vec![];
        for &id in requested {
            if !seen.insert(id) {
                continue;
            }
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| self.problem(e))?;
            let origin:Option<(Uuid,Uuid)> = tx
                .query_row(
                    "SELECT c.current_id,c.latest_result FROM candidates o JOIN candidates c ON o.current_id=c.candidate_id WHERE o.session_id=?1 AND o.candidate_id=?2",
                    [session, id],
                    |r| Ok((r.get(0)?,r.get(1)?)),
                )
                .optional()
                .map_err(|e| self.problem(e))?;
            let mut receipt = Receipt {
                requested_ids: vec![id],
                candidate_id: origin.map(|o| o.0),
                outcome: Outcome::NotFound,
                paper_id: None,
                completion_id: None,
                delivery: None,
            };
            let mut pending = None;
            if let Some((current, result)) = origin {
                if let Some(previous) = value.iter_mut().find(|r| r.candidate_id == Some(current)) {
                    previous.requested_ids.push(id);
                    continue;
                }
                receipt.outcome = match decision {
                    Decision::Pending => Outcome::Pending,
                    Decision::Excluded => Outcome::Excluded,
                    Decision::Selected => {
                        let mut before = None;
                        let outcome = admit(&tx, current, &mut receipt, &mut before)
                            .map_err(|e| self.problem(e))?;
                        if let Some(paper) = receipt.paper_id {
                            let after =
                                library::read_paper(&tx, paper).map_err(|e| self.problem(e))?;
                            pending = self.record_increment(&tx, before.as_ref(), &after)?;
                        }
                        if receipt.paper_id.is_none() {
                            receipt.outcome = outcome;
                            value.push(receipt);
                            continue;
                        }
                        outcome
                    }
                };
                if decision != Decision::Selected || receipt.paper_id.is_some() {
                    let encoded = encode(&decision).map_err(|e| self.problem(e))?;
                    tx.execute(
                        "UPDATE candidates SET decision=?2 WHERE candidate_id=?1",
                        params![current, encoded],
                    )
                    .map_err(|e| self.problem(e))?;
                    tx.execute(
                        "INSERT INTO screening_decisions VALUES(?1,?2,?3,?4,?5,?6)",
                        params![current, id, result, now() as i64, encoded, receipt.paper_id],
                    )
                    .map_err(|e| self.problem(e))?;
                }
            }
            tx.commit().map_err(|e| self.problem(e))?;
            if let Some(pending) = pending {
                let id = pending.completion_id;
                receipt.completion_id = Some(id);
                receipt.delivery = Some(match self.handoff(pending).await {
                    Ok(()) => completion::Delivery::Accepted,
                    Err(e) => {
                        warnings.push(e);
                        self.completion_status(id)
                            .map(|s| s.delivery)
                            .unwrap_or(completion::Delivery::Unconfirmed)
                    }
                });
            }
            value.push(receipt);
        }
        Ok(Report { value, warnings })
    }

    pub(super) async fn handoff(&self, pending: completion::Pending) -> Result<()> {
        if Self::local().is_ok_and(|local| local.path == self.path) {
            return crate::run::deliver_completion(pending).await.map(|_| ());
        }
        // The runtime only owns its application database. Never forward a UUID
        // from another Library to the local user's execution service.
        let id = pending.completion_id;
        let reason = "执行服务无法接管其他文献库的补全";
        self.reconcile_completion(id, Some((completion::Delivery::Blocked, reason.into())))?;
        let mut error = Error::new(ErrorKind::Runtime, reason, &self.path);
        error.completion_id = Some(Box::new(id));
        Err(error)
    }

    pub fn decision_history(&self, id: Uuid) -> Result<Vec<DecisionRecord>> {
        let db = self.reader()?.ok_or_else(|| self.missing_search(id))?;
        db.prepare("SELECT d.candidate_id,requested_id,result_id,decided_at_ms,d.decision,d.paper_id,p.paper_id IS NOT NULL
            FROM screening_decisions d JOIN candidates c ON d.candidate_id=c.candidate_id LEFT JOIN papers p ON p.paper_id=d.paper_id WHERE c.current_id=(SELECT current_id FROM candidates WHERE candidate_id=?1) ORDER BY d.rowid")
            .and_then(|mut stmt|stmt.query_map([id],|r|Ok(DecisionRecord{
                candidate_id:r.get(0)?,requested_id:r.get(1)?,result_id:r.get(2)?,decided_at_ms:r.get(3)?,decision:decode(r,4)?,paper_id:r.get(5)?,paper_exists:r.get(6)?
            }))?.collect()).map_err(|e|self.problem(e))
    }
}

// An admission (including a later completion) can connect already discovered
// publications in several sessions. Original occurrences and decisions never move.
pub(in crate::library) fn merge_owned(db: &Connection, paper: Uuid) -> rusqlite::Result<()> {
    let mut stmt = db.prepare(
        "SELECT DISTINCT c.session_id,c.current_id FROM identities i
        JOIN candidate_identities k ON k.identity=i.identity
        JOIN candidates c ON c.candidate_id=k.candidate_id WHERE i.paper_id=?1",
    )?;
    let mut groups: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for row in stmt.query_map([paper], |r| Ok((r.get(0)?, r.get(1)?)))? {
        let (session, id) = row?;
        groups.entry(session).or_default().push(id);
    }
    for ids in groups.values() {
        let mut root = ids[0];
        for &other in &ids[1..] {
            root = merge(db, root, other)?;
        }
    }
    Ok(())
}

pub(super) fn merge(db: &Connection, a: Uuid, b: Uuid) -> rusqlite::Result<Uuid> {
    let mut stmt=db.prepare("SELECT c.candidate_id,c.decision,c.latest_result,r.rowid FROM candidates c
        JOIN search_results r ON r.result_id=c.latest_result WHERE c.candidate_id IN (?1,?2) ORDER BY c.rowid")?;
    let facts = stmt
        .query_map([a, b], |r| {
            Ok((
                r.get::<_, Uuid>(0)?,
                decode::<Decision>(r, 1)?,
                r.get::<_, Uuid>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let (root, decision, result, order) = facts[0];
    let (alias, other, latest, index) = facts[1];
    db.execute(
        "UPDATE candidates SET current_id=?1 WHERE current_id=?2",
        [root, alias],
    )?;
    db.execute(
        "UPDATE candidates SET decision=?2,latest_result=?3 WHERE candidate_id=?1",
        params![
            root,
            encode(&decision.max(other))?,
            if index > order { latest } else { result }
        ],
    )?;
    Ok(root)
}

pub(super) fn evidence(db: &Connection, id: Uuid) -> rusqlite::Result<Vec<Evidence>> {
    db.prepare(
        "SELECT r.evidence FROM candidates c JOIN search_results r USING(candidate_id)
                WHERE c.current_id=?1 ORDER BY r.rowid",
    )?
    .query_map([id], |r| decode(r, 0))?
    .collect()
}

// A version declaration identifies its target's role, without claiming its DOI.
pub(super) fn versions(
    db: &Connection,
    session: Uuid,
    record: &Evidence,
    ids: &[Identifier],
) -> rusqlite::Result<Vec<Uuid>> {
    let Some(kind) = record.publication_type else {
        return Ok(vec![]);
    };
    let draft = kind == library::PublicationType::Preprint;
    let mut matches = vec![];
    let mut stmt=db.prepare("SELECT DISTINCT c.current_id FROM candidate_versions v JOIN candidates c USING(candidate_id)
        WHERE v.session_id=?1 AND v.target=?2 AND v.toward_preprint=?3")?;
    let mut declared = |key: &Identifier, preprint: bool| -> rusqlite::Result<()> {
        for id in stmt.query_map(params![session, key, preprint], |r| r.get(0))? {
            matches.push(id?);
        }
        Ok(())
    };
    for key in ids {
        declared(key, draft)?;
    }
    let targets = record.with_publication(|r| {
        if draft {
            r.published_targets(ids)
        } else {
            r.preprint_targets()
        }
    });
    for target in &targets {
        if draft {
            declared(target, false)?;
        }
    }
    for target in &targets {
        if let Some(id)=db.query_row("SELECT current_id FROM candidate_identities JOIN candidates USING(candidate_id,session_id)
            WHERE session_id=?1 AND identity=?2",params![session,target],|r|r.get(0)).optional()? {
            let typed=evidence(db,id)?.iter().any(|e|e.publication_type.is_some_and(|k|(k==library::PublicationType::Preprint)!=draft));
            if typed { matches.push(id); }
        }
    }
    matches.sort_unstable();
    matches.dedup();
    Ok(matches)
}

pub(super) fn index_versions(
    db: &Connection,
    session: Uuid,
    id: Uuid,
    e: &Evidence,
) -> rusqlite::Result<()> {
    if e.publication_type.is_none() {
        return Ok(());
    }
    let draft = e.publication_type == Some(library::PublicationType::Preprint);
    let targets = e.with_publication(|r| {
        if draft {
            r.published_targets(&r.identifiers())
        } else {
            r.preprint_targets()
        }
    });
    for key in targets {
        db.execute(
            "INSERT OR IGNORE INTO candidate_versions VALUES(?1,?2,?3,?4)",
            params![session, key, !draft, id],
        )?;
    }
    Ok(())
}

fn admit(
    db: &Connection,
    current: Uuid,
    receipt: &mut Receipt,
    before: &mut Option<library::Paper>,
) -> rusqlite::Result<Outcome> {
    let records = evidence(db, current)?;
    if let Some(c) = conflict(db, &records)? {
        return Ok(Outcome::Conflict(c));
    }
    let mut target = None;
    for record in &records {
        match resolve(db, record)? {
            RecordMatch::Matched(p) => {
                target = Some(p.paper_id);
                *before = Some(p);
            }
            RecordMatch::Conflict(c) => return Ok(Outcome::Conflict(c)),
            _ => (),
        }
    }
    let mut outcome = Outcome::Reused;
    let mut remaining = records;
    // Partial evidence may precede the title or the declaration that binds it.
    while !remaining.is_empty() {
        let count = remaining.len();
        let mut deferred = vec![];
        for record in remaining {
            match record
                .with_publication(|r| library::admit_record(db, r, r.identifiers(), target))?
            {
                Admission::Created(p) => {
                    target = Some(p.paper_id);
                    outcome = Outcome::Created;
                }
                Admission::Reused(_) => (),
                Admission::Supplemented { .. } => {
                    if outcome == Outcome::Reused {
                        outcome = Outcome::Supplemented;
                    }
                }
                Admission::Promoted { .. } => {
                    if outcome != Outcome::Created {
                        outcome = Outcome::Promoted;
                    }
                }
                Admission::Conflict(c) => return Ok(Outcome::Conflict(c)),
                Admission::InsufficientEvidence => deferred.push(record),
            }
        }
        if deferred.len() == count {
            return Ok(Outcome::InsufficientEvidence);
        }
        remaining = deferred;
    }
    receipt.paper_id = target;
    Ok(outcome)
}

// Each record may be consistent on its own while the set has competing owners,
// publication targets or incompatible roles. Never let arrival order decide.
pub(super) fn conflict(
    db: &Connection,
    records: &[Evidence],
) -> rusqlite::Result<Option<IdentityConflict>> {
    use library::ConflictReason;
    let mut formal = vec![];
    let mut drafts = vec![];
    let mut claims = vec![];
    for record in records {
        let Some(kind) = record.publication_type else {
            continue;
        };
        record.with_publication(|r| {
            let ids = r.identifiers();
            if ids.is_empty() {
                return;
            }
            if kind == library::PublicationType::Preprint {
                formal.extend(r.published_targets(&ids));
                drafts.extend(ids);
            } else {
                drafts.extend(r.preprint_targets());
                formal.extend(ids);
            }
        });
    }
    for key in formal.iter().chain(&drafts) {
        if !claims.contains(key) {
            claims.push(key.clone());
        }
    }
    let owners = claims
        .into_iter()
        .map(|k| Ok((k.clone(), library::owner(db, &k)?)))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let reason = if owners
        .iter()
        .filter_map(|(_, id)| *id)
        .collect::<HashSet<_>>()
        .len()
        > 1
    {
        ConflictReason::MultipleOwners
    } else if formal.iter().any(|k| drafts.contains(k)) {
        ConflictReason::IncompatibleVersion
    } else if library::inconsistent(&formal) {
        ConflictReason::CompetingPublication
    } else {
        return Ok(None);
    };
    Ok(Some(IdentityConflict { reason, owners }))
}
