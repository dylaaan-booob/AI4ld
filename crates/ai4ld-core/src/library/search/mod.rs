//! An active Search commits each accepted page independently of its final outcome.
use super::sources::{SourceLookup, SourceReport, SourceTarget};
use super::{Evidence, Identifier, IdentityConflict, Library, RecordMatch};
use crate::{
    Error, ErrorKind, Result,
    provider::{
        Coordinator, Wait, arxiv, concept, crossref, europe_pmc, openalex, opencitations, pages,
        pmlr, pubmed, rxiv, wos,
    },
};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::HashMap, fs, os::unix::fs::OpenOptionsExt};
use uuid::Uuid;

mod batch;
mod conference;
mod discovery;
pub(super) mod publication;
mod screening;
pub use conference::ConferenceOutcome;
pub use publication::PublicationOutcome;
#[cfg(test)]
mod tests;
pub use screening::*;

pub(super) const SCHEMA: &str = include_str!("schema.sql");

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Query {
    Concept(concept::Lookup),
    SourceLookup(SourceLookup),
    PubmedRelated {
        pmid: String,
        limit: Option<u64>,
    },
    PubmedCitation {
        pmid: String,
        direction: opencitations::Direction,
        limit: Option<u64>,
    },
    EuropePmcCitation {
        seed: pages::TargetKey,
        direction: opencitations::Direction,
        limit: Option<u64>,
    },
    WosKeyword(Box<wos::Keyword>),
    PubmedKeyword(Box<pubmed::Keyword>),
    EuropePmcDoiExact {
        doi: Vec<String>,
    },
    PubmedExact {
        pmid: Vec<String>,
        doi: Vec<String>,
    },
    EuropePmcExact {
        key: Vec<String>,
    },
    #[serde(rename = "opencitations_citation")]
    OpenCitationsCitation {
        seed: opencitations::Seed,
        direction: opencitations::Direction,
        limit: Option<u64>,
    },
    #[serde(rename = "openalex_keyword")]
    OpenAlexKeyword(Box<openalex::Keyword>),
    #[serde(rename = "openalex_count")]
    OpenAlexCount(Box<openalex::Keyword>),
    #[serde(rename = "openalex_group")]
    OpenAlexGroup {
        #[serde(flatten)]
        conditions: Box<openalex::Keyword>,
        #[serde(flatten)]
        grouping: openalex::Grouping,
    },
    EuropePmcKeyword(Box<europe_pmc::Keyword>),
    ArxivKeyword(Box<arxiv::Keyword>),
    RxivInterval(rxiv::Interval),
    RxivExact {
        server: rxiv::Server,
        doi: Vec<String>,
    },
    ArxivExact {
        id: Vec<String>,
    },
    PmlrExact {
        article: Vec<String>,
    },
    CrossrefExact {
        doi: Vec<String>,
    },
    #[serde(rename = "openalex_exact")]
    OpenAlexExact {
        work_id: Vec<String>,
        doi: Vec<String>,
    },
    #[serde(rename = "openalex_citation")]
    OpenAlexCitation {
        seed: pages::TargetKey,
        direction: openalex::Citation,
        limit: Option<u64>,
    },
    #[serde(rename = "openalex_related")]
    OpenAlexRelated {
        seed: pages::TargetKey,
        limit: Option<u64>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Recorded,
    Running,
    Completed,
    Partial,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    Recorded,
    Accepted,
    Unconfirmed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionProblem {
    HandoffFailed,
    ExecutorLost,
    LocalFailure(String),
}

impl ExecutionProblem {
    pub(super) fn local(error: &Error) -> Self {
        Self::LocalFailure(match &error.cause {
            Some(cause) => format!("{}（{cause}）", error.message),
            None => error.message.clone(),
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Summary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wos: Option<wos::Report>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aggregate: Option<openalex::Aggregate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_lookup: Option<SourceReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concept: Option<concept::Report>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub empty_scope: bool,
    pub delivery: Delivery,
    pub execution_problem: Option<ExecutionProblem>,
    pub session_id: Uuid,
    pub search_id: Uuid,
    pub provider: String,
    pub kind: String,
    pub state: State,
    pub started_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub retrieved: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub included: Option<u64>,
    pub relations: u64,
    pub unresolved_relations: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub limited: bool,
    pub matched_papers: i64,
    pub distinct_candidates: i64,
    pub confirmed: u64,
    pub new_candidates: u64,
    pub valid: u64,
    pub first_problem: Option<pages::Problem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_delivery_problem: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preference_warning: Option<Box<Error>>,
}

impl Summary {
    fn has_results(&self) -> bool {
        self.retrieved > 0 || self.aggregate.as_ref().is_some_and(|a| a.verified > 0)
    }
}

#[derive(Serialize, Deserialize)]
struct RecordedQuery {
    #[serde(flatten)]
    query: Query,
    effective_scope: Option<openalex::Scope>,
}

#[derive(Debug, Serialize)]
pub struct Search {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_scope: Option<openalex::Scope>,
    #[serde(flatten)]
    pub summary: Summary,
    pub query: Query,
    pub groups: Vec<pages::Group>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Pending,
    Excluded,
    Selected,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchStatus {
    CluesOnly,
    Unmatched,
    Matched,
    Conflict,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Candidate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wos: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<pages::Problem>,
    pub match_status: MatchStatus,
    pub session_id: Uuid,
    pub latest_result: Uuid,
    pub paper_id: Option<Uuid>,
    pub conflict: Option<IdentityConflict>,
    pub candidate_id: Uuid,
    pub decision: Decision,
    pub title: Option<String>,
    pub authors: Vec<Option<String>>,
    pub source_name: Option<String>,
    pub doi: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RelationPosition {
    pub group: usize,
    pub page: usize,
    pub index: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SearchResult {
    /// Jointly verified identities, distinct from this occurrence's own fields.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wos_identifiers: Vec<Identifier>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending_identity: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relation: Option<RelationPosition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_id: Option<String>,
    pub result_id: Uuid,
    pub paper_id: Option<Uuid>,
    pub conflict: Option<IdentityConflict>,
    pub search_id: Uuid,
    pub group: usize,
    pub page: usize,
    pub index: usize,
    pub candidate_id: Option<Uuid>,
    pub first: bool,
    pub title: Option<String>,
    pub doi: Option<String>,
    pub problem: Option<pages::Problem>,
}

impl SearchResult {
    // Withdrawn and unresolved Crossref claims remain visible in history,
    // but cannot supply a link for conflict checks, merging or admission.
    fn can_bind(&self, evidence: &Evidence) -> bool {
        !self.pending_identity
            && !(evidence.discovery.wos.is_some() && self.conflict.is_some())
            && !(evidence.source.provider == "crossref"
                && matches!(
                    self.conflict.as_ref().map(|c| &c.reason),
                    Some(
                        super::ConflictReason::TargetMismatch
                            | super::ConflictReason::IncompleteEvidence
                    )
                ))
    }
}

#[derive(Debug, Serialize)]
pub struct ResultDetail {
    #[serde(flatten)]
    pub result: SearchResult,
    pub evidence: Option<Evidence>,
}

#[derive(Clone, Copy)]
pub struct Page {
    pub offset: u32,
    pub limit: u32,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            offset: 0,
            limit: 50,
        }
    }
}

pub(super) fn encode(value: &impl Serialize) -> rusqlite::Result<String> {
    serde_json::to_string(value).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
}

pub(super) fn decode<T: DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    serde_json::from_str(&row.get::<_, String>(index)?).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, Box::new(e))
    })
}

pub(super) fn now() -> u64 {
    std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_millis() as u64
}

impl Library {
    /// Stop this verification subscription if another process deletes its session.
    async fn verify_while_open<T>(
        &self,
        session: Uuid,
        request: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let deleted = async {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                self.session(session)?;
            }
        };
        tokio::select! {
            result = request => result,
            error = deleted => error,
        }
    }

    pub async fn execute_search(
        &self,
        session_id: Uuid,
        search_id: Uuid,
        query: Query,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<Summary> {
        let recording = self.record_search(session_id, search_id, query)?;
        let execution = self.start_search(search_id)?;
        drop(recording);
        execution.execute(client, wait).await
    }

    pub(crate) fn record_search(
        &self,
        session_id: Uuid,
        search_id: Uuid,
        query: Query,
    ) -> Result<tempfile::NamedTempFile> {
        let effective_scope = match &query {
            Query::EuropePmcKeyword(q) => {
                Some(q.scope.resolve(&self.path.with_file_name("config.toml"))?)
            }
            Query::WosKeyword(q) => Some(
                openalex::Scope::Journal {
                    source_id: None,
                    issn: q.issn.clone(),
                }
                .resolve(&self.path.with_file_name("config.toml"))?,
            ),
            Query::PubmedKeyword(q) => Some(
                openalex::Scope::Journal {
                    source_id: None,
                    issn: q.issn.clone(),
                }
                .resolve(&self.path.with_file_name("config.toml"))?,
            ),
            Query::OpenAlexKeyword(q)
            | Query::OpenAlexCount(q)
            | Query::OpenAlexGroup { conditions: q, .. } => {
                Some(q.scope.resolve(&self.path.with_file_name("config.toml"))?)
            }
            _ => None,
        };
        let plan = query.validate(effective_scope.as_ref())?;
        let mut db = self
            .open_existing(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_session(session_id))?;
        db.pragma_update(None, "foreign_keys", true)
            .map_err(|e| self.problem(e))?;
        let summary = Summary {
            wos: match &plan {
                Plan::WosKeyword(q) => Some(wos::Report {
                    native: q.native.clone(),
                    batch: None,
                    total: None,
                    limit: q.limit,
                }),
                _ => None,
            },
            aggregate: match &plan {
                Plan::Count(q) | Plan::Group(q, _) => Some(openalex::Aggregate {
                    planned: q.aggregate_requests().len(),
                    ..Default::default()
                }),
                _ => None,
            },
            source_lookup: None,
            concept: None,
            delivery: Delivery::Recorded,
            execution_problem: None,
            session_id,
            search_id,
            provider: query.provider().into(),
            kind: query.kind().into(),
            empty_scope: matches!(&plan, Plan::Keyword(q) | Plan::Count(q) | Plan::Group(q,_) if q.empty())
                || matches!(&plan, Plan::WosKeyword(q) if q.issn.is_empty())
                || matches!(&plan, Plan::PubmedKeyword(q) if q.empty())
                || matches!(&plan, Plan::EuropePmcKeyword(q) if q.empty()),
            limited: false,
            state: State::Recorded,
            started_at_ms: now(),
            finished_at_ms: None,
            retrieved: 0,
            included: matches!(
                &query,
                Query::RxivInterval(_)
                    | Query::EuropePmcCitation { .. }
                    | Query::PubmedCitation { .. }
                    | Query::PubmedRelated { .. }
            )
            .then_some(0),
            relations: 0,
            unresolved_relations: 0,
            valid: 0,
            first_problem: None,
            first_delivery_problem: None,
            preference_warning: None,
            matched_papers: 0,
            distinct_candidates: 0,
            confirmed: 0,
            new_candidates: 0,
        };
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        if let Some(openalex::Scope::Journal {
            source_id: Some(ids),
            ..
        }) = &effective_scope
        {
            for id in ids {
                let identities = super::sources::identities(&tx, &SourceTarget::Id(id.clone()))
                    .map_err(|e| self.problem(e))?;
                if !matches!(identities.as_slice(), [(source, kind)] if source == id && kind == "journal")
                {
                    return Err(crate::provider::invalid(
                        "所选期刊身份未核实或来源类型存在冲突",
                    ));
                }
            }
        }
        let inserted = tx
            .execute(
                "INSERT INTO searches(search_id,session_id,summary,query)
             SELECT ?1,?2,?3,?4 WHERE EXISTS(SELECT 1 FROM search_sessions WHERE session_id=?2)",
                params![
                    search_id,
                    session_id,
                    encode(&summary).map_err(|e| self.problem(e))?,
                    encode(&RecordedQuery {
                        query,
                        effective_scope
                    })
                    .map_err(|e| self.problem(e))?
                ],
            )
            .map_err(|e| self.problem(e))?;
        if inserted == 0 {
            return Err(self.missing_session(session_id));
        }
        let owner = self.claim_search(&summary)?;
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(owner)
    }

    pub(crate) fn start_search(&self, search_id: Uuid) -> Result<Execution<'_>> {
        let mut db = self
            .open_existing(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_search(search_id))?;
        db.pragma_update(None, "foreign_keys", true)
            .map_err(|e| self.problem(e))?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let mut summary = self.read_summary(&tx, search_id)?;
        if summary.state != State::Recorded {
            return Err(self.problem("不能重复接管检索"));
        }
        let query: RecordedQuery = tx
            .query_row(
                "SELECT query FROM searches WHERE search_id=?1",
                [search_id],
                |r| decode(r, 0),
            )
            .map_err(|e| self.problem(e))?;
        let exact = query.query.validate(query.effective_scope.as_ref())?;
        let mut original = HashMap::new();
        for key in exact.identities() {
            if let Some(owner) = super::owner(&tx, &key).map_err(|e| self.problem(e))? {
                original.insert(key, owner);
            } else if matches!(key, Identifier::Doi(_))
                && let Some(id) = tx.query_row(
                    "SELECT paper_id FROM revision_links WHERE target=?1 AND paper_id IS NOT NULL",
                    [&key],
                    |r| r.get(0),
                ).optional().map_err(|e| self.problem(e))?
            {
                original.insert(key, id);
            }
        }
        summary.delivery = Delivery::Accepted;
        summary.state = State::Running;
        let owner = self.claim_search(&summary)?;
        self.update_summary(&tx, &summary)?;
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(Execution {
            owner,
            library: self,
            db,
            summary,
            exact,
            original,
        })
    }

    fn update_summary(&self, db: &Connection, summary: &Summary) -> Result<()> {
        db.execute(
            "UPDATE searches SET summary=?2 WHERE search_id=?1",
            params![
                summary.search_id,
                encode(summary).map_err(|e| self.problem(e))?
            ],
        )
        .map_err(|e| self.problem(e))?;
        if summary.provider == "crossref" && summary.state != State::Running {
            revisions::retire(db, summary.search_id).map_err(|e| self.problem(e))?;
        }
        Ok(())
    }

    fn search_owner(&self, summary: &Summary) -> std::path::PathBuf {
        let stage = if summary.state == State::Recorded {
            "submit"
        } else {
            "execute"
        };
        self.path
            .with_file_name(format!("search-{}-{stage}.lock", summary.search_id))
    }

    fn claim_search(&self, summary: &Summary) -> Result<tempfile::NamedTempFile> {
        self.claim_owner(self.search_owner(summary))
    }

    pub(super) fn claim_owner(&self, path: std::path::PathBuf) -> Result<tempfile::NamedTempFile> {
        let file = fs::File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| self.problem(e))?;
        let path = tempfile::TempPath::try_from_path(path).map_err(|e| self.problem(e))?;
        file.try_lock().map_err(|e| self.problem(e))?;
        Ok(tempfile::NamedTempFile::from_parts(file, path))
    }

    pub(super) fn owner_lost(&self, path: &std::path::Path) -> Result<bool> {
        match fs::File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
        {
            Ok(file) => match file.try_lock_shared() {
                Err(fs::TryLockError::WouldBlock) => return Ok(false),
                Err(fs::TryLockError::Error(e)) => return Err(self.problem(e)),
                Ok(()) => (),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(self.problem(e)),
        }
        Ok(true)
    }

    // Ownership precedes publication and lasts through the last commit. A dead
    // executor cannot be replaced for this search, even by a new runtime.
    fn reconcile_search(&self, summary: &mut Summary) -> Result<bool> {
        if !matches!(summary.state, State::Recorded | State::Running) {
            return Ok(false);
        }
        let id = summary.search_id;
        let path = self.search_owner(summary);
        if !self.owner_lost(&path)? {
            return Ok(false);
        }
        // Settlement may have won between reading the first snapshot and checking the lock.
        let mut db = self
            .open_existing(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_search(id))?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let previous = summary.state.clone();
        *summary = self.read_summary(&tx, id)?;
        if summary.state == previous {
            summary.state = if summary.has_results() {
                State::Partial
            } else {
                State::Failed
            };
            summary.execution_problem = Some(if previous == State::Recorded {
                summary.delivery = Delivery::Unconfirmed;
                ExecutionProblem::HandoffFailed
            } else {
                ExecutionProblem::ExecutorLost
            });
            self.update_summary(&tx, summary)?;
            tx.commit().map_err(|e| self.problem(e))?;
            let _ = fs::remove_file(path);
        }
        Ok(true)
    }

    fn read_summary(&self, db: &Connection, id: Uuid) -> Result<Summary> {
        db.query_row(
            "SELECT summary FROM searches WHERE search_id=?1",
            [id],
            |r| decode(r, 0),
        )
        .optional()
        .map_err(|e| self.problem(e))?
        .ok_or_else(|| self.missing_search(id))
    }

    pub fn search_status(&self, id: Uuid) -> Result<Summary> {
        let mut status =
            self.read_summary(&self.reader()?.ok_or_else(|| self.missing_search(id))?, id)?;
        self.reconcile_search(&mut status)?;
        Ok(status)
    }

    fn missing_search(&self, id: Uuid) -> Error {
        Error::new(ErrorKind::SearchNotFound, "未找到检索记录", &self.path).because(id)
    }

    pub fn search(&self, id: Uuid) -> Result<Search> {
        let db = self.reader()?.ok_or_else(|| self.missing_search(id))?;
        let mut result = db
            .query_row(
                "SELECT summary,query FROM searches WHERE search_id=?1",
                [id],
                |r| {
                    let groups = db
                    .prepare(
                        "SELECT progress FROM search_groups WHERE search_id=?1 ORDER BY position",
                    )?
                    .query_map([id], |r| decode(r, 0))?
                    .collect::<rusqlite::Result<_>>()?;
                    let recorded: RecordedQuery = decode(r, 1)?;
                    Ok(Search {
                        effective_scope: recorded.effective_scope,
                        summary: decode(r, 0)?,
                        query: recorded.query,
                        groups,
                    })
                },
            )
            .optional()
            .map_err(|e| self.problem(e))?
            .ok_or_else(|| self.missing_search(id))?;
        drop(db);
        if self.reconcile_search(&mut result.summary)? {
            return self.search(id);
        }
        Ok(result)
    }

    pub fn search_result(&self, id: Uuid) -> Result<ResultDetail> {
        let db = self.reader()?.ok_or_else(|| self.missing_search(id))?;
        db.query_row(
            "SELECT summary,evidence FROM search_results WHERE result_id=?1",
            [id],
            |r| {
                Ok(ResultDetail {
                    result: decode(r, 0)?,
                    evidence: decode(r, 1)?,
                })
            },
        )
        .optional()
        .map_err(|e| self.problem(e))?
        .ok_or_else(|| self.missing_search(id))
    }

    pub fn search_results(&self, id: Uuid, first: bool, page: Page) -> Result<Vec<SearchResult>> {
        let db = self.reader()?.ok_or_else(|| self.missing_search(id))?;
        let tx = db.unchecked_transaction().map_err(|e| self.problem(e))?;
        tx.query_row(
            "SELECT 1 FROM searches WHERE search_id=?1",
            [id],
            |_| Ok(()),
        )
        .optional()
        .map_err(|e| self.problem(e))?
        .ok_or_else(|| self.missing_search(id))?;
        tx.prepare(
            "SELECT summary FROM search_results
                    WHERE search_id=?1 AND (NOT ?4 OR first) ORDER BY rowid LIMIT ?2 OFFSET ?3",
        )
        .and_then(|mut stmt| {
            stmt.query_map(params![id, page.limit, page.offset, first], |r| {
                decode(r, 0)
            })?
            .collect()
        })
        .map_err(|e| self.problem(e))
    }

    pub fn search_relations(&self, id: Uuid, page: Page) -> Result<Vec<pages::Relation>> {
        self.search_status(id)?;
        self.page("SELECT detail FROM search_relations WHERE search_id=?1 ORDER BY source_group, source_page, position LIMIT ?2 OFFSET ?3",
            params![id,page.limit,page.offset])
    }

    pub fn search_history(&self, session: Uuid, page: Page) -> Result<Vec<Summary>> {
        self.session(session)?;
        let mut history = self.page(
            "SELECT summary FROM searches WHERE session_id=?1 ORDER BY rowid LIMIT ?2 OFFSET ?3",
            params![session, page.limit, page.offset],
        )?;
        for summary in &mut history {
            self.reconcile_search(summary)?;
        }
        Ok(history)
    }

    pub fn candidates(&self, session: Uuid, page: Page) -> Result<Vec<Candidate>> {
        self.session(session)?;
        let db = self.reader()?.ok_or_else(|| self.problem(session))?;
        db.prepare(&format!(
            "{CANDIDATE} WHERE c.session_id=?1 AND c.current_id=c.candidate_id ORDER BY c.rowid LIMIT ?2 OFFSET ?3"
        ))
        .and_then(|mut stmt| {
            stmt.query_map(params![session, page.limit, page.offset], |r| {
                current(&db, r)
            })?
            .collect()
        })
        .map_err(|e| self.problem(e))
    }

    pub fn candidate(&self, id: Uuid) -> Result<Candidate> {
        let db = self.reader()?.ok_or_else(|| self.missing_search(id))?;
        db.query_row(&format!("{CANDIDATE} WHERE c.candidate_id=(SELECT current_id FROM candidates WHERE candidate_id=?1)"), [id], |r| {
            current(&db, r)
        })
        .optional()
        .map_err(|e| self.problem(e))?
        .ok_or_else(|| self.missing_search(id))
    }

    fn page<T: DeserializeOwned>(&self, sql: &str, args: impl rusqlite::Params) -> Result<Vec<T>> {
        let db = self.reader()?.ok_or_else(|| self.problem("无文献库"))?;
        db.prepare(sql)
            .and_then(|mut stmt| stmt.query_map(args, |r| decode(r, 0))?.collect())
            .map_err(|e| self.problem(e))
    }
}

fn classify(
    db: &Connection,
    summary: &mut Summary,
    original: &HashMap<Identifier, Uuid>,
    before: &mut HashMap<Uuid, super::Paper>,
    result: &mut SearchResult,
    evidence: &Evidence,
    conflict: Option<IdentityConflict>,
) -> rusqlite::Result<()> {
    let ids = if evidence.discovery.wos.is_some() {
        result.wos_identifiers.clone()
    } else {
        evidence.with_publication(|record| record.identifiers())
    };
    let current = if let Some(conflict) = conflict {
        RecordMatch::Conflict(conflict)
    } else if evidence.discovery.wos.is_some() {
        evidence.with_publication(|record| super::resolve(db, ids.clone(), record, None, None))?
    } else {
        resolve(db, evidence)?
    };
    let stale = std::iter::once(evidence)
        .chain(&evidence.linked_preprints)
        .flat_map(|e| e.with_publication(|r| r.identifiers()))
        .filter_map(|key| original.get(&key))
        .any(|id| !matches!(&current,RecordMatch::Matched(p) if *id==p.paper_id));
    let mut paper = None;
    match current {
        RecordMatch::Matched(_) | RecordMatch::Unmatched(_) if stale => {
            result.conflict = Some(IdentityConflict {
                reason: super::ConflictReason::TargetMismatch,
                owners: ids
                    .iter()
                    .map(|key| Ok((key.clone(), super::owner(db, key)?)))
                    .collect::<rusqlite::Result<_>>()?,
            });
        }
        RecordMatch::Matched(p) => paper = Some(p),
        RecordMatch::Conflict(conflict) => result.conflict = Some(conflict),
        _ => (),
    }
    let (candidate, first, conflict) = discover(
        db,
        summary.session_id,
        result.result_id,
        if evidence.discovery.wos.is_some() && result.conflict.is_some() {
            &[]
        } else {
            &ids
        },
        paper.as_ref().map(|p| p.paper_id),
        result.conflict.is_none().then_some(evidence),
        None,
    )?;
    result.conflict = result.conflict.take().or(conflict);
    if result.conflict.is_none() && !ids.is_empty() {
        summary.confirmed += 1;
        if let Some(paper) = paper {
            if unresolved_doi(evidence, result.problem) {
                // A native key may already match. Don't install aliases while the DOI is disputed.
                result.paper_id = Some(paper.paper_id);
            } else {
                let applied = if evidence.discovery.wos.is_some() {
                    evidence.with_publication(|r| {
                        super::admit_record(db, r, ids, Some(paper.paper_id))
                    })?
                } else {
                    evidence.apply_to(db, &paper)?
                };
                match applied {
                    super::Admission::Conflict(c) => {
                        result.conflict = Some(c);
                        summary.confirmed -= 1;
                    }
                    super::Admission::InsufficientEvidence => (),
                    _ => {
                        result.paper_id = Some(paper.paper_id);
                        before.entry(paper.paper_id).or_insert(paper);
                    }
                }
            }
        }
    }
    if result.conflict.is_some() {
        result.wos_identifiers.clear();
    }
    if result.can_bind(evidence) {
        revisions::index(
            db,
            summary.session_id,
            candidate,
            evidence,
            result.conflict.is_some(),
        )?;
    }
    result.candidate_id = Some(candidate);
    result.first = first;
    summary.new_candidates += u64::from(first);

    Ok(())
}

mod interval;
pub(super) mod revisions;

// Check the union of declarations against the live owners before any
// revision can add an alias. Actual writes always use individual observations.
pub(super) fn revision_conflict(
    db: &Connection,
    record: &Evidence,
    targets: impl IntoIterator<Item = String>,
) -> rusqlite::Result<Option<IdentityConflict>> {
    let mut combined = record.clone();
    combined.published_dois = targets.into_iter().collect();
    match resolve(db, &combined)? {
        RecordMatch::Conflict(conflict) => Ok(Some(conflict)),
        _ => Ok(None),
    }
}

fn save_page(
    db: &Connection,
    summary: &mut Summary,
    page: &pages::Page,
    original: &HashMap<Identifier, Uuid>,
    relations: &mut [pages::RelationRow<'_>],
    mut revisions: Option<&mut interval::Revisions>,
    crossref_batch: bool,
) -> rusqlite::Result<HashMap<Uuid, super::Paper>> {
    let mut before = HashMap::new();
    let mut bindings = if summary.wos.is_some() {
        batch::wos_bindings(db, summary.session_id, &page.rows)?
    } else {
        HashMap::new()
    };
    let plain = relations.is_empty();
    let rows = page
        .rows
        .iter()
        .filter(|_| plain)
        .map(|row| (row, None))
        .chain(
            relations
                .iter_mut()
                .filter_map(|(relation, row)| Some(((*row)?, Some(relation)))),
        );
    for (index, (row, link)) in rows.enumerate() {
        let mut result = SearchResult {
            wos_identifiers: vec![],
            pending_identity: false,
            relation: link.as_ref().map(|r| RelationPosition {
                group: r.group,
                page: r.page,
                index: r.index,
            }),
            work_id: row.work_id.clone(),
            result_id: Uuid::new_v4(),
            search_id: summary.search_id,
            group: page.group,
            page: page.index,
            index,
            paper_id: None,
            conflict: None,
            candidate_id: None,
            first: false,
            title: None,
            doi: row.doi.clone(),
            problem: row.problem,
        };
        if let Some(relation) = link {
            if let pages::RelationEvidence::EuropePmc(citation) = &mut relation.native {
                citation.verification_results.push(result.result_id);
                if relation.problem.is_none() {
                    relation.result_id = Some(result.result_id);
                }
            } else {
                relation.result_id = Some(result.result_id);
            }
        } else {
            summary.retrieved += 1;
            if let Some(included) = &mut summary.included {
                *included += 1;
            }
        }
        if let Some(evidence) = &row.evidence {
            result.title = evidence.title.clone();
        }
        if let Some(evidence) = &row.evidence
            && !(evidence.discovery.wos.is_some() && row.problem.is_some())
        {
            summary.valid += 1;
            if let Some(revisions) = revisions.as_deref_mut() {
                revisions.retain(result.result_id, evidence);
            } else if crossref_batch {
                batch::stage(db, summary, &mut result, evidence)?;
            } else {
                let conflict = if evidence.discovery.wos.is_some() {
                    match bindings.remove(&index).unwrap() {
                        Ok(ids) => {
                            result.wos_identifiers = ids;
                            None
                        }
                        Err(c) => Some(c),
                    }
                } else if evidence.discovery.rxiv.is_some() && page.rows.len() > 1 {
                    let targets = page
                        .rows
                        .iter()
                        .filter_map(|r| r.evidence.as_ref())
                        .flat_map(|r| r.published_dois.iter().cloned());
                    revision_conflict(db, evidence, targets)?
                } else if evidence.source.provider == "crossref" {
                    revisions::conflict(
                        db,
                        summary.session_id,
                        std::slice::from_ref(evidence),
                        Some(revisions::Response {
                            search: summary.search_id,
                            page: &page.rows,
                            missing: &Default::default(),
                        }),
                    )?
                } else {
                    None
                };
                classify(
                    db,
                    summary,
                    original,
                    &mut before,
                    &mut result,
                    evidence,
                    conflict,
                )?;
            }
        }
        db.execute(
            "INSERT INTO search_results
             (result_id,search_id,candidate_id,first,summary,evidence,paper_id)
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                result.result_id,
                summary.search_id,
                result.candidate_id,
                result.first,
                encode(&result)?,
                encode(&row.evidence)?,
                result.paper_id
            ],
        )?;
    }
    if !plain {
        for (relation, row) in relations {
            db.execute(
                "INSERT OR REPLACE INTO search_relations
                  (search_id,source_group,source_page,position,resolved,detail) VALUES (?1,?2,?3,?4,?5,?6)",
                params![summary.search_id, relation.group as i64, relation.page as i64, relation.index as i64,
                        relation.result_id.is_some() && row.is_some_and(|r| r.evidence.is_some()), encode(relation)?],
            )?;
        }
        (summary.relations, summary.unresolved_relations) = db.query_row(
            "SELECT count(*),count(*) FILTER (WHERE NOT resolved) FROM search_relations WHERE search_id=?1",
            [summary.search_id], |r| Ok((r.get::<_,i64>(0)? as u64, r.get::<_,i64>(1)? as u64))
        )?;
        if let Some(n) = &mut summary.included {
            *n = summary.relations;
        } else {
            summary.retrieved = summary.relations;
        }
    }
    update_counts(db, summary)?;
    Ok(before)
}

fn update_counts(db: &Connection, summary: &mut Summary) -> rusqlite::Result<()> {
    (summary.matched_papers, summary.distinct_candidates) = db.query_row(
        "SELECT count(DISTINCT paper_id), count(DISTINCT candidate_id)
         FROM search_results WHERE search_id=?1",
        [summary.search_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    db.execute(
        "UPDATE searches SET summary=?2 WHERE search_id=?1",
        params![summary.search_id, encode(summary)?],
    )?;
    Ok(())
}

fn discover(
    db: &Connection,
    session: Uuid,
    result: Uuid,
    ids: &[Identifier],
    paper_id: Option<Uuid>,
    record: Option<&Evidence>,
    verified: Option<Uuid>,
) -> rusqlite::Result<(Uuid, bool, Option<IdentityConflict>)> {
    let mut related = verified.into_iter().collect::<Vec<_>>();
    let mut primary = verified;
    for (index, key) in ids.iter().enumerate() {
        if let Some(id) = db
            .query_row(
                "SELECT current_id FROM candidate_identities
             JOIN candidates USING(candidate_id,session_id)
             WHERE session_id=?1 AND identity=?2",
                params![session, key],
                |r| r.get(0),
            )
            .optional()?
        {
            if index == 0 {
                primary = Some(id);
            }
            related.push(id);
        }
    }
    let mut conflict = None;
    if let Some(e) = record
        && !ids.is_empty()
    {
        let mut links = screening::versions(db, session, e, ids)?;
        if let Some(paper) = paper_id {
            let mut stmt = db.prepare(
                "SELECT DISTINCT c.current_id FROM identities i
                 JOIN candidate_identities k ON i.identity=k.identity
                 JOIN candidates c ON k.candidate_id=c.candidate_id
                 WHERE k.session_id=?1 AND i.paper_id=?2",
            )?;
            for id in stmt.query_map(params![session, paper], |r| r.get::<_, Uuid>(0))? {
                links.push(id?);
            }
        }
        // Resolve all known occurrences before allowing a declaration to
        // merge candidates or bind a new identity to an existing Paper.
        let mut group = related.clone();
        group.extend(&links);
        group.sort_unstable();
        group.dedup();
        if !group.is_empty() {
            let mut records = vec![e.clone()];
            for &other in &group {
                records.extend(screening::evidence(db, other)?);
            }
            if let RecordMatch::Conflict(c) = screening::resolve_set(db, &records)? {
                conflict = Some(c);
            } else {
                related = group;
            }
        }
    }
    // Preserve the conflicting occurrence for review without joining
    // decisions or installing any of the disputed aliases.
    let disputed = record.is_none() || conflict.is_some();
    if disputed {
        related = primary.into_iter().collect();
    }
    related.sort_unstable();
    related.dedup();
    let mut id = related.first().copied().unwrap_or_else(Uuid::new_v4);
    for &other in related.iter().skip(1) {
        id = screening::merge(db, id, other)?;
    }
    // Verification enriches an existing occurrence. A merge already chose
    // the latest occurrence across both candidates.
    if verified.is_none() {
        db.execute(
        "INSERT INTO candidates (candidate_id,current_id,session_id,decision,latest_result)
         VALUES(?1,?1,?2,?3,?4) ON CONFLICT(candidate_id) DO UPDATE SET latest_result=excluded.latest_result
         WHERE NOT EXISTS (SELECT 1 FROM search_results incoming JOIN search_results prior
           ON prior.result_id=candidates.latest_result
           WHERE incoming.result_id=excluded.latest_result AND incoming.rowid<prior.rowid)",
        params![id,session,encode(&Decision::Pending)?,result],
    )?;
    }
    let keys = if disputed {
        ids.first().map_or(&[][..], std::slice::from_ref)
    } else {
        ids
    };
    for key in keys {
        db.execute(
            "INSERT OR IGNORE INTO candidate_identities (session_id,identity,candidate_id) VALUES (?1,?2,?3)",
            params![session, key, id],
        )?;
    }
    if let Some(e) = record
        && !disputed
        && !ids.is_empty()
    {
        screening::index_versions(db, session, id, e)?;
        if let Some(citation) = e.with_publication(super::pmlr::Citation::from) {
            citation.store(db, None, Some(id))?;
        }
    }
    if let Some(paper) = paper_id
        && conflict.is_none()
    {
        screening::retain_bindings(db, paper, id)?;
    }
    Ok((id, related.is_empty(), conflict))
}

fn resolve(db: &Connection, evidence: &Evidence) -> rusqlite::Result<RecordMatch> {
    let matched = evidence.with_publication(|record| {
        let proof = super::pmlr::verify(db, record)?;
        super::resolve(db, record.identifiers(), record, proof.as_ref(), None)
    })?;
    if let RecordMatch::Conflict(c) = &matched
        && c.reason == super::ConflictReason::IncompatibleVersion
        && !evidence.linked_preprints.is_empty()
        && let Some(owner) = c.owners.iter().find_map(|(_, id)| *id)
        && let Some(index) = evidence.untyped_draft_index(&super::read_paper(db, owner)?)
    {
        return resolve(db, &evidence.linked_preprints[index]);
    }
    Ok(matched)
}

const CANDIDATE: &str = "SELECT c.session_id,c.candidate_id,c.decision,c.latest_result,coalesce(v.evidence,r.evidence),r.summary
    FROM candidates c JOIN search_results r ON c.latest_result=r.result_id LEFT JOIN candidate_verifications v ON v.result_id=r.result_id";

fn unresolved_doi(evidence: &Evidence, problem: Option<pages::Problem>) -> bool {
    evidence.source.provider == "europe_pmc"
        && matches!(
            problem,
            Some(
                pages::Problem::UnconfirmedDoi
                    | pages::Problem::AmbiguousDoi
                    | pages::Problem::Duplicate
            )
        )
}

fn current(db: &Connection, row: &Row<'_>) -> rusqlite::Result<Candidate> {
    let evidence: Evidence = decode(row, 4)?;
    let records = screening::evidence(db, row.get(1)?)?;
    let result: SearchResult = decode(row, 5)?;
    let conflict = if records.is_empty() {
        result.conflict
    } else {
        revisions::conflict(db, row.get(0)?, &records, None)?
    };
    let resolved = match conflict {
        Some(c) => RecordMatch::Conflict(c),
        None => screening::resolve_set(db, &records)?,
    };
    let (match_status, paper_id, conflict) = match resolved {
        RecordMatch::CluesOnly => (MatchStatus::CluesOnly, None, None),
        RecordMatch::Unmatched(_) => (MatchStatus::Unmatched, None, None),
        RecordMatch::Matched(p) => (MatchStatus::Matched, Some(p.paper_id), None),
        RecordMatch::Conflict(c) => (MatchStatus::Conflict, None, Some(c)),
    };
    let problems = match result.problem {
        Some(problem)
            if let Some(position) = &result.relation
                && unresolved_doi(&evidence, result.problem) =>
        {
            let fact: pages::Relation = db.query_row(
                "SELECT detail FROM search_relations WHERE search_id=?1 AND source_group=?2 AND source_page=?3 AND position=?4",
                params![result.search_id,position.group as i64,position.page as i64,position.index as i64],
                |r|decode(r,0)
            )?;
            vec![fact.problem.unwrap_or(problem)]
        }
        Some(problem) if unresolved_doi(&evidence, result.problem) => {
            let group: pages::Group = db.query_row(
                "SELECT progress FROM search_groups WHERE search_id=?1 AND position=?2",
                params![result.search_id, result.group as i64],
                |r| decode(r, 0),
            )?;
            if group.problems.is_empty() {
                vec![problem]
            } else {
                group.problems
            }
        }
        Some(problem) => vec![problem],
        None => vec![],
    };
    Ok(Candidate {
        wos: records
            .iter()
            .find_map(|e| e.discovery.wos.as_ref()?.accession.clone()),
        problems,
        match_status,
        session_id: row.get(0)?,
        candidate_id: row.get(1)?,
        decision: decode(row, 2)?,
        latest_result: row.get(3)?,
        paper_id,
        conflict,
        title: evidence.title,
        authors: evidence.authors,
        source_name: evidence.source_name,
        doi: evidence.doi,
    })
}

fn save_group(
    db: &Connection,
    id: Uuid,
    position: usize,
    group: &pages::Group,
) -> rusqlite::Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO search_groups VALUES(?1,?2,?3)",
        params![id, position as i64, encode(group)?],
    )?;
    Ok(())
}

pub(crate) enum Plan {
    Concept(concept::Lookup),
    SourceLookup(SourceLookup),
    EuropePmcRelations(europe_pmc::Relations),
    EuropePmc(europe_pmc::Exact),
    Keyword(openalex::KeywordPlan),
    Count(openalex::KeywordPlan),
    Group(openalex::KeywordPlan, openalex::Grouping),
    EuropePmcKeyword(europe_pmc::KeywordPlan),
    ArxivKeyword(arxiv::KeywordPlan),
    RxivInterval(rxiv::Interval),
    Rxiv(rxiv::Exact),
    Arxiv(arxiv::Exact),
    Pmlr(pmlr::Exact),
    PubmedRelations(pubmed::Relations),
    Pubmed(pubmed::Exact),
    WosKeyword(wos::KeywordPlan),
    PubmedKeyword(pubmed::KeywordPlan),
    Crossref(crossref::Exact),
    OpenAlex(openalex::Exact),
    Relations(openalex::Relations),
    OpenCitations(opencitations::Relations),
}

impl Plan {
    fn identities(&self) -> Box<dyn Iterator<Item = Identifier> + '_> {
        match self {
            Self::Rxiv(q) => Box::new(q.identities()),
            Self::Arxiv(q) => Box::new(q.identities()),
            Self::Pubmed(q) => Box::new(q.identities()),
            Self::EuropePmc(q) => Box::new(q.identities()),
            Self::Pmlr(q) => Box::new(q.identities()),
            Self::Concept(_)
            | Self::SourceLookup(_)
            | Self::RxivInterval(_)
            | Self::PubmedRelations(_)
            | Self::WosKeyword(_)
            | Self::PubmedKeyword(_)
            | Self::Count(_)
            | Self::Group(..)
            | Self::Keyword(_)
            | Self::ArxivKeyword(_)
            | Self::EuropePmcKeyword(_) => Box::new(std::iter::empty()),
            Self::Crossref(q) => Box::new(q.groups().flatten().cloned().map(Identifier::Doi)),
            Self::OpenAlex(q) => Box::new(q.dois().cloned().map(Identifier::Doi)),
            Self::Relations(_) | Self::OpenCitations(_) | Self::EuropePmcRelations(_) => {
                Box::new(std::iter::empty())
            }
        }
    }
}

