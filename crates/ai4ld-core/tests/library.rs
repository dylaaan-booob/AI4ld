use ai4ld_core::library::{Admission, Identifier, Library, Publication};
use serde_json::json;

#[test]
fn matching_is_read_only_and_admission_makes_a_publication_retrievable() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    // A Crossref work response, reduced to the fields used for admission.
    let response =
        json!({"message": {"type":"journal-article", "DOI":"10.1234/A.7", "title":["边界条件"]}});
    let work = &response["message"];
    let record = Publication {
        title: work["title"][0].as_str(),
        doi: work["DOI"].as_str(),
    };
    assert!(library.lookup("10.1234/a.7").unwrap().is_none());
    assert_eq!(app.path().read_dir().unwrap().count(), 0);
    let Admission::Created(paper) = library.admit(record).unwrap() else {
        panic!("expected a new paper");
    };
    assert!(!paper.paper_id.is_nil());
    assert_eq!(paper.title, "边界条件");
    assert_eq!(
        paper.primary_identity,
        Identifier::Doi("10.1234/a.7".into())
    );
    assert_eq!(
        paper.direct_identifiers,
        [Identifier::Doi("10.1234/a.7".into())]
    );
    let reopened = Library::in_app_dir(app.path());
    assert_eq!(reopened.lookup("10.1234/a.7").unwrap(), Some(paper));
}

#[test]
fn creating_a_paper_requires_a_usable_title_and_a_valid_doi() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    for doi in [
        None,
        Some(""),
        Some("doi:  "),
        Some("10.123/x"),
        Some("10.1234567890/x"),
        Some("10.12A4/x"),
        Some("10.1234/"),
        Some("10.1234/a b"),
        Some("https://other.org/10.1234/y"),
    ] {
        assert_eq!(
            library
                .admit(Publication {
                    title: Some("边界条件"),
                    doi
                })
                .unwrap(),
            Admission::InsufficientEvidence,
            "{doi:?}"
        );
    }
    for title in [None, Some(" \n　")] {
        assert_eq!(
            library
                .admit(Publication {
                    title,
                    doi: Some("10.1234/abc")
                })
                .unwrap(),
            Admission::InsufficientEvidence
        );
    }
    assert!(library.lookup("10.1234/abc").unwrap().is_none());
}

#[test]
fn equivalent_resolver_urls_and_labels_match_the_case_folded_doi() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let Admission::Created(paper) = library
        .admit(Publication {
            title: Some("题名"),
            doi: Some("  HTTPS://DX.DOI.ORG/10.123456789/Straße/A(1). "),
        })
        .unwrap()
    else {
        panic!("expected a valid DOI");
    };
    assert_eq!(
        paper.primary_identity,
        Identifier::Doi("10.123456789/strasse/a(1).".into())
    );
    for prefix in [
        "doi: ",
        "DOI:",
        "http://doi.org/",
        "https://doi.org/",
        "http://dx.doi.org/",
        "",
    ] {
        let key = format!("{prefix}10.123456789/strasse/a(1).");
        assert_eq!(library.lookup(&key).unwrap().unwrap(), paper);
    }
    assert!(
        library
            .lookup("10.123456789/strasse/a(1)")
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_known_doi_suffices_for_reuse_without_replacing_the_title() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let Admission::Created(paper) = library
        .admit(Publication {
            title: Some("原题名"),
            doi: Some("10.1234/A"),
        })
        .unwrap()
    else {
        panic!("expected a new paper");
    };
    for title in [None, Some("其他题名")] {
        let Admission::Reused(existing) = library
            .admit(Publication {
                title,
                doi: Some("doi: 10.1234/a"),
            })
            .unwrap()
        else {
            panic!("expected reuse");
        };
        assert_eq!(existing, paper);
    }
    assert_eq!(library.lookup("10.1234/A").unwrap(), Some(paper));
}

#[test]
fn concurrent_admissions_share_one_doi_owner() {
    use std::{env, fs, process::Command, sync::Barrier, thread};
    const WORKER: &str = "AI4LD_ADMISSION_WORKER";
    if let Ok(index) = env::var(WORKER) {
        let app = env::current_dir().unwrap();
        let doi = if index.parse::<usize>().unwrap().is_multiple_of(2) {
            "https://doi.org/10.1234/ABC"
        } else {
            "doi:10.1234/abc"
        };
        let (created, paper) = match Library::in_app_dir(&app)
            .admit(Publication {
                title: Some("并发"),
                doi: Some(doi),
            })
            .unwrap()
        {
            Admission::Created(paper) => (true, paper),
            Admission::Reused(paper) => (false, paper),
            other => panic!("unexpected admission: {other:?}"),
        };
        fs::write(app.join(index), format!("{created} {}", paper.paper_id)).unwrap();
        return;
    }

    let app = tempfile::tempdir().unwrap();
    const CLIENTS: usize = 6;
    let gate = Barrier::new(CLIENTS);
    thread::scope(|scope| {
        for i in 0..CLIENTS {
            let mut worker = Command::new(env::current_exe().unwrap());
            worker
                .args(["--exact", "concurrent_admissions_share_one_doi_owner"])
                .current_dir(app.path())
                .env_clear()
                .env("HOME", app.path())
                .env(WORKER, i.to_string());
            let gate = &gate;
            scope.spawn(move || {
                gate.wait();
                let result = worker.output().unwrap();
                assert!(result.status.success(), "{result:?}");
            });
        }
    });
    let library = Library::in_app_dir(app.path());
    let owner = library.lookup("10.1234/abc").unwrap().unwrap();
    let papers = library.list().unwrap();
    assert_eq!(papers.len(), 1);
    assert_eq!(papers[0].paper_id, owner.paper_id);
    let mut creations = 0;
    for i in 0..CLIENTS {
        let response = fs::read_to_string(app.path().join(i.to_string())).unwrap();
        let (created, id) = response.split_once(' ').unwrap();
        assert_eq!(id, owner.paper_id.to_string());
        creations += usize::from(created == "true");
    }
    assert_eq!(creations, 1);
}
