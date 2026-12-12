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
            published_doi: Some("doi:10.1234/published"),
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
        published_doi: article().doi,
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
fn native_reverse_declaration_targets_only_its_named_family_in_either_order() {
    for formal_first in [true, false] {
        let app = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(app.path());
        let formal = Publication {
            has_preprint: Some("https://doi.org/10.48550/arXiv.2401.10001"),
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
fn reverse_declaration_cannot_override_any_forward_claim() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let first = create(
        &lib,
        Publication {
            published_doi: article().doi,
            ..draft()
        },
    );
    let rival = Publication {
        published_doi: Some("10.1234/Rival"),
        ..draft()
    };
    let Admission::Supplemented {
        paper: original, ..
    } = lib.complete(first.paper_id, rival).unwrap()
    else {
        panic!()
    };
    let reverse = Publication {
        has_preprint: Some("arxiv:2401.10001"),
        ..article()
    };
    let Admission::Conflict(conflict) = lib.admit(reverse).unwrap() else {
        panic!()
    };
    assert!(
        conflict
            .owners
            .contains(&(Identifier::Doi("10.1234/rival".into()), None))
    );
    assert!(
        conflict
            .owners
            .contains(&(Identifier::Doi("10.1234/published".into()), None))
    );
    assert!(
        conflict
            .owners
            .contains(&(original.primary_identity.clone(), Some(original.paper_id)))
    );
    assert_eq!(
        lib.match_record(reverse).unwrap(),
        RecordMatch::Conflict(conflict)
    );
    assert_eq!(lib.get("2401.10001").unwrap(), original);
    assert!(lib.lookup("10.1234/published").unwrap().is_none());
}

#[test]
fn a_second_publication_cannot_redirect_a_promoted_paper() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(
        &lib,
        Publication {
            published_doi: article().doi,
            ..draft()
        },
    );
    let Admission::Promoted { paper, .. } = lib.admit(article()).unwrap() else {
        panic!()
    };
    let competitor = Publication {
        doi: Some("10.1234/other"),
        has_preprint: Some("2401.10001"),
        ..article()
    };
    let competing_draft = Publication {
        published_doi: competitor.doi,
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
            has_preprint: None,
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
            published_doi: article().doi,
            pmid: Some("541"),
            ..draft()
        },
        Publication {
            has_preprint: Some("2401.10001"),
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
fn a_partial_preprint_alias_completes_only_the_named_family_after_promotion() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(
        &lib,
        Publication {
            published_doi: article().doi,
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
    let family = &paper.preprints[0];
    assert_eq!(
        family.bibliography.dates[0].version,
        original.primary_identity
    );
    assert_eq!(paper.bibliography, promoted.bibliography);
    assert!(
        family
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
            published_doi: article().doi,
            title: Some("Preprint"),
            ..Default::default()
        },
    );
    let mistaken = Publication {
        published_doi: Some("10.1101/123456"),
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
        published_doi: article().doi,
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
        published_doi: Some("10.1234/else"),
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
        has_preprint: Some("2401.10001"),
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
        published_doi: article().doi,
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
            published_doi: article().doi,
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
fn a_preprint_identified_by_doi_can_gain_its_native_family_and_promote() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(&lib, doi_preprint());
    let native = Publication {
        doi: Some("10.1101/123456"),
        preprint: Some(NativePreprint::Biorxiv { version: Some("2") }),
        published_doi: article().doi,
        ..Default::default()
    };
    let Admission::Supplemented { paper, .. } = lib.complete(original.paper_id, native).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        paper.preprints[0].family,
        Identifier::Biorxiv("10.1101/123456".into())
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
        published_doi: doi_preprint().doi,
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
fn a_new_native_family_cannot_publish_under_its_existing_preprint_doi() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let original = create(&lib, doi_preprint());
    let record = Publication {
        preprint: draft().preprint,
        wos: doi_preprint().wos,
        published_doi: doi_preprint().doi,
        ..Default::default()
    };
    assert!(matches!(lib.admit(record).unwrap(), Admission::Conflict(_)));
    assert_eq!(lib.get("10.1101/123456").unwrap(), original);
}
