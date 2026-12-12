use ai4ld_core::library::{
    Admission, Identifier, Library, NativePreprint, Publication, RecordMatch,
};

#[test]
fn arxiv_revisions_resolve_to_one_record_and_retain_the_observed_versions() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let first = Publication {
        preprint: Some(NativePreprint::Arxiv("http://arxiv.org/abs/2401.00123v1")),
        ..Default::default()
    };
    assert_eq!(
        library.admit(first).unwrap(),
        Admission::InsufficientEvidence
    );
    let Admission::Created(paper) = library
        .admit(Publication {
            title: Some("A preprint"),
            ..first
        })
        .unwrap()
    else {
        panic!()
    };
    let arxiv = Identifier::Arxiv("2401.00123".into());
    assert_eq!(paper.primary_identity, arxiv);
    let later = Publication {
        preprint: Some(NativePreprint::Arxiv("2401.00123v3")),
        ..Default::default()
    };
    assert_eq!(
        library.match_record(later).unwrap(),
        RecordMatch::Matched(paper)
    );
    let Admission::Supplemented { paper, added } = library.admit(later).unwrap() else {
        panic!()
    };
    assert!(added.is_empty());
    assert_eq!(paper.preprints[0].primary_identity, arxiv);
    assert_eq!(
        paper.preprints[0]
            .revisions
            .iter()
            .map(|r| r.version.as_str())
            .collect::<Vec<_>>(),
        ["v1", "v3"]
    );
    for key in [
        "2401.00123",
        "arXiv:2401.00123v1",
        "https://arxiv.org/abs/2401.00123v3",
    ] {
        assert_eq!(Library::in_app_dir(app.path()).get(key).unwrap(), paper);
    }
    assert_eq!(library.admit(later).unwrap(), Admission::Reused(paper));
}

#[test]
fn datacite_doi_is_a_preprint_identity_but_a_published_doi_is_only_a_claim() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let datacite = Publication {
        doi: Some("https://doi.org/10.48550/arXiv.2301.1234v2"),
        title: Some("DataCite preprint"),
        ..Default::default()
    };
    let Admission::Created(original) = library.admit(datacite).unwrap() else {
        panic!()
    };
    let arxiv = Identifier::Arxiv("2301.1234".into());
    let doi = Identifier::Doi("10.48550/arxiv.2301.1234".into());
    assert!(original.direct_identifiers.contains(&arxiv));
    assert!(original.direct_identifiers.contains(&doi));
    let atom = Publication {
        preprint: Some(NativePreprint::Arxiv("https://arxiv.org/abs/2301.1234v3")),
        published_dois: &["doi:10.1234/Paper"],
        ..Default::default()
    };
    let Admission::Supplemented { paper, .. } = library.admit(atom).unwrap() else {
        panic!()
    };
    assert_eq!(paper.paper_id, original.paper_id);
    assert_eq!(paper.title, original.title);
    assert_eq!(
        paper.preprints[0].published_dois,
        [Identifier::Doi("10.1234/paper".into())]
    );
    assert_eq!(paper.preprints[0].revisions[0].version, "v2");
    for key in [
        "arxiv:2301.1234",
        "10.48550/arXiv.2301.1234",
        "DOI:10.48550/arxiv.2301.1234v2",
    ] {
        assert_eq!(Library::in_app_dir(app.path()).get(key).unwrap(), paper);
    }
    assert!(library.lookup("10.1234/paper").unwrap().is_none());
    assert_eq!(library.admit(atom).unwrap(), Admission::Reused(paper));
}

#[test]
fn arxiv_record_owns_its_doi_and_only_declares_the_publication_target() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let record = Publication {
        title: Some("Preprint"),
        preprint: Some(NativePreprint::Arxiv("2401.00123v1")),
        doi: Some("10.1234/Draft"),
        published_dois: &["10.1234/Article"],
        ..Default::default()
    };
    let Admission::Created(paper) = library.admit(record).unwrap() else {
        panic!()
    };
    assert_eq!(library.get("10.1234/draft").unwrap(), paper);
    assert_eq!(
        paper.preprints[0].published_dois,
        [Identifier::Doi("10.1234/article".into())]
    );
    assert!(library.lookup("10.1234/article").unwrap().is_none());
}

