use std::{fs, os::unix::fs::PermissionsExt, panic, path::Path};

pub fn with_mode<T>(path: &Path, mode: u32, run: impl FnOnce() -> T + panic::UnwindSafe) -> T {
    // Restore the same object even if the command replaced its path.
    let file = fs::File::open(path).unwrap();
    let original = file.metadata().unwrap().permissions();
    file.set_permissions(fs::Permissions::from_mode(mode))
        .unwrap();
    let result = panic::catch_unwind(run);
    file.set_permissions(original).unwrap();
    result.unwrap_or_else(|err| panic::resume_unwind(err))
}
