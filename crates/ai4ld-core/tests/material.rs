use ai4ld_core::{
    ErrorKind,
    library::{material::*, *},
};
use std::{fs, path::Path};

fn fixture() -> (tempfile::TempDir, Library, Import) {
    let app = tempfile::tempdir().unwrap();
    let root = app.path();
    let lib = Library::in_app_dir(root);
    let paper_id = create(&lib);
    let file = root.join("source");
    fs::write(&file, b"%PDF-0123456789").unwrap();
    (
        app,
        lib,
        Import {
            target: Target::New {
                paper_id,
                kind: Kind::Body,
            },
            file,
            version: Some("v1".to_owned()),
        },
    )
}

fn create(lib: &Library) -> uuid::Uuid {
    let Admission::Created(paper) = lib
        .admit(Publication {
            title: Some("test"),
            doi: Some("10.1234/paper"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    paper.paper_id
}

// Inspect only the disposable filesystem. No assumptions about staging names.
fn files(root: &Path) -> Vec<std::path::PathBuf> {
    let mut found = vec![];
    for child in fs::read_dir(root).unwrap() {
        let file = child.unwrap().path();
        if file.is_dir() {
            found.extend(files(&file));
        } else {
            found.push(file)
        }
    }
    found.sort();
    found
}

#[test]
fn source_truncated_during_copy_cannot_publish_a_shorter_original() {
    let (app, lib, request) = fixture();
    let id = request.target.paper_id();
    let before = files(app.path());
    let file = request.file.clone();
    let mut interrupted = false;
    let result = lib.import_material(request, |written, total| {
        if !interrupted && written > 0 && written < total {
            fs::write(&file, b"").unwrap();
            interrupted = true;
        }
    });
    assert!(interrupted);
    assert_eq!(result.unwrap_err().kind, ErrorKind::MaterialCopyFailed);
    assert!(lib.materials(id).unwrap().items.is_empty());
    assert_eq!(files(app.path()), before);
}

#[test]
fn deletion_during_copy_withdraws_authority_even_if_the_doi_returns() {
    let (app, lib, request) = fixture();
    let id = request.target.paper_id();
    let before = files(app.path());
    let review = lib.delete_preview(id).unwrap();
    let mut replacement = None;
    let result = lib.import_material(request, |written, total| {
        if written == total {
            let active = lib.delete_preview(id).unwrap();
            let active_json = serde_json::to_value(&active).unwrap();
            assert_eq!(active_json["acquisitions"][0]["kind"], "body");
            assert_eq!(active_json["acquisitions"][0]["bytes"], total);
            assert_eq!(
                lib.delete(id, review.revision).unwrap_err().kind,
                ErrorKind::UserInterventionRequired
            );
            lib.delete(id, active.revision).unwrap();
            let new = create(&lib);
            assert_ne!(new, id);
            lib.save_note(new, &lib.read_note(new).unwrap(), "new")
                .unwrap();
            replacement = Some(new);
        }
    });
    let new = replacement.unwrap();
    assert_eq!(result.unwrap_err().kind, ErrorKind::PaperNotFound);
    assert_eq!(lib.read_note(new).unwrap().markdown, "new");
    assert!(lib.materials(new).unwrap().items.is_empty());
    assert_eq!(files(app.path()), before);
}

#[test]
fn changed_temporary_output_is_neither_published_nor_removed() {
    let (app, lib, request) = fixture();
    let id = request.target.paper_id();
    let before = files(app.path());
    let mut replaced = None;
    let result = lib.import_material(request, |written, total| {
        if written == total {
            let output = files(app.path())
                .into_iter()
                .find(|p| !before.contains(p))
                .unwrap();
            assert_eq!(fs::read(&output).unwrap(), b"%PDF-0123456789");
            fs::remove_file(&output).unwrap();
            fs::write(&output, b"unrelated").unwrap();
            replaced = Some(output);
        }
    });
    assert!(replaced.is_some(), "{result:?}");
    assert_eq!(fs::read(replaced.unwrap()).unwrap(), b"unrelated");
    assert_eq!(
        result.unwrap_err().kind,
        ErrorKind::MaterialPublicationFailed
    );
    assert_eq!(files(app.path()).len(), before.len() + 1);
    assert!(lib.materials(id).unwrap().items.is_empty());
}

#[test]
fn staging_cleanup_failure_is_reported_after_successful_association() {
    use std::process::Command;
    let (app, lib, request) = fixture();
    let id = request.target.paper_id();
    let before = files(app.path());
    let mut blocked = None;
    let mut acquisition = None;
    let mut other = None;
    let source = request.file.clone();
    let result = lib.import_material(request, |written, total| {
        if written == total {
            let output = files(app.path())
                .into_iter()
                .find(|p| !before.contains(p))
                .unwrap();
            let dir = output.parent().unwrap();
            // macOS ACL permits publication but denies retirement of the staging link.
            assert!(
                Command::new("/bin/chmod")
                    .args(["+a", "everyone deny delete_child"])
                    .arg(dir)
                    .status()
                    .unwrap()
                    .success()
            );
            blocked = Some(dir.to_owned());
            acquisition = Some(lib.delete_preview(id).unwrap().acquisitions[0].acquisition_id);
            other = Some(lib.import_material(
                Import {
                    target: Target::New {
                        paper_id: id,
                        kind: Kind::Supplement,
                    },
                    file: source.clone(),
                    version: None,
                },
                |_, _| {
                    assert_eq!(lib.delete_preview(id).unwrap().acquisitions.len(), 2);
                },
            ));
        }
    });
    assert!(
        Command::new("/bin/chmod")
            .arg("-N")
            .arg(blocked.unwrap())
            .status()
            .unwrap()
            .success()
    );
    assert!(other.unwrap().unwrap().warnings.is_empty());
    let report = result.unwrap();
    let status = lib.acquisition_status(acquisition.unwrap()).unwrap();
    assert_eq!(status.warnings, report.warnings);
    assert_eq!(
        status.material.unwrap().original_id,
        report.value.original_id
    );
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(report.warnings[0].kind, ErrorKind::MaterialCleanupFailed);
    let current = &lib.materials(id).unwrap().items[0];
    assert_eq!(current.original_id, report.value.original_id);
    assert_eq!(
        fs::read(current.path.as_ref().unwrap()).unwrap(),
        b"%PDF-0123456789"
    );
}

#[test]
fn authorized_deletion_requests_stop_during_transfer_and_settles_on_release() {
    let (_app, lib, request) = fixture();
    let paper = request.target.paper_id();
    let mut acquisition = None;
    let result = lib.import_material(request, |written, total| {
        if written < total {
            let preview = lib.delete_preview(paper).unwrap();
            let id = preview.acquisitions[0].acquisition_id;
            acquisition = Some(id);
            lib.delete(paper, preview.revision).unwrap();
            let task = lib.acquisition_status(id).unwrap();
            assert!(task.cancel_requested);
            assert!(!task.writer_closed && !task.settled);
        }
    });
    assert_eq!(result.unwrap_err().kind, ErrorKind::MaterialCancelled);
    let task = lib.acquisition_status(acquisition.unwrap()).unwrap();
    assert_eq!(task.transfer, Transfer::Cancelled);
    assert!(task.writer_closed && task.settled && task.material.is_none());
}

fn replace_fixture() -> (tempfile::TempDir, Library, Material, Import) {
    let (app, lib, request) = fixture();
    let old = lib.import_material(request, |_, _| {}).unwrap().value;
    let file = app.path().join("next.pdf");
    fs::write(&file, b"%PDF-next").unwrap();
    let target = Target::Replace(Original {
        paper_id: old.paper_id,
        material_id: old.material_id,
        original_id: old.original_id,
    });
    (
        app,
        lib,
        old,
        Import {
            target,
            file,
            version: None,
        },
    )
}

#[test]
fn a_file_returning_during_repair_must_stay_current() {
    let (app, lib, old, mut request) = replace_fixture();
    let Target::Replace(original) = request.target else {
        unreachable!()
    };
    request.target = Target::Repair(original);
    let path = old.path.unwrap();
    let before = files(app.path());
    let moved = app.path().join("moved");
    fs::rename(&path, &moved).unwrap();
    let result = lib.import_material(request, |n, total| {
        if n == total {
            fs::rename(&moved, &path).unwrap();
        }
    });
    assert_eq!(result.unwrap_err().kind, ErrorKind::OriginalPresent);
    assert_eq!(
        lib.materials(old.paper_id).unwrap().items[0].original_id,
        old.original_id
    );
    assert_eq!(fs::read(&path).unwrap(), b"%PDF-0123456789");
    assert_eq!(files(app.path()), before);
}

#[test]
fn replacement_preserves_the_previous_original_on_copy_publication_or_association_failure() {
    use ErrorKind::{
        MaterialAssociationFailed, MaterialCopyFailed, MaterialPublicationFailed, OriginalChanged,
    };
    for failure in [
        MaterialCopyFailed,
        MaterialPublicationFailed,
        MaterialAssociationFailed,
        OriginalChanged,
    ] {
        let (app, lib, old, request) = replace_fixture();
        let path = old.path.unwrap();
        let before = files(app.path());
        let source = request.file.clone();
        let moved = app.path().join("displaced");
        let mut reached = false;
        let result = lib.import_material(request, |n, total| {
            let ready = if failure == MaterialCopyFailed {
                n < total
            } else {
                n == total
            };
            if reached || !ready {
                return;
            }
            reached = true;
            assert_eq!(fs::read(&path).unwrap(), b"%PDF-0123456789");
            match failure {
                MaterialCopyFailed => fs::write(&source, b"").unwrap(),
                MaterialPublicationFailed => {
                    let part = files(app.path())
                        .into_iter()
                        .find(|p| !before.contains(p))
                        .unwrap();
                    assert_eq!(fs::read(&part).unwrap(), b"%PDF-next");
                    fs::remove_file(part).unwrap();
                }
                MaterialAssociationFailed => {
                    // Inject an SQLite failure after the copy, without inspecting database state.
                    rusqlite::Connection::open(app.path().join("library.sqlite"))
                        .unwrap()
                        .execute_batch(
                            "CREATE TRIGGER block_update BEFORE UPDATE ON materials
                            BEGIN SELECT RAISE(ABORT, 'association failed'); END;",
                        )
                        .unwrap();
                }
                OriginalChanged => {
                    fs::rename(&path, &moved).unwrap();
                    fs::write(&path, b"foreign").unwrap();
                }
                _ => unreachable!(),
            }
        });
        assert!(reached);
        assert_eq!(result.unwrap_err().kind, failure);
        if failure == OriginalChanged {
            assert_eq!(fs::read(&path).unwrap(), b"foreign");
            fs::remove_file(&path).unwrap();
            fs::rename(&moved, &path).unwrap();
        }
        let current = &lib.materials(old.paper_id).unwrap().items[0];
        assert_eq!(current.original_id, old.original_id);
        assert_eq!(current.version, old.version);
        assert_eq!(
            fs::read(current.path.as_ref().unwrap()).unwrap(),
            b"%PDF-0123456789"
        );
        assert_eq!(files(app.path()), before);
    }
}

#[test]
fn replacement_succeeds_with_a_persistent_warning_if_only_old_file_cleanup_fails() {
    use std::os::unix::fs::PermissionsExt;
    let (_app, lib, old, request) = replace_fixture();
    let path = old.path.unwrap();
    let dir = path.parent().unwrap();
    let mut id = None;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o500)).unwrap();
    let result = lib.import_material(request, |_, _| {
        id = Some(lib.delete_preview(old.paper_id).unwrap().acquisitions[0].acquisition_id);
    });
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    let report = result.unwrap();
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(report.warnings[0].kind, ErrorKind::MaterialCleanupFailed);
    assert_eq!(report.warnings[0].path.as_ref(), Some(&path));
    let task = lib.acquisition_status(id.unwrap()).unwrap();
    assert_eq!(task.warnings, report.warnings);
    assert!(task.settled && task.state == State::Succeeded);
    assert_eq!(fs::read(&path).unwrap(), b"%PDF-0123456789");
    let current = &lib.materials(old.paper_id).unwrap().items[0];
    assert_ne!(current.original_id, old.original_id);
    assert_eq!(current.original_id, report.value.original_id);
    assert_eq!(
        fs::read(current.path.as_ref().unwrap()).unwrap(),
        b"%PDF-next"
    );
}
