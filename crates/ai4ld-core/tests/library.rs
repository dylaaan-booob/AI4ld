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
        ..Default::default()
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
                    doi,
                    ..Default::default()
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
                    doi: Some("10.1234/abc"),
                    ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
                ..Default::default()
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
        let even = index.parse::<usize>().unwrap().is_multiple_of(2);
        let doi = if even {
            "https://doi.org/10.1234/ABC"
        } else {
            "doi:10.1234/abc"
        };
        let (created, paper) = match Library::in_app_dir(&app)
            .admit(Publication {
                title: Some("并发"),
                pmid: even.then_some("3456"),
                pmcid: (!even).then_some("PMC6543"),
                doi: Some(doi),
                ..Default::default()
            })
            .unwrap()
        {
            Admission::Created(paper) => (true, paper),
            Admission::Reused(paper) | Admission::Supplemented { paper, .. } => (false, paper),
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
    assert_eq!(library.get("3456").unwrap(), owner);
    assert_eq!(library.get("PMC6543").unwrap(), owner);
    assert_eq!(owner.direct_identifiers.len(), 3);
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

#[test]
fn a_pubmed_record_is_retrievable_by_its_numeric_id_and_urls() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let article = json!({"uid":"31512345","title":"Clinical outcomes"});
    let Admission::Created(paper) = library
        .admit(Publication {
            title: article["title"].as_str(),
            pmid: article["uid"].as_str(),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!("expected a PubMed record")
    };
    assert_eq!(paper.primary_identity, Identifier::Pmid("31512345".into()));
    assert_eq!(
        library.list().unwrap()[0].primary_identity,
        paper.primary_identity
    );
    for key in [
        "31512345",
        "https://pubmed.ncbi.nlm.nih.gov/31512345/",
        " HTTP://www.ncbi.nlm.nih.gov/pubmed/31512345// ",
    ] {
        assert_eq!(library.get(key).unwrap(), paper);
    }
    for invalid in [
        "",
        "PMID:31512345",
        "https://other.org/31512345",
        "3.14",
        "１２３",
        "31512345?q=1",
    ] {
        assert_eq!(
            library
                .admit(Publication {
                    title: Some("invalid"),
                    pmid: Some(invalid),
                    ..Default::default()
                })
                .unwrap(),
            Admission::InsufficientEvidence
        );
    }
}

#[test]
fn only_an_official_pmc_article_link_can_supply_a_numeric_pmcid() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let record = |id| Publication {
        title: Some("Manuscript"),
        pmcid: Some(id),
        ..Default::default()
    };
    let Admission::Created(paper) = library
        .admit(record("https://pmc.ncbi.nlm.nih.gov/articles/3045/"))
        .unwrap()
    else {
        panic!("expected PMCID")
    };
    assert_eq!(paper.primary_identity, Identifier::Pmcid("PMC3045".into()));
    for key in [
        " pmc3045/ ",
        "PMC3045",
        "http://NCBI.NLM.NIH.GOV/pmc/articles/pmc3045/",
        "https://www.ncbi.nlm.nih.gov/pmc/articles/3045",
    ] {
        assert_eq!(library.get(key).unwrap(), paper);
    }
    for id in [
        "3045",
        "PMC",
        "PMC-3045",
        "PMC１２３",
        "https://example.org/articles/3045/",
    ] {
        assert_eq!(
            library.admit(record(id)).unwrap(),
            Admission::InsufficientEvidence
        );
    }
    assert!(library.lookup("3045").unwrap().is_none());
}

#[test]
fn wos_requires_a_numeric_or_15_character_accession_with_at_least_one_digit() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    fn record(id: &str) -> Publication<'_> {
        Publication {
            title: Some("Article"),
            wos: Some(id),
            ..Default::default()
        }
    }
    for id in ["WOS:123", "WOS:A1995AB12300001"] {
        let Admission::Created(paper) = library
            .admit(record(&format!(" {} ", id.to_lowercase())))
            .unwrap()
        else {
            panic!("expected WoS")
        };
        assert_eq!(paper.primary_identity, Identifier::Wos(id.into()));
        assert_eq!(library.get(id).unwrap(), paper);
    }
    for id in [
        "123",
        "WoS:",
        "WOS:AB1",
        "WOS:ABCDEFGHIJKLMNO",
        "WOS:１２３",
        "WOS:A1995AB12300001X",
    ] {
        assert_eq!(
            library.admit(record(id)).unwrap(),
            Admission::InsufficientEvidence
        );
    }
}

