use ai4ld_core::library::*;

fn draft() -> Publication<'static> {
    Publication {
        title: Some("Working paper"),
        preprint: Some(NativePreprint::Arxiv("2401.10001v2")),
        doi: Some("10.48550/arXiv.2401.10001"),
        metadata: Metadata {
            abstract_text: Some("Draft abstract"),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn article() -> Publication<'static> {
    Publication {
        title: Some("Journal article"),
        doi: Some("10.1234/Published"),
        metadata: Metadata {
            abstract_text: Some("Final abstract"),
            publication_type: Some(PublicationType::Journal),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn create(lib: &Library, record: Publication<'_>) -> Paper {
    let Admission::Created(paper) = lib.admit(record).unwrap() else {
        panic!()
    };
    paper
}

#[test]
fn saved_publication_claim_promotes_only_on_receipt_of_the_formal_record() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(
        &lib,
        Publication {
            published_dois: &["doi:10.1234/published"],
            ..draft()
        },
    );
    assert_eq!(
        lib.match_record(article()).unwrap(),
        RecordMatch::Matched(lib.get("2401.10001").unwrap())
    );
    assert!(lib.lookup("10.1234/published").unwrap().is_none());
    let Admission::Promoted { paper, added } = lib.complete(original.paper_id, article()).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        paper.primary_identity,
        Identifier::Doi("10.1234/published".into())
    );
    assert_eq!(added, std::slice::from_ref(&paper.primary_identity));
    assert_eq!(paper.paper_id, original.paper_id);
    assert_eq!(paper.title, "Journal article");
    assert_eq!(
        paper.bibliography.abstract_text.as_ref().unwrap().value,
        "Final abstract"
    );
    assert_eq!(paper.preprints[0].title.as_deref(), Some("Working paper"));
    assert_eq!(paper.preprints[0].bibliography, original.bibliography);
    assert_eq!(paper.preprints[0].revisions[0].version, "v2");
    for key in [
        "10.48550/arXiv.2401.10001",
        "10.1234/published",
        "2401.10001",
    ] {
        assert_eq!(lib.get(key).unwrap(), paper);
    }
    assert_eq!(lib.list().unwrap().len(), 1);
    assert_eq!(lib.admit(article()).unwrap(), Admission::Reused(paper));
}

#[test]
fn a_formal_paper_adopts_a_later_preprint_without_borrowing_its_bibliography() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(&lib, article());
    let row = Publication {
        published_dois: &["10.1234/Published"],
        ..draft()
    };
    let Admission::Supplemented { paper, added } = lib.admit(row).unwrap() else {
        panic!()
    };
    assert_eq!(paper.paper_id, original.paper_id);
    assert_eq!(paper.bibliography, original.bibliography);
    assert_eq!(paper.title, original.title);
    assert_eq!(added, paper.preprints[0].direct_identifiers);
    assert_eq!(paper.preprints[0].title.as_deref(), Some("Working paper"));
    assert_eq!(
        paper.preprints[0]
            .bibliography
            .abstract_text
            .as_ref()
            .unwrap()
            .value,
        "Draft abstract"
    );
    assert_eq!(lib.get("2401.10001").unwrap(), paper);
    assert_eq!(lib.admit(row).unwrap(), Admission::Reused(paper));
}

#[test]
fn native_reverse_declaration_targets_only_its_named_record_in_either_order() {
    for formal_first in [true, false] {
        let app = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(app.path());
        let formal = Publication {
            has_preprints: &["https://doi.org/10.48550/arXiv.2401.10001"],
            ..article()
        };
        let (first, second) = if formal_first {
            (formal, draft())
        } else {
            (draft(), formal)
        };
        let original = create(&lib, first);
        assert!(matches!(
            lib.match_record(second).unwrap(),
            RecordMatch::Matched(_)
        ));
        lib.admit(second).unwrap();
        let result = lib.get("2401.10001").unwrap();
        assert_eq!(result.paper_id, original.paper_id);
        assert_eq!(result, lib.get("10.1234/published").unwrap());
        assert_eq!(
            result.bibliography.has_preprints[0].value,
            Identifier::Arxiv("2401.10001".into())
        );
        let independent = create(
            &lib,
            Publication {
                title: draft().title,
                preprint: Some(NativePreprint::Arxiv("2401.10002")),
                ..Default::default()
            },
        );
        assert_ne!(result.paper_id, independent.paper_id);
    }
}

#[test]
fn neither_reverse_nor_forward_declarations_can_override_an_existing_target() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(
        &lib,
        Publication {
            published_dois: &["10.1234/Published"],
            ..draft()
        },
    );
    let rival = Publication {
        published_dois: &["10.1234/Rival"],
        ..draft()
    };
    let reverse = Publication {
        doi: Some("10.1234/Rival"),
        has_preprints: &["arxiv:2401.10001"],
        ..article()
    };
    for evidence in [rival, reverse] {
        let Admission::Conflict(conflict) = lib.complete(original.paper_id, evidence).unwrap()
        else {
            panic!()
        };
        assert_eq!(conflict.reason, ConflictReason::CompetingPublication);
        for pair in [
            (Identifier::Doi("10.1234/rival".into()), None),
            (Identifier::Doi("10.1234/published".into()), None),
            (original.primary_identity.clone(), Some(original.paper_id)),
        ] {
            assert!(conflict.owners.contains(&pair));
        }
        assert_eq!(
            lib.match_record(evidence).unwrap(),
            RecordMatch::Conflict(conflict)
        );
        assert_eq!(lib.get("2401.10001").unwrap(), original);
        assert!(lib.lookup("10.1234/published").unwrap().is_none());
        assert!(lib.lookup("10.1234/rival").unwrap().is_none());
    }
}