#[test]
fn rxiv_native_dois_and_revision_numbers_are_scoped_to_their_platform() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let response = serde_json::json!({"collection":[{"doi":"10.1101/2024.01.02.123456","version":"2","server":"biorxiv","title":"Sample","published":"10.1234/Paper"}]});
    let row = &response["collection"][0];
    let doi = row["doi"].as_str().unwrap();
    let record = Publication {
        title: row["title"].as_str(),
        doi: Some(doi),
        preprint: Some(NativePreprint::Biorxiv {
            version: row["version"].as_str(),
        }),
        published_dois: &[row["published"].as_str().unwrap()],
        ..Default::default()
    };
    let Admission::Created(paper) = library.admit(record).unwrap() else {
        panic!()
    };
    assert_eq!(
        paper.preprints[0].primary_identity,
        Identifier::Biorxiv(doi.into())
    );
    assert_eq!(paper.preprints[0].revisions[0].version, "v2");
    assert_eq!(
        paper.preprints[0].published_dois,
        [Identifier::Doi("10.1234/paper".into())]
    );
    for key in [doi, "bioRxiv:doi:10.1101/2024.01.02.123456v2"] {
        assert_eq!(library.get(key).unwrap(), paper);
    }
    assert!(
        library
            .lookup("medRxiv:10.1101/2024.01.02.123456")
            .unwrap()
            .is_none()
    );
    assert!(library.lookup("10.1234/Paper").unwrap().is_none());

    let Admission::Created(med) = library
        .admit(Publication {
            title: Some("Other"),
            doi: Some("https://doi.org/10.64898/2025.12.07.A-1v3"),
            preprint: Some(NativePreprint::Medrxiv { version: None }),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        med.preprints[0].primary_identity,
        Identifier::Medrxiv("10.64898/2025.12.07.a-1".into())
    );
    assert_eq!(med.preprints[0].revisions[0].version, "v3");
    assert_eq!(library.get("medrxiv:10.64898/2025.12.07.a-1").unwrap(), med);
    assert_eq!(library.get("10.64898/2025.12.07.a-1").unwrap(), med);
}

#[test]
fn only_native_ppr_version_list_members_supplement_an_existing_record() {
    use ai4ld_core::library::PprVersion;
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let response = serde_json::json!({"source":"PPR","id":"PPR471","title":"Study",
        "versionList":{"version":[
            {"source":"PPR","id":"PPR469","versionNumber":1},
            {"source":"PPR","id":"PPR471","versionNumber":2},
            {"source":"MED","id":"221","versionNumber":3}]},
        "commentCorrectionList":{"commentCorrection":[{"source":"PPR","id":"PPR472","type":"Preprint in"}]}
    });
    let original = Publication {
        title: response["title"].as_str(),
        europe_pmc: Some("PPR:PPR469"),
        ..Default::default()
    };
    let Admission::Created(before) = lib.admit(original).unwrap() else {
        panic!()
    };
    let members = response["versionList"]["version"].as_array().unwrap();
    let keys = members
        .iter()
        .map(|row| {
            format!(
                "{}:{}",
                row["source"].as_str().unwrap(),
                row["id"].as_str().unwrap()
            )
        })
        .collect::<Vec<_>>();
    let versions = members
        .iter()
        .zip(&keys)
        .map(|(row, id)| PprVersion {
            key: id,
            number: row["versionNumber"].as_u64(),
        })
        .collect::<Vec<_>>();
    let native = NativePreprint::EuropePmc {
        versions: &versions,
    };
    let record = Publication {
        europe_pmc: Some("ppr:PPR471"),
        preprint: Some(native),
        ..Default::default()
    };
    let Admission::Supplemented { paper, added } = lib.admit(record).unwrap() else {
        panic!()
    };
    assert_eq!(paper.paper_id, before.paper_id);
    assert_eq!(paper.preprints.len(), 1);
    assert_eq!(
        paper.preprints[0].primary_identity,
        Identifier::EuropePmc("PPR:PPR469".into())
    );
    assert_eq!(paper.preprints[0].revisions.len(), 2);
    assert_eq!(
        paper.preprints[0].revisions[1].record,
        Identifier::EuropePmc("PPR:PPR471".into())
    );
    assert_eq!(paper.preprints[0].revisions[1].version, "v2");
    assert_eq!(added, [Identifier::EuropePmc("PPR:PPR471".into())]);
    for key in ["PPR:PPR469", "PPR:PPR471"] {
        assert_eq!(Library::in_app_dir(app.path()).get(key).unwrap(), paper);
    }
    assert_eq!(lib.admit(record).unwrap(), Admission::Reused(paper));
    for key in ["MED:221", "PPR:PPR472"] {
        assert!(lib.lookup(key).unwrap().is_none());
    }
    let unrelated = Publication {
        europe_pmc: Some("MED:221"),
        title: Some("Article"),
        ..record
    };
    assert_eq!(
        lib.admit(unrelated).unwrap(),
        Admission::InsufficientEvidence
    );
}