#[test]
fn europe_pmc_keys_fold_only_the_source_and_require_both_components() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let record = |id| Publication {
        title: Some("Article"),
        europe_pmc: Some(id),
        ..Default::default()
    };
    let Admission::Created(paper) = library.admit(record(" med:1234a ")).unwrap() else {
        panic!("expected Europe PMC")
    };
    assert_eq!(
        paper.primary_identity,
        Identifier::EuropePmc("MED:1234a".into())
    );
    assert_eq!(library.get("MED:1234a").unwrap(), paper);
    for key in ["PMC:1234a", "med:1234A", "1234a"] {
        assert!(library.lookup(key).unwrap().is_none());
    }
    for id in [
        "MED",
        "123",
        ":123",
        "MED:",
        "ME-D:123",
        "MED:12-3",
        "MED:12:3",
        "MED:１２３",
    ] {
        assert_eq!(
            library.admit(record(id)).unwrap(),
            Admission::InsufficientEvidence
        );
    }
}

#[test]
fn only_explicit_admission_extends_a_record_with_its_other_direct_identifiers() {
    use ai4ld_core::library::RecordMatch;
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let response = json!({"source":"MED","id":"2991","doi":"10.1234/Paper","pmid":"2991","pmcid":"PMC4087","title":"Original"});
    let key = format!(
        "{}:{}",
        response["source"].as_str().unwrap(),
        response["id"].as_str().unwrap()
    );
    let record = Publication {
        doi: response["doi"].as_str(),
        title: response["title"].as_str(),
        pmid: response["pmid"].as_str(),
        ..Default::default()
    };
    let doi = Identifier::Doi("10.1234/paper".into());
    let pmid = Identifier::Pmid("2991".into());
    assert_eq!(
        library.match_record(record).unwrap(),
        RecordMatch::Unmatched(vec![doi.clone(), pmid.clone()])
    );
    assert_eq!(app.path().read_dir().unwrap().count(), 0);
    let Admission::Created(original) = library.admit(record).unwrap() else {
        panic!("expected paper")
    };
    assert_eq!(original.primary_identity, doi);
    assert_eq!(original.direct_identifiers, [doi, pmid]);
    let partial = Publication {
        pmid: Some("https://pubmed.ncbi.nlm.nih.gov/2991/"),
        pmcid: response["pmcid"].as_str(),
        europe_pmc: Some(&key),
        ..Default::default()
    };
    let id = original.paper_id;
    assert_eq!(
        library.match_record(partial).unwrap(),
        RecordMatch::Matched(original)
    );
    assert!(library.lookup(&key).unwrap().is_none());
    let Admission::Supplemented { paper, added } = library.admit(partial).unwrap() else {
        panic!("expected aliases")
    };
    assert_eq!(paper.paper_id, id);
    assert_eq!(
        added,
        [
            Identifier::Pmcid("PMC4087".into()),
            Identifier::EuropePmc("MED:2991".into())
        ]
    );
    for key in ["2991", "10.1234/paper", "pmc4087", "med:2991"] {
        assert_eq!(Library::in_app_dir(app.path()).get(key).unwrap(), paper);
    }
    assert_eq!(library.admit(partial).unwrap(), Admission::Reused(paper));
}