#[test]
fn a_second_publication_cannot_redirect_a_promoted_paper() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(
        &lib,
        Publication {
            published_dois: &["10.1234/Published"],
            ..draft()
        },
    );
    let Admission::Promoted { paper, .. } = lib.admit(article()).unwrap() else {
        panic!()
    };
    let competitor = Publication {
        doi: Some("10.1234/other"),
        has_preprints: &["2401.10001"],
        ..article()
    };
    let competing_draft = Publication {
        published_dois: &["10.1234/other"],
        preprint: Some(NativePreprint::Arxiv("2401.10001v4")),
        ..draft()
    };
    for evidence in [competitor, competing_draft] {
        let Admission::Conflict(conflict) = lib.complete(original.paper_id, evidence).unwrap()
        else {
            panic!()
        };
        assert_eq!(conflict.reason, ConflictReason::CompetingPublication);
        for pair in [
            (paper.primary_identity.clone(), Some(original.paper_id)),
            (Identifier::Doi("10.1234/other".into()), None),
            (original.primary_identity.clone(), Some(original.paper_id)),
        ] {
            assert!(conflict.owners.contains(&pair));
        }
        assert_eq!(lib.get("2401.10001").unwrap(), paper);
    }
    let independent = create(
        &lib,
        Publication {
            has_preprints: &[],
            ..competitor
        },
    );
    assert_ne!(independent.paper_id, original.paper_id);
}

#[test]
fn late_relation_preserves_both_owners_and_rejects_all_new_evidence() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let link = Relation {
        asserted_by: None,
        kind: "is-preprint-of".into(),
        namespace: "doi".into(),
        target: article().doi.unwrap().into(),
    };
    let preprint = create(
        &lib,
        Publication {
            openalex_work: Some("W123"),
            metadata: Metadata {
                relations: &[link],
                ..draft().metadata
            },
            ..draft()
        },
    );
    let published = create(
        &lib,
        Publication {
            title: draft().title,
            openalex_work: Some("W123"),
            ..article()
        },
    );
    for late in [
        Publication {
            published_dois: &["10.1234/Published"],
            pmid: Some("541"),
            ..draft()
        },
        Publication {
            has_preprints: &["2401.10001"],
            pmid: Some("541"),
            ..article()
        },
    ] {
        let Admission::Conflict(conflict) = lib.admit(late).unwrap() else {
            panic!()
        };
        assert_eq!(conflict.reason, ConflictReason::MultipleOwners);
        for old in [&preprint, &published] {
            assert!(
                conflict
                    .owners
                    .contains(&(old.primary_identity.clone(), Some(old.paper_id)))
            );
            assert_eq!(&lib.get(&old.paper_id.to_string()).unwrap(), old);
        }
        assert!(
            conflict
                .owners
                .contains(&(Identifier::Pmid("541".into()), None))
        );
        assert!(lib.lookup("pmid:541").unwrap().is_none());
    }
}

