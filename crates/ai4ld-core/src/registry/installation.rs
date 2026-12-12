//! One replaceable, independently versioned file per application.
use super::{Registry, RegistryManifest, RegistryMatches, RegistryQuery, invalid};
use crate::ErrorKind;
use crate::provider::{Coordinator, Failure, Request, Wait};
use crate::{Error, Report, Result, storage};
use serde::{Deserialize, Serialize};
use std::os::unix::fs::MetadataExt;
use std::{
    fs,
    io::{ErrorKind::NotFound, Write},
    path::PathBuf,
};
use tempfile::NamedTempFile;

pub struct SourceRegistry {
    path: PathBuf,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RegistryStatus {
    NotInstalled,
    Available {
        installed: Option<String>,
        release: String,
        bytes: u64,
    },
    Installed {
        release: String,
    },
    Current {
        release: String,
    },
    Updated {
        previous: String,
        release: String,
    },
    Removed,
}

impl SourceRegistry {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn identity(&self) -> Result<Option<(u64, u64)>> {
        match self.path.symlink_metadata() {
            Err(e) if e.kind() == NotFound => Ok(None),
            Err(e) => Err(Error::io(&self.path, e)),
            Ok(m) if !m.is_file() => Err(invalid(&self.path)),
            Ok(m) => Ok(Some((m.dev(), m.ino()))),
        }
    }

    // macOS SQLite can report SQLITE_IOERR_VNODE after a file replacement,
    // even for read-only transactions. Finish each read before swapping the inode.
    pub(crate) fn read<T>(&self, read: impl FnOnce(Registry) -> Result<T>) -> Result<Option<T>> {
        if self.identity()?.is_none() {
            return Ok(None);
        }
        let io = |e| Error::io(&self.path, e);
        let lock = fs::File::open(self.path.with_added_extension("lock")).map_err(io)?;
        lock.lock_shared().map_err(io)?;
        if self.identity()?.is_none() {
            return Ok(None);
        }
        read(Registry::open(&self.path)?).map(Some)
    }

    pub fn lookup(
        &self,
        query: RegistryQuery<'_>,
        limit: Option<usize>,
    ) -> Result<Option<RegistryMatches>> {
        self.read(|registry| registry.lookup(query, limit))
    }

    pub fn status(&self) -> Result<RegistryStatus> {
        Ok(self
            .read(|r| Ok(RegistryStatus::Installed { release: r.release }))?
            .unwrap_or(RegistryStatus::NotInstalled))
    }

