//! Compare declarations with the other identified records in the response
//! and the investigation before linking any aliases. A conflict keeps the
//! candidates independent, so recheck adjacent evidence on read and Select.
use super::*;
use crate::library;
use std::collections::HashSet;

fn endpoints(e: &Evidence) -> Vec<Identifier> {
    if e.source.provider != "crossref" || e.relations.is_empty() {
        return vec![];
    }
    e.with_publication(|r| r.revision_targets())
}

pub(super) fn index(db: &Connection, id: Uuid, e: &Evidence) -> rusqlite::Result<()> {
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

pub(super) fn competing_numbers(records: &[Evidence]) -> bool {
    records.iter().any(|e| {
        let Some(number) = e.with_publication(|r| r.revision_number()) else {
            return false;
        };
        let targets = endpoints(e);
        records.iter().any(|other| {
            other
                .doi
                .as_deref()
                .and_then(library::normalize_doi)
                .is_some_and(|key| targets.contains(&key))
                && other.with_publication(|r| r.revision_number()).as_ref() == Some(&number)
        })
    })
}

pub(super) fn conflict(
    db: &Connection,
    session: Uuid,
    records: &[Evidence],
    page: &[pages::Row],
) -> rusqlite::Result<Option<IdentityConflict>> {
    let mut checked = HashSet::new();
    let mut related = records.to_vec();
    let mut offset = 0;
    let mut seen = HashSet::new();
    while offset < related.len() {
        let e = &related[offset];
        offset += 1;
        if e.publication_type.is_none() {
            continue;
        }
        let mut candidates = peers(db, session, e)?;
        // A declaration reserves no identity, but an unobserved DOI cannot
        // simultaneously denote a release and a formal publication.
        for target in endpoints(e) {
            let mut stmt=db.prepare("SELECT current_id FROM candidate_versions JOIN candidates USING(candidate_id,session_id)
                WHERE session_id=?1 AND target=?2 AND toward_preprint=0")?;
            for row in stmt.query_map(params![session, target], |r| r.get(0))? {
                candidates.push(row?);
            }
        }
        if !e.published_dois.is_empty()
            && e.publication_type == Some(library::PublicationType::Preprint)
        {
            for target in e.with_publication(|r| r.published_targets(&r.identifiers())) {
                let mut stmt = db.prepare(
                    "SELECT current_id FROM revision_links JOIN candidates USING(candidate_id)
                    WHERE session_id=?1 AND target=?2",
                )?;
                for row in stmt.query_map(params![session, target], |r| r.get(0))? {
                    candidates.push(row?);
                }
            }
        }
        if !page.is_empty()
            && let Some(own) = e.doi.as_deref().and_then(library::normalize_doi)
        {
            let targets = endpoints(e);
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
                        || endpoints(other).contains(&own))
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
