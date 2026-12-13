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
    SearchInProgress,
    VerificationUnavailable,
    VerificationFailed(pages::Problem),
}

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub requested_ids: Vec<Uuid>,
    pub candidate_id: Option<Uuid>,
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conference: Option<ConferenceOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publication: Option<PublicationOutcome>,
    pub paper_id: Option<Uuid>,
    pub completion_id: Option<Uuid>,
    pub delivery: Option<completion::Delivery>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub additional_deliveries: Vec<DeliveryReceipt>,
}

#[derive(Debug, Serialize)]
pub struct DeliveryReceipt {
    pub completion_id: Uuid,
    pub delivery: completion::Delivery,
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

pub type ScreeningResult = std::result::Result<Report<Vec<Receipt>>, Box<ScreeningFailure>>;

#[derive(Debug, Serialize)]
pub struct ScreeningFailure {
    #[serde(flatten)]
    pub error: Error,
    pub session_id: Uuid,
    pub failed_id: Option<Uuid>,
    pub settled: Vec<Receipt>,
    pub warnings: Vec<Error>,
}

fn handled_alias(
    db: &Connection,
    current: Uuid,
    handled: &HashMap<Uuid, usize>,
) -> rusqlite::Result<Option<usize>> {
    db.prepare("SELECT candidate_id FROM candidates WHERE current_id=?1")
        .and_then(|mut stmt| {
            let mut aliases = stmt.query([current])?;
            while let Some(row) = aliases.next()? {
                let alias: Uuid = row.get(0)?;
                if let Some(&index) = handled.get(&alias) {
                    return Ok(Some(index));
                }
            }
            Ok(None)
        })
}

impl Library {
    pub async fn screen(
        &self,
        session: Uuid,
        decision: Decision,
        requested: &[Uuid],
    ) -> ScreeningResult {
        let mut report = Report {
            value: vec![],
            warnings: vec![],
        };
        let mut failed_id = None;
        match self
            .screen_batch(session, decision, requested, &mut report, &mut failed_id)
            .await
        {
            Ok(()) => Ok(report),
            Err(error) => Err(Box::new(ScreeningFailure {
                error,
                session_id: session,
                failed_id,
                settled: report.value,
                warnings: report.warnings,
            })),
        }
    }

