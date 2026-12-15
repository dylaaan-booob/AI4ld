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
        let (file, (device, inode)) = create_transfer_output(&self.path)?;
        Ok((
            file,
            Identity {
                device: device as i64,
                inode: inode as i64,
            },
        ))
    }

    pub(super) fn open_verified(&self, identity: Identity, bytes: u64) -> Result<File> {
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK)
            .open(&self.path)
            .map_err(|e| Error::io(&self.path, e))?;
        let meta = file.metadata().map_err(|e| Error::io(&self.path, e))?;
        if !meta.is_file() || Identity::of(&meta) != identity || meta.len() != bytes {
            return Err(Error::new(
                ErrorKind::MaterialPublicationFailed,
                "材料输出身份或长度已改变",
                &self.path,
            ));
        }
        Ok(file)
    }

    pub(crate) fn clean(&self, identity: Identity) -> Result<()> {
        identity.remove(&self.path)?;
        self.clean_directory()
    }

    pub(super) fn clean_directory(&self) -> Result<()> {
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

/// Used by the desktop host for a leaf allocated by the execution service.
pub fn create_transfer_output(path: &Path) -> io::Result<(File, (u64, u64))> {
    let writer = File::options()
        .create_new(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW_ANY)
        .mode(0o600)
        .open(path)?;
    let meta = writer.metadata()?;
    Ok((writer, (meta.dev(), meta.ino())))
}
