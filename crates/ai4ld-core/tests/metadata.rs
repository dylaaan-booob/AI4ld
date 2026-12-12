use ai4ld_core::ErrorKind;
use ai4ld_core::library::*;
use uuid::Uuid;

fn trial<'a>(doi: &'a str) -> Publication<'a> {
    Publication {
        title: Some("Trial"),
        doi: Some(doi),
        ..Default::default()
    }
}

#[test]
fn completion_needs_a_live_target_and_a_direct_match_before_extending_it() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let trial_a = trial("10.1234/a");
    let trial_b = trial("10.1234/b");
    assert_eq!(
        lib.complete(Uuid::new_v4(), trial_a).unwrap_err().kind,
        ErrorKind::PaperNotFound
    );
    let Admission::Created(a) = lib.admit(trial_a).unwrap() else {
        panic!()
    };
    assert_eq!(
        lib.complete(a.paper_id, trial_b).unwrap(),
        Admission::InsufficientEvidence
    );
    assert!(lib.lookup("10.1234/b").unwrap().is_none());
    let Admission::Created(b) = lib.admit(trial_b).unwrap() else {
        panic!()
    };
    let update = Publication {
        title: None,
        pmid: Some("23"),
        ..trial_b
    };
    let Admission::Conflict(conflict) = lib.complete(a.paper_id, update).unwrap() else {
        panic!()
    };
    assert_eq!(conflict.reason, ConflictReason::TargetMismatch);
    assert!(
        conflict
            .owners
            .contains(&(b.primary_identity.clone(), Some(b.paper_id)))
    );
    assert!(lib.lookup("23").unwrap().is_none());
    assert!(matches!(
        lib.complete(b.paper_id, update).unwrap(),
        Admission::Supplemented { .. }
    ));
    assert_eq!(lib.get("23").unwrap().paper_id, b.paper_id);
}

fn observed(provider: &str, record_id: &str, observed_at: u64) -> Observation {
    Observation {
        provider: provider.into(),
        record_id: record_id.into(),
        observed_at,
    }
}

#[test]
fn completion_and_admission_keep_the_first_ordered_authors_abstract_and_field_sources() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let discovery = observed("crossref", "10.1234/a", 120);
    let article = Publication {
        source: Some(&discovery),
        authors: &["B. Li", "A. Li"],
        ..trial("10.1234/a")
    };
    let Admission::Created(a) = lib.admit(article).unwrap() else {
        panic!()
    };
    let supplement = observed("pubmed", "23", 140);
    let partial = Publication {
        source: Some(&supplement),
        metadata: Metadata {
            abstract_text: Some("Original abstract"),
            ..Default::default()
        },
        title: None,
        pmid: Some("23"),
        ..article
    };
    let Admission::Supplemented { paper, added } = lib.complete(a.paper_id, partial).unwrap()
    else {
        panic!()
    };
    assert_eq!(added, [Identifier::Pmid("23".into())]);
    let older = Publication {
        source: Some(&observed("pubmed", "23", 110)),
        authors: &["A. Li", "B. Li"],
        metadata: Metadata {
            abstract_text: Some("Outdated"),
            ..Default::default()
        },
        ..partial
    };
    assert_eq!(lib.admit(older).unwrap(), Admission::Reused(paper));
    let saved = Library::in_app_dir(app.path()).get("23").unwrap();
    let book = saved.bibliography;
    assert_eq!(book.title_source, Some(discovery.clone()));
    let byline = book.authors.unwrap();
    assert_eq!(byline.value, ["B. Li", "A. Li"]);
    assert_eq!(byline.source, Some(discovery));
    let summary = book.abstract_text.unwrap();
    assert_eq!(summary.value, "Original abstract");
    assert_eq!(summary.source, Some(supplement));
}