    async fn screen_batch(
        &self,
        session: Uuid,
        decision: Decision,
        requested: &[Uuid],
        report: &mut Report<Vec<Receipt>>,
        failed_id: &mut Option<Uuid>,
    ) -> Result<()> {
        self.session(session)?;
        let mut db = self
            .open_existing(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_session(session))?;
        let Report { value, warnings } = report;
        let mut seen = HashSet::new();
        let mut handled: HashMap<Uuid, usize> = HashMap::new();
        for &id in requested {
            if !seen.insert(id) {
                continue;
            }
            *failed_id = Some(id);
            let mut interrupted = Vec::new();
            let mut pending_identity = false;
            if decision == Decision::Selected {
                for (search, candidate, latest) in
                    batch::pending(&db, session, id).map_err(|e| self.problem(e))?
                {
                    pending_identity |= latest;
                    if self.search_status(search)?.execution_problem.is_some() {
                        interrupted.push((self.search(search)?, candidate));
                    }
                }
            }
            let needs_verification = decision == Decision::Selected
                && !pending_identity
                && (db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM candidates c
                 WHERE c.session_id=?1 AND c.candidate_id=?2
                 AND NOT EXISTS(SELECT 1 FROM candidates related
                    JOIN candidate_identities k USING(candidate_id)
                    WHERE related.current_id=c.current_id))",
                        [session, id],
                        |r| r.get::<_, bool>(0),
                    )
                    .map_err(|e| self.problem(e))?
                    || publication::needs_check(&db, session, id).map_err(|e| self.problem(e))?
                    || conference::needs_check(&db, session, id).map_err(|e| self.problem(e))?);
            let verification = if !needs_verification {
                None
            } else if Self::local().is_ok_and(|local| local.path == self.path) {
                match crate::run::verify(session, id).await {
                    Ok(problem) => problem.map(Outcome::VerificationFailed),
                    Err(_) => Some(Outcome::VerificationUnavailable),
                }
            } else {
                Some(Outcome::VerificationUnavailable)
            };
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| self.problem(e))?;
            for (search, candidate) in interrupted {
                batch::recheck(&tx, search, candidate).map_err(|e| self.problem(e))?;
            }
            let origin: Option<(Uuid, Uuid)> = tx
                .query_row(
                    "SELECT c.current_id,c.latest_result FROM candidates o
                    JOIN candidates c ON o.current_id=c.candidate_id
                    WHERE o.session_id=?1 AND o.candidate_id=?2",
                    [session, id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(|e| self.problem(e))?;
            let mut receipt = Receipt {
                requested_ids: vec![id],
                candidate_id: origin.map(|o| o.0),
                outcome: Outcome::NotFound,
                conference: None,
                publication: None,
                paper_id: None,
                completion_id: None,
                delivery: None,
                additional_deliveries: vec![],
            };
            let mut pending = None;
            let mut numbers = vec![];
            let mut merged = None;
            if let Some((current, result)) = origin {
                let previous =
                    handled_alias(&tx, current, &handled).map_err(|e| self.problem(e))?;
                if let Some(index) = previous {
                    value[index].candidate_id = Some(current);
                    value[index].requested_ids.push(id);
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
                            numbers = after.bibliography.journal_numbers();
                        }
                        if receipt.paper_id.is_none() {
                            receipt.outcome = if outcome == Outcome::InsufficientEvidence {
                                verification.unwrap_or(outcome)
                            } else {
                                outcome
                            };
                            handled.insert(current, value.len());
                            value.push(receipt);
                            continue;
                        }
                        outcome
                    }
                };
                // The admission itself can promote and merge two previously
                // independent candidates. The choice belongs to the new whole.
                let current: Uuid = tx
                    .query_row(
                        "SELECT current_id FROM candidates WHERE candidate_id=?1",
                        [current],
                        |r| r.get(0),
                    )
                    .map_err(|e| self.problem(e))?;
                receipt.candidate_id = Some(current);
                if decision == Decision::Selected {
                    merged = handled_alias(&tx, current, &handled).map_err(|e| self.problem(e))?;
                }
                handled.insert(current, merged.unwrap_or(value.len()));
                if !merged.is_some_and(|index| value[index].paper_id.is_some()) {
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
            if let Err(error) = self.adopt_journal_numbers(numbers) {
                warnings.push(crate::library::sources::preference_warning(error));
            }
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
            if let Some(index) = merged {
                let earlier = &mut value[index];
                earlier.candidate_id = receipt.candidate_id;
                earlier.requested_ids.push(id);
                earlier.paper_id = receipt.paper_id;
                if earlier.outcome != Outcome::Created {
                    earlier.outcome = receipt.outcome;
                }
                if let (Some(completion_id), Some(delivery)) =
                    (receipt.completion_id, receipt.delivery)
                {
                    if earlier.completion_id.is_some() {
                        earlier.additional_deliveries.push(DeliveryReceipt {
                            completion_id,
                            delivery,
                        });
                    } else {
                        earlier.completion_id = Some(completion_id);
                        earlier.delivery = Some(delivery);
                    }
                }
            } else {
                value.push(receipt);
            }
        }
        Ok(())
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

    pub fn original_results(&self, id: Uuid) -> Result<Vec<Uuid>> {
        let db = self.reader()?.ok_or_else(|| self.missing_search(id))?;
        db.prepare("SELECT result_id FROM search_results WHERE candidate_id=?1 ORDER BY rowid")
            .and_then(|mut stmt| stmt.query_map([id], |r| r.get(0))?.collect())
            .map_err(|e| self.problem(e))
    }

    pub fn decision_history(&self, id: Uuid) -> Result<Vec<DecisionRecord>> {
        let db = self.reader()?.ok_or_else(|| self.missing_search(id))?;
        db.prepare(
            "SELECT d.candidate_id,requested_id,result_id,decided_at_ms,d.decision,
                d.paper_id,p.paper_id IS NOT NULL FROM screening_decisions d
             JOIN candidates c ON d.candidate_id=c.candidate_id
             LEFT JOIN papers p ON p.paper_id=d.paper_id
             WHERE c.current_id=(SELECT current_id FROM candidates WHERE candidate_id=?1)
             ORDER BY d.rowid",
        )
        .and_then(|mut stmt| {
            stmt.query_map([id], |r| {
                Ok(DecisionRecord {
                    candidate_id: r.get(0)?,
                    requested_id: r.get(1)?,
                    result_id: r.get(2)?,
                    decided_at_ms: r.get(3)?,
                    decision: decode(r, 4)?,
                    paper_id: r.get(5)?,
                    paper_exists: r.get(6)?,
                })
            })?
            .collect()
        })
        .map_err(|e| self.problem(e))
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
        retain_bindings(db, paper, root)?;
    }
    Ok(())
}

pub(super) fn retain_bindings(db: &Connection, paper: Uuid, root: Uuid) -> rusqlite::Result<()> {
    db.execute(
        "WITH known AS (
            SELECT k.identity FROM candidates c JOIN candidate_identities k USING(candidate_id)
            JOIN identities i ON i.identity=k.identity AND i.paper_id=?1
            WHERE c.current_id=?2
        )
        INSERT OR IGNORE INTO candidate_bindings
        SELECT ?2,source,target,toward_preprint FROM version_targets v
        WHERE paper_id=?1 AND source IN known AND
          (target IN known OR (toward_preprint=0 AND EXISTS (
             SELECT 1 FROM version_targets sibling
             WHERE sibling.paper_id=?1 AND sibling.toward_preprint=0
               AND sibling.target=v.target AND sibling.source<>v.source AND sibling.source IN known
          )))",
        params![paper, root],
    )?;
    db.execute(
        "WITH known AS (
        SELECT k.identity FROM candidates c JOIN candidate_identities k USING(candidate_id)
        JOIN identities i ON i.identity=k.identity AND i.paper_id=?1 WHERE c.current_id=?2)
        INSERT OR IGNORE INTO revision_links(candidate_id,source,target,evidence)
        SELECT ?2,source,target,evidence FROM revision_links
        WHERE paper_id=?1 AND source IN known AND target IN known",
        params![paper, root],
    )?;
    Ok(())
}

