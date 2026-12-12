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
            ..Default::default()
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

#[test]
fn explicit_europe_pmc_source_disambiguates_an_accession_from_wos() {
    use ai4ld_core::library::{Admission, Library, Publication};
    let s = Sandbox::new();
    let library = Library::in_app_dir(&s.path(APP));
    for record in [
        Publication {
            title: Some("Europe PMC"),
            europe_pmc: Some("WOS:123"),
            ..Default::default()
        },
        Publication {
            title: Some("Web of Science"),
            wos: Some("WOS:123"),
            ..Default::default()
        },
    ] {
        assert!(matches!(
            library.admit(record).unwrap(),
            Admission::Created(_)
        ));
    }
    assert_eq!(
        s.json(".", &["library", "show", "wos:123"])["title"],
        "Web of Science"
    );
    assert_eq!(
        s.json(".", &["library", "show", "europe_pmc:WOS:123"])["title"],
        "Europe PMC"
    );
}

#[test]
fn all_aliases_resolve_to_the_same_detail_and_stay_out_of_the_summary() {
    use ai4ld_core::library::{Admission, Library, Publication};
    let s = Sandbox::new();
    let library = Library::in_app_dir(&s.path(APP));
    let Admission::Created(paper) = library
        .admit(Publication {
            title: Some("Trial"),
            doi: Some("10.1234/T"),
            pmid: Some("2991"),
            pmcid: Some("PMC4087"),
            europe_pmc: Some("MED:2991"),
            wos: Some("WOS:001"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!("expected paper")
    };
    let detail = s.json(".", &["library", "show", &paper.paper_id.to_string()]);
    assert_eq!(
        detail["direct_identifiers"],
        json!([
            {"doi":"10.1234/t"},{"pmid":"2991"},{"pmcid":"PMC4087"},{"wos":"WOS:001"},{"europe_pmc":"MED:2991"}
        ])
    );
    for key in [
        "10.1234/t",
        "2991",
        "pmid:2991",
        "https://pubmed.ncbi.nlm.nih.gov/2991/",
        "pmc4087",
        "pmcid:PMC4087",
        "https://pmc.ncbi.nlm.nih.gov/articles/4087/",
        "wos:001",
        "med:2991",
    ] {
        assert_eq!(s.json(".", &["library", "show", key]), detail, "{key}");
    }
    assert!(
        s.json(".", &["library", "list"])[0]
            .get("direct_identifiers")
            .is_none()
    );
    s.failure(".", &["library", "show", "PMC:2991"], "paper_not_found");
}

#[test]
fn unreadable_preferences_leave_library_sources_visible_with_a_diagnostic() {
    use ai4ld_core::library::{Library, Publication};
    let s = Sandbox::new();
    Library::in_app_dir(&s.path(APP))
        .admit(Publication {
            title: Some("Original paper"),
            doi: Some("10.1234/a"),
            ..Default::default()
        })
        .unwrap();
    fs::write(s.path(APP).join("config.toml"), "[broken").unwrap();
    assert_eq!(
        s.json(".", &["library", "sources"]),
        json!([{"source":"unresolved","count":1,"name":null}])
    );
    let detail = s.cli(".", &["library", "show", "10.1234/a"]);
    let value: serde_json::Value = serde_json::from_slice(&detail.stdout).unwrap();
    let warning: serde_json::Value = serde_json::from_slice(&detail.stderr).unwrap();
    assert_eq!(value["title"], "Original paper");
    assert_eq!(value["source_scopes"], serde_json::Value::Null);
    assert_eq!(warning["level"], "warning");
    assert_eq!(warning["code"], "config_error");
}