#[test]
fn a_venue_can_gain_an_identity_but_cannot_mix_imprints() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let article = Publication {
        metadata: Metadata {
            publication_type: Some(PublicationType::Journal),
            source_name: Some("Nature"),
            volume: Some("619"),
            ..Default::default()
        },
        ..trial("10.1234/n")
    };
    let Admission::Created(a) = lib.admit(article).unwrap() else {
        panic!()
    };
    let supplement = Publication {
        source: Some(&observed("openalex", "W33", 50)),
        title: None,
        source_id: Some("S33"),
        issn: Some("0028-0836"),
        metadata: Metadata {
            source_name: Some("Nature"),
            volume: Some("other"),
            issue: Some("2"),
            pages: Some("10-20"),
            ..Default::default()
        },
        ..article
    };
    let mut foreign = Publication {
        metadata: Metadata {
            source_name: Some("Other"),
            article_number: Some("e0001"),
            ..Default::default()
        },
        ..supplement
    };
    assert_eq!(
        lib.complete(a.paper_id, foreign).unwrap(),
        Admission::Reused(a)
    );
    lib.admit(supplement).unwrap();
    let paper = lib.get("10.1234/n").unwrap();
    foreign.metadata.source_name = Some("Nature");
    for (issn, source_id) in [("0028-0836", "S1"), ("1234-5679", "S33")] {
        let invalid = Publication {
            issn: Some(issn),
            source_id: Some(source_id),
            ..foreign
        };
        assert!(matches!(lib.admit(invalid).unwrap(), Admission::Reused(_)));
    }
    let book = lib.get("10.1234/n").unwrap().bibliography;
    assert_eq!(book, paper.bibliography);
    assert_eq!(
        book.publication_type.unwrap().value,
        PublicationType::Journal
    );
    assert_eq!(book.source_name.unwrap().value, "Nature");
    assert_eq!(book.issn.unwrap().value, "0028-0836");
    assert_eq!(book.source_id.unwrap().value, "S33");
    assert_eq!(book.volume.unwrap().value, "619");
    assert_eq!(book.issue.unwrap().value, "2");
    assert_eq!(book.pages.unwrap().value, "10-20");
    assert!(book.article_number.is_none());
}

#[test]
fn provider_counts_can_fall_and_set_evidence_is_idempotent() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let relation = Relation {
        asserted_by: None,
        kind: "references".into(),
        namespace: "doi".into(),
        target: "10.1234/b".into(),
    };
    let terms = Metadata {
        keywords: &["epigenetics", "genetics", "epigenetics"],
        subjects: &["DNA", "DNA"],
        relations: std::slice::from_ref(&relation),
        citation_count: Some(12),
        ..Default::default()
    };
    let first = Publication {
        source: Some(&observed("openalex", "W33", 3)),
        metadata: terms,
        ..trial("10.1234/a")
    };
    let Admission::Created(a) = lib.admit(first).unwrap() else {
        panic!()
    };
    for (provider, time, count) in [("openalex", 5, 7), ("openalex", 4, 18), ("crossref", 1, 25)] {
        let update = Publication {
            source: Some(&observed(provider, "id", time)),
            metadata: Metadata {
                citation_count: Some(count),
                keywords: &["gene", "genetics"],
                ..terms
            },
            ..first
        };
        lib.complete(a.paper_id, update).unwrap();
        assert!(matches!(lib.admit(update).unwrap(), Admission::Reused(_)));
    }
    let b = lib.get("10.1234/a").unwrap().bibliography;
    assert_eq!(
        b.keywords
            .iter()
            .map(|f| f.value.as_str())
            .collect::<Vec<_>>(),
        ["epigenetics", "genetics", "gene"]
    );
    assert_eq!(b.subjects.len(), 1);
    assert_eq!(b.relations.len(), 1);
    assert_eq!(b.relations[0].value, relation);
    assert_eq!(b.citation_counts.len(), 2);
    assert_eq!(b.citation_counts["openalex"].count, 7);
    assert_eq!(b.citation_counts["openalex"].source.observed_at, 5);
    assert_eq!(b.citation_counts["crossref"].count, 25);
}

