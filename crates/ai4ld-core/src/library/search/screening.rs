use super::*;
use crate::Report;
use std::collections::HashSet;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pending,
    Excluded,
    NotFound,
}

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub requested_ids: Vec<Uuid>,
    pub candidate_id: Option<Uuid>,
    pub outcome: Outcome,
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
            let found = tx
                .execute(
                    "UPDATE candidates SET decision=?3 WHERE session_id=?1 AND candidate_id=?2",
                    params![session, id, encode(&decision).map_err(|e| self.problem(e))?],
                )
                .map_err(|e| self.problem(e))?;
            let outcome = if found == 0 {
                Outcome::NotFound
            } else {
                match decision {
                    Decision::Pending => Outcome::Pending,
                    Decision::Excluded => Outcome::Excluded,
                }
            };
            tx.commit().map_err(|e| self.problem(e))?;
            value.push(Receipt {
                requested_ids: vec![id],
                candidate_id: (found > 0).then_some(id),
                outcome,
            });
        }
        Ok(Report {
            value,
            warnings: vec![],
        })
    }
}