#[test]
fn a_partial_preprint_alias_completes_only_the_named_record_after_promotion() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(
        &lib,
        Publication {
            published_dois: &["10.1234/Published"],
            ..draft()
        },
    );
    let Admission::Promoted {
        paper: promoted, ..
    } = lib
        .admit(Publication {
            pmid: Some("701"),
            ..article()
        })
        .unwrap()
    else {
        panic!()
    };
    let evidence = Observation {
        provider: "DataCite".into(),
        record_id: draft().doi.unwrap().into(),
        observed_at: 799,
    };
    let posted = PublicationEvent {
        kind: EventKind::Posted,
        date: EventDate::Year(2024),
        raw: "2024".into(),
        label: "published".into(),
        native: true,
        revision: Some(1),
        first_version: true,
    };
    let late = Publication {
        doi: draft().doi,
        source: Some(&evidence),
        wos: Some("WOS:002"),
        metadata: Metadata {
            dates: &[posted],
            ..Default::default()
        },
        ..Default::default()
    };
    let Admission::Supplemented { paper, .. } = lib.complete(original.paper_id, late).unwrap()
    else {
        panic!()
    };
    let record = &paper.preprints[0];
    assert_eq!(
        record.bibliography.dates[0].version,
        original.primary_identity
    );
    assert_eq!(paper.bibliography, promoted.bibliography);
    assert!(
        record
            .direct_identifiers
            .contains(&Identifier::Wos("WOS:002".into()))
    );
    let partial = Publication {
        wos: late.wos,
        authors: &["A"],
        ..Default::default()
    };
    let Admission::Supplemented { paper, .. } = lib.complete(original.paper_id, partial).unwrap()
    else {
        panic!()
    };
    assert_eq!(paper.bibliography, promoted.bibliography);
    assert_eq!(
        paper.preprints[0]
            .bibliography
            .authors
            .as_ref()
            .unwrap()
            .value,
        ["A"]
    );
    let mixed = Publication {
        pmid: Some("701"),
        pmcid: Some("PMC123"),
        ..partial
    };
    assert!(matches!(lib.admit(mixed).unwrap(), Admission::Conflict(_)));
    assert_eq!(lib.get("WOS:002").unwrap(), paper);
    assert!(lib.lookup("PMC123").unwrap().is_none());
}

#[test]
fn an_edge_to_another_preprint_cannot_establish_a_publication_chain() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let first = create(
        &lib,
        Publication {
            doi: Some("10.1101/123456"),
            preprint: Some(NativePreprint::Biorxiv { version: Some("1") }),
            published_dois: &["10.1234/Published"],
            title: Some("Preprint"),
            ..Default::default()
        },
    );
    let mistaken = Publication {
        published_dois: &["10.1101/123456"],
        ..draft()
    };
    assert!(matches!(
        lib.admit(mistaken).unwrap(),
        Admission::Conflict(_)
    ));
    assert_eq!(lib.get("10.1101/123456").unwrap(), first);
    lib.admit(article()).unwrap();
    assert!(matches!(
        lib.admit(mistaken).unwrap(),
        Admission::Conflict(_)
    ));
    assert!(lib.lookup("2401.10001").unwrap().is_none());
}