#[test]
fn only_explicit_confirmed_lookups_cover_their_provider_target_and_purpose() {
    use LookupStatus::*;
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let record = Publication {
        pmid: Some("23"),
        openalex_work: Some("https://openalex.org/W33"),
        ..trial("10.1234/a")
    };
    let Admission::Created(a) = lib.admit(record).unwrap() else {
        panic!()
    };
    assert!(a.bibliography.coverage.is_empty());
    let doi = LookupTarget::Direct(a.primary_identity.clone());
    let pmid = LookupTarget::Direct(Identifier::Pmid("23".into()));
    let work = LookupTarget::OpenAlex("W33".into());
    let observe = |provider: &str, target: &LookupTarget, purpose: &str, status, time| {
        let lookup = Lookup {
            target: target.clone(),
            purpose: purpose.into(),
            status,
        };
        lib.complete(
            a.paper_id,
            Publication {
                source: Some(&observed(provider, "23", time)),
                metadata: Metadata {
                    lookups: std::slice::from_ref(&lookup),
                    ..Default::default()
                },
                ..record
            },
        )
        .unwrap()
    };
    observe("pubmed", &doi, "exact", Matched, 5);
    observe("pubmed", &pmid, "exact", Empty, 5);
    observe("pubmed", &pmid, "fetch", Matched, 5);
    observe("europe_pmc", &doi, "exact", Empty, 5);
    observe("openalex", &work, "exact", Matched, 5);
    for status in [Partial, Failed, Cancelled] {
        observe("pubmed", &doi, "summary", status, 7);
        observe("pubmed", &doi, "exact", status, 7);
        observe("pubmed", &pmid, "exact", status, 7);
    }
    observe("pubmed", &doi, "exact", Empty, 4);
    observe(
        "pubmed",
        &LookupTarget::Direct(Identifier::Pmid("99".into())),
        "exact",
        Matched,
        6,
    );
    observe(
        "openalex",
        &LookupTarget::OpenAlex("W99".into()),
        "exact",
        Empty,
        6,
    );
    let b = lib.get("23").unwrap().bibliography;
    assert_eq!(b.coverage.len(), 5);
    for (provider, target, purpose, status) in [
        ("pubmed", &doi, "exact", Matched),
        ("pubmed", &pmid, "exact", Empty),
        ("pubmed", &pmid, "fetch", Matched),
        ("europe_pmc", &doi, "exact", Empty),
        ("openalex", &work, "exact", Matched),
    ] {
        assert!(b.coverage.iter().any(|c| c.source.provider == provider
            && c.lookup.target == *target
            && c.lookup.purpose == purpose
            && c.lookup.status == status));
    }
}

#[test]
fn dates_keep_raw_precision_event_and_origin_without_coalescing_providers() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let online = PublicationEvent {
        kind: EventKind::PublishedOnline,
        label: "published-online".into(),
        date: EventDate::Day(2024, 2, 29),
        raw: "[2024,2,29]".into(),
        native: true,
        revision: None,
        first_version: false,
    };
    let dates = [
        online.clone(),
        PublicationEvent {
            kind: EventKind::Published,
            label: "published-print".into(),
            date: EventDate::Month(2024, 4),
            raw: "[2024,4]".into(),
            ..online.clone()
        },
        PublicationEvent {
            kind: EventKind::Accepted,
            label: "accepted".into(),
            date: EventDate::Year(2023),
            raw: "[2023]".into(),
            ..online.clone()
        },
    ];
    let first = Publication {
        source: Some(&observed("crossref", "10.1234/a", 1)),
        metadata: Metadata {
            dates: &dates,
            ..Default::default()
        },
        ..trial("10.1234/a")
    };
    let Admission::Created(a) = lib.admit(first).unwrap() else {
        panic!()
    };
    let second = Publication {
        source: Some(&observed("openalex", "W12", 2)),
        metadata: Metadata {
            dates: &[PublicationEvent {
                kind: EventKind::SourceDate,
                label: "publication_date".into(),
                raw: "2024-02-29".into(),
                native: false,
                ..online.clone()
            }],
            ..Default::default()
        },
        ..first
    };
    lib.complete(a.paper_id, second).unwrap();
    let repeated = Publication {
        source: Some(&observed("crossref", "10.1234/a", 3)),
        ..first
    };
    assert!(matches!(lib.admit(repeated).unwrap(), Admission::Reused(_)));
    let events = lib.get("10.1234/a").unwrap().bibliography.dates;
    assert_eq!(events.len(), 4);
    for (saved, event) in events.iter().zip(dates) {
        assert_eq!(saved.version, a.primary_identity);
        assert_eq!(saved.event, event);
        assert_eq!(saved.source.provider, "crossref");
    }
    assert_eq!(events[3].source.provider, "openalex");
    assert!(!events[3].event.native);
}

