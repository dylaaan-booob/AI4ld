use ai4ld_core::library::*;

const KEY: &str = "pmlr-v300-hirose26a";
const URL: &str = "https://proceedings.mlr.press/v300/hirose26a.html";
const TITLE: &str =
    "Mixture Proportion Estimation and Weakly-supervised Kernel Test for Conditional Independence";
const AUTHORS: &[&str] = &["Yushi Hirose", "Akito Narahara", "Takafumi Kanamori"];
const CONFERENCE: &str = "International Conference on Artificial Intelligence and Statistics";

fn publisher() -> Observation {
    Observation {
        provider: "pmlr".into(),
        record_id: KEY.into(),
        observed_at: 100,
    }
}

fn article(source: &Observation) -> Publication<'_> {
    Publication {
        source: Some(source),
        title: Some(TITLE),
        authors: AUTHORS,
        pmlr_url: Some(URL),
        metadata: Metadata {
            volume: Some("300"),
            source_name: Some(CONFERENCE),
            publication_type: Some(PublicationType::Conference),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn publisher_key_and_url_preserve_the_publication_date_after_linking_arxiv() {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(dir.path());
    let source = publisher();
    let published = EventDate::Day(2026, 8, 30);
    let date = PublicationEvent {
        date: published,
        raw: "2026/08/30".into(),
        label: "citation_publication_date".into(),
        kind: EventKind::Published,
        native: true,
        revision: None,
        first_version: false,
    };
    let row = Publication {
        metadata: Metadata {
            dates: std::slice::from_ref(&date),
            ..article(&source).metadata
        },
        ..article(&source)
    };
    let Admission::Created(paper) = library.admit(row).unwrap() else {
        panic!()
    };
    assert_eq!(paper.primary_identity, Identifier::Pmlr(KEY.into()));
    assert_eq!(
        paper.bibliography.dates,
        [DateFact {
            event: date,
            version: paper.primary_identity.clone(),
            source
        }]
    );
    for key in [KEY, URL, "pmlr:pmlr-v300-hirose26a"] {
        assert_eq!(library.get(key).unwrap(), paper);
    }
    let standalone = library.get(KEY).unwrap().timeline();
    assert_eq!(standalone.publication_date, Some(published));
    assert_eq!(standalone.first_public, Some(published));

    let posted = EventDate::Day(2026, 4, 8);
    library
        .admit(Publication {
            arxiv_claims: &[ArxivClaim::Comment("Accepted at AISTATS 2026".into())],
            proceedings: Some(proceedings()),
            source: Some(&Observation {
                provider: "arxiv".into(),
                record_id: "2604.07191v1".into(),
                observed_at: 101,
            }),
            metadata: Metadata {
                dates: &[PublicationEvent {
                    date: posted,
                    raw: "2026-04-08".into(),
                    label: "published".into(),
                    kind: EventKind::Posted,
                    native: true,
                    revision: Some(1),
                    first_version: true,
                }],
                ..Default::default()
            },
            ..draft()
        })
        .unwrap();
    let linked = library.get(KEY).unwrap().timeline();
    assert_eq!(linked.publication_date, Some(published));
    assert_eq!(linked.first_public, Some(posted));
}

fn draft() -> Publication<'static> {
    Publication {
        preprint: Some(NativePreprint::Arxiv("https://arxiv.org/abs/2604.07191v1")),
        doi: Some("10.48550/arXiv.2604.07191"),
        title: Some(
            "Mixture proportion estimation and weakly supervised kernel test for conditional independence",
        ),
        authors: AUTHORS,
        ..Default::default()
    }
}

#[test]
fn neither_discovery_clues_nor_generic_reverse_links_prove_a_pmlr_relationship() {
    let source = publisher();
    for formal_first in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::in_app_dir(dir.path());
        let formal = Publication {
            has_preprints: &["arxiv:2604.07191"],
            source_id: Some("S4306419146"),
            ..article(&source)
        };
        for clue in [
            Publication {
                source: None,
                ..formal
            },
            Publication {
                source: Some(&Observation {
                    provider: "OpenAlex".into(),
                    ..publisher()
                }),
                ..formal
            },
            Publication {
                source: Some(&Observation {
                    record_id: URL.into(),
                    ..publisher()
                }),
                ..formal
            },
            Publication {
                source: Some(&Observation {
                    record_id: "pmlr-v300".into(),
                    ..publisher()
                }),
                pmlr_url: None,
                ..formal
            },
            Publication {
                source: Some(&Observation {
                    record_id: "pmlr-v03-test".into(),
                    ..publisher()
                }),
                pmlr_url: None,
                ..formal
            },
            Publication {
                pmlr_url: Some("https://proceedings.mlr.press/v300/another.html"),
                ..formal
            },
            Publication {
                metadata: Metadata {
                    volume: Some("30"),
                    ..formal.metadata
                },
                ..formal
            },
        ] {
            assert_eq!(library.match_record(clue).unwrap(), RecordMatch::CluesOnly);
            assert_eq!(
                library.admit(clue).unwrap(),
                Admission::InsufficientEvidence
            );
        }
        assert_eq!(
            library
                .admit(Publication {
                    title: Some(" "),
                    ..formal
                })
                .unwrap(),
            Admission::InsufficientEvidence
        );
        let formal = Publication {
            pmlr_url: None,
            ..formal
        };
        let (first, second) = if formal_first {
            (formal, draft())
        } else {
            (draft(), formal)
        };
        assert!(matches!(
            library.admit(first).unwrap(),
            Admission::Created(_)
        ));
        assert!(matches!(
            library.admit(second).unwrap(),
            Admission::Created(_)
        ));
        let paper = library.get(KEY).unwrap();
        assert!(paper.preprints.is_empty());
        assert!(paper.bibliography.conference_match.is_none());
        assert_ne!(paper.paper_id, library.get("2604.07191").unwrap().paper_id);
    }
}

