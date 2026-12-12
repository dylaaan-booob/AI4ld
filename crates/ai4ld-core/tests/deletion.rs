use ai4ld_core::{ErrorKind, library::*};

fn draft() -> Publication<'static> {
    Publication {
        title: Some("Early draft"),
        preprint: Some(NativePreprint::Arxiv("2401.10001v1")),
        published_dois: &["10.1234/article"],
        ..Default::default()
    }
}

fn article() -> Publication<'static> {
    Publication {
        metadata: Metadata {
            publication_type: Some(PublicationType::Journal),
            ..Default::default()
        },
        title: Some("Published article"),
        doi: Some("10.1234/article"),
        pmid: Some("2991"),
        ..Default::default()
    }
}

fn create(lib: &Library, record: Publication<'_>) -> uuid::Uuid {
    let Admission::Created(paper) = lib.admit(record).unwrap() else {
        panic!("expected new paper")
    };
    paper.paper_id
}

#[test]
fn deletion_releases_all_versions_and_never_retargets_old_requests() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let id = create(&lib, draft());
    lib.save_note(id, &lib.read_note(id).unwrap(), "保留原假设")
        .unwrap();
    assert!(matches!(
        lib.admit(article()).unwrap(),
        Admission::Promoted { .. }
    ));
    let review = lib.delete_preview(id).unwrap();
    assert_eq!(review.paper_id, id);
    assert_eq!(review.title, "Published article");
    assert!(review.has_note);
    lib.delete(id, review.revision).unwrap();

    let lib = Library::in_app_dir(app.path());
    assert!(lib.list().unwrap().is_empty());
    for key in ["2401.10001", "10.1234/article", "pmid:2991"] {
        assert_eq!(lib.lookup(key).unwrap(), None);
    }
    assert_eq!(
        lib.read_note(id).unwrap_err().kind,
        ErrorKind::PaperNotFound
    );
    assert!(matches!(
        lib.match_record(article()).unwrap(),
        RecordMatch::Unmatched(_)
    ));
    let new_id = create(&lib, article());
    assert_ne!(id, new_id);
    assert_eq!(lib.read_note(new_id).unwrap().markdown, "");
    assert_eq!(
        lib.delete(id, review.revision).unwrap_err().kind,
        ErrorKind::PaperNotFound
    );
    assert_eq!(
        lib.delete(new_id, review.revision).unwrap_err().kind,
        ErrorKind::UserInterventionRequired
    );
    assert_eq!(
        lib.complete(id, draft()).unwrap_err().kind,
        ErrorKind::PaperNotFound
    );
    assert_eq!(lib.lookup("2401.10001").unwrap(), None);
    assert_eq!(lib.get("10.1234/article").unwrap().paper_id, new_id);
}

#[test]
fn promotion_aliases_and_bibliography_changes_each_require_fresh_authorization() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let id = create(&lib, draft());
    let other = Library::in_app_dir(app.path());
    for update in [
        article(),
        Publication {
            pmcid: Some("PMC4087"),
            ..article()
        },
        Publication {
            metadata: Metadata {
                abstract_text: Some("补齐摘要"),
                ..Default::default()
            },
            ..article()
        },
    ] {
        let before = lib.delete_preview(id).unwrap();
        other.complete(id, update).unwrap();
        let updated = other.get("2401.10001").unwrap();
        assert_eq!(
            lib.delete(id, before.revision).unwrap_err().kind,
            ErrorKind::UserInterventionRequired
        );
        assert_eq!(lib.get("10.1234/article").unwrap(), updated);
    }
    let reviewed = lib.delete_preview(id).unwrap();
    assert!(matches!(
        other.admit(article()).unwrap(),
        Admission::Reused(_)
    ));
    lib.delete(id, reviewed.revision).unwrap();
    assert_eq!(lib.lookup("PMC4087").unwrap(), None);
}
