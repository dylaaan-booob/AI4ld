use super::*;

/// A single physical transfer owns an initially absent leaf. Keep its directory
/// pinned through publication. Never recursively remove an unverified entry.
pub(crate) struct PrivateOutput {
    pub(crate) id: Uuid,
    pub(crate) path: PathBuf,
    pub(super) paper: File,
    pub(super) staging: File,
}

impl Library {
    pub(crate) fn private_output(&self, paper_id: Uuid) -> Result<PrivateOutput> {
        let dir = self.documents(paper_id)?;
        ensure_directory(dir.parent().unwrap())?;
        let paper = ensure_directory(&dir)?;
        let id = Uuid::new_v4();
        let stage = dir.join(format!(".{id}"));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&stage)
            .map_err(|e| Error::io(&stage, e))?;
        let staging = open_directory(&stage).map_err(|e| Error::io(&stage, e))?;
        Ok(PrivateOutput {
            id,
            path: stage.join("output"),
            paper,
            staging,
        })
    }
}

impl PrivateOutput {
    pub(crate) fn create(&self) -> io::Result<(File, Identity)> {
        let writer = File::options()
            .create_new(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW_ANY)
            .mode(0o600)
            .open(&self.path)?;
        let identity = Identity::of(&writer.metadata()?);
        Ok((writer, identity))
    }

    pub(crate) fn clean(&self, identity: Identity) -> Result<()> {
        identity.remove(&self.path)?;
        let stage = self.path.parent().unwrap();
        let failure =
            |e| Error::new(ErrorKind::MaterialCleanupFailed, "无法清理传输目录", stage).because(e);
        let current = open_directory(stage)
            .and_then(|d| d.metadata())
            .map_err(failure)?;
        if Identity::of(&current) != Identity::of(&self.staging.metadata().map_err(failure)?) {
            return Err(failure(io::Error::other("传输目录已变化，保留现场")));
        }
        fs::remove_dir(stage).map_err(failure)
    }
}
