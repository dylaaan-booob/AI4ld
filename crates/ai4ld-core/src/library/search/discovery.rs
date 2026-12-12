//! A non-bibliographic Search uses the same execution owner, history and cancellation.
use super::*;
use crate::library::sources::{SourceEvidence, SourceResults, SourceStatus};

pub(super) fn save_rows<T: Serialize>(
    db: &Connection,
    id: Uuid,
    rows: &[T],
) -> rusqlite::Result<()> {
    let mut st =
        db.prepare("INSERT INTO discovery_results(search_id,position,detail) VALUES(?1,?2,?3)")?;
    for (position, item) in rows.iter().enumerate() {
        st.execute(params![id, position as i64, encode(item)?])?;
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

fn settle(summary: &mut Summary, problems: &[pages::Problem]) {
    summary.first_problem = problems.first().copied();
    summary.state = if problems.contains(&pages::Problem::Transport(
        crate::provider::Failure::Cancelled,
    )) {
        State::Cancelled
    } else if summary.first_problem.is_none() {
        State::Completed
    } else if summary.valid > 0 {
        State::Partial
    } else {
        State::Failed
    };
    summary.finished_at_ms = Some(now());
}