#[test]
fn conflicting_owners_are_reported_together_and_free_aliases_remain_free() {
    use ai4ld_core::library::{ConflictReason, RecordMatch};
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let Admission::Created(first) = library
        .admit(Publication {
            title: Some("A"),
            doi: Some("10.1234/a"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let Admission::Created(second) = library
        .admit(Publication {
            title: Some("B"),
            pmid: Some("502"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let mixed = Publication {
        title: Some("C"),
        doi: Some("doi:10.1234/A"),
        pmid: Some("502"),
        pmcid: Some("pmc503"),
        ..Default::default()
    };
    let Admission::Conflict(conflict) = library.admit(mixed).unwrap() else {
        panic!("expected ownership conflict")
    };
    assert_eq!(conflict.reason, ConflictReason::MultipleOwners);
    assert_eq!(
        conflict.owners,
        [
            (Identifier::Doi("10.1234/a".into()), Some(first.paper_id)),
            (Identifier::Pmid("502".into()), Some(second.paper_id)),
            (Identifier::Pmcid("PMC503".into()), None),
        ]
    );
    let reopened = Library::in_app_dir(app.path());
    assert_eq!(
        reopened.match_record(mixed).unwrap(),
        RecordMatch::Conflict(conflict)
    );
    assert_eq!(reopened.get("10.1234/a").unwrap(), first);
    assert_eq!(reopened.get("502").unwrap(), second);
    assert!(reopened.lookup("PMC503").unwrap().is_none());
}

#[test]
fn a_matching_pmid_cannot_bind_a_competing_doi_or_a_free_wos_alias() {
    use ai4ld_core::library::{ConflictReason, RecordMatch};
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let original = Publication {
        title: Some("A"),
        doi: Some("10.1234/a"),
        pmid: Some("123"),
        pmcid: Some("PMC456"),
        ..Default::default()
    };
    let Admission::Created(first) = library.admit(original).unwrap() else {
        panic!()
    };
    let competing = Publication {
        title: None,
        doi: Some("10.1234/B"),
        wos: Some("wos:999"),
        pmcid: Some("PMC457"),
        ..original
    };
    let Admission::Conflict(conflict) = library.admit(competing).unwrap() else {
        panic!("expected incompatible DOI")
    };
    assert_eq!(conflict.reason, ConflictReason::IncompatibleIdentifier);
    for claim in [
        (Identifier::Doi("10.1234/a".into()), Some(first.paper_id)),
        (Identifier::Pmid("123".into()), Some(first.paper_id)),
        (Identifier::Doi("10.1234/b".into()), None),
        (Identifier::Wos("WOS:999".into()), None),
        (Identifier::Pmcid("PMC456".into()), Some(first.paper_id)),
        (Identifier::Pmcid("PMC457".into()), None),
    ] {
        assert!(conflict.owners.contains(&claim))
    }
    assert_eq!(
        library.match_record(competing).unwrap(),
        RecordMatch::Conflict(conflict)
    );
    assert_eq!(library.get("123").unwrap(), first);
    assert!(library.lookup("10.1234/b").unwrap().is_none());
    assert!(library.lookup("WOS:999").unwrap().is_none());
}

#[test]
fn shared_openalex_work_and_source_clues_do_not_own_or_merge_publications() {
    use ai4ld_core::library::RecordMatch;
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let work = json!({"id":"https://openalex.org/W9001","title":"Shared","primary_location":{"source":{"id":"https://openalex.org/S9002","issn_l":"0028-0836"}}});
    let source = &work["primary_location"]["source"];
    let clues = Publication {
        title: work["title"].as_str(),
        authors: &["J. Doe"],
        openalex_work: work["id"].as_str(),
        issn: source["issn_l"].as_str(),
        source_id: source["id"].as_str(),
        ..Default::default()
    };
    for doi in ["10.1234/a", "10.1234/b"] {
        assert_eq!(library.match_record(clues).unwrap(), RecordMatch::CluesOnly);
        assert_eq!(
            library.admit(clues).unwrap(),
            Admission::InsufficientEvidence
        );
        let record = Publication {
            doi: Some(doi),
            ..clues
        };
        assert!(matches!(
            library.admit(record).unwrap(),
            Admission::Created(_)
        ));
        assert_eq!(
            library.get(doi).unwrap().direct_identifiers,
            [Identifier::Doi(doi.into())]
        );
    }
    assert_ne!(
        library.get("10.1234/a").unwrap().paper_id,
        library.get("10.1234/b").unwrap().paper_id
    );
    for key in [
        "https://openalex.org/W9001",
        "W9001",
        "S9002",
        "0028-0836",
        "Shared",
        "J. Doe",
    ] {
        assert!(library.lookup(key).unwrap().is_none());
    }
}

#[test]
fn local_queries_preserve_read_only_library_files() {
    use std::os::unix::fs::PermissionsExt;
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let Admission::Created(paper) = library
        .admit(Publication {
            title: Some("Read only"),
            doi: Some("10.1234/test"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let db = app.path().join("library.sqlite");
    let original = std::fs::read(&db).unwrap();
    for mode in [0o600, 0o400] {
        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(mode)).unwrap();
        let reopened = Library::in_app_dir(app.path());
        assert_eq!(reopened.get("10.1234/test").unwrap(), paper);
        assert_eq!(
            reopened.delete_preview(paper.paper_id).unwrap().paper_id,
            paper.paper_id
        );
        assert_eq!(std::fs::read(&db).unwrap(), original);
        assert_eq!(app.path().read_dir().unwrap().count(), 1);
    }
}