const VOLUME_URL: &str = "https://proceedings.mlr.press/v300/";
const ENTRIES: &[ProceedingsEntry<'static>] = &[
    ProceedingsEntry {
        title: "Other paper",
        authors: AUTHORS,
        url: "https://proceedings.mlr.press/v300/other26a.html",
    },
    ProceedingsEntry {
        title: "Mixture Proportion Estimation and Weakly‐supervised Kernel Test for Conditional Independence!",
        authors: AUTHORS,
        url: URL,
    },
];

fn proceedings() -> PmlrProceedings<'static> {
    PmlrProceedings {
        arxiv: "2604.07191",
        canonical_url: VOLUME_URL,
        year: 2026,
        conference: CONFERENCE,
        entries: ENTRIES,
    }
}

#[test]
fn one_official_match_and_native_declaration_link_either_arrival_order() {
    let source = publisher();
    let claims = [ArxivClaim::Comment("Accepted at AISTATS 2026".into())];
    let draft = Publication {
        arxiv_claims: &claims,
        ..draft()
    };
    let formal = article(&source);
    for formal_first in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::in_app_dir(dir.path());
        let (first, second) = if formal_first {
            (formal, draft)
        } else {
            (draft, formal)
        };
        let Admission::Created(original) = library.admit(first).unwrap() else {
            panic!()
        };
        let second = Publication {
            proceedings: Some(proceedings()),
            ..second
        };
        assert_eq!(
            library.match_record(second).unwrap(),
            RecordMatch::Matched(original)
        );
        let first_key = if formal_first { KEY } else { "2604.07191" };
        let id = library.get(first_key).unwrap().paper_id;
        let result = library.complete(id, second).unwrap();
        let paper = match result {
            Admission::Promoted { paper, .. } if !formal_first => paper,
            Admission::Supplemented { paper, .. } if formal_first => paper,
            other => panic!("{other:?}"),
        };
        assert_eq!(paper.paper_id, id);
        assert_eq!(paper.primary_identity, Identifier::Pmlr(KEY.into()));
        assert_eq!(paper.title, TITLE);
        assert_eq!(paper.preprints[0].arxiv_claims, claims);
        assert_eq!(paper.preprints[0].revisions[0].version, "v1");
        let proof = paper.bibliography.conference_match.as_ref().unwrap();
        assert_eq!(proof.volume_url, VOLUME_URL);
        assert_eq!(proof.year, 2026);
        assert_eq!(proof.arxiv, Identifier::Arxiv("2604.07191".into()));
        assert_eq!(proof.article, paper.primary_identity);
        assert_eq!(library.get(URL).unwrap(), paper);
        assert_eq!(library.get("10.48550/arXiv.2604.07191").unwrap(), paper);
        assert_eq!(library.admit(second).unwrap(), Admission::Reused(paper));
    }
}

