use super::*;
use crate::{
    Report,
    library::{self, Admission},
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
            };
            if let Some((current, result)) = origin {
                if let Some(previous) = value.iter_mut().find(|r| r.candidate_id == Some(current)) {
                    previous.requested_ids.push(id);
                    continue;
                }
                receipt.outcome = match decision {
                    Decision::Pending => Outcome::Pending,
                    Decision::Excluded => Outcome::Excluded,
                    Decision::Selected => {
                        let evidence: Evidence = tx
                            .query_row(
                                "SELECT evidence FROM search_results WHERE result_id=?1",
                                [result],
                                |r| decode(r, 0),
                            )
                            .map_err(|e| self.problem(e))?;
                        match evidence
                            .with_publication(|r| {
                                library::admit_record(&tx, r, r.identifiers(), None)
                            })
                            .map_err(|e| self.problem(e))?
                        {
                            Admission::Created(p) => {
                                receipt.paper_id = Some(p.paper_id);
                                Outcome::Created
                            }
                            Admission::Reused(p) => {
                                receipt.paper_id = Some(p.paper_id);
                                Outcome::Reused
                            }
                            Admission::Supplemented { paper, .. } => {
                                receipt.paper_id = Some(paper.paper_id);
                                Outcome::Supplemented
                            }
                            Admission::Promoted { paper, .. } => {
                                receipt.paper_id = Some(paper.paper_id);
                                Outcome::Promoted
                            }
                            Admission::Conflict(conflict) => Outcome::Conflict(conflict),
                            Admission::InsufficientEvidence => Outcome::InsufficientEvidence,
                        }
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
            value.push(receipt);
        }
        Ok(Report {
            value,
            warnings: vec![],
        })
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

fn merge(db: &Connection, a: Uuid, b: Uuid) -> rusqlite::Result<Uuid> {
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
