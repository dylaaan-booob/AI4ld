use ai4ld_core::library::{EventDate::*, EventKind::*, *};

const DOI: &str = "10.1234/timeline";

fn event(kind: EventKind, date: EventDate) -> PublicationEvent {
    PublicationEvent {
        kind,
        date,
        label: "published".into(),
        raw: match date {
            Year(y) => format!("{y}"),
            Month(y, m) => format!("{y}-{m:02}"),
            Day(y, m, d) => format!("{y}-{m:02}-{d:02}"),
        },
        native: true,
        revision: None,
        first_version: false,
    }
}

fn formal<'a>(dates: &'a [PublicationEvent], source: &'a Observation) -> Publication<'a> {
    Publication {
        title: Some("Journal article"),
        doi: Some(DOI),
        source: Some(source),
        metadata: Metadata {
            publication_type: Some(PublicationType::Journal),
            dates,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn observation(provider: &str, record: &str) -> Observation {
    Observation {
        provider: provider.into(),
        record_id: record.into(),
        observed_at: 1781000000000,
    }
}

#[test]
fn publication_order_uses_precision_only_within_overlapping_periods() {
    let year = Year(2025);
    let june = Day(2025, 6, 7);
    let april = Month(2025, 4);
    for order in [
        [year, june, april],
        [june, year, april],
        [april, june, year],
        [year, april, june],
        [april, year, june],
        [june, april, year],
    ] {
        let app = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(app.path());
        for date in order {
            lib.admit(formal(
                &[event(Published, date)],
                &observation("crossref", DOI),
            ))
            .unwrap();
            if date == order[1] && order[2] == april {
                let result = lib.get(DOI).unwrap().timeline();
                assert_eq!(result.first_public, Some(june));
                assert_eq!(result.publication_date, Some(june));
            }
        }
        let result = lib.get(DOI).unwrap().timeline();
        assert_eq!(result.first_public, Some(april));
        assert_eq!(result.publication_date, Some(april));
    }
}

#[test]
fn publication_date_and_first_public_have_distinct_grounds() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let crossref = observation("crossref", DOI);
    let excluded =
        [Received, Accepted, Conference, Revised, Posted].map(|kind| event(kind, Year(2019)));
    lib.admit(formal(&excluded, &crossref)).unwrap();
    let none = lib.get(DOI).unwrap().timeline();
    assert_eq!(none.first_public, None);
    assert_eq!(none.publication_date, None);
    lib.admit(formal(
        &[event(PublishedOnline, Day(2021, 4, 5))],
        &crossref,
    ))
    .unwrap();
    let online = lib.get(DOI).unwrap().timeline();
    assert_eq!(online.first_public, Some(Day(2021, 4, 5)));
    assert_eq!(online.publication_date, Some(Day(2021, 4, 5)));
    lib.admit(formal(&[event(Published, Month(2021, 7))], &crossref))
        .unwrap();
    let print = lib.get(DOI).unwrap().timeline();
    assert_eq!(print.first_public, Some(Day(2021, 4, 5)));
    assert_eq!(print.publication_date, Some(Month(2021, 7)));
}

#[test]
fn a_conference_source_or_a_future_publication_does_not_establish_public_access() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let source = observation("openalex", "W123");
    let dates = [PublicationEvent {
        native: false,
        label: "publication_date".into(),
        ..event(SourceDate, Year(2021))
    }];
    let mut record = formal(&dates, &source);
    record.metadata.publication_type = Some(PublicationType::Conference);
    lib.admit(record).unwrap();
    let conference = lib.get(DOI).unwrap().timeline();
    assert_eq!(conference.publication_date, Some(Year(2021)));
    assert_eq!(conference.first_public, None);
    lib.admit(formal(
        &[event(Published, Day(9999, 1, 1))],
        &observation("crossref", DOI),
    ))
    .unwrap();
    assert_eq!(lib.get(DOI).unwrap().timeline().first_public, None);
}

fn draft<'a>(
    id: &'a str,
    dates: &'a [PublicationEvent],
    source: &'a Observation,
) -> Publication<'a> {
    Publication {
        title: Some("Working paper"),
        preprint: Some(NativePreprint::Arxiv(id)),
        published_dois: &[DOI],
        source: Some(source),
        metadata: Metadata {
            dates,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn posted(date: EventDate) -> PublicationEvent {
    PublicationEvent {
        first_version: true,
        revision: Some(1),
        ..event(Posted, date)
    }
}

#[test]
fn promotion_and_reverse_link_preserve_v1_but_never_lend_it_to_the_journal() {
    let earlier = Day(2022, 6, 7);
    let dates = [posted(earlier)];
    let arxiv = observation("arxiv", "2206.10001v1");
    let crossref = observation("crossref", DOI);
    let preprint = draft("2206.10001v1", &dates, &arxiv);
    let journal = formal(&[], &crossref);
    for records in [[preprint, journal], [journal, preprint]] {
        let app = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(app.path());
        let Admission::Created(first) = lib.admit(records[0]).unwrap() else {
            panic!()
        };
        if records[0].preprint.is_some() {
            assert_eq!(first.timeline().first_public, Some(earlier));
            assert_eq!(first.timeline().publication_date, Some(earlier));
        }
        lib.admit(records[1]).unwrap();
        let promoted = lib.get(DOI).unwrap();
        assert_eq!(promoted.paper_id, first.paper_id);
        assert_eq!(promoted.timeline().publication_date, None);
        assert_eq!(promoted.timeline().first_public, Some(earlier));
    }
}

#[test]
fn native_publication_displaces_aggregate_in_either_order_but_not_an_independent_v1() {
    let shared = Day(2022, 6, 7);
    let official = Month(2024, 5);
    let openalex = observation("openalex", "W123");
    let crossref = observation("crossref", DOI);
    let aggregate = [PublicationEvent {
        native: false,
        label: "publication_date".into(),
        ..event(Published, shared)
    }];
    let publication = [event(Published, official)];
    let a = formal(&aggregate, &openalex);
    let b = formal(&publication, &crossref);
    for records in [[a, b], [b, a]] {
        let app = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(app.path());
        for record in records {
            lib.admit(record).unwrap();
        }
        let journal = lib.get(DOI).unwrap();
        assert_eq!(journal.bibliography.dates.len(), 2);
        assert_eq!(journal.timeline().first_public, Some(official));
        assert_eq!(journal.timeline().publication_date, Some(official));
        lib.complete(
            journal.paper_id,
            draft(
                "2206.10001v1",
                &[posted(shared)],
                &observation("arxiv", "2206.10001v1"),
            ),
        )
        .unwrap();
        let linked = lib.get(DOI).unwrap().timeline();
        assert_eq!(linked.publication_date, Some(official));
        assert_eq!(linked.first_public, Some(shared));

        // Even if v1 is later retracted, the independent electronic publication
        // on the same day must survive replacement of the aggregate date.
        let electronic = PublicationEvent {
            native: false,
            label: "ArticleDate".into(),
            ..event(PublishedOnline, shared)
        };
        lib.admit(formal(&[electronic], &observation("pubmed", "888")))
            .unwrap();
        lib.admit(draft(
            "2206.10001v2",
            &[revision(Year(2021))],
            &observation("arxiv", "2206.10001v2"),
        ))
        .unwrap();
        let revised = lib.get(DOI).unwrap().timeline();
        assert_eq!(revised.first_public, Some(shared));
        assert_eq!(revised.publication_date, Some(official));
        assert_eq!(revised.assessments[2].first_public, DateUse::Selected);
    }
}

fn revision(date: EventDate) -> PublicationEvent {
    PublicationEvent {
        revision: Some(2),
        label: "updated".into(),
        ..event(Revised, date)
    }
}

#[test]
fn only_certain_inversions_retract_v1_and_recompute_from_other_records_or_the_journal() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let x = "2206.10001";
    let y = "2304.10002";
    let journal = [event(Published, Year(2024))];
    let Admission::Created(article) = lib
        .admit(formal(&journal, &observation("crossref", DOI)))
        .unwrap()
    else {
        panic!()
    };
    let add = |id, event| {
        let record = observation("arxiv", id);
        lib.complete(article.paper_id, draft(id, &[event], &record))
            .unwrap();
        lib.get(DOI).unwrap().timeline().first_public
    };
    let first = Month(2022, 6);
    assert_eq!(add(x, posted(first)), Some(first));
    assert_eq!(add(x, revision(Year(2022))), Some(first));
    assert_eq!(add(x, revision(Day(2022, 6, 1))), Some(first));
    let other = Day(2023, 4, 2);
    assert_eq!(add(y, posted(other)), Some(first));
    assert_eq!(add(x, revision(Month(2022, 5))), Some(other));
    assert_eq!(add(y, revision(Month(2023, 4))), Some(other));
    assert_eq!(add(y, revision(Day(2023, 4, 1))), Some(Year(2024)));
}

#[test]
fn a_late_v1_is_explained_against_the_already_known_revision_even_without_a_fallback() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let provider = observation("arxiv", "2206.10001v2");
    let later = PublicationEvent {
        kind: Posted,
        ..revision(Year(2021))
    };
    lib.admit(draft("2206.10001v2", &[later], &provider))
        .unwrap();
    lib.admit(draft(
        "2206.10001v1",
        &[posted(Day(2022, 6, 1))],
        &observation("arxiv", "2206.10001v1"),
    ))
    .unwrap();
    let paper = lib.get("2206.10001").unwrap();
    let timeline = paper.timeline();
    assert_eq!(timeline.first_public, None);
    let v1 = &timeline.assessments[1];
    assert_eq!(v1.version, paper.primary_identity);
    assert_eq!(paper.bibliography.dates[v1.index].event.revision, Some(1));
    assert_eq!(v1.first_public, DateUse::ContradictedByRevision);
    assert_eq!(timeline.assessments[0].first_public, DateUse::LaterRevision);
}