#[test]
fn failed_cross_checks_leave_the_publisher_record_independently_usable() {
    let source = publisher();
    let claims = [ArxivClaim::JournalRef("2026 AISTATS".into())];
    let draft = Publication {
        arxiv_claims: &claims,
        ..draft()
    };
    let formal = article(&source);
    let entry = ENTRIES[1];
    let volume = proceedings();
    let wrong_year = [ArxivClaim::Comment("AISTATS 2025".into())];
    let contrary = [
        claims[0].clone(),
        ArxivClaim::Comment("Accepted at ICML 2026".into()),
    ];
    let other_journal = [
        claims[0].clone(),
        ArxivClaim::JournalRef("Another journal".into()),
    ];
    let duplicate = [
        entry,
        ProceedingsEntry {
            url: ENTRIES[0].url,
            ..entry
        },
    ];
    let incomplete = [
        entry,
        ProceedingsEntry {
            authors: &[],
            ..entry
        },
    ];
    let wrong_key = [ProceedingsEntry {
        url: ENTRIES[0].url,
        ..entry
    }];
    let swapped = [ProceedingsEntry {
        authors: &[AUTHORS[1], AUTHORS[0], AUTHORS[2]],
        ..entry
    }];
    for (case, candidate, check) in [
        (
            "no declaration",
            Publication {
                arxiv_claims: &[],
                ..draft
            },
            volume,
        ),
        (
            "duplicate",
            draft,
            PmlrProceedings {
                entries: &duplicate,
                ..volume
            },
        ),
        (
            "wrong meeting",
            draft,
            PmlrProceedings {
                conference: "ICML",
                ..volume
            },
        ),
        (
            "wrong year",
            Publication {
                arxiv_claims: &wrong_year,
                ..draft
            },
            volume,
        ),
        (
            "missing byline",
            Publication {
                authors: &[],
                ..draft
            },
            volume,
        ),
        (
            "partial byline",
            Publication {
                authors: &AUTHORS[..2],
                ..draft
            },
            volume,
        ),
        (
            "different title",
            Publication {
                title: Some("Other"),
                ..draft
            },
            volume,
        ),
        (
            "wrong author order",
            draft,
            PmlrProceedings {
                entries: &swapped,
                ..volume
            },
        ),
        (
            "wrong article",
            draft,
            PmlrProceedings {
                entries: &wrong_key,
                ..volume
            },
        ),
        (
            "wrong volume",
            draft,
            PmlrProceedings {
                canonical_url: "https://proceedings.mlr.press/v30/",
                ..volume
            },
        ),
        (
            "wrong record",
            draft,
            PmlrProceedings {
                arxiv: "2604.07192",
                ..volume
            },
        ),
        (
            "competing published DOI",
            Publication {
                published_dois: &["10.1234/other"],
                ..draft
            },
            volume,
        ),
        (
            "contrary comment",
            Publication {
                arxiv_claims: &contrary,
                ..draft
            },
            volume,
        ),
        (
            "contrary journal",
            Publication {
                arxiv_claims: &other_journal,
                ..draft
            },
            volume,
        ),
        (
            "incomplete same-title row",
            draft,
            PmlrProceedings {
                entries: &incomplete,
                ..volume
            },
        ),
    ] {
        for formal_first in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let library = Library::in_app_dir(dir.path());
            let (first, second) = if formal_first {
                (formal, candidate)
            } else {
                (candidate, formal)
            };
            assert!(matches!(
                library.admit(first).unwrap(),
                Admission::Created(_)
            ));
            let admission = library
                .admit(Publication {
                    proceedings: Some(check),
                    ..second
                })
                .unwrap();
            assert!(
                matches!(admission, Admission::Created(_)),
                "{case} formal_first={formal_first}, {admission:?}"
            );
            let paper = library.get(KEY).unwrap();
            assert!(paper.preprints.is_empty());
            assert!(paper.bibliography.conference_match.is_none());
            assert_ne!(paper.paper_id, library.get("2604.07191").unwrap().paper_id);
        }
    }
}

