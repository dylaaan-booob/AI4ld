//! Exact local reads of a separately distributed OpenAlex Sources snapshot.
#[cfg(any(test, feature = "test-support"))]
pub(crate) mod fixture;
mod installation;
pub use installation::{RegistryStatus, SourceRegistry};
mod manifest;
use crate::{Error, ErrorKind, Result};
pub use manifest::{RegistryCounts, RegistryManifest};
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug)]
pub struct Registry {
    db: Connection,
    path: PathBuf,
    release: String,
}

#[derive(Clone, Copy)]
pub enum RegistryQuery<'a> {
    Id(&'a str),
    Name(&'a str),
    Issn(&'a str),
}

pub use crate::library::sources::Source as RegistrySource;

#[derive(Debug)]
pub struct RegistryMatches {
    pub release: String,
    pub total: usize,
    pub sources: Vec<RegistrySource>,
}

const FORMAT: &str = "allfold-openalex-sources-v2";
const LICENSE: &str = "CC0-1.0";

fn unsupported(path: &Path) -> Error {
    Error::new(
        ErrorKind::UnsupportedRegistryFormat,
        "不支持此来源名录格式",
        path,
    )
}

fn invalid(path: &Path) -> Error {
    Error::new(ErrorKind::InvalidRegistry, "OpenAlex 来源名录无效", path)
}

pub(crate) fn name_key(raw: &str) -> String {
    caseless::default_case_fold_str(&raw.nfkc().collect::<String>())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

impl Registry {
    pub fn release(&self) -> &str {
        &self.release
    }

    /// Read a previously verified registry without hashing the entire file on each lookup.
    pub fn open(path: &Path) -> Result<Self> {
        let error = |e| invalid(path).because(e);
        let db =
            Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(error)?;
        db.execute_batch("PRAGMA trusted_schema=OFF")
            .map_err(error)?;
        let pragma = |key| {
            db.pragma_query_value(None, key, |r| r.get::<_, i64>(0))
                .map_err(error)
        };
        if pragma("application_id")? != 0x41464A52 {
            return Err(invalid(path));
        }
        if pragma("user_version")? != 2 {
            return Err(unsupported(path));
        }
        let metadata = |key: &str| {
            db.query_row("SELECT value FROM metadata WHERE key=?1", [key], |r| {
                r.get::<_, String>(0)
            })
            .map_err(error)
        };
        if metadata("format")? != FORMAT
            || metadata("layout")? != "compact"
            || metadata("normalization")? != "NFKC+casefold+whitespace"
        {
            return Err(unsupported(path));
        }
        let release = metadata("snapshot_date")?;
        if !crate::provider::valid_date(&release)
            || metadata("license")? != LICENSE
            || metadata("upstream")? != "OpenAlex"
            || metadata("upstream_entity")? != "sources"
        {
            return Err(invalid(path));
        }
        // Check all required columns even for lookups that would return no keys.
        db.prepare(
            "SELECT s.id,s.type,s.title,s.issn_l,s.publisher_id,p.id,p.name,
                    a.source_id,a.role,a.name,i.source_id,i.issn,n.source_id,n.norm
                    FROM sources s,publishers p,aliases a,identifiers i,name_keys n LIMIT 0",
        )
        .map_err(error)?;
        db.query_row("SELECT 1 FROM sources LIMIT 1", [], |_| Ok(()))
            .map_err(error)?;
        Ok(Self {
            db,
            release,
            path: path.into(),
        })
    }

    pub fn lookup(
        &self,
        query: RegistryQuery<'_>,
        limit: Option<usize>,
    ) -> Result<RegistryMatches> {
        let error = |e| invalid(&self.path).because(e);
        let (sql, key) = match query {
            RegistryQuery::Name(raw) => {
                let name = name_key(raw);
                if name.is_empty() {
                    return Err(crate::provider::invalid("来源名称不能为空"));
                }
                (
                    "SELECT source_id FROM name_keys WHERE norm=?1 ORDER BY source_id",
                    name,
                )
            }
            RegistryQuery::Issn(raw) => {
                let issn = crate::library::normalize_issn(raw)
                    .ok_or_else(|| crate::provider::invalid("无效的 ISSN"))?;
                (
                    "SELECT source_id FROM identifiers WHERE issn=?1 ORDER BY source_id",
                    issn,
                )
            }
            RegistryQuery::Id(raw) => {
                let id = crate::source_id(raw)
                    .ok_or_else(|| crate::provider::invalid("无效的 OpenAlex Source ID"))?;
                ("SELECT id FROM sources WHERE id=?1", id[1..].to_owned())
            }
        };
        let keys = self
            .db
            .prepare(sql)
            .map_err(error)?
            .query_map([&key], |r| r.get::<_, i64>(0))
            .map_err(error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(error)?;
        let total = keys.len();
        let sources: Vec<_> = keys
            .into_iter()
            .take(limit.unwrap_or(total))
            .map(|id| self.source(id))
            .collect::<Result<_>>()?;
        if matches!(query, RegistryQuery::Name(_))
            && sources.iter().any(|source| {
                !std::iter::once(&source.name)
                    .chain(&source.aliases)
                    .chain(&source.abbreviation)
                    .any(|title| name_key(title) == key)
            })
        {
            return Err(invalid(&self.path));
        }
        Ok(RegistryMatches {
            release: self.release.clone(),
            total,
            sources,
        })
    }

    fn source(&self, id: i64) -> Result<RegistrySource> {
        let error = |e| invalid(&self.path).because(e);
        let (name, kind, issn_l, publisher): (String, String, Option<String>, Option<String>) =
            self.db
                .query_row(
                    "SELECT s.title, s.type, s.issn_l, p.name
                 FROM sources s LEFT JOIN publishers p ON p.id=s.publisher_id
                 WHERE s.id=?1 AND (s.publisher_id IS NULL OR p.name IS NOT NULL)",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .map_err(error)?;
        let issns: Vec<String> = self
            .db
            .prepare("SELECT issn FROM identifiers WHERE source_id=?1 ORDER BY issn")
            .map_err(error)?
            .query_map([id], |r| r.get(0))
            .map_err(error)?
            .collect::<rusqlite::Result<_>>()
            .map_err(error)?;
        if id <= 0
            || name.trim().is_empty()
            || kind.trim().is_empty()
            || publisher.as_ref().is_some_and(|n| n.trim().is_empty())
            || issns
                .iter()
                .any(|n| crate::library::normalize_issn(n).as_ref() != Some(n))
            || issn_l
                .as_ref()
                .is_some_and(|n| crate::library::normalize_issn(n).as_ref() != Some(n))
        {
            return Err(invalid(&self.path));
        }
        let mut aliases = Vec::new();
        let mut abbreviation = None;
        let mut statement = self
            .db
            .prepare("SELECT role, name FROM aliases WHERE source_id=?1 ORDER BY role,name")
            .map_err(error)?;
        let names = statement
            .query_map([id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(error)?;
        for entry in names {
            let (role, title) = entry.map_err(error)?;
            if title.trim().is_empty() {
                return Err(invalid(&self.path));
            }
            match role.as_str() {
                "alias" => aliases.push(title),
                "abbreviation" if abbreviation.is_none() => abbreviation = Some(title),
                _ => return Err(invalid(&self.path)),
            }
        }
        Ok(RegistrySource {
            id: format!("S{id}"),
            name,
            kind,
            issn_l,
            issns,
            publisher,
            aliases,
            abbreviation,
        })
    }
}
