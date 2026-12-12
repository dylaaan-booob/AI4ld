//! A non-bibliographic Search uses the same execution owner, history and cancellation.
use super::*;
use crate::library::sources::{SourceEvidence, SourceResults, SourceStatus};

pub(super) fn save_rows<T: Serialize>(
    db: &Connection,
    id: Uuid,
    rows: &[T],
) -> rusqlite::Result<()> {
    save_rows_at(db, id, 0, rows)
}

fn save_rows_at<T: Serialize>(
    db: &Connection,
    id: Uuid,
    offset: usize,
    rows: &[T],
) -> rusqlite::Result<()> {
    let mut st =
        db.prepare("INSERT INTO discovery_results(search_id,position,detail) VALUES(?1,?2,?3)")?;
    for (position, item) in rows.iter().enumerate() {
        st.execute(params![id, (offset + position) as i64, encode(item)?])?;
    }
    Ok(())
}

impl Library {
    pub(super) fn discovery_rows<T: DeserializeOwned>(
        &self,
        id: Uuid,
        kind: &str,
        page: Page,
    ) -> Result<Vec<T>> {
        let db = self.reader()?.ok_or_else(|| self.missing_search(id))?;
        let tx = db.unchecked_transaction().map_err(|e| self.problem(e))?;
        if self.read_summary(&tx, id)?.kind != kind {
            return Err(crate::provider::invalid("检索类型与所请求的结果不符"));
        }
        let mut stmt = tx.prepare(
            "SELECT detail FROM discovery_results WHERE search_id=?1 ORDER BY position LIMIT ?2 OFFSET ?3"
        ).map_err(|e|self.problem(e))?;
        stmt.query_map(params![id, page.limit, page.offset], |row| decode(row, 0))
            .and_then(|rows| rows.collect())
            .map_err(|e| self.problem(e))
    }

    pub fn search_sources(&self, id: Uuid, page: Page) -> Result<Vec<SourceEvidence>> {
        self.discovery_rows(id, "source_lookup", page)
    }

    pub fn search_terms(&self, id: Uuid, page: Page) -> Result<Vec<concept::Term>> {
        self.discovery_rows(id, "concept", page)
    }

    pub(super) async fn execute_concept_search(
        &self,
        db: &mut Connection,
        summary: &mut Summary,
        lookup: concept::Lookup,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<()> {
        let result = self
            .verify_while_open(summary.session_id, async {
                Ok(lookup.fetch(client, wait).await)
            })
            .await?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        self.read_summary(&tx, summary.search_id)?;
        save_rows(&tx, summary.search_id, &result.terms).map_err(|e| self.problem(e))?;
        summary.valid = result.terms.len() as u64;
        summary.retrieved = result.retrieved;
        summary.limited = result.limited;
        settle(summary, &result.report.problems);
        summary.concept = Some(result.report);
        self.update_summary(&tx, summary)?;
        tx.commit().map_err(|e| self.problem(e))
    }

    pub(super) async fn execute_source_search(
        &self,
        db: &mut Connection,
        summary: &mut Summary,
        lookup: SourceLookup,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<()> {
        let mut result = self
            .verify_while_open(summary.session_id, async {
                match lookup.fetch(self, client, wait).await {
                    Err(error) => {
                        let problem = match error.kind {
                            ErrorKind::UnsupportedRegistryFormat => {
                                pages::Problem::UnsupportedRegistryFormat
                            }
                            ErrorKind::InvalidRegistry => pages::Problem::InvalidRegistry,
                            _ => pages::Problem::Transport(crate::provider::Failure::LocalResource),
                        };
                        Ok(SourceResults::registry_failure(problem))
                    }
                    result => result,
                }
            })
            .await?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        self.read_summary(&tx, summary.search_id)?;
        summary.valid = result.sources.len() as u64;
        self.record_sources(&tx, &lookup, &mut result)?;
        save_rows(&tx, summary.search_id, &result.sources).map_err(|e| self.problem(e))?;
        let report = result.report;
        summary.retrieved = report.retrieved;
        summary.limited = report.limited;
        settle(summary, &report.problems);
        summary.confirmed = u64::from(report.status == SourceStatus::Confirmed);
        summary.source_lookup = Some(report);
        self.update_summary(&tx, summary)?;
        tx.commit().map_err(|e| self.problem(e))
    }
}

impl Library {
    pub fn search_counts(&self, id: Uuid, page: Page) -> Result<Vec<openalex::RequestCount>> {
        self.discovery_rows(id, "count", page)
    }

    pub(super) async fn execute_count(
        &self,
        db: &mut Connection,
        summary: &mut Summary,
        plan: openalex::KeywordPlan,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<()> {
        let mut counts = vec![];
        let mut samples = std::collections::HashSet::new();
        let mut duplicate = false;
        if plan.empty() {
            settle(summary, &[]);
            return self.update_summary(db, summary);
        }
        for (index, params) in plan.count_requests().enumerate() {
            let part = self
                .verify_while_open(summary.session_id, async {
                    Ok(openalex::count(client, wait.clone(), params).await)
                })
                .await?;
            let aggregate = summary.aggregate.as_mut().expect("recorded count plan");
            let mut problem = part.problem;
            if let Some(total) = part.work_count {
                counts.push(total);
                aggregate.verified += 1;
            }
            if let Some(id) = &part.sample_work_id {
                duplicate |= !samples.insert(id.clone());
            }
            if aggregate.verified == aggregate.planned {
                aggregate.possible_overlap = duplicate || plan.possible_overlap(&counts);
                if duplicate {
                    problem = Some(pages::Problem::Duplicate);
                } else if aggregate.possible_overlap {
                    problem = Some(pages::Problem::PossibleOverlap);
                } else {
                    aggregate.work_count = counts.iter().try_fold(0_u64, |n, v| n.checked_add(*v));
                    if aggregate.work_count.is_none() {
                        problem = Some(pages::Problem::TotalExceeded);
                    }
                }
            }
            if problem.is_some() || aggregate.verified == aggregate.planned {
                settle(summary, problem.as_slice());
            }
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| self.problem(e))?;
            self.read_summary(&tx, summary.search_id)?;
            save_rows_at(&tx, summary.search_id, index, &[part]).map_err(|e| self.problem(e))?;
            self.update_summary(&tx, summary)?;
            tx.commit().map_err(|e| self.problem(e))?;
            if summary.first_problem.is_some() {
                break;
            }
        }
        Ok(())
    }
}

fn settle(summary: &mut Summary, problems: &[pages::Problem]) {
    summary.first_problem = problems.first().copied();
    summary.state = if problems.contains(&pages::Problem::Transport(
        crate::provider::Failure::Cancelled,
    )) {
        State::Cancelled
    } else if summary.first_problem.is_none() {
        State::Completed
    } else if summary.valid > 0 || summary.aggregate.as_ref().is_some_and(|a| a.verified > 0) {
        State::Partial
    } else {
        State::Failed
    };
    summary.finished_at_ms = Some(now());
}