    async fn download(
        &self,
        request: Request,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<bytes::Bytes> {
        let access = |failure: Failure| {
            Error::new(
                ErrorKind::RegistryAccess,
                "无法获取来源名录清单或制品",
                &self.path,
            )
            .because(match serde_json::to_value(failure).unwrap() {
                serde_json::Value::String(reason) => reason,
                other => other.to_string(),
            })
        };
        let reply = client.execute(request, wait).await.map_err(access)?;
        if reply.status != 200 {
            return Err(access(Failure::Http(reply.status)));
        }
        Ok(reply.body)
    }

    async fn manifest(&self, client: &Coordinator, wait: Wait) -> Result<RegistryManifest> {
        let bytes = self
            .download(Request::RegistryManifest, client, wait)
            .await?;
        let manifest: RegistryManifest = serde_json::from_slice(&bytes)
            .map_err(|_| invalid(&self.path).because("版本清单格式无效"))?;
        manifest.validate(&self.path)?;
        Ok(manifest)
    }

    fn compare(&self, manifest: &RegistryManifest, update: bool) -> Result<Report<RegistryStatus>> {
        let mut warnings = vec![];
        let installed = self.read(|r| {
            if r.release == manifest.release {
                Registry::verify(&self.path, manifest)?;
                if update && let Err(e) = self.adopt(&r) {
                    warnings.push(crate::library::sources::preference_warning(e));
                }
            }
            Ok(r.release)
        })?;
        if installed
            .as_ref()
            .is_some_and(|release| release > &manifest.release)
        {
            return Err(Error::new(
                ErrorKind::RegistryChanged,
                "版本清单早于本机已安装版次，保留现有名录",
                &self.path,
            ));
        }
        if installed.as_ref() == Some(&manifest.release) {
            return Ok(Report {
                value: RegistryStatus::Current {
                    release: manifest.release.clone(),
                },
                warnings,
            });
        }
        Ok(Report {
            value: RegistryStatus::Available {
                installed,
                release: manifest.release.clone(),
                bytes: manifest.bytes,
            },
            warnings,
        })
    }

    pub async fn check(&self, client: &Coordinator, wait: Wait) -> Result<RegistryStatus> {
        self.compare(&self.manifest(client, wait).await?, false)
            .map(|r| r.value)
    }

    fn adopt(&self, registry: &Registry) -> Result<()> {
        crate::library::Library::in_app_dir(self.path.parent().unwrap()).adopt_registry(registry)
    }

    pub async fn update(&self, client: &Coordinator, wait: Wait) -> Result<Report<RegistryStatus>> {
        let original = self.identity()?;
        let manifest = self.manifest(client, wait.clone()).await?;
        let previous = match self.compare(&manifest, true) {
            Ok(Report {
                value: RegistryStatus::Available { installed, .. },
                ..
            }) => installed,
            Ok(current) => return Ok(current),
            Err(e) if e.kind == ErrorKind::InvalidRegistry => None,
            Err(e) => return Err(e),
        };
        let cancel = wait.cancel.clone();
        let body = self
            .download(
                Request::RegistryArtifact(manifest.release.clone()),
                client,
                wait,
            )
            .await?;
        let dir = self.path.parent().unwrap();
        let io = |e| Error::io(&self.path, e);
        fs::create_dir_all(dir).map_err(io)?;
        let mut file = NamedTempFile::new_in(dir).map_err(io)?;
        file.write_all(&body).map_err(io)?;
        Registry::verify(file.path(), &manifest)?;
        let _lock = storage::write_lock(&self.path).map_err(io)?;
        // The network wait can finish before a cancellation during SQLite verification.
        if cancel.is_cancelled() {
            return Err(
                Error::new(ErrorKind::RegistryAccess, "已取消来源名录下载", &self.path)
                    .because("cancelled"),
            );
        }
        if self.identity()? != original {
            // Another subscriber may have published this very download.
            drop(_lock);
            if let Ok(
                current @ Report {
                    value: RegistryStatus::Current { .. },
                    ..
                },
            ) = self.compare(&manifest, true)
            {
                return Ok(current);
            }
            return Err(Error::new(
                ErrorKind::RegistryChanged,
                "下载期间本机名录已变更，请核对当前状态",
                &self.path,
            ));
        }
        crate::Sources::read(&dir.join("config.toml"))?;
        file.persist(&self.path).map_err(|e| io(e.error))?;
        // Once published, preference failures cannot undo or obscure the
        // installed edition. A later update rechecks it even when current.
        let warnings = Registry::open(&self.path)
            .and_then(|r| self.adopt(&r))
            .err()
            .map(crate::library::sources::preference_warning)
            .into_iter()
            .collect();
        let release = manifest.release;
        Ok(Report {
            value: match previous {
                Some(previous) => RegistryStatus::Updated { previous, release },
                None => RegistryStatus::Installed { release },
            },
            warnings,
        })
    }

    pub fn remove(&self) -> Result<RegistryStatus> {
        let _lock = storage::write_lock(&self.path).map_err(|e| Error::io(&self.path, e))?;
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(RegistryStatus::Removed),
            Err(e) if e.kind() == NotFound => Ok(RegistryStatus::NotInstalled),
            Err(e) => Err(Error::io(&self.path, e)),
        }
    }
}

#[cfg(test)]
mod tests;
