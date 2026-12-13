//! Compare declarations with the other identified records in the response
//! and the investigation before linking any aliases. A conflict keeps the
//! candidates independent, so recheck adjacent evidence on read and Select.
use super::*;
use crate::library;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

// A reverse link may arrive without any prior clue. Record just the removed
// keys for running searches instead of snapshotting every Paper on each request.
pub(in crate::library) fn withdraw(db: &Connection, id: Uuid) -> rusqlite::Result<()> {
    let mut stmt = db.prepare("SELECT identity FROM identities WHERE paper_id=?1")?;
    // Hash the canonical, namespaced identity. For example, a has-preprint
    // DOI can resolve to an arXiv ID with no DOI stored on the Paper.
    let removed = stmt
        .query_map([id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    for key in &removed {
        db.execute("INSERT OR IGNORE INTO withdrawn_revisions
            SELECT search_id,?1 FROM searches
            WHERE json_extract(summary,'$.state')='running' AND json_extract(summary,'$.provider')='crossref'",
            [Sha256::digest(key).as_slice()])?;
    }
    // After executor loss only committed evidence can still be selected.
    // Never accumulate unrelated future deletions against abandoned searches.
    let mut pending = db.prepare(
        "SELECT r.search_id,r.evidence FROM search_results r
        JOIN searches s USING(search_id) WHERE json_extract(r.summary,'$.pending_identity')
        AND json_extract(s.summary,'$.state')!='running'",
    )?;
    for row in pending.query_map([], |r| {
        Ok((r.get::<_, Uuid>(0)?, decode::<Evidence>(r, 1)?))
    })? {
        let (search, e) = row?;
        for key in guarded_claims(db, &e)? {
            let encoded = encode(&key)?;
            if removed.contains(&encoded) {
                db.execute(
                    "INSERT OR IGNORE INTO withdrawn_revisions VALUES(?1,?2)",
                    params![search, Sha256::digest(encoded).as_slice()],
                )?;
            }
        }
    }
    Ok(())
}

pub(super) fn retire(db: &Connection, search: Uuid) -> rusqlite::Result<()> {
    db.execute("DELETE FROM withdrawn_revisions WHERE search_id=?1 AND NOT EXISTS
        (SELECT 1 FROM search_results WHERE search_id=?1 AND json_extract(summary,'$.pending_identity'))",
        [search])?;
    Ok(())
}

pub(super) fn claims(e: &Evidence) -> Vec<Identifier> {
    e.with_publication(|r| {
        let mut keys = r.identifiers();
        keys.extend(r.published_targets(&keys));
        keys.extend(r.preprint_targets());
        keys.extend(r.revision_targets());
        keys
    })
}

// A reverse declaration on the owner may be the only link to the response.
fn guarded_claims(db: &Connection, e: &Evidence) -> rusqlite::Result<Vec<Identifier>> {
    let mut keys = claims(e);
    if let RecordMatch::Matched(paper) = resolve(db, e)? {
        keys.extend(paper.direct_identifiers);
    }
    Ok(keys)
}

fn endpoints(e: &Evidence) -> Vec<Identifier> {
    if e.source.provider != "crossref" || e.relations.is_empty() {
        return vec![];
    }
    e.with_publication(|r| r.revision_targets())
}

fn publications(e: &Evidence) -> Vec<Identifier> {
    if e.published_dois.is_empty() || e.publication_type != Some(library::PublicationType::Preprint)
    {
        return vec![];
    }
    e.with_publication(|r| r.published_targets(&r.identifiers()))
}

fn publication_edges(e: &Evidence) -> Vec<(Identifier, bool)> {
    match e.publication_type {
        None => vec![],
        Some(library::PublicationType::Preprint) => publications(e)
            .into_iter()
            .map(|key| (key, false))
            .collect(),
        Some(_) => e
            .with_publication(|r| r.preprint_targets())
            .into_iter()
            .map(|key| (key, true))
            .collect(),
    }
}

pub(super) fn index(
    db: &Connection,
    session: Uuid,
    id: Uuid,
    e: &Evidence,
    disputed: bool,
) -> rusqlite::Result<()> {
    // Retain contradictory roles for conflict checks only, never for merging candidates.
    if disputed {
        for (key, reverse) in publication_edges(e) {
            db.execute(
                "INSERT OR IGNORE INTO candidate_versions VALUES(?1,?2,?3,?4,1)",
                params![session, key, reverse, id],
            )?;
        }
    }
    if let Some(source) = e.doi.as_deref().and_then(library::normalize_doi) {
        for key in endpoints(e) {
            db.execute("INSERT OR IGNORE INTO revision_links(candidate_id,source,target) VALUES (?1,?2,?3)",params![id,source,key])?;
        }
    }
    Ok(())
}

pub(super) fn peers(db: &Connection, session: Uuid, e: &Evidence) -> rusqlite::Result<Vec<Uuid>> {
    let Some(own) = e.doi.as_deref().and_then(library::normalize_doi) else {
        return Ok(vec![]);
    };
    if e.publication_type.is_none() {
        return Ok(vec![]);
    }
    let mut found = db
        .prepare(
            "SELECT c.current_id FROM revision_links r JOIN candidates c USING(candidate_id)
         WHERE c.session_id=?1 AND r.target=?2",
        )?
        .query_map(params![session, own], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<Uuid>>>()?;
    for key in endpoints(e) {
        let candidate:Option<Uuid> = db.query_row(
            "SELECT current_id FROM candidate_identities JOIN candidates USING(candidate_id,session_id)
             WHERE session_id=?1 AND identity=?2",params![session,key],|r|r.get(0)).optional()?;
        if let Some(id) = candidate
            && screening::evidence(db, id)?.iter().any(|other| {
                other.publication_type.is_some()
                    && other.with_publication(|r| r.identifiers().contains(&key))
            })
        {
            found.push(id);
        }
    }
    Ok(found)
}

// Revision numbers are unique within a connected set of declarations.
// Sharing a publication alone never puts two drafts in this set.
pub(super) fn competing_numbers(records: &[Evidence], paper: Option<&library::Paper>) -> bool {
    let mut links: HashMap<Identifier, Vec<Identifier>> = HashMap::new();
    let mut numbers: HashMap<Identifier, HashSet<String>> = HashMap::new();
    let mut connect = |a: Identifier, b: Identifier| {
        links.entry(a.clone()).or_default().push(b.clone());
        links.entry(b).or_default().push(a);
    };
    for e in records {
        let Some(doi) = e.doi.as_deref().and_then(library::normalize_doi) else {
            continue;
        };
        for target in endpoints(e) {
            connect(doi.clone(), target);
        }
        if let Some(number) = e.with_publication(|r| r.revision_number()) {
            numbers.entry(doi).or_default().insert(number);
        }
    }
    for draft in paper.into_iter().flat_map(|p| &p.preprints) {
        for (source, target) in draft.revision_links() {
            connect(source, target);
        }
        for (doi, number) in draft.numbered_dois() {
            numbers
                .entry(Identifier::Doi(doi.to_owned()))
                .or_default()
                .insert(number);
        }
    }
    while let Some(start) = links.keys().next().cloned() {
        let mut stack = vec![start];
        let mut used = HashSet::new();
        while let Some(key) = stack.pop() {
            if let Some(neighbors) = links.remove(&key) {
                stack.extend(neighbors);
                if let Some(values) = numbers.remove(&key)
                    && (values.len() > 1 || values.into_iter().any(|n| !used.insert(n)))
                {
                    return true;
                }
            }
        }
    }
    false
}

// Walk only indexed Library declarations. These extra endpoints are for
// conflict checks, never for claiming the identity of a missing revision.
fn connected(db: &Connection, e: &Evidence) -> rusqlite::Result<Vec<Identifier>> {
    let mut keys = endpoints(e);
    let mut pending = keys.clone();
    pending.extend(e.doi.as_deref().and_then(library::normalize_doi));
    let mut stmt = db.prepare(
        "SELECT source FROM revision_links WHERE paper_id IS NOT NULL AND target=?1
        UNION SELECT target FROM revision_links WHERE paper_id IS NOT NULL AND source=?1",
    )?;
    while let Some(key) = pending.pop() {
        for key in stmt.query_map([key], |r| r.get::<_, Identifier>(0))? {
            let key = key?;
            if !keys.contains(&key) {
                pending.push(key.clone());
                keys.push(key);
            }
        }
    }
    Ok(keys)
}

pub(super) struct Response<'a> {
    pub search: Uuid,
    pub page: &'a [pages::Row],
    pub missing: &'a HashSet<Identifier>,
}

pub(super) fn conflict(
    db: &Connection,
    session: Uuid,
    records: &[Evidence],
    response: Option<Response<'_>>,
) -> rusqlite::Result<Option<IdentityConflict>> {
    let page = response.as_ref().map_or(&[][..], |r| r.page);
    let withdrawn = match &response {
        Some(Response { search, .. }) => db
            .prepare("SELECT doi_hash FROM withdrawn_revisions WHERE search_id=?1")?
            .query_map([search], |r| r.get::<_, Vec<u8>>(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?,
        None => HashSet::new(),
    };
    let mut checked = HashSet::new();
    let mut related = records.to_vec();
    let mut offset = 0;
    let mut seen = HashSet::new();
    while offset < related.len() {
        let e = &related[offset];
        offset += 1;
        if !withdrawn.is_empty() {
            for key in guarded_claims(db, e)? {
                if withdrawn.contains(Sha256::digest(encode(&key)?).as_slice()) {
                    return Ok(Some(IdentityConflict {
                        reason: library::ConflictReason::TargetMismatch,
                        owners: vec![(key.clone(), library::owner(db, &key)?)],
                    }));
                }
            }
        }
        if e.publication_type.is_none() {
            continue;
        }
        let mut candidates = peers(db, session, e)?;
        // A declared article can itself arrive as a draft (and conversely).
        // Check the other end's evidence even if its role prevents a merge.
        if e.source.provider == "crossref"
            && let Some(own) = e.doi.as_deref().and_then(library::normalize_doi)
        {
            let mut incoming = db.prepare(
                "SELECT current_id FROM candidate_versions JOIN candidates USING(session_id,candidate_id)
                 WHERE session_id=?1 AND target=?2")?;
            for row in incoming.query_map(params![session, own], |r| r.get(0))? {
                candidates.push(row?);
            }
            let mut direct = db.prepare(
                "SELECT current_id FROM candidate_identities JOIN candidates USING(session_id,candidate_id)
                 WHERE session_id=?1 AND identity=?2")?;
            for (key, _) in publication_edges(e) {
                for row in direct.query_map(params![session, key], |r| r.get(0))? {
                    candidates.push(row?);
                }
            }
        }
        // A declaration reserves no identity, but an unobserved DOI cannot
        // simultaneously denote a release and a formal publication.
        let targets = connected(db, e)?;
        for target in &targets {
            let mut stmt=db.prepare("SELECT current_id FROM candidate_versions JOIN candidates USING(candidate_id,session_id)
                WHERE session_id=?1 AND target=?2 AND toward_preprint=0
                UNION SELECT current_id FROM revision_links JOIN candidates USING(candidate_id)
                WHERE session_id=?1 AND target=?2
                UNION SELECT current_id FROM candidate_identities JOIN candidates USING(candidate_id,session_id)
                WHERE session_id=?1 AND identity=?2")?;
            for row in stmt.query_map(params![session, target], |r| r.get(0))? {
                candidates.push(row?);
            }
        }
        let formal = publications(e);
        for target in &formal {
            let mut stmt = db.prepare(
                "SELECT current_id FROM revision_links JOIN candidates USING(candidate_id)
                    WHERE session_id=?1 AND target=?2",
            )?;
            for row in stmt.query_map(params![session, target], |r| r.get(0))? {
                candidates.push(row?);
            }
        }
        if !page.is_empty()
            && let Some(own) = e.doi.as_deref().and_then(library::normalize_doi)
        {
            for (i, item) in page.iter().enumerate() {
                let Some(other) = item
                    .evidence
                    .as_ref()
                    .filter(|v| v.publication_type.is_some())
                else {
                    continue;
                };
                if !seen.contains(&i)
                    && (other
                        .doi
                        .as_deref()
                        .and_then(library::normalize_doi)
                        .is_some_and(|k| targets.contains(&k))
                        || endpoints(other)
                            .iter()
                            .any(|t| t == &own || targets.contains(t) || formal.contains(t))
                        || publications(other).iter().any(|t| targets.contains(t)))
                {
                    seen.insert(i);
                    related.push(other.clone());
                }
            }
        }
        candidates.retain(|id| checked.insert(*id));
        for id in candidates {
            related.extend(screening::evidence(db, id)?);
        }
    }
    if related.len() > records.len()
        && let RecordMatch::Conflict(c) = screening::resolve_set(db, &related)?
    {
        return Ok(Some(c));
    }
    if let Some(response) = response.filter(|r| !r.missing.is_empty()) {
        // An interrupted lookup cannot establish the other end's role. A direct
        // identity already verified in the Library or session is still usable.
        for e in &related {
            for key in endpoints(e)
                .into_iter()
                .chain(publication_edges(e).into_iter().map(|p| p.0))
            {
                if response.missing.contains(&key)
                    && library::owner(db, &key)?.is_none()
                    && !related.iter().any(|other| {
                        other.publication_type.is_some()
                            && other.with_publication(|r| r.identifiers().contains(&key))
                    })
                {
                    return Ok(Some(IdentityConflict {
                        reason: library::ConflictReason::IncompleteEvidence,
                        owners: vec![(key, None)],
                    }));
                }
            }
        }
    }
    Ok(None)
}

// Re-admission can outlive the Paper and the Search that attested its link.
// Carry the original declaration alone, never another session's book or coverage.
pub(super) fn retained(
    db: &Connection,
    current: Uuid,
    records: &mut Vec<Evidence>,
) -> rusqlite::Result<()> {
    let mut stmt = db.prepare(
        "SELECT evidence FROM revision_links JOIN candidates USING(candidate_id)
        WHERE current_id=?1 AND evidence IS NOT NULL",
    )?;
    for row in stmt.query_map([current], |r| {
        decode::<library::Fact<library::Relation>>(r, 0)
    })? {
        let fact = row?;
        let Some(source) = fact.source else {
            continue;
        };
        if records.iter().any(|e| {
            e.source.provider == source.provider
                && e.source.record_id == source.record_id
                && e.relations.contains(&fact.value)
        }) {
            continue;
        }
        records.push(Evidence {
            doi: Some(source.record_id.clone()),
            source,
            publication_type: Some(library::PublicationType::Preprint),
            relations: vec![fact.value],
            title: None,
            source_id: None,
            keywords: vec![],
            authors: vec![],
            abstract_text: None,
            source_name: None,
            issns: vec![],
            volume: None,
            issue: None,
            pages: None,
            article_number: None,
            citation_count: None,
            discovery: Default::default(),
            dates: vec![],
            published_dois: vec![],
            has_preprints: vec![],
            linked_preprints: vec![],
            lookups: vec![],
        });
    }
    Ok(())
}
