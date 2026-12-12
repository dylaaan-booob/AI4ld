use crate::{Error, ErrorKind, Result, storage};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, ErrorKind as IoKind},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
pub enum Field {
    NcbiKey,
    OpenCitationsToken,
    OpenAlexKey,
    CrossrefKey,
    CrossrefMailto,
}

#[derive(Serialize)]
pub struct Access {
    pub ncbi_key: bool,
    pub opencitations_token: bool,
    pub openalex_key: bool,
    pub crossref_key: bool,
    pub crossref_mailto: Option<String>,
}

// Never format credentials or include parsing errors in external diagnostics.
#[derive(Default, Deserialize, Serialize)]
pub(super) struct Credentials {
    pub ncbi_key: Option<String>,
    pub opencitations_token: Option<String>,
    pub openalex_key: Option<String>,
    pub crossref_key: Option<String>,
    pub crossref_mailto: Option<String>,
}

fn failure() -> Error {
    Error {
        kind: ErrorKind::Config,
        message: "无法安全读写 Provider 访问配置，请检查私有目录、权限和配置值".into(),
        cause: None,
        path: None,
        run_id: None,
        completion_id: None,
        search_id: None,
    }
}

fn check(meta: fs::Metadata, directory: bool) -> Result<()> {
    if meta.uid() != unsafe { libc::geteuid() }
        || meta.mode() & 0o077 != 0
        || if directory {
            !meta.is_dir()
        } else {
            !meta.is_file() || meta.nlink() > 1
        }
    {
        return Err(failure());
    }
    Ok(())
}

fn path(app: &Path, create: bool) -> Result<PathBuf> {
    let dir = app.join("private");
    if create {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|_| failure())?;
    }
    match fs::symlink_metadata(&dir) {
        Ok(meta) => check(meta, true)?,
        Err(err) if err.kind() == IoKind::NotFound && !create => (),
        Err(_) => return Err(failure()),
    }
    Ok(dir.join("providers.json"))
}

impl Credentials {
    fn view(self) -> Access {
        Access {
            ncbi_key: self.ncbi_key.is_some(),
            opencitations_token: self.opencitations_token.is_some(),
            openalex_key: self.openalex_key.is_some(),
            crossref_key: self.crossref_key.is_some(),
            crossref_mailto: self.crossref_mailto,
        }
    }

    fn validate(&self) -> Result<()> {
        for key in [
            &self.ncbi_key,
            &self.opencitations_token,
            &self.openalex_key,
            &self.crossref_key,
            &self.crossref_mailto,
        ]
        .into_iter()
        .flatten()
        {
            if key.is_empty() || !key.bytes().all(|c| c.is_ascii_graphic()) {
                return Err(failure());
            }
        }
        if let Some(email) = &self.crossref_mailto
            && !email.split_once('@').is_some_and(|(name, domain)| {
                !name.is_empty() && !domain.is_empty() && !domain.contains('@')
            })
        {
            return Err(failure());
        }
        Ok(())
    }

    pub(super) fn read(app: &Path) -> Result<Self> {
        let file = match File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path(app, false)?)
        {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(_) => return Err(failure()),
        };
        check(file.metadata().map_err(|_| failure())?, false)?;
        let access: Self = serde_json::from_reader(file).map_err(|_| failure())?;
        access.validate()?;
        Ok(access)
    }
}

pub fn access() -> Result<Access> {
    Ok(Credentials::read(&storage::app_dir().map_err(|_| failure())?)?.view())
}

pub fn update(field: Field, value: Option<String>) -> Result<Access> {
    update_in(&storage::app_dir().map_err(|_| failure())?, field, value)
}

pub(super) fn update_in(app: &Path, field: Field, value: Option<String>) -> Result<Access> {
    let path = path(app, true)?;
    let _lock = storage::write_lock(&path).map_err(|_| failure())?;
    let mut current = Credentials::read(app)?;
    let entry = match field {
        Field::NcbiKey => &mut current.ncbi_key,
        Field::OpenCitationsToken => &mut current.opencitations_token,
        Field::OpenAlexKey => &mut current.openalex_key,
        Field::CrossrefKey => &mut current.crossref_key,
        Field::CrossrefMailto => &mut current.crossref_mailto,
    };
    if *entry != value {
        *entry = value;
        current.validate()?;
        storage::publish(&path, &serde_json::to_vec(&current).map_err(|_| failure())?)
            .map_err(|_| failure())?;
    }
    Ok(current.view())
}
