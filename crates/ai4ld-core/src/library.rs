use crate::{Error, ErrorKind, Result};
use regex::Regex;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use uuid::Uuid;

mod note;
pub use note::*;

pub struct Library {
    path: PathBuf,
}

/// Direct evidence from a publication record, excluding links to other versions.
#[derive(Debug, Clone, Copy)]
pub struct Publication<'a> {
    pub title: Option<&'a str>,
    pub doi: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Identifier {
    Doi(String),
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Paper {
    pub paper_id: Uuid,
    pub title: String,
    pub primary_identity: Identifier,
    pub direct_identifiers: Vec<Identifier>,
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
    InsufficientEvidence,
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
        if let Ok(id) = Uuid::parse_str(key) {
            return db
                .query_row(
                    "SELECT paper_id, title, doi FROM papers WHERE paper_id = ?1",
                    [id],
                    read_paper,
                )
                .optional()
                .map_err(|e| self.problem(e));
        }
        let Some(doi) = normalize_doi(key) else {
            return Ok(None);
        };
        lookup_doi(&db, &doi).map_err(|e| self.problem(e))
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
        db.prepare("SELECT paper_id, title, doi FROM papers ORDER BY rowid DESC")
            .and_then(|mut stmt| {
                stmt.query_map([], |row| {
                    Ok(PaperSummary {
                        paper_id: row.get(0)?,
                        title: row.get(1)?,
                        primary_identity: Identifier::Doi(row.get(2)?),
                    })
                })?
                .collect()
            })
            .map_err(|e| self.problem(e))
    }

    pub fn admit(&self, record: Publication<'_>) -> Result<Admission> {
        let Some(doi) = record.doi.and_then(normalize_doi) else {
            return Ok(Admission::InsufficientEvidence);
        };
        let Some(title) = record.title.map(str::trim).filter(|t| !t.is_empty()) else {
            return Ok(self
                .lookup(&doi)?
                .map_or(Admission::InsufficientEvidence, Admission::Reused));
        };
        fs::create_dir_all(self.path.parent().unwrap()).map_err(|e| self.problem(e))?;
        let mut db = Connection::open(&self.path).map_err(|e| self.problem(e))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        tx.execute(
            "CREATE TABLE IF NOT EXISTS papers (
            paper_id BLOB PRIMARY KEY NOT NULL,
            title TEXT NOT NULL,
            doi TEXT UNIQUE NOT NULL,
            note TEXT NOT NULL DEFAULT ''
        )",
            [],
        )
        .map_err(|e| self.problem(e))?;
        if let Some(existing) = lookup_doi(&tx, &doi).map_err(|e| self.problem(e))? {
            return Ok(Admission::Reused(existing));
        }
        let id = Uuid::new_v4();
        tx.execute(
            "INSERT INTO papers (paper_id, title, doi) VALUES (?1, ?2, ?3)",
            params![id, title, doi],
        )
        .map_err(|e| self.problem(e))?;
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(Admission::Created(paper(id, title.to_owned(), doi)))
    }
}

fn lookup_doi(db: &Connection, doi: &str) -> rusqlite::Result<Option<Paper>> {
    db.query_row(
        "SELECT paper_id, title, doi FROM papers WHERE doi = ?1",
        [doi],
        read_paper,
    )
    .optional()
}

fn read_paper(row: &rusqlite::Row<'_>) -> rusqlite::Result<Paper> {
    Ok(paper(row.get(0)?, row.get(1)?, row.get(2)?))
}

fn paper(paper_id: Uuid, title: String, doi: String) -> Paper {
    let primary_identity = Identifier::Doi(doi);
    Paper {
        paper_id,
        title,
        direct_identifiers: vec![primary_identity.clone()],
        primary_identity,
    }
}

fn normalize_doi(input: &str) -> Option<String> {
    static DOI: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:(?:https?://(?:dx\.)?doi\.org/|doi:)\s*)?(10\.\d{4,9}/\S+)$").unwrap()
    });
    let value = caseless::default_case_fold_str(input.trim());
    Some(DOI.captures(&value)?[1].to_owned())
}