#[test]
fn a_native_claim_on_an_existing_preprint_doi_is_checked_even_without_platform_fields() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(
        &lib,
        Publication {
            doi: Some("10.1101/123456"),
            preprint: Some(NativePreprint::Biorxiv { version: Some("1") }),
            title: Some("Preprint"),
            ..Default::default()
        },
    );
    let update = Publication {
        doi: Some("10.1101/123456"),
        published_dois: &["10.1234/Published"],
        ..Default::default()
    };
    assert!(matches!(
        lib.complete(original.paper_id, update).unwrap(),
        Admission::Supplemented { .. }
    ));
    let Admission::Promoted { paper, .. } = lib.admit(article()).unwrap() else {
        panic!()
    };
    let rival = Publication {
        published_dois: &["10.1234/else"],
        authors: &["Wrong"],
        ..update
    };
    assert!(matches!(lib.admit(rival).unwrap(), Admission::Conflict(_)));
    assert_eq!(lib.get("10.1101/123456").unwrap(), paper);
}

#[test]
fn a_reverse_link_without_a_direct_identity_cannot_promote_a_paper() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(&lib, draft());
    let link = Publication {
        title: article().title,
        has_preprints: &["2401.10001"],
        ..Default::default()
    };
    assert_eq!(lib.match_record(link).unwrap(), RecordMatch::CluesOnly);
    assert_eq!(
        lib.complete(original.paper_id, link).unwrap(),
        Admission::InsufficientEvidence
    );
    assert_eq!(lib.get("2401.10001").unwrap(), original);
}

#[test]
fn a_misdirected_completion_reports_the_owner_of_the_publication_claim() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let published = create(&lib, article());
    let other = create(
        &lib,
        Publication {
            doi: Some("10.1234/other"),
            ..article()
        },
    );
    let evidence = Publication {
        published_dois: &["10.1234/Published"],
        ..draft()
    };
    let Admission::Conflict(conflict) = lib.complete(other.paper_id, evidence).unwrap() else {
        panic!()
    };
    assert_eq!(conflict.reason, ConflictReason::TargetMismatch);
    assert!(
        conflict
            .owners
            .contains(&(published.primary_identity.clone(), Some(published.paper_id)))
    );
    assert_eq!(lib.get("10.1234/published").unwrap(), published);
    assert_eq!(lib.get("10.1234/other").unwrap(), other);
}

#[test]
fn a_partial_preprint_alias_cannot_claim_the_declared_formal_doi() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(
        &lib,
        Publication {
            wos: Some("WOS:101"),
            published_dois: &["10.1234/Published"],
            title: draft().title,
            preprint: draft().preprint,
            ..Default::default()
        },
    );
    let mixed = Publication {
        wos: Some("WOS:101"),
        doi: article().doi,
        ..Default::default()
    };
    assert!(matches!(
        lib.match_record(mixed).unwrap(),
        RecordMatch::Conflict(_)
    ));
    assert!(matches!(lib.admit(mixed).unwrap(), Admission::Conflict(_)));
    assert_eq!(lib.get("WOS:101").unwrap(), original);
    assert!(lib.lookup("10.1234/published").unwrap().is_none());
}

fn doi_preprint() -> Publication<'static> {
    Publication {
        title: Some("Working paper"),
        doi: Some("10.1101/123456"),
        wos: Some("WOS:101"),
        metadata: Metadata {
            publication_type: Some(PublicationType::Preprint),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn a_preprint_identified_by_doi_can_gain_its_platform_identity_and_promote() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(&lib, doi_preprint());
    let native = Publication {
        doi: Some("10.1101/123456"),
        preprint: Some(NativePreprint::Biorxiv { version: Some("2") }),
        published_dois: &["10.1234/Published"],
        ..Default::default()
    };
    let Admission::Supplemented { paper, .. } = lib.complete(original.paper_id, native).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        paper.preprints[0].primary_identity,
        original.primary_identity
    );
    assert!(
        paper.preprints[0]
            .direct_identifiers
            .contains(&Identifier::Biorxiv("10.1101/123456".into()))
    );
    assert_eq!(paper.preprints[0].revisions[0].version, "v2");
    let Admission::Promoted { paper, .. } = lib.admit(article()).unwrap() else {
        panic!()
    };
    assert_eq!(paper.paper_id, original.paper_id);
    assert_eq!(paper.preprints[0].bibliography, original.bibliography);
    for id in &original.direct_identifiers {
        assert!(paper.preprints[0].direct_identifiers.contains(id));
    }
    assert_eq!(lib.get("biorxiv:10.1101/123456").unwrap(), paper);
}

