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
                    Err(error) => Ok(SourceResults::registry_error(error)),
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
        let numbers = result.journal_numbers();
        summary.retrieved = result.report.retrieved;
        summary.limited = result.report.limited;
        summary.confirmed = u64::from(result.report.status == SourceStatus::Confirmed);
        summary.source_lookup = Some(result.report.clone());
        if numbers.is_empty() {
            settle(summary, &result.report.problems);
            self.update_summary(&tx, summary)?;
            return tx.commit().map_err(|e| self.problem(e));
        }
        // Preserve the rows on executor loss, but keep waiters attached through adoption.
        self.update_summary(&tx, summary)?;
        tx.commit().map_err(|e| self.problem(e))?;
        if let Err(error) = self.adopt_journal_numbers(numbers) {
            summary.preference_warning =
                Some(Box::new(crate::library::sources::preference_warning(error)));
        }
        settle(summary, &result.report.problems);
        self.update_summary(db, summary)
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
            }
            if let Some(id) = &part.sample_work_id {
                duplicate |= !samples.insert(id.clone());
            }
            problem = problem.or_else(|| aggregate.verify_total(&plan, &counts, duplicate));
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

impl Library {
    pub fn search_group_pages(&self, id: Uuid, page: Page) -> Result<Vec<openalex::GroupPage>> {
        self.discovery_rows(id, "group", page)
    }

    pub fn search_groups(
        &self,
        id: Uuid,
        part: Option<usize>,
        page: Page,
    ) -> Result<Vec<openalex::Bucket>> {
        let db = self.reader()?.ok_or_else(|| self.missing_search(id))?;
        let tx = db.unchecked_transaction().map_err(|e| self.problem(e))?;
        let summary = self.read_summary(&tx, id)?;
        if summary.kind != "group" {
            return Err(crate::provider::invalid("检索类型与所请求的结果不符"));
        }
        let planned = summary.aggregate.unwrap().planned;
        if part.is_some_and(|n| n == 0 || n > planned) {
            return Err(crate::provider::invalid("分项序号超出计划范围"));
        }
        let selected = part.unwrap_or(usize::from(planned == 1));
        let mut st=tx.prepare("SELECT detail FROM aggregate_groups WHERE search_id=?1 AND part=?2 ORDER BY position LIMIT ?3 OFFSET ?4").map_err(|e|self.problem(e))?;
        st.query_map(params![id, selected as i64, page.limit, page.offset], |r| {
            decode(r, 0)
        })
        .and_then(|rows| rows.collect())
        .map_err(|e| self.problem(e))
    }

    pub(super) async fn execute_groups(
        &self,
        db: &mut Connection,
        summary: &mut Summary,
        (plan, grouping): (openalex::KeywordPlan, openalex::Grouping),
        client: &Coordinator,
        wait: Wait,
    ) -> Result<()> {
        if plan.empty() {
            settle(summary, &[]);
            return self.update_summary(db, summary);
        }
        let mut page_index = 0;
        let mut counts = vec![];
        let mut global_problem = None;
        let mut parts = vec![];
        let mut observed_works = HashMap::new();
        let mut duplicate = false;
        for (index, params) in plan.aggregate_requests().enumerate() {
            let mut walk = openalex::Walk::default();
            let mut cursor = String::from("*");
            let mut offset = 0;
            loop {
                let (mut page, mut groups) = self
                    .verify_while_open(summary.session_id, async {
                        Ok(grouping
                            .fetch(client, wait.clone(), index + 1, params.clone(), &cursor)
                            .await)
                    })
                    .await?;
                let aggregate = summary.aggregate.as_mut().expect("recorded group plan");
                if grouping.all_groups
                    && let Err(problem) = walk.check(&page, &groups)
                {
                    page.problem = Some(problem);
                    groups.clear();
                    if problem == pages::Problem::TotalChanged {
                        aggregate.work_count = None
                    }
                }
                if aggregate.planned > 1 && grouping.group_by.iter().any(|f| f == "ids.openalex") {
                    duplicate |= groups
                        .iter()
                        .any(|b| b.repeated_work(page.part, &mut observed_works));
                }
                if cursor == "*"
                    && let Some(total) = page.work_count
                {
                    counts.push(total);
                    global_problem = aggregate.verify_total(&plan, &counts, duplicate);
                } else if duplicate {
                    aggregate.possible_overlap = true;
                    aggregate.work_count = None;
                    global_problem = Some(pages::Problem::Duplicate);
                }
                if !plan.matches_groups(index, &groups) {
                    page.problem = Some(pages::Problem::OutOfScope);
                    aggregate.work_count = None;
                    aggregate.verified = counts.len().saturating_sub(1);
                }
                summary.retrieved += page.groups_count.unwrap_or_default() as u64;
                summary.valid += groups.len() as u64;
                summary.limited |= page.limited || groups.iter().any(openalex::Bucket::truncated);
                let more = grouping.all_groups && page.next_cursor.is_some();
                if page.problem.is_none() && !more && aggregate.planned == 1 {
                    aggregate.groups_count = Some(offset + groups.len());
                }
                let mut merged = None;
                let last = !more && index + 1 == aggregate.planned;
                if page.problem.is_none() && aggregate.planned > 1 {
                    if summary.limited {
                        parts.clear();
                        if last {
                            global_problem.get_or_insert(pages::Problem::PossiblyTruncated);
                        }
                    } else if global_problem.is_none() {
                        parts.extend_from_slice(&groups);
                        if last {
                            match grouping.merge(std::mem::take(&mut parts)) {
                                Ok((rows, limited)) => {
                                    summary.limited |=
                                        limited || rows.iter().any(openalex::Bucket::truncated);
                                    aggregate.groups_count = Some(rows.len());
                                    merged = Some(rows);
                                }
                                Err(p) => global_problem = Some(p),
                            }
                        }
                    }
                }
                if page.problem.is_some() || last {
                    settle(summary, page.problem.or(global_problem).as_slice());
                }
                let tx = db
                    .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                    .map_err(|e| self.problem(e))?;
                self.read_summary(&tx, summary.search_id)?;
                save_buckets(&tx, summary.search_id, page.part, offset, &groups)
                    .map_err(|e| self.problem(e))?;
                if let Some(rows) = merged {
                    save_buckets(&tx, summary.search_id, 0, 0, &rows)
                        .map_err(|e| self.problem(e))?;
                }
                save_rows_at(
                    &tx,
                    summary.search_id,
                    page_index,
                    std::slice::from_ref(&page),
                )
                .map_err(|e| self.problem(e))?;
                self.update_summary(&tx, summary)?;
                tx.commit().map_err(|e| self.problem(e))?;
                page_index += 1;
                if summary.first_problem.is_some() {
                    return Ok(());
                }
                let Some(next) = page.next_cursor.filter(|_| more) else {
                    break;
                };
                cursor = next;
                offset += groups.len();
            }
        }
        Ok(())
    }
}

fn save_buckets(
    db: &Connection,
    id: Uuid,
    part: usize,
    offset: usize,
    rows: &[openalex::Bucket],
) -> rusqlite::Result<()> {
    let mut st = db.prepare(
        "INSERT INTO aggregate_groups(search_id,part,position,detail) VALUES(?1,?2,?3,?4)",
    )?;
    for (pos, row) in rows.iter().enumerate() {
        st.execute(params![
            id,
            part as i64,
            (offset + pos) as i64,
            encode(row)?
        ])?;
    }
    Ok(())
}
