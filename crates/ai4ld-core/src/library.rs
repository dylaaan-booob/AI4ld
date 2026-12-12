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

mod metadata;
pub use metadata::*;
mod preprint;
pub use preprint::*;
mod note;
pub use note::*;

pub struct Library {
    path: PathBuf,
}

/// Direct evidence from a publication record, excluding links to other versions.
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
    pub doi: Option<&'a str>,
    pub pmid: Option<&'a str>,
    pub pmcid: Option<&'a str>,
    pub wos: Option<&'a str>,
    pub europe_pmc: Option<&'a str>,
    pub preprint: Option<NativePreprint<'a>>,
    /// A native declaration pointing to a separate publication, never a direct alias.
    pub published_doi: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Identifier {
    Doi(String),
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
    Created(Paper),
    Reused(Paper),
    Supplemented {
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

#[derive(Debug, PartialEq, Eq)]
pub struct IdentityConflict {
    pub reason: ConflictReason,
    /// Includes unbound claims. An absent UUID means no current owner.
    pub owners: Vec<(Identifier, Option<Uuid>)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ConflictReason {
    MultipleOwners,
    IncompatibleIdentifier,
    TargetMismatch,
    IncompatibleVersion,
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
            .chain(self.other_identifiers())
            .collect()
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
        lookup(&tx, key).map_err(|e| self.problem(e))
    }

    pub fn match_record(&self, record: Publication<'_>) -> Result<RecordMatch> {
        let ids = record.identifiers();
        if ids.is_empty() {
            return Ok(RecordMatch::CluesOnly);
        }
        let Some(db) = self.reader()? else {
            return Ok(unmatched(ids));
        };
        let tx = db.unchecked_transaction().map_err(|e| self.problem(e))?;
        resolve(&tx, ids, record.metadata.publication_type).map_err(|e| self.problem(e))
    }

    pub fn get(&self, key: &str) -> Result<Paper> {
        self.lookup(key)?.ok_or_else(|| {
            Error::new(ErrorKind::PaperNotFound, "未找到文献", &self.path).because(key)
        })
    }

    fn reader(&self) -> Result<Option<Connection>> {
        self.open_existing(OpenFlags::SQLITE_OPEN_READ_ONLY)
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
        Ok(result)
    }

    pub fn admit(&self, record: Publication<'_>) -> Result<Admission> {
        let ids = record.identifiers();
        let title = record.title.map(str::trim).filter(|t| !t.is_empty());
        if ids.is_empty() {
            return Ok(Admission::InsufficientEvidence);
        }
        let mut db = if title.is_some() {
            fs::create_dir_all(self.path.parent().unwrap()).map_err(|e| self.problem(e))?;
            Connection::open(&self.path).map_err(|e| self.problem(e))?
        } else if let Some(db) = self.open_existing(OpenFlags::SQLITE_OPEN_READ_WRITE)? {
            db
        } else {
            return Ok(Admission::InsufficientEvidence);
        };
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS papers (
                paper_id BLOB PRIMARY KEY NOT NULL,
                title TEXT NOT NULL,
                primary_identity TEXT NOT NULL,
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
            CREATE TABLE IF NOT EXISTS preprints (
                paper_id BLOB NOT NULL REFERENCES papers(paper_id) ON DELETE CASCADE,
                family TEXT NOT NULL,
                evidence TEXT NOT NULL,
                PRIMARY KEY (paper_id, family)
            );",
        )
        .map_err(|e| self.problem(e))?;
        let result = admit_record(&tx, record, ids, None).map_err(|e| self.problem(e))?;
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(result)
    }
}

fn admit_record(
    db: &Connection,
    record: Publication<'_>,
    ids: Vec<Identifier>,
    target: Option<Uuid>,
) -> rusqlite::Result<Admission> {
    match resolve(db, ids.clone(), record.metadata.publication_type)? {
        RecordMatch::CluesOnly => Ok(Admission::InsufficientEvidence),
        RecordMatch::Conflict(conflict) => Ok(Admission::Conflict(conflict)),
        RecordMatch::Matched(mut paper) => {
            if target.is_some_and(|target| target != paper.paper_id) {
                let owners = ids
                    .into_iter()
                    .map(|key| Ok((key.clone(), owner(db, &key)?)))
                    .collect::<rusqlite::Result<_>>()?;
                return Ok(Admission::Conflict(IdentityConflict {
                    reason: ConflictReason::TargetMismatch,
                    owners,
                }));
            }
            let added: Vec<_> = ids
                .into_iter()
                .filter(|id| !paper.direct_identifiers.contains(id))
                .collect();
            let updated = preprint::supplement(db, &mut paper, record.preprint_evidence())?;
            let changed = metadata::supplement(db, &mut paper, record)?;
            if added.is_empty() && !updated && !changed {
                return Ok(Admission::Reused(paper));
            }
            add_identifiers(db, paper.paper_id, &added)?;
            paper.direct_identifiers.extend_from_slice(&added);
            Ok(Admission::Supplemented { paper, added })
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
                "INSERT INTO papers (paper_id,title,primary_identity) VALUES (?1,?2,?3)",
                params![paper_id, title, primary_identity],
            )?;
            add_identifiers(db, paper_id, &ids)?;
            let preprints = record.preprint_evidence().into_iter().collect::<Vec<_>>();
            if let Some(family) = preprints.first() {
                family.save(db, paper_id)?;
            }
            let mut paper = Paper {
                bibliography: Box::default(),
                preprints,
                paper_id,
                title: title.to_owned(),
                primary_identity,
                direct_identifiers: ids,
            };
            metadata::supplement(db, &mut paper, record)?;
            Ok(Admission::Created(paper))
        }
    }
}

fn add_identifiers(db: &Connection, id: Uuid, ids: &[Identifier]) -> rusqlite::Result<()> {
    let mut stmt = db.prepare("INSERT INTO identities (identity,paper_id) VALUES (?1,?2)")?;
    for key in ids {
        stmt.execute(params![key, id])?;
    }
    Ok(())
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
            "biorxiv" => return preprint::rxiv(Identifier::Biorxiv, value, None).map(|p| p.family),
            "medrxiv" => return preprint::rxiv(Identifier::Medrxiv, value, None).map(|p| p.family),
            "arxiv" => return preprint::arxiv(value).map(|p| p.family),
            "doi" => return preprint::lookup_doi(key),
            "pmid" => return normalize_pmid(value),
            "pmcid" => return normalize_pmcid(value),
            "wos" => return normalize_wos(key),
            "europe_pmc" => return normalize_europe_pmc(value),
            _ => {}
        }
    }
    preprint::lookup_doi(key)
        .or_else(|| preprint::arxiv(key).map(|p| p.family))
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
    a != b
        && !(preprint::is_ppr(a) && preprint::is_ppr(b))
        && std::mem::discriminant(a) == std::mem::discriminant(b)
}