#[test]
fn a_native_record_cannot_take_another_owner_or_publish_any_partial_change() {
    use ai4ld_core::library::{ConflictReason, PprVersion};
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let [first, second] = ["PPR:PPR1", "PPR:PPR2"].map(|key| {
        let Admission::Created(paper) = library
            .admit(Publication {
                title: Some(key),
                europe_pmc: Some(key),
                ..Default::default()
            })
            .unwrap()
        else {
            panic!()
        };
        paper
    });
    let versions = [
        PprVersion {
            key: "PPR:PPR2",
            number: Some(2),
        },
        PprVersion {
            key: "PPR:PPR3",
            number: Some(3),
        },
    ];
    let mixed = Publication {
        europe_pmc: Some("PPR:PPR1"),
        preprint: Some(NativePreprint::EuropePmc {
            versions: &versions,
        }),
        published_dois: &["10.1234/related"],
        ..Default::default()
    };
    let Admission::Conflict(conflict) = library.admit(mixed).unwrap() else {
        panic!()
    };
    assert_eq!(conflict.reason, ConflictReason::MultipleOwners);
    assert_eq!(
        conflict.owners,
        [
            (
                Identifier::EuropePmc("PPR:PPR1".into()),
                Some(first.paper_id)
            ),
            (
                Identifier::EuropePmc("PPR:PPR2".into()),
                Some(second.paper_id)
            ),
            (Identifier::EuropePmc("PPR:PPR3".into()), None),
            (Identifier::Doi("10.1234/related".into()), None),
        ]
    );
    assert_eq!(
        library.match_record(mixed).unwrap(),
        RecordMatch::Conflict(conflict)
    );
    assert_eq!(library.get("PPR:PPR1").unwrap(), first);
    assert_eq!(library.get("PPR:PPR2").unwrap(), second);
    assert!(library.lookup("PPR:PPR3").unwrap().is_none());
}

#[test]
fn an_arxiv_doi_cannot_hide_an_existing_owner_of_another_direct_id() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let first = Publication {
        title: Some("Preprint"),
        preprint: Some(NativePreprint::Arxiv("2301.01001v1")),
        ..Default::default()
    };
    let second = Publication {
        title: Some("Another preprint"),
        europe_pmc: Some("PPR:PPR123"),
        ..Default::default()
    };
    let Admission::Created(a) = library.admit(first).unwrap() else {
        panic!()
    };
    let Admission::Created(b) = library.admit(second).unwrap() else {
        panic!()
    };
    let mixed = Publication {
        doi: Some("10.48550/arXiv.2301.01001v3"),
        ..second
    };
    let Admission::Conflict(conflict) = library.admit(mixed).unwrap() else {
        panic!()
    };
    assert!(
        conflict
            .owners
            .contains(&(a.primary_identity.clone(), Some(a.paper_id)))
    );
    assert!(
        conflict
            .owners
            .contains(&(b.primary_identity.clone(), Some(b.paper_id)))
    );
    let qualified = Publication {
        preprint: Some(NativePreprint::EuropePmc { versions: &[] }),
        ..mixed
    };
    assert!(matches!(
        library.admit(qualified).unwrap(),
        Admission::Conflict(_)
    ));
    assert_eq!(library.get("2301.01001").unwrap(), a);
    assert_eq!(library.get("PPR:PPR123").unwrap(), b);
}