#[test]
fn conflicting_aliases_cannot_leave_metadata_coverage_or_date_facts_behind() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let Admission::Created(a) = lib.admit(trial("10.1234/a")).unwrap() else {
        panic!()
    };
    let Admission::Created(b) = lib
        .admit(Publication {
            title: Some("Other"),
            pmid: Some("999"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let mixed = Publication {
        source: Some(&observed("europe_pmc", "MED:999", 58)),
        pmid: Some("999"),
        pmcid: Some("PMC555"),
        metadata: Metadata {
            abstract_text: Some("Sent to wrong record"),
            dates: &[PublicationEvent {
                kind: EventKind::Published,
                date: EventDate::Year(2000),
                raw: "2000".into(),
                label: "pubYear".into(),
                native: false,
                revision: None,
                first_version: false,
            }],
            lookups: &[Lookup {
                target: LookupTarget::Direct(a.primary_identity.clone()),
                purpose: "exact".into(),
                status: LookupStatus::Matched,
            }],
            ..Default::default()
        },
        ..trial("10.1234/a")
    };
    assert!(matches!(
        lib.complete(a.paper_id, mixed).unwrap(),
        Admission::Conflict(_)
    ));
    let fresh = Library::in_app_dir(app.path());
    assert_eq!(fresh.get("10.1234/a").unwrap(), a);
    assert_eq!(fresh.get("999").unwrap(), b);
    assert!(fresh.lookup("PMC555").unwrap().is_none());
}

#[test]
fn nonexistent_calendar_dates_are_not_publication_facts() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let invalid = [
        EventDate::Year(0),
        EventDate::Month(2024, 13),
        EventDate::Day(1900, 2, 29),
        EventDate::Day(2024, 4, 31),
    ];
    let events = invalid.map(|date| PublicationEvent {
        kind: EventKind::Published,
        date,
        raw: format!("{date:?}"),
        label: "published".into(),
        native: true,
        revision: None,
        first_version: false,
    });
    lib.admit(Publication {
        source: Some(&observed("crossref", "10.1234/a", 1)),
        metadata: Metadata {
            dates: &events,
            ..Default::default()
        },
        ..trial("10.1234/a")
    })
    .unwrap();
    assert!(lib.get("10.1234/a").unwrap().bibliography.dates.is_empty());
}

#[test]
fn a_preprint_cannot_complete_a_formal_record_with_the_same_claimed_doi() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let published = Publication {
        metadata: Metadata {
            publication_type: Some(PublicationType::Journal),
            ..Default::default()
        },
        ..trial("10.1234/p")
    };
    let Admission::Created(a) = lib.admit(published).unwrap() else {
        panic!()
    };
    let wrong_version = Publication {
        metadata: Metadata {
            publication_type: Some(PublicationType::Preprint),
            abstract_text: Some("Working paper"),
            ..Default::default()
        },
        pmid: Some("123"),
        ..published
    };
    assert!(matches!(
        lib.complete(a.paper_id, wrong_version).unwrap(),
        Admission::Conflict(_)
    ));
    assert_eq!(lib.get("10.1234/p").unwrap(), a);
    assert!(lib.lookup("123").unwrap().is_none());
}

#[test]
fn native_platform_evidence_prevents_mixing_a_formal_abstract_into_a_preprint() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let preprint = Publication {
        doi: Some("10.1101/123456"),
        preprint: Some(NativePreprint::Biorxiv { version: Some("1") }),
        title: Some("Trial"),
        ..Default::default()
    };
    let Admission::Created(a) = lib.admit(preprint).unwrap() else {
        panic!()
    };
    let formal = Publication {
        metadata: Metadata {
            publication_type: Some(PublicationType::Journal),
            abstract_text: Some("Published"),
            ..Default::default()
        },
        ..trial("10.1101/123456")
    };
    assert!(matches!(
        lib.complete(a.paper_id, formal).unwrap(),
        Admission::Conflict(_)
    ));
    assert_eq!(lib.get("10.1101/123456").unwrap(), a);
}