#[test]
fn a_preprint_doi_cannot_also_be_a_formal_target_in_either_order() {
    let native = Publication {
        preprint: Some(NativePreprint::Biorxiv { version: Some("1") }),
        ..doi_preprint()
    };
    let claim = Publication {
        published_dois: &["10.1101/123456"],
        ..draft()
    };
    for (first, second) in [
        (doi_preprint(), claim),
        (claim, doi_preprint()),
        (claim, native),
    ] {
        let app = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(app.path());
        let original = create(&lib, first);
        assert!(matches!(lib.admit(second).unwrap(), Admission::Conflict(_)));
        assert_eq!(lib.get(&original.paper_id.to_string()).unwrap(), original);
        assert_eq!(lib.list().unwrap().len(), 1);
    }
}

#[test]
fn a_new_native_record_cannot_publish_under_its_existing_preprint_doi() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(&lib, doi_preprint());
    let record = Publication {
        preprint: draft().preprint,
        wos: doi_preprint().wos,
        published_dois: &["10.1101/123456"],
        ..Default::default()
    };
    assert!(matches!(lib.admit(record).unwrap(), Admission::Conflict(_)));
    assert_eq!(lib.get("10.1101/123456").unwrap(), original);
}

#[test]
fn a_typed_doi_preprint_keeps_its_book_and_claim_without_inventing_a_platform_or_revision() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(
        &lib,
        Publication {
            wos: None,
            published_dois: &["10.1234/Published"],
            ..doi_preprint()
        },
    );
    let saved = lib.get("10.1101/123456").unwrap();
    assert_eq!(saved.preprints.len(), 1);
    let record = &saved.preprints[0];
    assert_eq!(
        record.direct_identifiers,
        [Identifier::Doi("10.1101/123456".into())]
    );
    assert!(record.revisions.is_empty());
    assert_eq!(record.title.as_deref(), Some("Working paper"));
    assert_eq!(record.bibliography, original.bibliography);
    assert_eq!(
        record.published_dois,
        [Identifier::Doi("10.1234/published".into())]
    );
    assert!(lib.lookup("10.1234/Published").unwrap().is_none());
    let Admission::Promoted { paper, .. } = lib.admit(article()).unwrap() else {
        panic!()
    };
    assert_eq!(paper.paper_id, original.paper_id);
    assert_eq!(paper.preprints, saved.preprints);
}

#[test]
fn all_reverse_claims_are_normalized_and_checked_before_matching_any_owner() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let a = draft();
    let b = doi_preprint();
    let formal = Publication {
        has_preprints: &[
            "arxiv:2401.10001",
            "https://doi.org/10.1101/123456",
            "10.48550/arxiv.2401.10001",
        ],
        ..article()
    };
    let original = create(&lib, formal);
    assert_eq!(original.bibliography.has_preprints.len(), 2);
    for key in [a.doi.unwrap(), b.doi.unwrap()] {
        assert!(lib.lookup(key).unwrap().is_none());
    }
    for preprint in [a, b] {
        let Admission::Supplemented { paper, .. } = lib.admit(preprint).unwrap() else {
            panic!()
        };
        assert_eq!(paper.paper_id, original.paper_id);
    }
    assert_eq!(lib.get("2401.10001").unwrap().preprints.len(), 2);

    let other = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(other.path());
    let left = create(&lib, a);
    let right = create(&lib, b);
    let Admission::Conflict(conflict) = lib.admit(formal).unwrap() else {
        panic!()
    };
    assert_eq!(conflict.reason, ConflictReason::MultipleOwners);
    assert_eq!(
        lib.match_record(formal).unwrap(),
        RecordMatch::Conflict(conflict)
    );
    assert_eq!(lib.get("2401.10001").unwrap(), left);
    assert_eq!(lib.get("10.1101/123456").unwrap(), right);
    assert!(lib.lookup("10.1234/published").unwrap().is_none());
}