#[test]
fn invalid_native_claims_never_admit_and_legacy_arxiv_subject_codes_survive_doi_folding() {
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let record = |native, doi| Publication {
        title: Some("Entry"),
        preprint: Some(native),
        doi,
        ..Default::default()
    };
    for invalid in [
        record(NativePreprint::Arxiv("2202.123"), None),
        record(NativePreprint::Arxiv("2202.123456"), None),
        record(NativePreprint::Arxiv("math.ag/0101234"), None),
        record(
            NativePreprint::Arxiv("https://example.org/abs/2202.12345"),
            None,
        ),
        record(NativePreprint::Arxiv("2202.12345vA"), None),
        record(
            NativePreprint::Biorxiv { version: None },
            Some("10.1234/1234"),
        ),
        record(
            NativePreprint::Medrxiv { version: Some("1") },
            Some("10.1101/abc/def"),
        ),
        record(
            NativePreprint::Medrxiv {
                version: Some("v0"),
            },
            Some("10.64898/abc"),
        ),
        record(
            NativePreprint::Biorxiv { version: Some("3") },
            Some("10.1101/1234v2"),
        ),
    ] {
        assert_eq!(
            library.match_record(invalid).unwrap(),
            RecordMatch::CluesOnly
        );
        assert_eq!(
            library.admit(invalid).unwrap(),
            Admission::InsufficientEvidence
        );
    }
    let Admission::Created(paper) = library
        .admit(record(NativePreprint::Arxiv("math.AG/0101234v2"), None))
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        library.get("10.48550/arXiv.math.AG/0101234").unwrap(),
        paper
    );
    assert_eq!(library.get("math.AG/0101234").unwrap(), paper);
    assert_eq!(library.get("arxiv:math.AG/0101234v2").unwrap(), paper);
}

#[test]
fn incompatible_arxiv_identifier_and_datacite_doi_report_both_claims() {
    use ai4ld_core::library::ConflictReason;
    let app = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(app.path());
    let first = Publication {
        title: Some("Preprint"),
        preprint: Some(NativePreprint::Arxiv("2301.01001v1")),
        ..Default::default()
    };
    let mixed = Publication {
        doi: Some("10.48550/arXiv.2301.01002"),
        ..first
    };
    let Admission::Conflict(conflict) = library.admit(mixed).unwrap() else {
        panic!()
    };
    assert_eq!(conflict.reason, ConflictReason::IncompatibleIdentifier);
    assert!(library.list().unwrap().is_empty());
    let Admission::Created(a) = library.admit(first).unwrap() else {
        panic!()
    };
    let Admission::Created(b) = library
        .admit(Publication {
            preprint: None,
            ..mixed
        })
        .unwrap()
    else {
        panic!()
    };
    let Admission::Conflict(conflict) = library.admit(mixed).unwrap() else {
        panic!()
    };
    assert_eq!(conflict.reason, ConflictReason::MultipleOwners);
    assert!(
        conflict
            .owners
            .contains(&(a.primary_identity.clone(), Some(a.paper_id)))
    );
    assert!(
        conflict
            .owners
            .contains(&(b.primary_identity.clone(), Some(b.paper_id)))
    );
    assert_eq!(library.get("2301.01001").unwrap(), a);
    assert_eq!(library.get("2301.01002").unwrap(), b);
}

#[test]
fn a_shared_doi_cannot_transfer_revisions_between_rxiv_platforms() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let doi = "10.1101/2024.01.02.123456";
    let original = Publication {
        title: Some("Sample"),
        doi: Some(doi),
        preprint: Some(NativePreprint::Biorxiv { version: Some("1") }),
        ..Default::default()
    };
    let Admission::Created(paper) = lib.admit(original).unwrap() else {
        panic!()
    };
    let wrong = Publication {
        preprint: Some(NativePreprint::Medrxiv { version: Some("2") }),
        ..original
    };
    assert!(matches!(lib.admit(wrong).unwrap(), Admission::Conflict(_)));
    assert_eq!(lib.get(doi).unwrap(), paper);
    assert!(lib.lookup(&format!("medrxiv:{doi}")).unwrap().is_none());
}