#[test]
fn previously_saved_declarations_are_checked_before_accepting_a_late_relationship() {
    let source = publisher();
    let claims = [ArxivClaim::Comment("AISTATS 2026".into())];
    let other = [ArxivClaim::JournalRef("ICML 2026".into())];
    for contrary in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::in_app_dir(dir.path());
        let Admission::Created(formal) = library.admit(article(&source)).unwrap() else {
            panic!()
        };
        let Admission::Created(original) = library
            .admit(Publication {
                arxiv_claims: if contrary { &other } else { &claims },
                ..draft()
            })
            .unwrap()
        else {
            panic!()
        };
        let late = Publication {
            arxiv_claims: &claims,
            proceedings: Some(proceedings()),
            ..draft()
        };
        if contrary {
            assert_eq!(
                library.match_record(late).unwrap(),
                RecordMatch::Matched(original)
            );
        } else {
            for row in [
                late,
                Publication {
                    proceedings: Some(proceedings()),
                    ..article(&source)
                },
            ] {
                let Admission::Conflict(conflict) = library.admit(row).unwrap() else {
                    panic!()
                };
                assert_eq!(conflict.reason, ConflictReason::MultipleOwners);
                assert_eq!(library.get(KEY).unwrap(), formal);
                assert_eq!(library.get("2604.07191").unwrap(), original);
            }
        }
    }
}

#[test]
fn an_alias_cannot_supply_a_reverse_link_around_the_proceedings_check() {
    let source = publisher();
    let dir = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(dir.path());
    let formal = Publication {
        wos: Some("WOS:101"),
        ..article(&source)
    };
    let Admission::Created(original) = library.admit(formal).unwrap() else {
        panic!()
    };
    let link = Publication {
        wos: formal.wos,
        has_preprints: &["2604.07191"],
        ..Default::default()
    };
    assert!(matches!(
        library.admit(link).unwrap(),
        Admission::Supplemented { .. }
    ));
    assert_eq!(library.get(KEY).unwrap().paper_id, original.paper_id);
    assert!(matches!(
        library.admit(draft()).unwrap(),
        Admission::Created(_)
    ));
    assert!(matches!(
        library.match_record(link).unwrap(),
        RecordMatch::Matched(_)
    ));
}

#[test]
fn a_saved_generic_reverse_target_is_insufficient_even_if_the_publisher_is_identified_later() {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(dir.path());
    let source = publisher();
    let link = Publication {
        title: Some(TITLE),
        wos: Some("WOS:101"),
        has_preprints: &["2604.07191"],
        ..Default::default()
    };
    let Admission::Created(original) = library.admit(link).unwrap() else {
        panic!()
    };
    let formal = Publication {
        wos: link.wos,
        ..article(&source)
    };
    assert!(matches!(
        library.admit(formal).unwrap(),
        Admission::Supplemented { .. }
    ));
    assert!(matches!(
        library.admit(draft()).unwrap(),
        Admission::Created(_)
    ));
    assert_eq!(library.get(KEY).unwrap().paper_id, original.paper_id);
    assert!(library.get(KEY).unwrap().preprints.is_empty());
}

#[test]
fn a_second_native_record_cannot_reuse_the_same_pmlr_match() {
    let source = publisher();
    let dir = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(dir.path());
    library.admit(article(&source)).unwrap();
    let claim = [ArxivClaim::Comment("AISTATS 2026".into())];
    let first = Publication {
        arxiv_claims: &claim,
        proceedings: Some(proceedings()),
        ..draft()
    };
    let Admission::Supplemented { paper, .. } = library.admit(first).unwrap() else {
        panic!()
    };
    let rival = Publication {
        preprint: Some(NativePreprint::Arxiv("2604.07192")),
        doi: None,
        proceedings: Some(PmlrProceedings {
            arxiv: "2604.07192",
            ..proceedings()
        }),
        ..first
    };
    assert!(matches!(
        library.admit(rival).unwrap(),
        Admission::Created(_)
    ));
    assert_eq!(library.get(KEY).unwrap(), paper);
}

#[test]
fn a_different_named_preprint_blocks_the_cross_check_in_either_order() {
    let source = publisher();
    let formal = Publication {
        has_preprints: &["arxiv:2604.07192"],
        ..article(&source)
    };
    let claims = [ArxivClaim::Comment("AISTATS 2026".into())];
    let draft = Publication {
        arxiv_claims: &claims,
        ..draft()
    };
    for (first, second) in [(formal, draft), (draft, formal)] {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::in_app_dir(dir.path());
        library.admit(first).unwrap();
        assert!(matches!(
            library
                .admit(Publication {
                    proceedings: Some(proceedings()),
                    ..second
                })
                .unwrap(),
            Admission::Created(_)
        ));
        assert!(library.get(KEY).unwrap().preprints.is_empty());
    }
}

