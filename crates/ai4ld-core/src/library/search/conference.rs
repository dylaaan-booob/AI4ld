//! Verify the publication independently from a possible preprint relationship.
//! Only the compact lookup plan survives the network wait. Screen re-reads the
//! matching observations and checks existing UUIDs inside its admission transaction.
use super::*;
use crate::library::{self, ConferenceMatch, pmlr::Citation};

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ConferenceOutcome {
    Verified {
        revision: String,
    },
    Unresolved {
        reason: &'static str,
        problem: Option<pages::Problem>,
        uuid_conflict_possible: bool,
    },
}

impl ConferenceOutcome {
    pub(super) fn pending(reason: &'static str, problem: Option<pages::Problem>) -> Self {
        Self::Unresolved {
            reason,
            problem,
            uuid_conflict_possible: true,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Check {
    plan: Pair,
    native: Option<Evidence>,
    result: std::result::Result<ConferenceMatch, pages::Problem>,
    insufficient: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Pair {
    article: Citation,
    draft: Option<Citation>,
    arxiv: Identifier,
    article_owner: Option<Uuid>,
    draft_owner: Option<Uuid>,
    rivals: Vec<Identifier>,
}

fn pair(db: &Connection, session: Uuid, current: Uuid) -> rusqlite::Result<Option<Pair>> {
    let mut plan: Option<Pair> = None;
    let mut consider =
        |article: Citation, arxiv: Identifier, draft: Option<Citation>| -> rusqlite::Result<()> {
            let article_owner = library::owner(db, &article.key)?;
            let draft_owner = library::owner(db, &arxiv)?;
            if article_owner.is_some() && article_owner == draft_owner {
                return Ok(());
            }
            let next = Pair {
                article,
                arxiv,
                draft,
                article_owner,
                draft_owner,
                rivals: vec![],
            };
            if let Some(selected) = &mut plan
                && selected.eligible()
            {
                if !next.eligible() {
                    return Ok(());
                }
                let Pair { article, arxiv, .. } = next;
                for key in [arxiv, article.key] {
                    if key != selected.article.key
                        && key != selected.arxiv
                        && !selected.rivals.contains(&key)
                    {
                        selected.rivals.push(key);
                    }
                }
            } else {
                plan = Some(next);
            }
            Ok(())
        };
    let mut stmt = db.prepare(
        "SELECT a.evidence,b.evidence FROM conference_records a
         JOIN candidates c ON c.candidate_id=a.candidate_id
         JOIN conference_records b ON b.title=a.title AND b.identity<>a.identity
         LEFT JOIN candidates other ON other.candidate_id=b.candidate_id
         WHERE c.current_id=?1 AND c.session_id=?2 AND (other.session_id=?2 OR b.paper_id IS NOT NULL)
         ORDER BY a.rowid,b.rowid"
    )?;
    let mut rows = stmt.query(params![current, session])?;
    while let Some(row) = rows.next()? {
        let a: Citation = decode(row, 0)?;
        let b: Citation = decode(row, 1)?;
        let (article, draft) = match (&a.key, &b.key) {
            (Identifier::Pmlr(_), Identifier::Arxiv(_)) => (a, b),
            (Identifier::Arxiv(_), Identifier::Pmlr(_)) => (b, a),
            _ => continue,
        };
        if !article.same_work(&draft) {
            continue;
        }
        consider(article, draft.key.clone(), Some(draft))?;
    }
    let mut stmt = db.prepare(
        "SELECT a.evidence,r.evidence FROM conference_records a
         JOIN candidates c USING(candidate_id)
         JOIN search_results r USING(candidate_id)
         WHERE c.current_id=?1 AND c.session_id=?2",
    )?;
    let mut rows = stmt.query(params![current, session])?;
    while let Some(row) = rows.next()? {
        let article: Citation = decode(row, 0)?;
        if !matches!(article.key, Identifier::Pmlr(_)) {
            continue;
        }
        let original: Evidence = decode(row, 1)?;
        if original.source.provider == "pmlr"
            && Identifier::Pmlr(original.source.record_id.clone()) == article.key
        {
            for link in &original.discovery.locations {
                if let Some(id) = arxiv::Key::parse(&link.url) {
                    consider(article.clone(), id.identity(), None)?;
                }
            }
        } else if pmlr::clue(&original).map(Identifier::Pmlr) == Some(article.key.clone())
            && let Some(arxiv) = arxiv_clue(&original)
        {
            consider(article, arxiv, None)?;
        }
    }
    // Selecting either end must detect alternatives at the opposite end too.
    if let Some(plan) = &mut plan
        && plan.eligible()
    {
        let mut peers = db.prepare(
            "SELECT evidence FROM conference_records LEFT JOIN candidates USING(candidate_id)
             WHERE title=?1 AND identity NOT IN (?2,?3)
             AND (paper_id IS NOT NULL OR session_id=?4)",
        )?;
        let mut rows = peers.query(params![
            library::pmlr::normalized(&plan.article.title),
            plan.article.key,
            plan.arxiv,
            session
        ])?;
        while let Some(row) = rows.next()? {
            let peer: Citation = decode(row, 0)?;
            if plan.article.same_work(&peer)
                && !plan.rivals.contains(&peer.key)
                && match peer.key {
                    Identifier::Arxiv(_) => plan.article.declared_by(&peer),
                    Identifier::Pmlr(_) => plan
                        .draft
                        .as_ref()
                        .is_some_and(|draft| peer.declared_by(draft)),
                    _ => false,
                }
            {
                plan.rivals.push(peer.key)
            }
        }
    }
    Ok(plan)
}

fn arxiv_clue(original: &Evidence) -> Option<Identifier> {
    let work = original.discovery.openalex.as_ref()?;
    let mut keys = std::collections::HashSet::new();
    for pos in &work.positions {
        if let Some(id) = pos
            .id
            .as_deref()
            .and_then(|s| s.strip_prefix("pmh:oai:arXiv.org:"))
            .and_then(arxiv::Key::parse)
        {
            keys.insert(id.identity());
        }
    }
    for location in &original.discovery.locations {
        if let Some(id) = arxiv::Key::parse(&location.url) {
            keys.insert(id.identity());
        }
    }
    for doi in work.top_doi.iter().chain(
        work.positions
            .iter()
            .flat_map(|p| p.doi.iter().chain(&p.conflicting_dois)),
    ) {
        let id = library::preprint::lookup_doi(doi)?;
        if !matches!(id, Identifier::Arxiv(_)) {
            return None;
        }
        keys.insert(id);
    }
    (keys.len() == 1).then(|| keys.into_iter().next().unwrap())
}

impl Pair {
    fn eligible(&self) -> bool {
        self.draft
            .as_ref()
            .is_none_or(|draft| self.article.declared_by(draft))
    }

    async fn check(self, client: &Coordinator, wait: Wait) -> Result<Check> {
        let mut native = None;
        let mut problem = pages::Problem::InvalidResponse;
        let draft = if let Some(draft) = self.draft.clone() {
            Some(draft)
        } else {
            let Identifier::Arxiv(id) = &self.arxiv else {
                unreachable!()
            };
            let exact = arxiv::Exact::new(std::slice::from_ref(id)).expect("validated arXiv clue");
            let groups = exact
                .fetch_progress(client, wait.clone(), |page, _| {
                    native = page.rows.first().and_then(|r| r.evidence.clone());
                    Ok(())
                })
                .await?;
            if let Some(p) = groups[0].problems.first() {
                problem = *p;
            }
            native
                .as_ref()
                .and_then(|e| e.with_publication(Citation::from))
        };
        let matched = draft.filter(|d| d.same_work(&self.article) && self.article.declared_by(d));
        let insufficient = native.is_some() && matched.is_none();
        let result = if let Some(draft) = matched {
            pmlr::check_volume(client, wait, &self.article, &draft).await
        } else {
            Err(problem)
        };
        Ok(Check {
            plan: self,
            native,
            result,
            insufficient,
        })
    }
}

impl Library {
    pub(super) async fn verify_conference(
        &self,
        session: Uuid,
        id: Uuid,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<()> {
        let candidate = self.candidate(id)?;
        let current = candidate.candidate_id;
        let mut db = self
            .open_existing(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_session(session))?;
        let Some(plan) = pair(&db, session, current).map_err(|e| self.problem(e))? else {
            return Ok(());
        };
        if !plan.rivals.is_empty() || !plan.eligible() {
            return Ok(());
        }
        let deleted = async {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                if let Err(e) = self.session(session) {
                    break e;
                }
            }
        };
        let checked = tokio::select! {
            check=plan.check(client,wait)=>check?,
            e=deleted=>return Err(e),
        };
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let stored = encode(&checked).map_err(|e| self.problem(e))?;
        let unchanged = tx
            .execute(
                "INSERT OR REPLACE INTO conference_checks SELECT latest_result,?2 FROM candidates
             WHERE candidate_id=?3 AND latest_result=?1 AND current_id=candidate_id",
                params![candidate.latest_result, stored, current],
            )
            .map_err(|e| self.problem(e))?;
        if unchanged == 0 {
            drop(tx);
            self.session(session)?;
            return Ok(());
        }
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(())
    }
}

pub(super) fn proof(
    db: &Connection,
    current: Uuid,
    records: &mut Vec<Evidence>,
    receipt: &mut Receipt,
) -> rusqlite::Result<std::result::Result<Option<ConferenceMatch>, IdentityConflict>> {
    let session = db.query_row(
        "SELECT session_id FROM candidates WHERE candidate_id=?1",
        [current],
        |r| r.get(0),
    )?;
    let check = previous(db, current)?;
    if let Some(saved) = &check {
        for (key, initial) in [
            (&saved.plan.article.key, saved.plan.article_owner),
            (&saved.plan.arxiv, saved.plan.draft_owner),
        ] {
            let owner = library::owner(db, key)?;
            if initial.is_some() && owner != initial {
                return Ok(Err(IdentityConflict {
                    reason: library::ConflictReason::TargetMismatch,
                    owners: vec![(key.clone(), owner)],
                }));
            }
        }
    }
    let Some(plan) = pair(db, session, current)? else {
        return Ok(Ok(None));
    };
    if !plan.eligible() {
        receipt.conference = Some(ConferenceOutcome::pending("insufficient_evidence", None));
        return Ok(Ok(None));
    }
    if !plan.rivals.is_empty() {
        let mut owners = vec![
            (plan.article.key, plan.article_owner),
            (plan.arxiv, plan.draft_owner),
        ];
        for rival in plan.rivals {
            let owner = library::owner(db, &rival)?;
            owners.push((rival, owner));
        }
        return Ok(Err(IdentityConflict {
            reason: library::ConflictReason::CompetingPublication,
            owners,
        }));
    }
    match check {
        Some(Check {
            plan: saved,
            result: Ok(proof),
            native,
            ..
        }) if saved.article == plan.article
            && saved.draft == plan.draft
            && saved.arxiv == plan.arxiv =>
        {
            records.extend(native);
            for key in [&proof.article, &proof.arxiv] {
                let peer: Option<Uuid> = db
                    .query_row(
                        "SELECT current_id FROM candidate_identities
                     JOIN candidates USING(session_id,candidate_id)
                     WHERE session_id=?1 AND identity=?2 AND current_id<>?3",
                        params![session, key, current],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(peer) = peer {
                    records.extend(screening::evidence(db, peer)?);
                }
            }
            Ok(Ok(Some(proof)))
        }
        check => {
            let insufficient = check.as_ref().is_some_and(|c| c.insufficient);
            let missing = check
                .as_ref()
                .is_some_and(|c| c.plan.draft.is_none() && c.native.is_none());
            let problem = check.and_then(|c| c.result.err());
            let reason = match problem {
                _ if insufficient => "insufficient_evidence",
                _ if missing => "arxiv_unavailable",
                Some(pages::Problem::Transport(_)) => "volume_unavailable",
                Some(_) => "volume_not_confirmed",
                None => "verification_incomplete",
            };
            receipt.conference = Some(ConferenceOutcome::pending(reason, problem));
            Ok(Ok(None))
        }
    }
}

fn previous(db: &Connection, current: Uuid) -> rusqlite::Result<Option<Check>> {
    db.query_row(
        "SELECT evidence FROM candidates JOIN conference_checks ON latest_result=result_id
         WHERE candidate_id=?1",
        [current],
        |r| decode(r, 0),
    )
    .optional()
}

pub(super) fn needs_check(db: &Connection, session: Uuid, id: Uuid) -> rusqlite::Result<bool> {
    let current = db
        .query_row(
            "SELECT current_id FROM candidates WHERE session_id=?1 AND candidate_id=?2",
            params![session, id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(current) = current else {
        return Ok(false);
    };
    let Some(plan) = pair(db, session, current)? else {
        return Ok(false);
    };
    Ok(plan.eligible()
        && plan.rivals.is_empty()
        && !previous(db, current)?.is_some_and(|saved| saved.plan == plan && saved.result.is_ok()))
}