pub(super) fn merge(db: &Connection, a: Uuid, b: Uuid) -> rusqlite::Result<Uuid> {
    let mut stmt = db.prepare(
        "SELECT c.candidate_id,c.decision,c.latest_result,r.rowid
        FROM candidates c
        JOIN search_results r ON r.result_id=c.latest_result
        WHERE c.candidate_id IN (?1,?2) ORDER BY c.rowid",
    )?;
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

impl Evidence {
    pub(super) fn bind_publication(&mut self, target: &Identifier) {
        match target {
            _ if let Some(link) = library::Relation::preprint_of(target) => {
                if !self.relations.contains(&link) {
                    self.relations.push(link);
                }
            }
            Identifier::Doi(doi) if !self.published_dois.contains(doi) => {
                self.published_dois.push(doi.clone());
            }
            _ => (),
        }
    }
}

pub(super) fn evidence(db: &Connection, id: Uuid) -> rusqlite::Result<Vec<Evidence>> {
    let mut records = db
        .prepare(
            "SELECT coalesce(v.evidence,r.evidence) FROM candidates c
         JOIN search_results r USING(candidate_id)
         LEFT JOIN candidate_verifications v USING(result_id)
                WHERE c.current_id=?1
                  AND json_extract(r.summary,'$.pending_identity') IS NOT TRUE
                  AND NOT (coalesce(json_extract(r.summary,'$.conflict.reason'),'') IN ('target_mismatch','incomplete_evidence')
                       AND json_extract(r.evidence,'$.source.provider') IS 'crossref')
                ORDER BY r.rowid",
        )?
        .query_map([id], |r| decode(r, 0))?
        .collect::<rusqlite::Result<Vec<Evidence>>>()?;
    // A withdrawn or unresolved occurrence remains in history but cannot supply a binding.
    if records.is_empty() {
        return Ok(records);
    }
    // Use only the verified link for matching and admission. The original
    // SearchResult and the latest provider observation remain unchanged.
    let mut stmt = db.prepare(
        "SELECT source,target,toward_preprint FROM candidate_bindings
         JOIN candidates USING(candidate_id) WHERE current_id=?1",
    )?;
    let mut links = stmt.query([id])?;
    while let Some(link) = links.next()? {
        let source: Identifier = link.get(0)?;
        let target: Identifier = link.get(1)?;
        let reverse: bool = link.get(2)?;
        for record in &mut records {
            let ids = record.with_publication(|r| r.identifiers());
            if ids.contains(if reverse { &target } else { &source }) {
                record
                    .publication_type
                    .get_or_insert(library::PublicationType::Preprint);
            }
            if ids.contains(&source) {
                if !reverse {
                    record.bind_publication(&target);
                    continue;
                }
                let key = match &target {
                    Identifier::Pmid(id) => format!("pmid:{id}"),
                    Identifier::Pmcid(id) => format!("pmcid:{id}"),
                    Identifier::EuropePmc(id) => format!("europe_pmc:{id}"),
                    Identifier::Doi(doi) => doi.clone(),
                    Identifier::Arxiv(id) => format!("arxiv:{id}"),
                    _ => continue,
                };
                if !record.has_preprints.contains(&key) {
                    record.has_preprints.push(key);
                }
            }
        }
    }
    revisions::retained(db, id, &mut records)?;
    Ok(records)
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
    let mut stmt = db.prepare(
        "SELECT DISTINCT c.current_id FROM candidate_versions v
        JOIN candidates c USING(candidate_id)
        WHERE v.session_id=?1 AND v.target=?2 AND v.toward_preprint=?3 AND NOT v.disputed",
    )?;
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
        let candidate = db
            .query_row(
                "SELECT current_id FROM candidate_identities
             JOIN candidates USING(candidate_id,session_id)
             WHERE session_id=?1 AND identity=?2",
                params![session, target],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = candidate {
            let typed = evidence(db, id)?.iter().any(|e| {
                e.publication_type
                    .is_some_and(|kind| (kind == library::PublicationType::Preprint) != draft)
            });
            if typed {
                matches.push(id);
            }
        }
    }
    if draft {
        matches.extend(revisions::peers(db, session, record)?);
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
    let mut separate = targets
        .iter()
        .filter(|key| matches!(key, Identifier::Doi(_) | Identifier::Pmid(_)));
    if draft && let Some(source) = e.with_publication(|r| r.identifiers().into_iter().next()) {
        if let (Some(key), None) = (separate.next(), separate.next()) {
            publication::clue(db, None, Some(id), e.title.as_deref(), &source, key)?;
        }
        if let Some(native) = &e.discovery.europe_pmc {
            for key in native.separate_targets.iter().flatten() {
                publication::clue(db, None, Some(id), e.title.as_deref(), &source, key)?;
            }
        }
    }
    for key in targets {
        db.execute(
            "INSERT INTO candidate_versions VALUES(?1,?2,?3,?4,0) ON CONFLICT DO UPDATE SET disputed=0",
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
    let mut records = evidence(db, current)?;
    if records.is_empty() {
        let result: SearchResult = db.query_row(
            "SELECT summary FROM candidates JOIN search_results ON latest_result=result_id WHERE candidates.candidate_id=?1",
            [current], |r| decode(r, 0)
        )?;
        if result.pending_identity {
            return Ok(Outcome::SearchInProgress);
        }
        return Ok(result
            .conflict
            .map_or(Outcome::InsufficientEvidence, Outcome::Conflict));
    }
    let session = db.query_row(
        "SELECT session_id FROM candidates WHERE candidate_id=?1",
        [current],
        |r| r.get(0),
    )?;
    if let Some(c) = revisions::conflict(db, session, &records, None)? {
        return Ok(Outcome::Conflict(c));
    }
    if let Some(c) = publication::verified(db, current, &mut records, receipt)? {
        return Ok(Outcome::Conflict(c));
    }
    let proof = match conference::proof(db, current, &mut records, receipt)? {
        Ok(proof) => proof,
        Err(c) => return Ok(Outcome::Conflict(c)),
    };
    let mut target = match resolve_set(db, &records)? {
        RecordMatch::Matched(p) => {
            let id = p.paper_id;
            *before = Some(p);
            Some(id)
        }
        RecordMatch::Conflict(c) => return Ok(Outcome::Conflict(c)),
        RecordMatch::CluesOnly => return Ok(Outcome::InsufficientEvidence),
        RecordMatch::Unmatched(_) => None,
    };
    if let Some(proof) = &proof {
        for key in [&proof.article, &proof.arxiv] {
            if let Some(id) = library::owner(db, key)? {
                target = Some(id);
                *before = Some(library::read_paper(db, id)?);
            }
        }
    }
    let mut outcome = Outcome::Reused;
    let mut remaining: Vec<_> = records
        .iter()
        .flat_map(|r| r.admission_order(before.as_ref()))
        .collect();
    // Partial evidence may precede the title or the declaration that binds it.
    while !remaining.is_empty() {
        let count = remaining.len();
        let mut deferred = vec![];
        for record in remaining {
            match record.with_publication(|r| {
                let ids = r.identifiers();
                let checked = proof
                    .as_ref()
                    .filter(|p| ids.contains(&p.arxiv) || ids.contains(&p.article));
                library::admit_checked(db, r, ids, target, checked.cloned())
            })? {
                Admission::WithWarnings(_) => unreachable!("admission still in transaction"),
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
    if let Some(proof) = proof {
        receipt.conference = Some(ConferenceOutcome::Verified {
            revision: proof.revision,
        });
    }
    Ok(outcome)
}

// Each record may be consistent on its own while the set has competing owners,
// publication targets or incompatible roles. Never let arrival order decide.
fn conflict(
    db: &Connection,
    records: &[Evidence],
    paper: Option<&library::Paper>,
) -> rusqlite::Result<Option<IdentityConflict>> {
    use library::ConflictReason;
    let mut formal = vec![];
    let mut drafts = vec![];
    let mut claims = vec![];
    for record in records
        .iter()
        .flat_map(|e| std::iter::once(e).chain(&e.linked_preprints))
    {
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
                drafts.extend(r.revision_targets());
                drafts.extend(ids);
            } else {
                drafts.extend(r.preprint_targets());
                formal.extend(ids);
            }
        });
    }
    if let Some(paper) = paper {
        formal.extend(
            paper
                .preprints
                .iter()
                .flat_map(|p| p.declarations())
                .cloned(),
        );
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
    } else if formal.iter().any(|k| drafts.contains(k))
        || revisions::competing_numbers(records, paper)
    {
        ConflictReason::IncompatibleVersion
    } else if library::inconsistent(&formal) {
        ConflictReason::CompetingPublication
    } else {
        return Ok(None);
    };
    Ok(Some(IdentityConflict { reason, owners }))
}

impl Library {
    pub fn candidate_evidence(&self, id: Uuid) -> Result<Evidence> {
        let db = self.reader()?.ok_or_else(|| self.missing_search(id))?;
        let sql = format!(
            "{CANDIDATE} WHERE c.candidate_id=(SELECT current_id FROM candidates WHERE candidate_id=?1)"
        );
        db.query_row(&sql, [id], |r| decode(r, 4))
            .optional()
            .map_err(|e| self.problem(e))?
            .ok_or_else(|| self.missing_search(id))
    }

    /// Only unresolved discovery clues need a provider lookup. A verified
    /// publication is retained separately from the original SearchResult.
    pub async fn verify_candidate(
        &self,
        session: Uuid,
        id: Uuid,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<Option<pages::Problem>> {
        let current = self.candidate(id)?;
        if current.session_id != session {
            return Ok(None);
        }
        if current.match_status == MatchStatus::CluesOnly
            && let Some(problem) = self.verify_identity(current, client, wait.clone()).await?
        {
            return Ok(Some(problem));
        }
        self.verify_publication(session, id, client, wait.clone())
            .await?;
        self.verify_conference(session, id, client, wait).await?;
        Ok(None)
    }

    async fn verify_identity(
        &self,
        current: Candidate,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<Option<pages::Problem>> {
        let id = current.candidate_id;
        let session = current.session_id;
        let original = self.candidate_evidence(id)?;
        if original.source.provider != "openalex" {
            return Ok(None);
        }
        let publisher = pmlr::clue(&original);
        let owner = publisher
            .as_ref()
            .map(|key| self.lookup(key))
            .transpose()?
            .flatten()
            .map(|paper| paper.paper_id);
        let mut hit = None;
        let lookup = async {
            let collect = |page: &pages::Page, _: &pages::Group| {
                hit = page.rows.first().and_then(|r| r.evidence.clone());
                Ok(())
            };
            if let Some(key) = &publisher {
                pmlr::Exact::new(std::slice::from_ref(key))
                    .map_err(|_| self.problem("无效 PMLR 文章键"))?
                    .fetch_progress(client, wait, collect)
                    .await
            } else {
                openalex::Exact::new(std::slice::from_ref(&original.source.record_id), &[])
                    .map_err(|_| self.problem("无效的 Work ID"))?
                    .for_candidate(original.source_id.clone())
                    .fetch_progress(client, wait, collect)
                    .await
            }
        };
        let groups = self.verify_while_open(session, lookup).await?;
        // A verified secondary DOI can identify this publication even though
        // the response cannot establish complete Work coverage.
        if let Some(problem) = groups[0]
            .problems
            .iter()
            .find(|p| **p != pages::Problem::IncompleteWork)
        {
            return Ok(Some(*problem));
        }
        let Some(mut hit) = hit.filter(|e| {
            if publisher.is_some() {
                pmlr::confirms(&original, e)
            } else {
                e.doi.is_some() && same_publication(&original, e)
            }
        }) else {
            return Ok(groups[0].problems.first().copied());
        };
        if publisher.is_some() {
            // Only the verified position belongs to this PMLR article. Work-level
            // identifiers, bibliographic fields and coverage may describe a draft.
            hit.discovery.verified_location = original.with_publication(|record| {
                Some(Box::new(library::Fact {
                    value: record.publication_source()?,
                    source: Some(original.source.clone()),
                }))
            });
        }
        let mut db = self
            .open_existing(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_session(session))?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        if let (Some(key), Some(old)) = (publisher, owner)
            && library::owner(&tx, &Identifier::Pmlr(key)).map_err(|e| self.problem(e))?
                != Some(old)
        {
            return Ok(Some(pages::Problem::TargetLost));
        }
        let unchanged=tx.execute(
            "INSERT OR IGNORE INTO candidate_verifications(result_id,evidence)
             SELECT latest_result,?4 FROM candidates
             WHERE session_id=?1 AND candidate_id=?2 AND current_id=candidate_id AND latest_result=?3",
            params![
                session,
                current.candidate_id,
                current.latest_result,
                encode(&hit).map_err(|e|self.problem(e))?
            ],
        ).map_err(|e|self.problem(e))?;
        if unchanged == 0 {
            drop(tx);
            self.session(session)?;
            return Ok(None);
        }
        let ids = hit.with_publication(|r| r.identifiers());
        let matched = resolve(&tx, &hit).map_err(|e| self.problem(e))?;
        let paper = match &matched {
            RecordMatch::Matched(p) => Some(p.paper_id),
            _ => None,
        };
        discover(
            &tx,
            session,
            current.latest_result,
            &ids,
            paper,
            (!matches!(matched, RecordMatch::Conflict(_))).then_some(&hit),
            Some(current.candidate_id),
        )
        .map_err(|e| self.problem(e))?;
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(None)
    }
}

fn same_publication(clue: &Evidence, hit: &Evidence) -> bool {
    if clue.publication_type.is_some() && clue.publication_type != hit.publication_type {
        return false;
    }
    if let Some(source) = &clue.source_id {
        if hit.source_id.as_ref() != Some(source) {
            return false;
        }
        if hit.discovery.version.as_deref() == Some("submittedVersion") {
            return false;
        }
    } else if clue.publication_type == Some(library::PublicationType::Conference) {
        return false;
    }
    let Some(work) = &hit.discovery.openalex else {
        return false;
    };
    work.positions.iter().all(|pos| {
        (clue.source_id.is_some() && clue.source_id != pos.source_id)
            || (pos.conflicting_dois.is_empty() && (pos.doi.is_none() || pos.doi == hit.doi))
    })
}

pub(super) fn resolve_set(db: &Connection, records: &[Evidence]) -> rusqlite::Result<RecordMatch> {
    let mut matched = RecordMatch::CluesOnly;
    for record in records {
        match resolve(db, record)? {
            bad @ RecordMatch::Conflict(_) => return Ok(bad),
            RecordMatch::Matched(paper) => {
                if let RecordMatch::Matched(prior) = &matched
                    && prior.paper_id != paper.paper_id
                {
                    return Ok(RecordMatch::Conflict(IdentityConflict {
                        reason: library::ConflictReason::MultipleOwners,
                        owners: [prior, &paper]
                            .map(|p| (p.primary_identity.clone(), Some(p.paper_id)))
                            .into(),
                    }));
                }
                matched = RecordMatch::Matched(paper);
            }
            direct @ RecordMatch::Unmatched(_) if matches!(matched, RecordMatch::CluesOnly) => {
                matched = direct
            }
            _ => (),
        }
    }
    let paper = match &matched {
        RecordMatch::Matched(p) => Some(p),
        _ => None,
    };
    if let Some(c) = conflict(db, records, paper)? {
        return Ok(RecordMatch::Conflict(c));
    }
    Ok(matched)
}
