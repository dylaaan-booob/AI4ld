mod common;
use common::Sandbox;
use serde_json::json;
use std::fs;

const APP: &str = "Library/Application Support/AI4ld";

#[test]
fn an_empty_library_is_distinct_from_an_unreadable_store() {
    let s = Sandbox::new();
    assert_eq!(s.json(".", &["library", "list"]), json!([]));
    s.failure(
        ".",
        &["-C", "missing", "library", "list"],
        "invalid_directory",
    );
    fs::create_dir_all(s.path(APP)).unwrap();
    fs::write(s.path(APP).join("library.sqlite"), "damaged").unwrap();
    s.failure(".", &["library", "list"], "library_store_error");
}

#[test]
fn a_paper_is_visible_inside_and_outside_projects_by_uuid_or_doi() {
    use ai4ld_core::library::{Admission, Library, Publication};
    let s = Sandbox::new();
    s.json(".", &["project", "create", "实验"]);
    let project = "Research/实验/main";
    let note = s.path(project).join("WORKSPACE.md");
    fs::remove_file(&note).unwrap();
    fs::create_dir(&note).unwrap();
    fs::write(s.path(APP).join("projects.json"), "unreadable index").unwrap();
    let before = s.git(project, &["status", "--porcelain"]);

    let work = json!({"type":"journal-article", "title":["边界条件"], "DOI":"10.1234/Paper.7"});
    let Admission::Created(paper) = Library::in_app_dir(&s.path(APP))
        .admit(Publication {
            doi: work["DOI"].as_str(),
            title: work["title"][0].as_str(),
        })
        .unwrap()
    else {
        panic!("expected a new paper");
    };
    let id = paper.paper_id.to_string();
    assert_eq!(
        s.json(".", &["-C", project, "library", "list"]),
        json!([{
            "paper_id": id, "title": "边界条件", "primary_identity": {"doi":"10.1234/paper.7"}
        }])
    );
    let detail = s.json(
        project,
        &["library", "show", "https://doi.org/10.1234/PAPER.7"],
    );
    assert_eq!(detail["paper_id"], id);
    assert_eq!(detail["title"], "边界条件");
    assert_eq!(detail["primary_identity"], json!({"doi":"10.1234/paper.7"}));
    assert_eq!(
        detail["direct_identifiers"],
        json!([{"doi":"10.1234/paper.7"}])
    );
    assert_eq!(
        s.json(
            project,
            &["--directory", "../../..", "library", "show", &id]
        ),
        detail
    );
    s.failure(
        ".",
        &["library", "show", "10.1234/missing"],
        "paper_not_found",
    );
    s.failure(
        ".",
        &["--directory", "missing", "library", "show", &id],
        "invalid_directory",
    );
    assert_eq!(s.git(project, &["status", "--porcelain"]), before);
    assert!(note.is_dir());
    assert_eq!(
        fs::read_to_string(s.path(APP).join("projects.json")).unwrap(),
        "unreadable index"
    );
    assert!(!s.path(APP).join("runs").exists());
}

#[test]
fn a_broken_library_link_does_not_look_like_an_empty_library() {
    let s = Sandbox::new();
    fs::create_dir_all(s.path(APP)).unwrap();
    std::os::unix::fs::symlink("missing", s.path(APP).join("library.sqlite")).unwrap();
    s.failure(".", &["library", "list"], "library_store_error");
}
