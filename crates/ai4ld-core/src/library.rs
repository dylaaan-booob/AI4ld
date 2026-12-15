use crate::{Error, ErrorKind, Result};
use regex::Regex;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use uuid::Uuid;

#[cfg(test)]
mod connection_tests;
mod session;
pub use session::SearchSession;
mod deletion;
pub mod material;
pub use deletion::*;
mod publication_source;
pub use publication_source::*;
mod metadata;
pub(crate) mod pdf;
pub use metadata::*;
pub use pdf::*;
pub(crate) mod pmlr;
pub use pmlr::*;
mod preprint;
pub use preprint::*;
mod note;
pub use note::*;
mod timeline;
pub use timeline::*;

pub struct Library {
    path: PathBuf,
}

/// Evidence for one publication record. Providers map source fields to their
/// roles here before Core checks ownership and relationships between versions.
#[derive(Debug, Clone, Copy, Default)]
pub struct Publication<'a> {
    pub title: Option<&'a str>,
    pub source: Option<&'a Observation>,
    pub metadata: Metadata<'a>,
    pub authors: &'a [&'a str],
    /// Venue identifiers, never paper identities.
    pub issn: Option<&'a str>,
    pub source_id: Option<&'a str>,
    /// Discovery clue. A Work can cover more than one publication.
    pub openalex_work: Option<&'a str>,
    /// Canonical article URL, if present. Only PMLR’s own BibTeX record_id confirms identity.
    pub pmlr_url: Option<&'a str>,
    pub arxiv_claims: &'a [ArxivClaim],
    pub proceedings: Option<PmlrProceedings<'a>>,
    /// This record's own DOI, including a preprint's DOI or arXiv DataCite DOI.
    pub doi: Option<&'a str>,
    pub pmid: Option<&'a str>,
    pub pmcid: Option<&'a str>,
    pub wos: Option<&'a str>,
    pub europe_pmc: Option<&'a str>,
    pub preprint: Option<NativePreprint<'a>>,
    /// Native has-preprint relations on a formal record. Ordinary links belong in Metadata.
    pub has_preprints: &'a [&'a str],
    /// Formal publication declared by a preprint, e.g. the journal DOI in arXiv Atom.
    pub published_dois: &'a [&'a str],
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Identifier {
    Doi(String),
    Pmlr(String),
    Pmid(String),
    Pmcid(String),
    Wos(String),
    EuropePmc(String),
    Arxiv(String),
    Biorxiv(String),
    Medrxiv(String),
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Paper {
    pub paper_id: Uuid,
    pub title: String,
    pub primary_identity: Identifier,
    pub direct_identifiers: Vec<Identifier>,
    #[serde(skip_serializing_if = "Bibliography::is_empty")]
    pub bibliography: Box<Bibliography>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub preprints: Vec<Preprint>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct PaperSummary {
    pub paper_id: Uuid,
    pub title: String,
    pub primary_identity: Identifier,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Admission {
    /// A post-commit warning preserves the original admission and its UUID.
    WithWarnings(Box<crate::Report<Admission>>),
    Created(Paper),
    Reused(Paper),
    Supplemented {
        paper: Paper,
        added: Vec<Identifier>,
    },
    Promoted {
        paper: Paper,
        added: Vec<Identifier>,
    },
    Conflict(IdentityConflict),
    InsufficientEvidence,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RecordMatch {
    CluesOnly,
    Unmatched(Vec<Identifier>),
    Matched(Paper),
    Conflict(IdentityConflict),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityConflict {
    pub reason: ConflictReason,
    /// Includes unbound claims. An absent UUID means no current owner.
    pub owners: Vec<(Identifier, Option<Uuid>)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictReason {
    MultipleOwners,
    IncompatibleIdentifier,
    TargetMismatch,
    IncompleteEvidence,
    IncompatibleVersion,
    CompetingPublication,
}

impl Publication<'_> {
    fn identifiers(self) -> Vec<Identifier> {
        if let Some(preprint) = self.preprint_evidence() {
            return preprint.direct_identifiers;
        }
        if self.preprint.is_some() {
            return vec![];
        }
        // The first valid identifier is primary on admission.
        self.doi
            .and_then(normalize_doi)
            .into_iter()
            .chain(self.pmlr_identity())
            .chain(self.other_identifiers())
            .collect()
    }

    fn preprint_targets(self) -> Vec<Identifier> {
        let mut targets = vec![];
        if self.has_preprints.is_empty() {
            return targets;
        }
        let ids = self.identifiers();
        for target in self
            .has_preprints
            .iter()
            .filter_map(|key| lookup_identifier(key.trim()))
        {
            if !matches!(target, Identifier::Pmlr(_))
                && !ids.contains(&target)
                && !targets.contains(&target)
            {
                targets.push(target);
            }
        }
        targets
    }

    fn other_identifiers(self) -> impl Iterator<Item = Identifier> {
        [
            self.pmid.and_then(normalize_pmid),
            self.pmcid.and_then(normalize_pmcid),
            self.wos.and_then(normalize_wos),
            self.europe_pmc.and_then(normalize_europe_pmc),
        ]
        .into_iter()
        .flatten()
    }
}

impl Library {
    pub fn local() -> Result<Self> {
        let dir = crate::storage::app_dir().map_err(|e| {
            Error::new(
                ErrorKind::LibraryStore,
                "无法定位文献库",
                Path::new("library.sqlite"),
            )
            .because(e)
        })?;
        Ok(Self::in_app_dir(&dir))
    }

    pub fn in_app_dir(dir: &Path) -> Self {
        Self {
            path: dir.join("library.sqlite"),
        }
    }

    fn problem(&self, cause: impl ToString) -> Error {
        Error::new(ErrorKind::LibraryStore, "无法访问文献库", &self.path).because(cause)
    }

    pub fn lookup(&self, key: &str) -> Result<Option<Paper>> {
        let Some(db) = self.reader()? else {
            return Ok(None);
        };
        let tx = db.unchecked_transaction().map_err(|e| self.problem(e))?;
        let mut paper = lookup(&tx, key).map_err(|e| self.problem(e))?;
        if let Some(paper) = &mut paper {
            paper
                .bibliography
                .attribute_source(&tx)
                .map_err(|e| self.problem(e))?;
            for draft in &mut paper.preprints {
                draft
                    .bibliography
                    .attribute_source(&tx)
                    .map_err(|e| self.problem(e))?;
            }
        }
        Ok(paper)
    }

    pub fn match_record(&self, record: Publication<'_>) -> Result<RecordMatch> {
        let ids = record.identifiers();
        if ids.is_empty() {
            return Ok(RecordMatch::CluesOnly);
        }
        let Some(db) = self.reader()? else {
            return Ok(unmatched(ids, record));
        };
        let tx = db.unchecked_transaction().map_err(|e| self.problem(e))?;
        pmlr::verify(&tx, record)
            .and_then(|proof| resolve(&tx, ids, record, proof.as_ref(), None))
            .map_err(|e| self.problem(e))
    }

    pub fn get(&self, key: &str) -> Result<Paper> {
        self.lookup(key)?.ok_or_else(|| {
            Error::new(ErrorKind::PaperNotFound, "未找到文献", &self.path).because(key)
        })
    }

    fn reader(&self) -> Result<Option<Connection>> {
        // With macOS system SQLite, a concurrent READ_ONLY transaction can
        // make BEGIN IMMEDIATE on another connection fail with IOERR_LOCK
        // (EBADF). Use the same open mode without CREATE and forbid writes
        // on this connection. SQLite still opens read-only files read-only.
        let db = self.open_existing(OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        if let Some(db) = &db {
            db.pragma_update(None, "query_only", true)
                .map_err(|e| self.problem(e))?;
        }
        Ok(db)
    }

    fn open_existing(&self, flags: OpenFlags) -> Result<Option<Connection>> {
        if matches!(self.path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        {
            return Ok(None);
        }
        Connection::open_with_flags(&self.path, flags)
            .map(Some)
            .map_err(|e| self.problem(e))
    }

    pub fn list(&self) -> Result<Vec<PaperSummary>> {
        let Some(db) = self.reader()? else {
            return Ok(vec![]);
        };
        db.prepare("SELECT paper_id, title, primary_identity FROM papers ORDER BY rowid DESC")
            .and_then(|mut stmt| {
                stmt.query_map([], |row| {
                    Ok(PaperSummary {
                        paper_id: row.get(0)?,
                        title: row.get(1)?,
                        primary_identity: row.get(2)?,
                    })
                })?
                .collect()
            })
            .map_err(|e| self.problem(e))
    }

    /// Apply only evidence matching an existing paper. Never insert or retarget.
    pub fn complete(&self, target: Uuid, record: Publication<'_>) -> Result<Admission> {
        let mut db = self
            .open_existing(OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_paper(target))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        if !tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM papers WHERE paper_id=?1)",
                [target],
                |r| r.get::<_, bool>(0),
            )
            .map_err(|e| self.problem(e))?
        {
            return Err(self.missing_paper(target));
        }
        let result = admit_record(&tx, record, record.identifiers(), Some(target))
            .map_err(|e| self.problem(e))?;
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(self.adopt_admission(result))
    }

    pub fn admit(&self, record: Publication<'_>) -> Result<Admission> {
        let ids = record.identifiers();
        let title = record.title.map(str::trim).filter(|t| !t.is_empty());
        if ids.is_empty() {
            return Ok(Admission::InsufficientEvidence);
        }
        let mut db = if title.is_some() {
            self.writer()?
        } else if let Some(db) = self.open_existing(OpenFlags::SQLITE_OPEN_READ_WRITE)? {
            db
        } else {
            return Ok(Admission::InsufficientEvidence);
        };
        let tx = self.initialize(&mut db)?;
        let result = admit_record(&tx, record, ids, None).map_err(|e| self.problem(e))?;
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(self.adopt_admission(result))
    }

    fn writer(&self) -> Result<Connection> {
        fs::create_dir_all(self.path.parent().unwrap()).map_err(|e| self.problem(e))?;
        Connection::open(&self.path).map_err(|e| self.problem(e))
    }

    fn initialize<'a>(&self, db: &'a mut Connection) -> Result<rusqlite::Transaction<'a>> {
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS papers (
                paper_id BLOB PRIMARY KEY NOT NULL,
                title TEXT NOT NULL,
                primary_identity TEXT NOT NULL,
                revision BLOB NOT NULL,
                note TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE IF NOT EXISTS bibliographies (
                paper_id BLOB NOT NULL REFERENCES papers(paper_id) ON DELETE CASCADE,
                version TEXT NOT NULL,
                payload TEXT NOT NULL,
                PRIMARY KEY(paper_id,version)
            );
            CREATE TABLE IF NOT EXISTS identities (
                identity TEXT PRIMARY KEY NOT NULL,
                paper_id BLOB NOT NULL REFERENCES papers(paper_id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS paper_identities ON identities(paper_id);
            CREATE TABLE IF NOT EXISTS version_targets (
                target TEXT NOT NULL,
                paper_id BLOB NOT NULL REFERENCES papers(paper_id) ON DELETE CASCADE,
                source TEXT NOT NULL,
                toward_preprint INTEGER NOT NULL,
                PRIMARY KEY (target, source, paper_id)
            );
            CREATE TABLE IF NOT EXISTS preprints (
                paper_id BLOB NOT NULL REFERENCES papers(paper_id) ON DELETE CASCADE,
                primary_identity TEXT NOT NULL,
                evidence TEXT NOT NULL,
                PRIMARY KEY (paper_id, primary_identity)
            );
            CREATE TABLE IF NOT EXISTS pending_revision_fields (
                paper_id BLOB NOT NULL REFERENCES papers(paper_id) ON DELETE CASCADE,
                doi TEXT NOT NULL,
                title TEXT,
                fields TEXT NOT NULL,
                PRIMARY KEY (paper_id, doi)
            );
            CREATE TABLE IF NOT EXISTS completions (
                completion_id BLOB PRIMARY KEY NOT NULL,
                paper_id BLOB NOT NULL,
                summary TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS paper_completions ON completions(paper_id);
            CREATE TABLE IF NOT EXISTS search_sessions (
                session_id BLOB PRIMARY KEY NOT NULL,
                context TEXT
            );",
        )
        .map_err(|e| self.problem(e))?;
        tx.execute_batch(material::SCHEMA)
            .map_err(|e| self.problem(e))?;
        tx.execute_batch(search::SCHEMA)
            .map_err(|e| self.problem(e))?;
        Ok(tx)
    }
}

fn admit_record(
    db: &Connection,
    record: Publication<'_>,
    ids: Vec<Identifier>,
    target: Option<Uuid>,
) -> rusqlite::Result<Admission> {
    let proof = pmlr::verify(db, record)?;
    admit_checked(db, record, ids, target, proof)
}

fn admit_checked(
    db: &Connection,
    record: Publication<'_>,
    ids: Vec<Identifier>,
    target: Option<Uuid>,
    proof: Option<ConferenceMatch>,
) -> rusqlite::Result<Admission> {
    let result = match resolve(db, ids.clone(), record, proof.as_ref(), target)? {
        RecordMatch::CluesOnly => Admission::InsufficientEvidence,
        RecordMatch::Conflict(conflict) => Admission::Conflict(conflict),
        RecordMatch::Matched(mut paper) => {
            let preprint = record.preprint_evidence().is_some()
                || ids.iter().any(|id| paper.preprint_of(id).is_some());
            let promoted = paper.is_preprint() && !preprint;
            if promoted {
                let Some(title) = record.title.map(str::trim).filter(|t| !t.is_empty()) else {
                    return Ok(Admission::InsufficientEvidence);
                };
                paper.promote(db, title, &ids[0])?;
            }
            let updated = preprint && preprint::supplement(db, &mut paper, &ids, record)?;
            let changed = (!preprint || proof.is_some())
                && metadata::supplement(
                    db,
                    &mut paper,
                    if preprint {
                        Publication::default()
                    } else {
                        record
                    },
                    proof,
                )?;
            let added: Vec<_> = ids
                .into_iter()
                .filter(|id| !paper.direct_identifiers.contains(id))
                .collect();
            if added.is_empty() && !updated && !changed {
                return Ok(Admission::Reused(paper));
            }
            db.execute(
                "UPDATE papers SET revision=?1 WHERE paper_id=?2",
                [Uuid::new_v4(), paper.paper_id],
            )?;
            add_identifiers(db, paper.paper_id, &added)?;
            paper.direct_identifiers.extend_from_slice(&added);
            if promoted {
                Admission::Promoted { paper, added }
            } else {
                Admission::Supplemented { paper, added }
            }
        }
        RecordMatch::Unmatched(ids) => {
            let Some(title) = record
                .title
                .map(str::trim)
                .filter(|t| target.is_none() && !t.is_empty())
            else {
                return Ok(Admission::InsufficientEvidence);
            };
            let paper_id = Uuid::new_v4();
            let primary_identity = ids[0].clone();
            db.execute(
                "INSERT INTO papers (paper_id,title,primary_identity,revision) VALUES (?1,?2,?3,?4)",
                params![paper_id, title, primary_identity, Uuid::new_v4()],
            )?;
            add_identifiers(db, paper_id, &ids)?;
            let mut paper = Paper {
                bibliography: Box::default(),
                preprints: vec![],
                paper_id,
                title: title.to_owned(),
                primary_identity,
                direct_identifiers: vec![],
            };
            if record.preprint_evidence().is_some() {
                preprint::supplement(db, &mut paper, &ids, record)?;
            } else {
                metadata::supplement(db, &mut paper, record, None)?;
            }
            paper.direct_identifiers = ids;
            Admission::Created(paper)
        }
    };

    if matches!(
        &result,
        Admission::Created(_) | Admission::Supplemented { .. } | Admission::Promoted { .. }
    ) {
        if let Some(venue) = record.publication_source() {
            sources::remember_position(db, &venue, record.source)?;
        }
        if let Some(location) = record
            .metadata
            .discovery
            .and_then(|d| d.verified_location.as_ref())
        {
            sources::remember_position(db, &location.value, location.source.as_ref())?;
        }
    }
    if let Some(citation) = pmlr::Citation::from(record) {
        match &result {
            Admission::Created(p)
            | Admission::Supplemented { paper: p, .. }
            | Admission::Promoted { paper: p, .. }
            | Admission::Reused(p) => citation.store(db, Some(p.paper_id), None)?,
            _ => (),
        }
    }
    Ok(result)
}

fn add_identifiers(db: &Connection, id: Uuid, ids: &[Identifier]) -> rusqlite::Result<()> {
    let mut stmt = db.prepare("INSERT INTO identities (identity,paper_id) VALUES (?1,?2)")?;
    for key in ids {
        stmt.execute(params![key, id])?;
    }
    search::merge_owned(db, id)
}

fn lookup(db: &Connection, key: &str) -> rusqlite::Result<Option<Paper>> {
    if let Ok(id) = Uuid::parse_str(key) {
        return read_paper(db, id).optional();
    }
    let Some(identity) = lookup_identifier(key.trim()) else {
        return Ok(None);
    };
    owner(db, &identity)?
        .map(|id| read_paper(db, id))
        .transpose()
}

fn lookup_identifier(key: &str) -> Option<Identifier> {
    if let Some((prefix, value)) = key.split_once(':') {
        match prefix.to_ascii_lowercase().as_str() {
            "biorxiv" => {
                return preprint::rxiv(Identifier::Biorxiv, value, None)
                    .map(|p| p.primary_identity);
            }
            "medrxiv" => {
                return preprint::rxiv(Identifier::Medrxiv, value, None)
                    .map(|p| p.primary_identity);
            }
            "arxiv" => return preprint::arxiv(value).map(|p| p.primary_identity),
            "doi" => return preprint::lookup_doi(key),
            "pmlr" => return pmlr::lookup(value),
            "pmid" => return normalize_pmid(value),
            "pmcid" => return normalize_pmcid(value),
            "wos" => return normalize_wos(key),
            "europe_pmc" => return normalize_europe_pmc(value),
            _ => {}
        }
    }
    preprint::lookup_doi(key)
        .or_else(|| preprint::arxiv(key).map(|p| p.primary_identity))
        .or_else(|| pmlr::lookup(key))
        .or_else(|| normalize_pmid(key))
        .or_else(|| normalize_pmcid(key))
        .or_else(|| normalize_europe_pmc(key))
}

fn owner(db: &Connection, identity: &Identifier) -> rusqlite::Result<Option<Uuid>> {
    db.query_row(
        "SELECT paper_id FROM identities WHERE identity=?1",
        [identity],
        |row| row.get(0),
    )
    .optional()
}

fn incompatible(a: &Identifier, b: &Identifier) -> bool {
    if let (Identifier::EuropePmc(x), Identifier::EuropePmc(y)) = (a, b) {
        // Only matching direct evidence can reach this check. MED and PMC
        // identify different sources, each with its own accession space.
        return x != y
            && !preprint::is_ppr(a)
            && x.split_once(':').map(|v| v.0) == y.split_once(':').map(|v| v.0);
    }
    let platform_id = |id: &Identifier| {
        matches!(
            id,
            Identifier::Arxiv(_) | Identifier::Biorxiv(_) | Identifier::Medrxiv(_)
        )
    };
    a != b
        && ((platform_id(a) && platform_id(b))
            || std::mem::discriminant(a) == std::mem::discriminant(b))
}

pub(crate) fn inconsistent(ids: &[Identifier]) -> bool {
    ids.iter()
        .enumerate()
        .any(|(i, a)| ids[..i].iter().any(|b| incompatible(a, b)))
}

fn unmatched(mut ids: Vec<Identifier>, record: Publication<'_>) -> RecordMatch {
    let draft = record.preprint_evidence();
    let targets = record.published_targets(&ids);
    let reverse = record.preprint_targets();
    let reason = if draft
        .as_ref()
        .is_some_and(|d| !reverse.is_empty() || d.competing_ppr_keys(d))
        || (record
            .metadata
            .publication_type
            .is_some_and(|kind| kind != PublicationType::Preprint)
            && (draft.is_some() || !targets.is_empty()))
    {
        ConflictReason::IncompatibleVersion
    } else if draft.is_some() && inconsistent(&targets) {
        ConflictReason::CompetingPublication
    } else if inconsistent(&ids) {
        ConflictReason::IncompatibleIdentifier
    } else {
        return RecordMatch::Unmatched(ids);
    };
    ids.extend(targets);
    ids.extend(reverse);
    RecordMatch::Conflict(IdentityConflict {
        reason,
        owners: ids.into_iter().map(|id| (id, None)).collect(),
    })
}

fn resolve(
    db: &Connection,
    ids: Vec<Identifier>,
    record: Publication<'_>,
    proof: Option<&ConferenceMatch>,
    target: Option<Uuid>,
) -> rusqlite::Result<RecordMatch> {
    if ids.is_empty() {
        return Ok(RecordMatch::CluesOnly);
    }
    let publication_type = record.metadata.publication_type;
    let mut owners: Vec<_> = ids
        .iter()
        .map(|key| Ok((key.clone(), owner(db, key)?)))
        .collect::<rusqlite::Result<_>>()?;
    let draft = record.preprint_evidence();
    // Keep native statements as evidence, but a PMLR relationship needs proceedings.
    let mut reverse = record.preprint_targets();
    if record.pmlr_identity().is_some() {
        reverse.clear();
    }
    if !reverse.is_empty() {
        for id in owners.iter().filter_map(|(_, owner)| *owner) {
            if read_paper(db, id)?.has_pmlr_identity() {
                reverse.clear();
                break;
            }
        }
    }
    let targets = if draft.is_some()
        || publication_type.is_some()
        || owners.iter().any(|(_, id)| id.is_some())
    {
        record.published_targets(&ids)
    } else {
        vec![]
    };
    let conference_target = proof.map(|p| {
        if draft.is_some() {
            &p.article
        } else {
            &p.arxiv
        }
    });
    for target in targets.iter().chain(&reverse).chain(conference_target) {
        owners.push((target.clone(), owner(db, target)?));
    }
    let revisions = record.revision_targets();
    let mut revision_role_conflict = false;
    if publication_type.is_some() {
        for key in &revisions {
            let existing = owner(db, key)?;
            if let Some(id) = existing
                && read_paper(db, id)?.preprint_of(key).is_none()
            {
                revision_role_conflict = true;
            }
            owners.push((key.clone(), existing));
        }
        let mut incoming = db.prepare(
            "SELECT source,paper_id FROM revision_links WHERE target=?1 AND paper_id IS NOT NULL",
        )?;
        for key in ids.iter().chain(&targets) {
            for row in incoming.query_map([key], |r| Ok((r.get(0)?, r.get(1)?)))? {
                revision_role_conflict |= draft.is_none() || targets.contains(key);
                owners.push(row?);
            }
        }
    }
    // Check both roles even for an unbound target. Two forward declarations
    // may share a formal DOI, but that DOI cannot itself be a preprint.
    let mut candidates =
        db.prepare("SELECT source,paper_id,toward_preprint FROM version_targets WHERE target=?1")?;
    let mut roles = vec![];
    for key in ids.iter().chain(&targets).chain(&reverse).chain(&revisions) {
        for result in
            candidates.query_map([key], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, bool>(2)?)))?
        {
            let (source, id, toward_preprint) = result?;
            if toward_preprint && read_paper(db, id)?.has_pmlr_identity() {
                continue;
            }
            if revisions.contains(key) && !ids.contains(key) {
                revision_role_conflict |= !toward_preprint;
                // A shared, unbound preprint target cannot join two publications.
                continue;
            }
            roles.push((key, toward_preprint));
            let candidate = (source, Some(id));
            if !owners.contains(&candidate) {
                owners.push(candidate);
            }
        }
    }
    if revision_role_conflict || revisions.iter().any(|k| targets.contains(k)) {
        return Ok(RecordMatch::Conflict(IdentityConflict {
            reason: ConflictReason::IncompatibleVersion,
            owners,
        }));
    }
    let Some(id) = owners.iter().find_map(|(_, id)| *id) else {
        return Ok(unmatched(ids, record));
    };
    if owners
        .iter()
        .any(|(_, other)| other.is_some_and(|other| other != id))
    {
        return Ok(RecordMatch::Conflict(IdentityConflict {
            reason: ConflictReason::MultipleOwners,
            owners,
        }));
    }
    let paper = read_paper(db, id)?;
    if let Some(binding) = proof.or(paper.bibliography.conference_match.as_ref())
        && ((!binding.compatible(record.arxiv_claims) && ids.contains(&binding.arxiv))
            || paper
                .preprint_of(&binding.arxiv)
                .is_some_and(|draft| !binding.compatible(&draft.arxiv_claims))
            || paper
                .bibliography
                .has_preprints
                .iter()
                .any(|hint| hint.value != binding.arxiv))
    {
        return Ok(RecordMatch::Conflict(IdentityConflict {
            reason: ConflictReason::CompetingPublication,
            owners,
        }));
    }
    let matches = paper
        .preprints
        .iter()
        .filter(|p| p.matches(&ids, record))
        .collect::<Vec<_>>();
    let confirming_type = draft.is_some()
        && paper.preprints.is_empty()
        && paper.bibliography.publication_type.is_none()
        && paper.bibliography.has_preprints.is_empty()
        && !paper.has_pmlr_identity()
        && ids.iter().any(|key| paper.direct_identifiers.contains(key));
    let current_preprint = paper.is_preprint() || confirming_type;
    let incoming_preprint = draft.is_some() || !matches.is_empty();
    let formal_ids: Vec<_> = paper
        .direct_identifiers
        .iter()
        .filter(|id| !current_preprint && paper.preprint_of(id).is_none())
        .collect();
    let formal_hit = formal_ids.iter().any(|key| ids.contains(key));
    let formal_type_missing = if current_preprint {
        !incoming_preprint && publication_type.is_none()
    } else {
        incoming_preprint && matches.is_empty() && paper.bibliography.publication_type.is_none()
    };
    let incompatible_role = roles.into_iter().any(|(key, toward_preprint)| {
        let preprint = reverse.contains(key) || (ids.contains(key) && incoming_preprint);
        toward_preprint != preprint
    });
    if incompatible_role
        || preprint::conflicting_revisions(&matches, draft.as_ref(), record)
        || (formal_type_missing && proof.is_none())
        || (!incoming_preprint && !targets.is_empty())
        || !paper.verified_pmlr_links(&ids, proof)
        || ((incoming_preprint || !targets.is_empty()) && formal_hit)
        || targets
            .iter()
            .any(|key| paper.direct_identifiers.contains(key) && !formal_ids.contains(&key))
        || reverse
            .iter()
            .any(|key| incoming_preprint || formal_ids.contains(&key))
    {
        return Ok(RecordMatch::Conflict(IdentityConflict {
            reason: ConflictReason::IncompatibleVersion,
            owners,
        }));
    }
    let unconfirmed_formal = !incoming_preprint
        && !current_preprint
        && !formal_hit
        && !proof.is_some_and(|p| {
            ids.contains(&p.article)
                && !formal_ids
                    .iter()
                    .any(|k| matches!(k, Identifier::Doi(_) | Identifier::Pmlr(_)))
                && p.confirms_existing(&paper)
        });
    let mut declared = targets;
    for doi in paper.preprints.iter().flat_map(Preprint::declarations) {
        if !declared.contains(doi) {
            declared.push(doi.clone());
        }
    }
    // The article may report only one of a declaration's identifiers.
    // Compare like namespaces and require an actual common identifier.
    let article = formal_ids
        .iter()
        .copied()
        .chain(ids.iter().filter(|_| !incoming_preprint));
    let competing = inconsistent(&declared)
        || declared
            .iter()
            .any(|key| article.clone().any(|id| incompatible(key, id)))
        || (!declared.is_empty()
            && (!incoming_preprint || !current_preprint)
            && !article.clone().any(|id| declared.contains(id)));
    if unconfirmed_formal || competing {
        for key in declared {
            if !owners.iter().any(|(saved, _)| saved == &key) {
                let id = owner(db, &key)?;
                owners.push((key, id));
            }
        }
        for key in formal_ids {
            if !owners.iter().any(|(saved, _)| saved == key) {
                owners.push((key.clone(), Some(id)));
            }
        }
        return Ok(RecordMatch::Conflict(IdentityConflict {
            reason: ConflictReason::CompetingPublication,
            owners,
        }));
    }
    // PPR keys must share a native accession or independently identify
    // distinct numbered releases already verified by their own DOIs.
    let before = owners.len();
    for saved in &paper.direct_identifiers {
        let saved_draft = paper.preprint_of(saved);
        if (draft.is_some() && matches.is_empty() && !current_preprint)
            || saved_draft.map_or(!matches.is_empty(), |d| !matches.contains(&d))
        {
            continue;
        }
        let unrelated_ppr = ids.iter().any(preprint::is_ppr)
            && saved_draft.is_some_and(|d| {
                !d.direct_identifiers
                    .iter()
                    .any(|id| preprint::is_ppr(id) && ids.contains(id))
                    && !d.distinct_ppr(saved, record)
            });
        if !ids.contains(saved)
            && ((unrelated_ppr && preprint::is_ppr(saved))
                || ids.iter().any(|claim| {
                    incompatible(claim, saved)
                        && !saved_draft.is_some_and(|d| {
                            d.distinct_revision(saved, claim, record)
                                || (matches!(
                                    (claim, saved),
                                    (Identifier::Doi(_), Identifier::Doi(_))
                                ) && d.linked_revision(&ids, record))
                        })
                }))
        {
            owners.push((saved.clone(), Some(id)));
        }
    }
    if owners.len() > before || inconsistent(&ids) {
        return Ok(RecordMatch::Conflict(IdentityConflict {
            reason: ConflictReason::IncompatibleIdentifier,
            owners,
        }));
    }
    if incoming_preprint && publication_type.is_some_and(|kind| kind != PublicationType::Preprint) {
        return Ok(RecordMatch::Conflict(IdentityConflict {
            reason: ConflictReason::IncompatibleVersion,
            owners,
        }));
    }
    if target.is_some_and(|target| target != id) {
        return Ok(RecordMatch::Conflict(IdentityConflict {
            reason: ConflictReason::TargetMismatch,
            owners,
        }));
    }
    Ok(RecordMatch::Matched(paper))
}

impl Paper {
    fn verified_pmlr_links(&self, ids: &[Identifier], proof: Option<&ConferenceMatch>) -> bool {
        let all = self.direct_identifiers.iter().chain(ids);
        let Some(article) = all.clone().find(|id| matches!(id, Identifier::Pmlr(_))) else {
            return true;
        };
        let proof = proof.or(self.bibliography.conference_match.as_ref());
        all.filter(|id| matches!(id, Identifier::Arxiv(_)))
            .all(|arxiv| proof.is_some_and(|p| &p.article == article && &p.arxiv == arxiv))
    }

    fn has_pmlr_identity(&self) -> bool {
        self.direct_identifiers
            .iter()
            .any(|key| matches!(key, Identifier::Pmlr(_)))
    }

    fn preprint_of(&self, key: &Identifier) -> Option<&Preprint> {
        self.preprints
            .iter()
            .find(|record| record.direct_identifiers.contains(key))
    }

    fn is_preprint(&self) -> bool {
        self.preprint_of(&self.primary_identity).is_some()
    }

    fn promote(
        &mut self,
        db: &Connection,
        title: &str,
        primary: &Identifier,
    ) -> rusqlite::Result<()> {
        self.title = title.to_owned();
        *self.bibliography = Default::default();
        self.primary_identity = primary.clone();
        db.execute(
            "UPDATE papers SET title=?1, primary_identity=?2 WHERE paper_id=?3",
            params![title, primary, self.paper_id],
        )?;
        Ok(())
    }
}

fn read_paper(db: &Connection, paper_id: Uuid) -> rusqlite::Result<Paper> {
    let (title, primary_identity) = db.query_row(
        "SELECT title, primary_identity FROM papers WHERE paper_id=?1",
        [paper_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let direct_identifiers = db
        .prepare("SELECT identity FROM identities WHERE paper_id=?1 ORDER BY rowid")?
        .query_map([paper_id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let preprints = preprint::read(db, paper_id)?;
    let bibliography = match preprints
        .iter()
        .find(|p| p.primary_identity == primary_identity)
    {
        Some(current) => current.bibliography.clone(),
        None => metadata::read(db, paper_id, &primary_identity)?,
    };
    Ok(Paper {
        bibliography,
        preprints,
        paper_id,
        title,
        primary_identity,
        direct_identifiers,
    })
}

pub(crate) fn doi_spelling(input: &str) -> Option<&str> {
    static DOI: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i-u:^(?:(?:https?://(?:dx\.)?doi\.org/|doi:)\s*)?)(10\.\d{4,9}/\S+)$")
            .unwrap()
    });
    Some(DOI.captures(input.trim())?.get(1)?.as_str())
}

pub(crate) fn normalize_doi(input: &str) -> Option<Identifier> {
    Some(Identifier::Doi(caseless::default_case_fold_str(
        doi_spelling(input)?,
    )))
}

pub(crate) fn normalize_pmid(input: &str) -> Option<Identifier> {
    static PMID: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:(?i-u:https?://(?:pubmed\.ncbi\.nlm\.nih\.gov/|(?:www\.)?ncbi\.nlm\.nih\.gov/pubmed/)))?([0-9]+)/*$").unwrap()
    });
    Some(Identifier::Pmid(PMID.captures(input.trim())?[1].to_owned()))
}

pub(crate) fn normalize_pmcid(input: &str) -> Option<Identifier> {
    static PMC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?i-u)(https?://(?:(?:www\.)?ncbi\.nlm\.nih\.gov/pmc/articles/|pmc\.ncbi\.nlm\.nih\.gov/articles/))?(PMC)?([0-9]+)/*$").unwrap()
    });
    let key = PMC.captures(input.trim())?;
    key.get(1).or_else(|| key.get(2))?;
    Some(Identifier::Pmcid(format!("PMC{}", &key[3])))
}

pub(crate) fn normalize_wos(input: &str) -> Option<Identifier> {
    let value = input.trim().to_ascii_uppercase();
    let key = value.strip_prefix("WOS:")?;
    if !key.bytes().any(|c| c.is_ascii_digit())
        || !(key.bytes().all(|c| c.is_ascii_digit())
            || key.len() == 15 && key.bytes().all(|c| c.is_ascii_alphanumeric()))
    {
        return None;
    }
    Some(Identifier::Wos(value))
}

pub(crate) fn normalize_europe_pmc(input: &str) -> Option<Identifier> {
    let (source, key) = input.trim().split_once(':')?;
    if [source, key]
        .iter()
        .any(|part| part.is_empty() || !part.bytes().all(|c| c.is_ascii_alphanumeric()))
    {
        return None;
    }
    Some(Identifier::EuropePmc(format!(
        "{}:{key}",
        source.to_ascii_uppercase()
    )))
}

impl ToSql for Identifier {
    fn to_sql(&self, a: Assign<'_>) -> rusqlite::Result<()> {
        serde_json::to_string(self)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?
            .to_sql(a)
    }
}

impl FromSql for Identifier {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        serde_json::from_str(value.as_str()?).map_err(|e| FromSqlError::Other(Box::new(e)))
    }
}

mod evidence;
pub use evidence::*;

pub mod completion;
pub mod search;

pub mod sources;