#[test]
fn adding_a_pmlr_key_to_an_article_already_linked_to_arxiv_requires_proof() {
    let source = publisher();
    for formal_first in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::in_app_dir(dir.path());
        let generic = Publication {
            metadata: Metadata {
                publication_type: Some(PublicationType::Conference),
                ..Default::default()
            },
            title: Some(TITLE),
            authors: AUTHORS,
            wos: Some("WOS:101"),
            has_preprints: &["2604.07191"],
            ..Default::default()
        };
        let claims = [ArxivClaim::Comment("AISTATS 2026".into())];
        let draft = Publication {
            arxiv_claims: &claims,
            ..draft()
        };
        let (first, second) = if formal_first {
            (generic, draft)
        } else {
            (draft, generic)
        };
        library.admit(first).unwrap();
        library.admit(second).unwrap();
        let linked = library.get("WOS:101").unwrap();
        assert_eq!(library.get("2604.07191").unwrap(), linked);
        let late = Publication {
            wos: generic.wos,
            ..article(&source)
        };
        assert!(matches!(
            library.match_record(late).unwrap(),
            RecordMatch::Conflict(_)
        ));
        assert!(matches!(
            library.admit(late).unwrap(),
            Admission::Conflict(_)
        ));
        assert!(library.lookup(KEY).unwrap().is_none());
        assert_eq!(library.get("WOS:101").unwrap(), linked);
        let verified = Publication {
            proceedings: Some(proceedings()),
            ..late
        };
        assert!(matches!(
            library.admit(verified).unwrap(),
            Admission::Supplemented { .. }
        ));
        let saved = library.get(KEY).unwrap();
        assert_eq!(saved.paper_id, linked.paper_id);
        assert_eq!(
            saved
                .bibliography
                .conference_match
                .as_ref()
                .unwrap()
                .article,
            Identifier::Pmlr(KEY.into())
        );
    }
}

#[test]
fn a_late_pmlr_key_must_match_the_archived_arxiv_byline() {
    let source = publisher();
    let dir = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(dir.path());
    let generic = Publication {
        metadata: Metadata {
            publication_type: Some(PublicationType::Conference),
            ..Default::default()
        },
        title: Some(TITLE),
        authors: AUTHORS,
        wos: Some("WOS:101"),
        has_preprints: &["2604.07191"],
        ..Default::default()
    };
    library.admit(generic).unwrap();
    library
        .admit(Publication {
            authors: &[AUTHORS[1], AUTHORS[0], AUTHORS[2]],
            arxiv_claims: &[ArxivClaim::Comment("AISTATS 2026".into())],
            ..draft()
        })
        .unwrap();
    let late = Publication {
        wos: generic.wos,
        proceedings: Some(proceedings()),
        ..article(&source)
    };
    assert!(matches!(
        library.admit(late).unwrap(),
        Admission::Conflict(_)
    ));
    assert!(library.lookup(KEY).unwrap().is_none());
}

#[test]
fn a_proof_uses_one_complete_revision_after_a_retitle() {
    for complete in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::in_app_dir(dir.path());
        let source = publisher();
        let claims = [ArxivClaim::Comment("AISTATS 2026".into())];
        for (version, title, statement) in [
            (
                "2604.07191v1",
                TITLE,
                if complete { &claims[..] } else { &[] },
            ),
            (
                "2604.07191v2",
                "Revised title",
                if complete { &[] } else { &claims[..] },
            ),
        ] {
            library
                .admit(Publication {
                    preprint: Some(NativePreprint::Arxiv(version)),
                    title: Some(title),
                    arxiv_claims: statement,
                    ..draft()
                })
                .unwrap();
        }
        let id = library.get("2604.07191").unwrap().paper_id;
        library
            .admit(Publication {
                proceedings: Some(proceedings()),
                ..article(&source)
            })
            .unwrap();
        let paper = library.get(KEY).unwrap();
        assert_eq!(paper.paper_id == id, complete);
        if complete {
            assert_eq!(paper.preprints[0].title.as_deref(), Some("Revised title"));
            let proof = serde_json::to_value(paper.bibliography.conference_match).unwrap();
            assert_eq!(proof["revision"], "v1");
            assert_eq!(proof["claims"][0]["comment"], "AISTATS 2026");
        }
    }
}