#[test]
fn only_a_native_first_posting_can_replace_an_aggregate_first_posting() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let id = "2206.10001";
    let aggregate = PublicationEvent {
        native: false,
        label: "publication_date".into(),
        ..posted(Year(2021))
    };
    lib.admit(draft(id, &[aggregate], &observation("openalex", "W123")))
        .unwrap();
    lib.admit(draft(
        id,
        &[revision(Year(2023))],
        &observation("arxiv", id),
    ))
    .unwrap();
    assert_eq!(
        lib.get(id).unwrap().timeline().first_public,
        Some(Year(2021))
    );
    let original = Day(2022, 6, 3);
    lib.admit(draft(id, &[posted(original)], &observation("arxiv", id)))
        .unwrap();
    let timeline = lib.get(id).unwrap().timeline();
    assert_eq!(timeline.first_public, Some(original));
    assert_eq!(timeline.publication_date, Some(original));
    assert_eq!(
        timeline.assessments[0].first_public,
        DateUse::ReplacedByNative
    );
}

#[test]
fn earlier_sibling_changes_only_first_public_and_a_late_revision_retracts_only_its_own_v1() {
    let app = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(app.path());
    let first = "2304.10002";
    let earlier = "2206.10001";
    let Admission::Created(original) = lib
        .admit(draft(
            first,
            &[posted(Year(2023))],
            &observation("arxiv", first),
        ))
        .unwrap()
    else {
        panic!()
    };
    let id = original.paper_id;
    let dates = [posted(Year(2022))];
    let source = observation("arxiv", earlier);
    let other = draft(earlier, &dates, &source);
    assert_eq!(
        lib.match_record(other).unwrap(),
        RecordMatch::Matched(original)
    );
    let Admission::Supplemented { paper, .. } = lib.complete(id, other).unwrap() else {
        panic!()
    };
    let timeline = paper.timeline();
    assert_eq!(timeline.assessments.len(), 2);
    assert_eq!(timeline.publication_date, Some(Year(2023)));
    assert_eq!(timeline.first_public, Some(Year(2022)));
    let Admission::Promoted {
        paper: published, ..
    } = lib
        .admit(formal(
            &[event(Published, Year(2024))],
            &observation("crossref", DOI),
        ))
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(published.timeline().first_public, Some(Year(2022)));
    lib.complete(
        id,
        draft(
            "2206.10001v2",
            &[revision(Year(2021))],
            &observation("arxiv", "2206.10001v2"),
        ),
    )
    .unwrap();
    let corrected = lib.get(earlier).unwrap();
    assert_eq!(corrected.paper_id, id);
    assert_eq!(corrected.bibliography, published.bibliography);
    assert_eq!(corrected.preprints[0], paper.preprints[0]);
    assert_eq!(corrected.preprints[1].revisions[0].version, "v2");
    assert_eq!(corrected.timeline().publication_date, Some(Year(2024)));
    assert_eq!(corrected.timeline().first_public, Some(Year(2023)));
}