#[test]
fn competing_forward_claims_are_rejected_together_even_without_a_library() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let mixed = Publication {
        published_dois: &[
            "doi:10.1234/Published",
            "https://doi.org/10.1234/published",
            "10.1234/other",
        ],
        ..doi_preprint()
    };
    let RecordMatch::Conflict(conflict) = lib.match_record(mixed).unwrap() else {
        panic!()
    };
    assert_eq!(conflict.reason, ConflictReason::CompetingPublication);
    for doi in ["10.1234/published", "10.1234/other"] {
        assert!(
            conflict
                .owners
                .contains(&(Identifier::Doi(doi.into()), None))
        );
    }
    assert_eq!(lib.admit(mixed).unwrap(), Admission::Conflict(conflict));
    assert!(lib.list().unwrap().is_empty());
    let one = create(
        &lib,
        Publication {
            published_dois: &mixed.published_dois[..2],
            ..mixed
        },
    );
    assert_eq!(
        one.preprints[0].published_dois,
        [Identifier::Doi("10.1234/published".into())]
    );
    assert!(matches!(lib.admit(mixed).unwrap(), Admission::Conflict(_)));
    assert_eq!(lib.get("10.1101/123456").unwrap(), one);
}

#[test]
fn a_declared_formal_target_requires_confirmed_publication_type_in_both_orders() {
    let preprint = Publication {
        published_dois: &["10.1234/Published"],
        ..doi_preprint()
    };
    let unknown = Publication {
        metadata: Metadata::default(),
        ..article()
    };
    for [first, second] in [[preprint, unknown], [unknown, preprint]] {
        let app = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(app.path());
        let original = create(&lib, first);
        let Admission::Conflict(conflict) = lib.admit(second).unwrap() else {
            panic!()
        };
        assert_eq!(conflict.reason, ConflictReason::IncompatibleVersion);
        assert_eq!(
            lib.match_record(second).unwrap(),
            RecordMatch::Conflict(conflict)
        );
        assert_eq!(lib.get(first.doi.unwrap()).unwrap(), original);
        assert!(lib.lookup(second.doi.unwrap()).unwrap().is_none());
        lib.admit(article()).unwrap();
        lib.admit(preprint).unwrap();
        assert_eq!(
            lib.get("10.1101/123456").unwrap().paper_id,
            original.paper_id
        );
        assert_eq!(
            lib.get("10.1234/published").unwrap().paper_id,
            original.paper_id
        );
    }
}

#[test]
fn a_reverse_claim_rejects_a_competing_formal_target_even_before_the_preprint_arrives() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(
        &lib,
        Publication {
            has_preprints: &["10.1101/123456"],
            ..article()
        },
    );
    let rival = Publication {
        doi: Some("10.1234/rival"),
        has_preprints: &["10.1101/other", "https://doi.org/10.1101/123456"],
        ..article()
    };
    let Admission::Conflict(conflict) = lib.admit(rival).unwrap() else {
        panic!()
    };
    assert_eq!(conflict.reason, ConflictReason::CompetingPublication);
    for pair in [
        (original.primary_identity.clone(), Some(original.paper_id)),
        (Identifier::Doi("10.1234/rival".into()), None),
        (Identifier::Doi("10.1101/123456".into()), None),
    ] {
        assert!(conflict.owners.contains(&pair));
    }
    assert!(lib.lookup("10.1234/rival").unwrap().is_none());
    assert_eq!(lib.get("10.1234/published").unwrap(), original);
    lib.admit(doi_preprint()).unwrap();
    assert_eq!(
        lib.get("10.1101/123456").unwrap().paper_id,
        original.paper_id
    );
}

#[test]
fn conflicting_types_or_claim_directions_do_not_admit_even_a_new_record() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    for row in [
        Publication {
            metadata: article().metadata,
            ..draft()
        },
        Publication {
            has_preprints: &["10.1101/other"],
            ..doi_preprint()
        },
        Publication {
            published_dois: &["10.1234/Other"],
            ..article()
        },
    ] {
        let RecordMatch::Conflict(conflict) = lib.match_record(row).unwrap() else {
            panic!()
        };
        assert_eq!(conflict.reason, ConflictReason::IncompatibleVersion);
        assert_eq!(lib.admit(row).unwrap(), Admission::Conflict(conflict));
        assert!(lib.list().unwrap().is_empty());
    }
}

