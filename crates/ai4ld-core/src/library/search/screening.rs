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
        let mut value = vec![];
        for &id in requested {
            if !seen.insert(id) {
                continue;
            }
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| self.problem(e))?;
            let result_id: Option<Uuid> = tx
                .query_row(
                    "SELECT latest_result FROM candidates WHERE session_id=?1 AND candidate_id=?2",
                    [session, id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| self.problem(e))?;
            let mut receipt = Receipt {
                requested_ids: vec![id],
                candidate_id: result_id.map(|_| id),
                outcome: Outcome::NotFound,
                paper_id: None,
                completion_id: None,
            };
            if let Some(result) = result_id {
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
                        params![id, encoded],
                    )
                    .map_err(|e| self.problem(e))?;
                    tx.execute(
                        "INSERT INTO screening_decisions VALUES(?1,?1,?2,?3,?4,?5)",
                        params![id, result, now() as i64, encoded, receipt.paper_id],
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
        db.prepare("SELECT d.candidate_id,requested_id,result_id,decided_at_ms,decision,d.paper_id,p.paper_id IS NOT NULL
            FROM screening_decisions d LEFT JOIN papers p ON p.paper_id=d.paper_id WHERE d.candidate_id=?1 ORDER BY d.rowid")
            .and_then(|mut stmt|stmt.query_map([id],|r|Ok(DecisionRecord{
                candidate_id:r.get(0)?,requested_id:r.get(1)?,result_id:r.get(2)?,decided_at_ms:r.get(3)?,decision:decode(r,4)?,paper_id:r.get(5)?,paper_exists:r.get(6)?
            }))?.collect()).map_err(|e|self.problem(e))
    }
}
