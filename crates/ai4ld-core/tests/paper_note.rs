use ai4ld_core::ErrorKind;
use ai4ld_core::library::{Admission, Library, Publication};
use uuid::Uuid;

fn admit(library: &Library, doi: &str) -> Uuid {
    let Admission::Created(paper) = library
        .admit(Publication {
            title: Some("边界条件"),
            doi: Some(doi),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!("expected new paper");
    };
    paper.paper_id
}

#[test]
fn only_an_existing_paper_has_an_initially_empty_note() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    assert_eq!(
        library.read_note(Uuid::new_v4()).unwrap_err().kind,
        ErrorKind::PaperNotFound
    );
    let id = admit(&library, "10.1234/test");
    let base = library.read_note(id).unwrap();
    assert_eq!(base.paper_id, id);
    assert_eq!(base.markdown, "");
    assert_eq!(
        library.read_note(Uuid::new_v4()).unwrap_err().kind,
        ErrorKind::PaperNotFound
    );
}

#[test]
fn saving_exact_markdown_and_resubmitting_an_unchanged_note_are_distinct() {
    use ai4ld_core::library::NoteSave;
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let id = admit(&library, "10.1234/test");
    let base = library.read_note(id).unwrap();
    let text = "第一段\r\n\n 第二段 \n\n";
    assert_eq!(library.save_note(id, &base, text).unwrap(), NoteSave::Saved);
    let reopened = Library::in_app_dir(app.path());
    let latest = reopened.read_note(id).unwrap();
    assert_eq!(latest.markdown, text);
    assert_eq!(
        reopened.save_note(id, &latest, text).unwrap(),
        NoteSave::Unchanged
    );
    assert_eq!(
        reopened.save_note(id, &latest, "").unwrap(),
        NoteSave::Saved
    );
    assert_eq!(library.read_note(id).unwrap(), base);
}

#[test]
fn a_stale_base_cannot_overwrite_the_latest_markdown() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let id = admit(&library, "10.1234/test");
    let empty = library.read_note(id).unwrap();
    library.save_note(id, &empty, "首版").unwrap();
    let base = library.read_note(id).unwrap();
    library.save_note(id, &base, "首版\n").unwrap();
    let saved = library.read_note(id).unwrap();
    let outcome = library.save_note(id, &base, "另一个提案").unwrap();
    assert_eq!(library.read_note(id).unwrap(), saved);
    assert_eq!(saved.markdown, "首版\n");
    let ai4ld_core::library::NoteSave::NeedsReview {
        current, proposed, ..
    } = outcome
    else {
        panic!("expected review");
    };
    assert_eq!(current, saved);
    assert_eq!(proposed, "另一个提案");
}

#[test]
fn a_base_is_bound_to_one_paper_even_when_the_markdown_matches() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let id = admit(&library, "10.1234/test");
    let other = admit(&library, "10.1234/other");
    let base = library.read_note(id).unwrap();
    assert_eq!(
        library
            .save_note(other, &base, "另一个提案")
            .unwrap_err()
            .kind,
        ErrorKind::InvalidNoteBase
    );
    assert_eq!(library.read_note(other).unwrap().markdown, "");
    assert_eq!(library.read_note(id).unwrap(), base);
}

#[test]
fn saving_a_note_never_creates_a_missing_paper_or_library() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let id = admit(&library, "10.1234/test");
    let base = library.read_note(id).unwrap();

    let other = tempfile::tempdir().unwrap();
    let empty = Library::in_app_dir(other.path());
    assert_eq!(
        empty.save_note(id, &base, "新提案").unwrap_err().kind,
        ErrorKind::PaperNotFound
    );
    assert_eq!(other.path().read_dir().unwrap().count(), 0);
    admit(&empty, "10.1234/different");
    assert_eq!(
        empty.save_note(id, &base, "新提案").unwrap_err().kind,
        ErrorKind::PaperNotFound
    );
    assert_eq!(empty.list().unwrap().len(), 1);
}