#[test]
fn an_unbound_target_cannot_switch_publication_stages() {
    let formal = Publication {
        has_preprints: &["10.1101/123456"],
        ..article()
    };
    let conflicting_formal = Publication {
        doi: Some("10.1101/123456"),
        ..article()
    };
    let conflicting_declaration = Publication {
        published_dois: &["10.1101/123456"],
        ..draft()
    };
    for [first, next] in [
        [formal, conflicting_formal],
        [formal, conflicting_declaration],
        [conflicting_declaration, formal],
    ] {
        let app = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(app.path());
        let original = create(&lib, first);
        let Admission::Conflict(conflict) = lib.admit(next).unwrap() else {
            panic!()
        };
        assert_eq!(conflict.reason, ConflictReason::IncompatibleVersion);
        assert_eq!(
            lib.match_record(next).unwrap(),
            RecordMatch::Conflict(conflict)
        );
        assert_eq!(lib.get(first.doi.unwrap()).unwrap(), original);
        assert!(lib.lookup("10.1101/123456").unwrap().is_none());
    }
}

#[test]
fn confirming_a_previously_untyped_doi_as_preprint_preserves_its_existing_evidence() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let untyped = Publication {
        metadata: Metadata {
            abstract_text: Some("Initial abstract"),
            ..Default::default()
        },
        ..doi_preprint()
    };
    let original = create(&lib, untyped);
    let later = Publication {
        title: None,
        wos: None,
        published_dois: &["10.1234/published"],
        ..doi_preprint()
    };
    let Admission::Supplemented { paper, .. } = lib.complete(original.paper_id, later).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        paper.preprints[0].direct_identifiers,
        original.direct_identifiers
    );
    assert_eq!(
        paper.preprints[0].bibliography.abstract_text,
        original.bibliography.abstract_text
    );
    assert_eq!(paper.preprints[0].title.as_deref(), untyped.title);
    assert_eq!(lib.get("WOS:101").unwrap(), paper);
    let Admission::Promoted { paper, .. } = lib.admit(article()).unwrap() else {
        panic!()
    };
    assert_eq!(paper.paper_id, original.paper_id);
    assert_eq!(
        paper.preprints[0].bibliography.abstract_text,
        original.bibliography.abstract_text
    );
}

#[test]
fn promotion_and_note_save_during_local_import_preserve_each_original() {
    use material::{Import, Kind};
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let id = create(
        &lib,
        Publication {
            published_dois: &["10.1234/published"],
            ..draft()
        },
    )
    .paper_id;
    let file = app.path().join("local.pdf");
    std::fs::write(&file, b"%PDF-local").unwrap();
    let request = |kind| Import {
        target: material::Target::New { paper_id: id, kind },
        file: file.clone(),
        version: Some("preprint v2".to_owned()),
    };
    let body = lib
        .import_material(request(Kind::Body), |_, _| {})
        .unwrap()
        .value;
    let data = lib
        .import_material(request(Kind::Supplement), |_, _| {})
        .unwrap()
        .value;
    let mut promoted = false;
    let second = lib
        .import_material(request(Kind::Supplement), |written, total| {
            if written < total && !promoted {
                lib.save_note(id, &lib.read_note(id).unwrap(), "v2 notes")
                    .unwrap();
                assert!(matches!(
                    lib.complete(id, article()).unwrap(),
                    Admission::Promoted { .. }
                ));
                promoted = true;
            }
        })
        .unwrap()
        .value;
    let list = lib.materials(id).unwrap();
    assert!(promoted && list.has_note);
    assert_eq!(lib.read_note(id).unwrap().markdown, "v2 notes");
    assert_eq!(lib.get("2401.10001").unwrap().title, "Journal article");
    assert_eq!(list.items.len(), 3);
    for (current, original) in list.items.into_iter().zip([body, data, second]) {
        assert_eq!(current.material_id, original.material_id);
        assert_eq!(current.original_id, original.original_id);
        assert_eq!(current.version.as_deref(), Some("preprint v2"));
        assert_eq!(std::fs::read(current.path.unwrap()).unwrap(), b"%PDF-local");
    }
}