impl Query {
    fn kind(&self) -> &'static str {
        match self {
            Self::Concept(_) => "concept",
            Self::SourceLookup(_) => "source_lookup",
            Self::OpenAlexCount(_) => "count",
            Self::OpenAlexGroup { .. } => "group",
            Self::RxivInterval(_) => "interval",
            Self::OpenAlexKeyword(_)
            | Self::ArxivKeyword(_)
            | Self::EuropePmcKeyword(_)
            | Self::WosKeyword(_)
            | Self::PubmedKeyword(_) => "keyword",
            Self::OpenAlexCitation { .. }
            | Self::OpenCitationsCitation { .. }
            | Self::PubmedCitation { .. }
            | Self::EuropePmcCitation { .. } => "citation",
            Self::OpenAlexRelated { .. } | Self::PubmedRelated { .. } => "related",
            _ => "exact",
        }
    }

    fn provider(&self) -> &'static str {
        match self {
            Self::WosKeyword(_) => "wos",
            Self::Concept(q) => q.vocabulary.provider(),
            Self::RxivInterval(q) => q.server.name(),
            Self::RxivExact { server, .. } => server.name(),
            Self::ArxivExact { .. } | Self::ArxivKeyword(_) => "arxiv",
            Self::EuropePmcKeyword(_)
            | Self::EuropePmcCitation { .. }
            | Self::EuropePmcDoiExact { .. }
            | Self::EuropePmcExact { .. } => "europe_pmc",
            Self::PubmedRelated { .. }
            | Self::PubmedCitation { .. }
            | Self::PubmedExact { .. }
            | Self::PubmedKeyword(_) => "pubmed",
            Self::PmlrExact { .. } => "pmlr",
            Self::CrossrefExact { .. } => "crossref",
            Self::OpenCitationsCitation { .. } => "opencitations",
            Self::SourceLookup(_)
            | Self::OpenAlexCount(_)
            | Self::OpenAlexGroup { .. }
            | Self::OpenAlexKeyword(_)
            | Self::OpenAlexExact { .. }
            | Self::OpenAlexCitation { .. }
            | Self::OpenAlexRelated { .. } => "openalex",
        }
    }

    fn validate(&self, scope: Option<&openalex::Scope>) -> Result<Plan> {
        match self {
            Self::Concept(q) => return q.checked().map(Plan::Concept),
            Self::SourceLookup(q) => return q.checked().map(Plan::SourceLookup),
            Self::OpenAlexGroup {
                conditions: q,
                grouping,
            } => {
                grouping.validate(q)?;
                return q
                    .plan_with(scope, grouping.params())
                    .map(|q| Plan::Group(q, grouping.clone()));
            }
            Self::OpenAlexCount(q) => {
                if q.limit.is_some() || q.sort.is_some() {
                    return Err(crate::provider::invalid("计数不接受书目限量或排序"));
                }
                return q.plan(scope).map(Plan::Count);
            }
            Self::OpenAlexKeyword(q) => {
                return q.plan(scope).map(Plan::Keyword);
            }
            Self::EuropePmcKeyword(q) => return q.plan(scope).map(Plan::EuropePmcKeyword),
            Self::WosKeyword(q) => return q.plan(scope).map(Plan::WosKeyword),
            Self::PubmedKeyword(q) => return q.plan(scope).map(Plan::PubmedKeyword),
            Self::ArxivKeyword(q) => return q.plan().map(Plan::ArxivKeyword),
            Self::RxivInterval(q) => return q.checked().map(Plan::RxivInterval),
            Self::RxivExact { server, doi } => rxiv::Exact::new(*server, doi).map(Plan::Rxiv),
            Self::ArxivExact { id } => arxiv::Exact::new(id).map(Plan::Arxiv),
            Self::EuropePmcCitation {
                seed,
                direction,
                limit,
            } => europe_pmc::Relations::new(seed, *direction, *limit).map(Plan::EuropePmcRelations),
            Self::EuropePmcDoiExact { doi } => europe_pmc::Exact::by_doi(doi).map(Plan::EuropePmc),
            Self::PubmedCitation {
                pmid,
                direction,
                limit,
            } => pubmed::Relations::new(pmid, Some(*direction), *limit).map(Plan::PubmedRelations),
            Self::PubmedRelated { pmid, limit } => {
                pubmed::Relations::new(pmid, None, *limit).map(Plan::PubmedRelations)
            }
            Self::PubmedExact { pmid, doi } => pubmed::Exact::new(pmid, doi).map(Plan::Pubmed),
            Self::EuropePmcExact { key } => europe_pmc::Exact::new(key).map(Plan::EuropePmc),
            Self::PmlrExact { article } => pmlr::Exact::new(article).map(Plan::Pmlr),
            Self::CrossrefExact { doi } => crossref::Exact::new(doi).map(Plan::Crossref),
            Self::OpenAlexExact { work_id, doi } => {
                openalex::Exact::new(work_id, doi).map(Plan::OpenAlex)
            }
            Self::OpenCitationsCitation {
                seed,
                direction,
                limit,
            } => opencitations::Relations::new(seed, *direction, *limit).map(Plan::OpenCitations),
            Self::OpenAlexCitation {
                seed,
                direction,
                limit,
            } => openalex::Relations::new(seed, Some(*direction), *limit).map(Plan::Relations),
            Self::OpenAlexRelated { seed, limit } => {
                openalex::Relations::new(seed, None, *limit).map(Plan::Relations)
            }
        }
        .map_err(|_| Error {
            kind: ErrorKind::InvalidQuery,
            message: if matches!(self, Self::EuropePmcCitation { .. }) {
                "请提供有效的 Europe PMC 来源键或 PMID，限量必须为正数".into()
            } else if matches!(self, Self::OpenCitationsCitation { .. }) {
                "请提供有效的 DOI、PMID 或 br/数字 格式的 OMID，限量必须为正数".into()
            } else if matches!(
                self,
                Self::PubmedCitation { .. } | Self::PubmedRelated { .. }
            ) {
                "请提供一个有效 PMID，限量必须为正数".into()
            } else if matches!(
                self,
                Self::OpenAlexCitation { .. } | Self::OpenAlexRelated { .. }
            ) {
                "请提供一个有效 DOI 或 Work ID 作为种子，限量必须为正数".into()
            } else {
                format!(
                    "{} Exact 需要至少一个目标，所有标识均须有效",
                    self.provider()
                )
            },
            path: None,
            cause: None,
            run_id: None,
            completion_id: None,
            search_id: None,
        })
    }
}

