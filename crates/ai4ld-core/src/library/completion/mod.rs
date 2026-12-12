//! Each target is checked against the original Paper at commit time.
//! Recording the next target or settling in that same transaction closes
//! the gap between the final plan and a concurrent admission.
#[cfg(test)]
mod tests;
use super::{
    Identifier, Library, LookupStatus, LookupTarget, Paper, read_paper,
    search::{decode, encode, now},
};
use crate::{
    Error, ErrorKind, Result,
    provider::{Coordinator, Wait, crossref},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use super::search::{ExecutionProblem, State};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    Recorded,
    Accepted,
    Blocked,
    Unconfirmed,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    Provider(crossref::Problem),
    TargetLost,
    Conflict(super::IdentityConflict),
    InsufficientEvidence,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Complete,
    Automatic { excluded: Vec<Target> },
    Refresh { doi: Vec<String> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub version: Identifier,
    pub provider: String,
    pub key: LookupTarget,
    pub purpose: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Attempt {
    pub target: Target,
    pub status: LookupStatus,
    pub problem: Option<Problem>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Summary {
    pub completion_id: Uuid,
    pub paper_id: Uuid,
    pub mode: Mode,
    pub delivery: Delivery,
    pub delivery_cause: Option<String>,
    pub execution_problem: Option<ExecutionProblem>,
    pub current: Option<Target>,
    pub recorded_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub state: State,
    pub attempts: Vec<Attempt>,
}

fn plan(p: &Paper) -> Vec<(Target, bool)> {
    let mut targets = Vec::new();
    for key in &p.direct_identifiers {
        if !matches!(key, Identifier::Doi(_)) {
            continue;
        }
        let (version, bibliography) = match p.preprint_of(key) {
            Some(draft) => (&draft.primary_identity, &draft.bibliography),
            None => (&p.primary_identity, &p.bibliography),
        };
        let target = Target {
            version: version.clone(),
            provider: "crossref".into(),
            key: LookupTarget::Direct(key.clone()),
            purpose: "exact".into(),
        };
        let covered = bibliography.coverage.iter().any(|c| {
            c.source.provider == target.provider
                && c.lookup.target == target.key
                && c.lookup.purpose == target.purpose
        });
        targets.push((target, covered));
    }
    targets
}

impl Summary {
    fn settle(&mut self) {
        self.finished_at_ms = Some(now());
        let good = self
            .attempts
            .iter()
            .filter(|a| matches!(a.status, LookupStatus::Matched | LookupStatus::Empty))
            .count();
        self.state = if self
            .attempts
            .iter()
            .any(|a| a.status == LookupStatus::Cancelled)
        {
            State::Cancelled
        } else if good == self.attempts.len() {
            State::Completed
        } else if good == 0 {
            State::Failed
        } else {
            State::Partial
        };
    }

    fn next(&self, p: &Paper) -> Option<Target> {
        plan(p).into_iter().find_map(|(target, covered)| {
            let wanted = match &self.mode {
                Mode::Complete => !covered,
                Mode::Automatic { excluded } => !covered && !excluded.contains(&target),
                Mode::Refresh { doi } => {
                    doi.is_empty()
                        || doi.iter().any(|key| {
                            super::normalize_doi(key).map(LookupTarget::Direct).as_ref()
                                == Some(&target.key)
                        })
                }
            };
            (wanted && !self.attempts.iter().any(|a| a.target == target)).then_some(target)
        })
    }
}

pub struct Pending {
    _owner: tempfile::NamedTempFile,
    pub completion_id: Uuid,
}

impl Library {
    fn missing_completion(&self, id: Uuid) -> Error {
        Error::new(ErrorKind::CompletionNotFound, "未找到补全记录", &self.path).because(id)
    }

    pub fn completion_history(&self, id: Uuid, page: super::search::Page) -> Result<Vec<Summary>> {
        let Some(db) = self.reader()? else {
            return Ok(vec![]);
        };
        let ids = db.prepare(
            "SELECT completion_id FROM completions WHERE paper_id=?1 ORDER BY rowid LIMIT ?2 OFFSET ?3"
        ).and_then(|mut stmt| {
            stmt.query_map(params![id,page.limit,page.offset],|r|r.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        }).map_err(|e|self.problem(e))?;
        ids.into_iter()
            .map(|id| self.completion_status(id))
            .collect()
    }

    fn read_completion(&self, db: &Connection, id: Uuid) -> Result<Summary> {
        db.query_row(
            "SELECT summary FROM completions WHERE completion_id=?1",
            [id],
            |r| decode(r, 0),
        )
        .optional()
        .map_err(|e| self.problem(e))?
        .ok_or_else(|| self.missing_completion(id))
    }

    fn completion_owner(&self, id: Uuid, recorded: bool) -> std::path::PathBuf {
        let stage = if recorded { "submit" } else { "execute" };
        self.path
            .with_file_name(format!("completion-{id}-{stage}.lock"))
    }

    pub fn completion_status(&self, id: Uuid) -> Result<Summary> {
        self.reconcile_completion(id, None)
    }

    pub(crate) fn reconcile_completion(
        &self,
        id: Uuid,
        handoff: Option<(Delivery, String)>,
    ) -> Result<Summary> {
        let summary = self.read_completion(
            &self.reader()?.ok_or_else(|| self.missing_completion(id))?,
            id,
        )?;
        let recorded = summary.state == State::Recorded;
        let path = self.completion_owner(id, recorded);
        if (!recorded && summary.state != State::Running)
            || (!(recorded && handoff.is_some()) && !self.owner_lost(&path)?)
        {
            return Ok(summary);
        }
        let mut db = self
            .open_existing(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_completion(id))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let mut latest = self.read_completion(&tx, id)?;
        if latest.state == summary.state {
            latest.state = if latest
                .attempts
                .iter()
                .any(|a| matches!(a.status, LookupStatus::Matched | LookupStatus::Empty))
            {
                State::Partial
            } else {
                State::Failed
            };
            latest.execution_problem = Some(if recorded {
                let (delivery, cause) = handoff
                    .unwrap_or_else(|| (Delivery::Unconfirmed, "提交者已失联，未确认接管".into()));
                latest.delivery = delivery;
                latest.delivery_cause = Some(cause);
                ExecutionProblem::HandoffFailed
            } else {
                ExecutionProblem::ExecutorLost
            });
            self.save_completion(&tx, &latest)?;
            tx.commit().map_err(|e| self.problem(e))?;
            let _ = std::fs::remove_file(path);
        }
        Ok(latest)
    }

    /// An admission and its new automatic obligations become visible together.
    /// Deliver the returned responsibility only after a successful commit.
    pub fn admit_with_completion(
        &self,
        record: super::Publication<'_>,
    ) -> Result<(super::Admission, Option<Pending>)> {
        let mut db = self.writer()?;
        let tx = self.initialize(&mut db)?;
        let ids = record.identifiers();
        let proof = super::pmlr::verify(&tx, record).map_err(|e| self.problem(e))?;
        let before = match super::resolve(&tx, ids.clone(), record, proof.as_ref(), None)
            .map_err(|e| self.problem(e))?
        {
            super::RecordMatch::Matched(paper) => Some(paper),
            _ => None,
        };
        let result = super::admit_record(&tx, record, ids, None).map_err(|e| self.problem(e))?;
        let pending = match &result {
            super::Admission::Created(paper)
            | super::Admission::Supplemented { paper, .. }
            | super::Admission::Promoted { paper, .. } => {
                self.record_increment(&tx, before.as_ref(), paper)?
            }
            _ => None,
        };
        tx.commit().map_err(|e| self.problem(e))?;
        Ok((result, pending))
    }

    /// Call inside the writer transaction with the Paper at both boundaries.
    pub(super) fn record_increment(
        &self,
        db: &Connection,
        before: Option<&Paper>,
        after: &Paper,
    ) -> Result<Option<Pending>> {
        let excluded: Vec<_> = before.into_iter().flat_map(plan).map(|(t, _)| t).collect();
        if !plan(after)
            .iter()
            .any(|(t, covered)| !*covered && !excluded.contains(t))
        {
            return Ok(None);
        }
        self.record(db, after, Mode::Automatic { excluded })
            .map(Some)
    }

    pub(crate) fn record_completion(&self, paper_id: Uuid, mode: Mode) -> Result<Pending> {
        let mut db = self
            .open_existing(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_paper(paper_id))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let paper = read_paper(&tx, paper_id)
            .optional()
            .map_err(|e| self.problem(e))?
            .ok_or_else(|| self.missing_paper(paper_id))?;
        if let Mode::Refresh { doi } = &mode
            && doi.iter().any(|raw| {
                !super::normalize_doi(raw)
                    .is_some_and(|key| paper.direct_identifiers.contains(&key))
            })
        {
            return Err(Error::new(
                ErrorKind::InvalidQuery,
                "刷新目标须为该文献的 DOI",
                &self.path,
            ));
        }
        let pending = self.record(&tx, &paper, mode)?;
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(pending)
    }

    fn record(&self, db: &Connection, paper: &Paper, mode: Mode) -> Result<Pending> {
        let completion_id = Uuid::new_v4();
        let mut summary = Summary {
            completion_id,
            paper_id: paper.paper_id,
            mode,
            delivery: Delivery::Recorded,
            delivery_cause: None,
            execution_problem: None,
            current: None,
            state: State::Recorded,
            attempts: vec![],
            recorded_at_ms: now(),
            finished_at_ms: None,
        };
        summary.current = summary.next(paper);
        db.execute(
            "INSERT INTO completions VALUES(?1,?2,?3)",
            params![
                completion_id,
                paper.paper_id,
                encode(&summary).map_err(|e| self.problem(e))?
            ],
        )
        .map_err(|e| self.problem(e))?;
        Ok(Pending {
            completion_id,
            _owner: self.claim_owner(self.completion_owner(completion_id, true))?,
        })
    }

    pub async fn execute_completion(
        &self,
        paper_id: Uuid,
        mode: Mode,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<Summary> {
        let pending = self.record_completion(paper_id, mode)?;
        self.run_completion(pending.completion_id, client, wait, || {})
            .await
    }

    pub(crate) async fn run_completion(
        &self,
        id: Uuid,
        client: &Coordinator,
        wait: Wait,
        accepted: impl FnOnce(),
    ) -> Result<Summary> {
        let mut db = self
            .open_existing(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.problem(id))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let mut summary = self.read_completion(&tx, id)?;
        if summary.state != State::Recorded {
            return Err(self.problem("不能重复接管补全"));
        }
        let paper_id = summary.paper_id;
        let paper = read_paper(&tx, paper_id)
            .optional()
            .map_err(|e| self.problem(e))?
            .ok_or_else(|| self.missing_paper(paper_id))?;
        let _owner = self.claim_owner(self.completion_owner(id, false))?;
        summary.delivery = Delivery::Accepted;
        summary.state = State::Running;
        let mut next = summary.next(&paper);
        if next.is_none() {
            summary.settle();
        }
        summary.current = next.clone();
        self.save_completion(&tx, &summary)?;
        tx.commit().map_err(|e| self.problem(e))?;
        accepted();
        while let Some(target) = next {
            let LookupTarget::Direct(Identifier::Doi(doi)) = &target.key else {
                unreachable!()
            };
            let exact = crossref::Exact::new(std::slice::from_ref(doi))
                .map_err(|_| self.problem("无效 DOI"))?;
            let mut evidence = None;
            let groups = exact
                .fetch(client, wait.clone(), |page| {
                    evidence = page.rows.first().and_then(|r| r.evidence.clone());
                    Ok(())
                })
                .await?;
            let group = &groups[0];
            let tx = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| self.problem(e))?;
            let mut attempt = Attempt {
                target,
                status: group.targets[0].status,
                problem: group.problems.first().copied().map(Problem::Provider),
            };
            let original = read_paper(&tx, paper_id)
                .optional()
                .map_err(|e| self.problem(e))?;
            if let Some(paper) =
                original.filter(|p| plan(p).iter().any(|(t, _)| *t == attempt.target))
            {
                if let Some(record) = evidence {
                    let result = record
                        .with_publication(|r| {
                            super::admit_record(&tx, r, r.identifiers(), Some(paper_id))
                        })
                        .map_err(|e| self.problem(e))?;
                    match result {
                        super::Admission::Conflict(conflict) => {
                            attempt.status = LookupStatus::Failed;
                            attempt.problem = Some(Problem::Conflict(conflict));
                        }
                        super::Admission::InsufficientEvidence => {
                            attempt.status = LookupStatus::Failed;
                            attempt.problem = Some(Problem::InsufficientEvidence);
                        }
                        _ => (),
                    }
                } else if let Some(empty) = group.empty_coverage().next() {
                    super::metadata::apply_empty(&tx, paper, &empty)
                        .map_err(|e| self.problem(e))?;
                }
                summary.attempts.push(attempt);
                let paper = read_paper(&tx, paper_id).map_err(|e| self.problem(e))?;
                next = summary.next(&paper);
            } else {
                attempt.status = LookupStatus::Failed;
                attempt.problem = Some(Problem::TargetLost);
                summary.attempts.push(attempt);
                next = None;
            }
            if next.is_some() && wait.cancel.is_cancelled() {
                summary.state = State::Cancelled;
                summary.finished_at_ms = Some(now());
                next = None;
            } else if next.is_none()
                || matches!(
                    summary.attempts.last().and_then(|a| a.problem.as_ref()),
                    Some(Problem::Provider(crossref::Problem::Transport(
                        crate::provider::Failure::BudgetExhausted
                    )))
                )
            {
                next = None;
                summary.settle();
            }
            summary.current = next.clone();
            self.save_completion(&tx, &summary)?;
            tx.commit().map_err(|e| self.problem(e))?;
        }
        Ok(summary)
    }

    fn save_completion(&self, db: &Connection, summary: &Summary) -> Result<()> {
        db.execute(
            "UPDATE completions SET summary=?2 WHERE completion_id=?1",
            params![
                summary.completion_id,
                encode(summary).map_err(|e| self.problem(e))?
            ],
        )
        .map_err(|e| self.problem(e))?;
        Ok(())
    }
}