fn inconsistent(ids: &[Identifier]) -> bool {
    ids.iter()
        .enumerate()
        .any(|(i, a)| ids[..i].iter().any(|b| incompatible(a, b)))
}

fn unmatched(ids: Vec<Identifier>) -> RecordMatch {
    if inconsistent(&ids) {
        return RecordMatch::Conflict(IdentityConflict {
            reason: ConflictReason::IncompatibleIdentifier,
            owners: ids.into_iter().map(|id| (id, None)).collect(),
        });
    }
    RecordMatch::Unmatched(ids)
}

fn resolve(
    db: &Connection,
    ids: Vec<Identifier>,
    publication_type: Option<PublicationType>,
) -> rusqlite::Result<RecordMatch> {
    let mut owners: Vec<_> = ids
        .iter()
        .map(|key| Ok((key.clone(), owner(db, key)?)))
        .collect::<rusqlite::Result<_>>()?;
    let Some(id) = owners.iter().find_map(|(_, id)| *id) else {
        return Ok(unmatched(ids));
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
    for saved in &paper.direct_identifiers {
        if !ids.contains(saved) && ids.iter().any(|claim| incompatible(claim, saved)) {
            owners.push((saved.clone(), Some(id)));
        }
    }
    if owners.len() > ids.len() || inconsistent(&ids) {
        return Ok(RecordMatch::Conflict(IdentityConflict {
            reason: ConflictReason::IncompatibleIdentifier,
            owners,
        }));
    }
    let current_preprint = paper
        .preprints
        .iter()
        .any(|family| family.direct_identifiers.contains(&paper.primary_identity));
    let current = if current_preprint {
        Some(PublicationType::Preprint)
    } else {
        paper
            .bibliography
            .publication_type
            .as_ref()
            .map(|fact| fact.value)
    };
    let incoming = publication_type.or_else(|| {
        ids.iter()
            .any(|id| {
                matches!(
                    id,
                    Identifier::Arxiv(_) | Identifier::Biorxiv(_) | Identifier::Medrxiv(_)
                ) || preprint::is_ppr(id)
            })
            .then_some(PublicationType::Preprint)
    });
    if let (Some(old), Some(new)) = (current, incoming)
        && (old == PublicationType::Preprint) != (new == PublicationType::Preprint)
    {
        return Ok(RecordMatch::Conflict(IdentityConflict {
            reason: ConflictReason::IncompatibleVersion,
            owners,
        }));
    }
    Ok(RecordMatch::Matched(paper))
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
    Ok(Paper {
        bibliography: metadata::read(db, paper_id, &primary_identity)?,
        preprints: preprint::read(db, paper_id)?,
        paper_id,
        title,
        primary_identity,
        direct_identifiers,
    })
}

fn normalize_doi(input: &str) -> Option<Identifier> {
    static DOI: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:(?:https?://(?:dx\.)?doi\.org/|doi:)\s*)?(10\.\d{4,9}/\S+)$").unwrap()
    });
    let value = caseless::default_case_fold_str(input.trim());
    Some(Identifier::Doi(DOI.captures(&value)?[1].to_owned()))
}

fn normalize_pmid(input: &str) -> Option<Identifier> {
    static PMID: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:(?i-u:https?://(?:pubmed\.ncbi\.nlm\.nih\.gov/|(?:www\.)?ncbi\.nlm\.nih\.gov/pubmed/)))?([0-9]+)/*$").unwrap()
    });
    Some(Identifier::Pmid(PMID.captures(input.trim())?[1].to_owned()))
}

fn normalize_pmcid(input: &str) -> Option<Identifier> {
    static PMC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?i-u)(https?://(?:(?:www\.)?ncbi\.nlm\.nih\.gov/pmc/articles/|pmc\.ncbi\.nlm\.nih\.gov/articles/))?(PMC)?([0-9]+)/*$").unwrap()
    });
    let key = PMC.captures(input.trim())?;
    key.get(1).or_else(|| key.get(2))?;
    Some(Identifier::Pmcid(format!("PMC{}", &key[3])))
}

fn normalize_wos(input: &str) -> Option<Identifier> {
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

fn normalize_europe_pmc(input: &str) -> Option<Identifier> {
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