pub(crate) struct Execution<'a> {
    owner: tempfile::NamedTempFile,
    library: &'a Library,
    db: Connection,
    pub(crate) summary: Summary,
    exact: Plan,
    original: HashMap<Identifier, Uuid>,
}

impl Execution<'_> {
    pub(crate) async fn execute(self, client: &Coordinator, wait: Wait) -> Result<Summary> {
        let Self {
            owner: _owner,
            library,
            mut db,
            mut summary,
            exact,
            original,
        } = self;
        let result = match exact {
            Plan::WosKeyword(mut q) if q.export.is_none() => {
                if let Some(native) = &q.native {
                    let watch = async {
                        loop {
                            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                            if let Err(error) = library.read_summary(&db, summary.search_id) {
                                break error;
                            }
                        }
                    };
                    let query = wos::query::search(native, &wait, summary.wos.as_mut().unwrap());
                    tokio::pin!(query);
                    let result = tokio::select! {
                        error = watch => {
                            // Let the provider settle its owned task before returning.
                            wait.cancel.cancel();
                            let _ = query.await;
                            return Err(error);
                        }
                        result = &mut query => result,
                    };
                    match result {
                        Ok(Some(export)) => {
                            q.export = Some(export);
                        }
                        Ok(None) => summary.state = State::Completed,
                        Err(problem) => {
                            summary.first_problem = Some(problem);
                            summary.state = if wait.cancel.is_cancelled() {
                                State::Cancelled
                            } else {
                                State::Failed
                            };
                        }
                    }
                } else {
                    summary.state = State::Completed;
                }
                if q.export.is_some() {
                    Self::execute_pages(
                        library,
                        &mut db,
                        &mut summary,
                        Plan::WosKeyword(q),
                        original,
                        client,
                        wait,
                    )
                    .await
                } else {
                    summary.finished_at_ms = Some(now());
                    library.update_summary(&db, &summary)
                }
            }
            Plan::Group(q, grouping) => {
                library
                    .execute_groups(&mut db, &mut summary, (q, grouping), client, wait)
                    .await
            }
            Plan::Count(q) => {
                library
                    .execute_count(&mut db, &mut summary, q, client, wait)
                    .await
            }
            Plan::Concept(q) => {
                library
                    .execute_concept_search(&mut db, &mut summary, q, client, wait)
                    .await
            }
            Plan::SourceLookup(q) => {
                library
                    .execute_source_search(&mut db, &mut summary, q, client, wait)
                    .await
            }
            _ => {
                Self::execute_pages(
                    library,
                    &mut db,
                    &mut summary,
                    exact,
                    original,
                    client,
                    wait,
                )
                .await
            }
        };
        if let Err(error) = &result
            && error.kind == ErrorKind::LibraryStore
        {
            // A page may have mutated the in-memory summary before rollback.
            // Publish only committed counts while still holding execution ownership.
            let mut saved = library.read_summary(&db, summary.search_id)?;
            saved.state = if saved.has_results() {
                State::Partial
            } else {
                State::Failed
            };
            saved.execution_problem = Some(ExecutionProblem::local(error));
            saved.first_delivery_problem = summary.first_delivery_problem;
            saved.preference_warning = summary.preference_warning.clone();
            saved.finished_at_ms = Some(now());
            library.update_summary(&db, &saved)?;
        }
        result.map(|()| summary)
    }

    async fn execute_pages(
        library: &Library,
        db: &mut Connection,
        summary: &mut Summary,
        exact: Plan,
        original: HashMap<Identifier, Uuid>,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<()> {
        let (session_id, search_id) = (summary.session_id, summary.search_id);
        let check = |db: &Connection| {
            if db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM searches WHERE search_id=?1)",
                    [search_id],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(|e| library.problem(e))?
            {
                Ok(())
            } else {
                Err(library.missing_session(session_id))
            }
        };
        // Also notice a deletion by another process during a long provider wait.
        // Dropping this subscriber leaves any other Exact consumers attached.
        let watch_deletion = async {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                if let Err(error) = check(db) {
                    break error;
                }
            }
        };
        let mut handoffs = tokio::task::JoinSet::new();
        let mut preference_warning = None;
        let mut deliver =
            |tx: rusqlite::Transaction<'_>, before: HashMap<Uuid, super::Paper>| -> Result<()> {
                let mut pending = vec![];
                let mut numbers = vec![];
                for (id, prior) in before {
                    let after = super::read_paper(&tx, id).map_err(|e| library.problem(e))?;
                    numbers.extend(after.bibliography.journal_numbers());
                    if let Some(item) = library.record_increment(&tx, Some(&prior), &after)? {
                        pending.push(item);
                    }
                }
                tx.commit().map_err(|e| library.problem(e))?;
                // Keep delivery alive even when the session disappears on a later page.
                if !pending.is_empty() {
                    let lib = Library {
                        path: library.path.clone(),
                    };
                    handoffs.spawn(async move {
                        let mut failure = None;
                        for item in pending {
                            let id = item.completion_id;
                            if lib.handoff(item).await.is_err() {
                                failure.get_or_insert(id);
                            }
                        }
                        failure
                    });
                }
                if let Err(error) = library.adopt_journal_numbers(numbers) {
                    preference_warning
                        .get_or_insert_with(|| Box::new(super::sources::preference_warning(error)));
                }
                Ok(())
            };
        let crossref_batch =
            matches!(&exact, Plan::Crossref(q) if q.groups().flatten().nth(1).is_some());
        let mut revisions =
            matches!(exact, Plan::RxivInterval(_)).then(interval::Revisions::default);
        let mut commit = |page: &pages::Page,
                          group: &pages::Group,
                          relations: &mut [pages::RelationRow<'_>]| {
            let tx =
                rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
                    .map_err(|e| library.problem(e))?;
            check(&tx)?;
            if !relations.is_empty() || summary.included.is_some() {
                summary.limited |= group.limited;
            }
            if !relations.is_empty() && summary.included.is_some() {
                summary.retrieved = group.retrieved;
            }
            let before = save_page(
                &tx,
                summary,
                page,
                &original,
                relations,
                revisions.as_mut(),
                crossref_batch,
            )
            .map_err(|e| library.problem(e))?;
            save_group(&tx, search_id, page.group, group).map_err(|e| library.problem(e))?;
            deliver(tx, before)
        };
        let fetch = async {
            let emit = |page: &pages::Page, group: &pages::Group| commit(page, group, &mut []);
            match exact {
                Plan::WosKeyword(q) => q.export.unwrap().deliver(&q.issn, q.limit, now(), emit),
                Plan::Count(_) | Plan::Group(..) | Plan::Concept(_) | Plan::SourceLookup(_) => {
                    unreachable!("non-bibliographic result")
                }
                Plan::Keyword(q) => q.fetch_progress(client, wait, emit).await,
                Plan::EuropePmcKeyword(q) => q.fetch_progress(client, wait, emit).await,
                Plan::ArxivKeyword(q) => q.fetch_progress(client, wait, emit).await,
                Plan::RxivInterval(q) => q.fetch_progress(client, wait, emit).await,
                Plan::Rxiv(q) => q.fetch_progress(client, wait, emit).await,
                Plan::Arxiv(q) => q.fetch_progress(client, wait, emit).await,
                Plan::PubmedKeyword(q) => q.fetch_progress(client, wait, emit).await,
                Plan::PubmedRelations(q) => q.fetch(client, wait, &mut commit).await,
                Plan::Pubmed(q) => q.fetch_progress(client, wait, emit).await,
                Plan::EuropePmc(q) => q.fetch_progress(client, wait, emit).await,
                Plan::Pmlr(q) => q.fetch_progress(client, wait, emit).await,
                Plan::Crossref(q) => q.fetch_progress(client, wait, emit).await,
                Plan::OpenAlex(q) => q.fetch_progress(client, wait, emit).await,
                Plan::EuropePmcRelations(q) => q.fetch(client, wait, &mut commit).await,
                Plan::OpenCitations(q) => q.fetch(client, wait, &mut commit).await,
                Plan::Relations(q) => q.fetch(client, wait, &mut commit).await,
            }
        };
        let mut groups = tokio::select! {
            error = watch_deletion => Err(error),
            fetched = fetch => fetched,
        };
        if let (Some(revisions), Ok(groups)) = (revisions, &mut groups) {
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| library.problem(e))?;
            check(&tx)?;
            let before = revisions
                .classify(&tx, summary, &original, &mut groups[0])
                .map_err(|e| library.problem(e))?;
            deliver(tx, before)?;
        }
        let finish =
            |tx: &Connection, summary: &mut Summary, groups: &[pages::Group]| -> Result<()> {
                if let Some(wos) = &mut summary.wos {
                    wos.total = groups.first().and_then(|g| g.total);
                }
                summary.limited = groups.iter().any(|g| g.limited);
                summary.first_problem = groups.iter().flat_map(|g| &g.problems).next().copied();
                summary.state = if groups.iter().any(|g| {
                    g.problems.contains(&pages::Problem::Transport(
                        crate::provider::Failure::Cancelled,
                    ))
                }) {
                    State::Cancelled
                } else if summary.first_problem.is_none() {
                    State::Completed
                } else if summary.valid > 0
                    || (matches!(
                        summary.kind.as_str(),
                        "citation" | "related" | "keyword" | "interval"
                    ) && summary.retrieved > 0)
                    || groups
                        .iter()
                        .any(|g| g.observed_at > 0 && g.problems.is_empty())
                {
                    State::Partial
                } else {
                    State::Failed
                };
                summary.retrieved = groups.iter().map(|g| g.retrieved).sum();
                summary.finished_at_ms = Some(now());
                library.update_summary(tx, summary)?;
                for (position, group) in groups.iter().enumerate() {
                    for empty in group.empty_coverage() {
                        if let super::LookupTarget::Direct(key) = &empty.lookup.target
                            && let Some(id) = original.get(key)
                            && super::owner(tx, key).map_err(|e| library.problem(e))? == Some(*id)
                        {
                            let paper =
                                super::read_paper(tx, *id).map_err(|e| library.problem(e))?;
                            super::metadata::apply_empty(tx, paper, &empty)
                                .map_err(|e| library.problem(e))?;
                        }
                    }
                    save_group(tx, search_id, position, group).map_err(|e| library.problem(e))?;
                }
                Ok(())
            };
        if crossref_batch && let Ok(groups) = &groups {
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| library.problem(e))?;
            check(&tx)?;
            let before =
                batch::settle(&tx, summary, &original, groups).map_err(|e| library.problem(e))?;
            // Publish the final state and the selectable candidates atomically.
            finish(&tx, summary, groups)?;
            deliver(tx, before)?;
        }
        summary.preference_warning = preference_warning;
        while let Some(done) = handoffs.join_next().await {
            if let Some(id) = done.map_err(|e| library.problem(e))? {
                summary.first_delivery_problem.get_or_insert(id);
            }
        }
        let groups = groups?;
        if crossref_batch
            && summary.first_delivery_problem.is_none()
            && summary.preference_warning.is_none()
        {
            return Ok(());
        }
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| library.problem(e))?;
        check(&tx)?;
        if crossref_batch {
            library.update_summary(&tx, summary)?;
        } else {
            finish(&tx, summary, &groups)?;
        }
        tx.commit().map_err(|e| library.problem(e))?;
        Ok(())
    }
}
