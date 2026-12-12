//! Explicit publication links can identify a different publication. Work
//! clues still require an independent identifier on the queried record.
use super::{Identifier, LookupTarget, Paper, Target, pubmed};
use crate::library::{
    self, Admission, Bibliography, ConflictReason, Evidence, IdentityConflict, Metadata,
    Observation, Preprint, Publication, PublicationType, Relation,
};
use rusqlite::{Connection, Result};

fn probe_key(key: &Identifier) -> Option<Identifier> {
    match key {
        Identifier::Pmid(id) => pubmed::pmid(id),
        Identifier::Pmcid(id) => Some(Identifier::EuropePmc(format!("PMC:{id}"))),
        _ => None,
    }
}

// Europe PMC retained each statement separately because they have no
// common identifier. None of them has been used for ownership yet.
fn separate(draft: &Preprint) -> impl Iterator<Item = (&Observation, &[Vec<Identifier>])> {
    draft.bibliography.discovery.iter().filter_map(|fact| {
        let source = fact.source.as_ref()?;
        let groups = &fact.value.europe_pmc.as_ref()?.separate_targets;
        (source.provider == "europe_pmc"
            && !groups.is_empty()
            && groups
                .iter()
                .flatten()
                .any(|key| !draft.declarations().any(|old| old == key)))
        .then_some((source, groups.as_slice()))
    })
}

pub(super) fn declarations(
    paper: &Paper,
) -> impl Iterator<Item = (&Identifier, &Bibliography, Identifier)> {
    let forward = paper.preprints.iter().flat_map(|draft| {
        draft
            .published_ids
            .iter()
            .chain(separate(draft).flat_map(|(_, groups)| groups.iter().flatten()))
            .filter_map(probe_key)
            .map(|key| (&draft.primary_identity, &*draft.bibliography, key))
    });
    let reverse = paper.bibliography.has_preprints.iter().filter_map(|fact| {
        let Identifier::Pmid(id) = &fact.value else {
            return None;
        };
        (!paper.is_preprint() && paper.bibliography.publication_type.is_some()).then_some((
            &paper.primary_identity,
            &*paper.bibliography,
            pubmed::pmid(id)?,
        ))
    });
    forward.chain(reverse)
}

pub(super) fn apply(
    db: &Connection,
    paper: &Paper,
    record: &Evidence,
    target: &Target,
) -> Result<Admission> {
    let key = match (target.purpose.as_str(), &target.key) {
        ("efetch", LookupTarget::Direct(id @ Identifier::Pmid(_))) => id,
        ("core", LookupTarget::Direct(id @ Identifier::EuropePmc(k))) if k.starts_with("PMC:") => {
            id
        }
        _ => return record.apply_to(db, paper),
    };
    let mut pending = paper
        .preprints
        .iter()
        .flat_map(separate)
        .filter(|(_, groups)| {
            groups
                .iter()
                .flatten()
                .any(|id| probe_key(id).as_ref() == Some(key))
        })
        .peekable();
    if pending.peek().is_none() {
        return record.apply_to(db, paper);
    }
    let ids = record.with_publication(|p| p.identifiers());
    let mut links = vec![];
    for (source, groups) in pending {
        let keys: Vec<_> = groups.iter().flatten().collect();
        let reason = if record.publication_type == Some(PublicationType::Preprint) {
            Some(ConflictReason::IncompatibleVersion)
        } else if keys
            .iter()
            .any(|key| ids.iter().any(|id| library::incompatible(key, id)))
        {
            Some(ConflictReason::CompetingPublication)
        } else {
            None
        };
        if let Some(reason) = reason {
            let owners = keys
                .into_iter()
                .chain(&ids)
                .map(|key| Ok((key.clone(), library::owner(db, key)?)))
                .collect::<Result<_>>()?;
            return Ok(Admission::Conflict(IdentityConflict { reason, owners }));
        }
        if record.publication_type != Some(PublicationType::Journal)
            || groups
                .iter()
                .any(|group| !group.iter().any(|key| ids.contains(key)))
        {
            return Ok(Admission::InsufficientEvidence);
        }
        links.push((source, keys));
    }
    // Re-admit just the original declarations, then the verified article.
    // Both pass through the usual ownership checks. An independent owner
    // of any alias on the article must also roll back the draft's links.
    db.execute_batch("SAVEPOINT medical_links")?;
    let mut result = None;
    for (source, keys) in links {
        let relations = keys
            .iter()
            .filter_map(|id| Relation::preprint_of(id))
            .collect::<Vec<_>>();
        let dois = keys
            .iter()
            .filter_map(|id| match id {
                Identifier::Doi(doi) => Some(doi.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        let declaration = Publication {
            source: Some(source),
            europe_pmc: Some(&source.record_id),
            published_dois: &dois,
            metadata: Metadata {
                publication_type: Some(PublicationType::Preprint),
                relations: &relations,
                ..Default::default()
            },
            ..Default::default()
        };
        let admission = library::admit_record(
            db,
            declaration,
            declaration.identifiers(),
            Some(paper.paper_id),
        )?;
        if matches!(
            admission,
            Admission::Conflict(_) | Admission::InsufficientEvidence
        ) {
            result = Some(admission);
            break;
        }
    }
    let result = match result {
        Some(rejected) => rejected,
        None => record.apply_to(db, paper)?,
    };
    if matches!(
        result,
        Admission::Conflict(_) | Admission::InsufficientEvidence
    ) {
        db.execute_batch("ROLLBACK TO medical_links")?;
    }
    db.execute_batch("RELEASE medical_links")?;
    Ok(result)
}
