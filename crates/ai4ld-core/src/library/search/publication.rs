//! A title is only a reason to ask PubMed. Only a matching formal record
//! can connect declarations that name different namespaces.
use super::*;
use crate::library::{self, PublicationType};

pub(in crate::library) fn clue(
    db: &Connection,
    paper: Option<Uuid>,
    candidate: Option<Uuid>,
    title: Option<&str>,
    source: &Identifier,
    target: &Identifier,
) -> rusqlite::Result<()> {
    if matches!(target, Identifier::Pmid(_) | Identifier::Doi(_)) {
        db.execute(
            "INSERT OR IGNORE INTO publication_clues VALUES(?1,?2,?3,?4,?5)",
            params![
                paper,
                candidate,
                library::pmlr::normalized(title.unwrap_or_default()),
                source,
                target
            ],
        )?;
    }
    Ok(())
}

#[derive(Debug, Serialize, Deserialize)]
struct Pair {
    doi: String,
    pmid: String,
    peer: Option<Uuid>,
    owners: Vec<(Identifier, Option<Uuid>)>,
}

impl Pair {
    // A candidate peer may already have entered the Library while EFetch
    // was running. Reuse the article only for the same source and target
    // keys, and never transfer a check away from an existing owner.
    fn still_applies(&self, current: &Self) -> bool {
        self.doi == current.doi
            && self.pmid == current.pmid
            && self
                .owners
                .iter()
                .zip(&current.owners)
                .all(|((key, old), (other, now))| key == other && (old.is_none() || old == now))
    }
}

#[derive(Serialize, Deserialize)]
struct Check {
    plan: Pair,
    article: Option<Evidence>,
    problem: Option<pages::Problem>,
}

fn pair(db: &Connection, session: Uuid, id: Uuid) -> rusqlite::Result<Option<Pair>> {
    let mut rows = db.prepare(
        "SELECT a.target,b.target,a.source,b.source,peer.current_id
         FROM candidates origin
         JOIN candidates c ON c.current_id=origin.current_id
         JOIN publication_clues a ON a.candidate_id=c.candidate_id
         JOIN publication_clues b ON (a.title<>'' AND b.title=a.title) OR b.source=a.source
         LEFT JOIN candidates peer ON peer.candidate_id=b.candidate_id
         WHERE origin.session_id=?1 AND origin.candidate_id=?2
         AND (peer.session_id=?1 OR b.paper_id IS NOT NULL) AND a.target<>b.target
         ORDER BY a.source<>b.source, b.paper_id IS NULL, b.rowid",
    )?;
    let mut rows = rows.query(params![session, id])?;
    let mut selected: Option<Pair> = None;
    while let Some(row) = rows.next()? {
        let (doi, pmid) = match (row.get(0)?, row.get(1)?) {
            (Identifier::Doi(doi), Identifier::Pmid(pmid))
            | (Identifier::Pmid(pmid), Identifier::Doi(doi)) => (doi, pmid),
            _ => continue,
        };
        let mut owners = vec![];
        for key in [
            row.get(2)?,
            row.get(3)?,
            Identifier::Doi(doi.clone()),
            Identifier::Pmid(pmid.clone()),
        ] {
            let owner = library::owner(db, &key)?;
            owners.push((key, owner));
        }
        if owners[0].0 != owners[1].0 && owners[2].1.is_some() && owners[2].1 == owners[3].1 {
            continue;
        }
        if let Some(old) = &selected {
            if old.doi != doi || old.pmid != pmid {
                return Ok(None);
            }
        } else {
            selected = Some(Pair {
                doi,
                pmid,
                owners,
                peer: row.get(4)?,
            });
        }
    }
    Ok(selected)
}

fn previous(db: &Connection, current: Uuid) -> rusqlite::Result<Option<Check>> {
    db.query_row("SELECT evidence FROM candidates JOIN publication_checks ON latest_result=result_id WHERE candidate_id=?1",[current],|r|decode(r,0)).optional()
}

pub(super) fn needs_check(db: &Connection, session: Uuid, id: Uuid) -> rusqlite::Result<bool> {
    let Some(plan) = pair(db, session, id)? else {
        return Ok(false);
    };
    Ok(!previous(db, id)?.is_some_and(|c| c.plan.still_applies(&plan) && c.article.is_some()))
}

