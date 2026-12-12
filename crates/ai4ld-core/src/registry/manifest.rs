use super::{FORMAT, LICENSE, Registry, invalid, unsupported};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs::File, io, path::Path};

/// Publication manifest from the trusted distribution channel. Never supplies a download URL.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RegistryManifest {
    pub dataset_id: String,
    pub release: String,
    pub license: String,
    pub format: String,
    pub bytes: u64,
    pub sha256: String,
    pub rows: RegistryCounts,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryCounts {
    pub sources: u64,
    pub identifiers: u64,
    pub publishers: u64,
    pub aliases: u64,
    pub name_keys: u64,
}

impl RegistryManifest {
    pub fn validate(&self, path: &Path) -> Result<()> {
        if self.format != FORMAT {
            return Err(unsupported(path));
        }
        if self.dataset_id != "openalex-source-registry"
            || self.license != LICENSE
            || !crate::provider::valid_date(&self.release)
            || self.bytes == 0
            || self.sha256.len() != 64
            || !self
                .sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || self.rows.sources == 0
            || self.rows.name_keys < self.rows.sources
        {
            return Err(invalid(path).because("版本清单无效"));
        }
        Ok(())
    }
}

impl Registry {
    /// Check a private, completed download before publishing the file atomically.
    pub fn verify(path: &Path, manifest: &RegistryManifest) -> Result<Self> {
        manifest.validate(path)?;
        let io_error = |e| Error::io(path, e);
        let mut file = File::open(path).map_err(io_error)?;
        if file.metadata().map_err(io_error)?.len() != manifest.bytes {
            return Err(invalid(path).because("制品大小与版本清单不符"));
        }
        let mut hash = Sha256::new();
        io::copy(&mut file, &mut hash).map_err(io_error)?;
        if format!("{:x}", hash.finalize()) != manifest.sha256 {
            return Err(invalid(path).because("制品 SHA-256 与版本清单不符"));
        }
        let registry = Self::open(path)?;
        if registry.release != manifest.release {
            return Err(invalid(path).because("名录版次与版本清单不符"));
        }
        let error = |e| invalid(path).because(e);
        let db = &registry.db;
        let integrity: String = db
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .map_err(error)?;
        if integrity != "ok"
            || db
                .prepare("PRAGMA foreign_key_check")
                .map_err(error)?
                .exists([])
                .map_err(error)?
        {
            return Err(invalid(path).because("名录完整性检查失败"));
        }
        let count = |table| {
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| {
                r.get::<_, i64>(0).map(|n| n as u64)
            })
            .map_err(error)
        };
        let actual = RegistryCounts {
            sources: count("sources")?,
            identifiers: count("identifiers")?,
            publishers: count("publishers")?,
            aliases: count("aliases")?,
            name_keys: count("name_keys")?,
        };
        if manifest.rows != actual {
            return Err(invalid(path).because("名录关系数量与版本清单不符"));
        }
        // ISSN-L membership is a domain constraint beyond SQLite's source_id foreign key.
        if db
            .prepare(
                "SELECT 1 FROM sources s WHERE s.issn_l IS NOT NULL AND NOT EXISTS
             (SELECT 1 FROM identifiers i WHERE i.issn=s.issn_l AND i.source_id=s.id)",
            )
            .map_err(error)?
            .exists([])
            .map_err(error)?
        {
            return Err(invalid(path).because("ISSN-L 未关联到相应来源"));
        }
        let mut numbers = db.prepare("SELECT issn FROM identifiers").map_err(error)?;
        for row in numbers
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(error)?
        {
            let number = row.map_err(error)?;
            if crate::library::normalize_issn(&number).as_ref() != Some(&number) {
                return Err(invalid(path).because("名录含无效 ISSN"));
            }
        }
        drop(numbers);
        Ok(registry)
    }
}