impl Library {
    pub(super) async fn verify_publication(
        &self,
        session: Uuid,
        id: Uuid,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<()> {
        let current = self.candidate(id)?;
        let db = self
            .open_existing(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_session(session))?;
        let Some(plan) = pair(&db, session, id).map_err(|e| self.problem(e))? else {
            return Ok(());
        };
        let mut article = None;
        let exact = pubmed::Exact::new(std::slice::from_ref(&plan.pmid), &[])
            .map_err(|_| self.problem("无效的 PMID"))?;
        let fetch = exact.fetch_progress(client, wait, |page, _| {
            article = page.rows.first().and_then(|row| row.evidence.clone());
            Ok(())
        });
        let deleted = async {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                if let Err(e) = self.session(session) {
                    break e;
                }
            }
        };
        let groups = tokio::select! { res=fetch=>res?, e=deleted=>return Err(e) };
        let check = Check {
            plan,
            article,
            problem: groups[0].problems.first().copied(),
        };
        db.execute(
            "INSERT OR REPLACE INTO publication_checks SELECT latest_result,?3 FROM candidates
            WHERE candidate_id=?1 AND current_id=candidate_id AND latest_result=?2",
            params![
                current.candidate_id,
                current.latest_result,
                encode(&check).map_err(|e| self.problem(e))?
            ],
        )
        .map_err(|e| self.problem(e))?;
        self.session(session)?;
        Ok(())
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PublicationOutcome {
    Verified {
        pmid: String,
        doi: String,
    },
    Unresolved {
        reason: &'static str,
        problem: Option<pages::Problem>,
    },
    Distinct {
        pmid: String,
        doi: String,
    },
}

pub(super) fn verified(
    db: &Connection,
    current: Uuid,
    records: &mut Vec<Evidence>,
    receipt: &mut Receipt,
) -> rusqlite::Result<Option<IdentityConflict>> {
    use PublicationOutcome::*;
    use library::ConflictReason;
    let session = db.query_row(
        "SELECT session_id FROM candidates WHERE candidate_id=?1",
        [current],
        |r| r.get(0),
    )?;
    let check = previous(db, current)?;
    if let Some(c) = &check {
        for (key, original) in &c.plan.owners {
            let now = library::owner(db, key)?;
            if original.is_some() && *original != now {
                return Ok(Some(IdentityConflict {
                    reason: ConflictReason::TargetMismatch,
                    owners: vec![(key.clone(), now)],
                }));
            }
        }
    }
    let Some(plan) = pair(db, session, current)? else {
        return Ok(None);
    };
    let Some(check) = check.filter(|c| c.plan.still_applies(&plan)) else {
        receipt.publication = Some(Unresolved {
            reason: "verification_incomplete",
            problem: None,
        });
        return Ok(None);
    };
    let Some(article) = check.article else {
        receipt.publication = Some(Unresolved {
            reason: "efetch_unavailable",
            problem: check.problem,
        });
        return Ok(None);
    };
    if article.publication_type == Some(PublicationType::Preprint)
        || article.discovery.pmid.as_ref() != Some(&plan.pmid)
    {
        return Ok(Some(IdentityConflict {
            reason: ConflictReason::IncompatibleVersion,
            owners: plan.owners,
        }));
    }
    let Some(doi) = &article.doi else {
        receipt.publication = Some(Unresolved {
            reason: "missing_article_doi",
            problem: None,
        });
        return Ok(None);
    };
    if article.publication_type != Some(PublicationType::Journal) {
        receipt.publication = Some(Unresolved {
            reason: "missing_article_role",
            problem: None,
        });
        return Ok(None);
    }
    if doi != &plan.doi {
        if plan.owners[0].0 == plan.owners[1].0 {
            return Ok(Some(IdentityConflict {
                reason: ConflictReason::CompetingPublication,
                owners: plan.owners,
            }));
        }
        receipt.publication = Some(Distinct {
            pmid: plan.pmid,
            doi: doi.clone(),
        });
        return Ok(None);
    }
    // Only augment the admission copy. Keep the original statements
    // independently readable in the SearchResult and the native evidence.
    for record in records.iter_mut() {
        let Some(native) = &record.discovery.europe_pmc else {
            continue;
        };
        let targets = native.separate_targets.iter().flatten();
        if plan.owners[2..]
            .iter()
            .all(|(key, _)| targets.clone().any(|t| t == key))
        {
            for (key, _) in &plan.owners[2..] {
                record.bind_publication(key);
            }
        }
    }
    receipt.publication = Some(Verified {
        pmid: plan.pmid,
        doi: plan.doi,
    });
    records.push(article);
    if let Some(peer) = plan.peer
        && peer != current
    {
        records.extend(screening::evidence(db, peer)?);
    }
    Ok(None)
}
