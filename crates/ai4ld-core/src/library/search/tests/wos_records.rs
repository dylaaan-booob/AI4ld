use super::*;
use crate::library::EventDate;

async fn export(lib: &Library, session: Uuid, client: &Coordinator, rows: &[&str]) -> Uuid {
    export_during(lib, session, client, rows, || {}).await
}

async fn export_during(
    lib: &Library,
    session: Uuid,
    client: &Coordinator,
    rows: &[&str],
    during: impl FnOnce(),
) -> Uuid {
    let id = Uuid::new_v4();
    let query = Query::WosKeyword(Box::new(wos::Keyword {
        search: "TS=(dependence)".into(),
        issn: Some(vec!["0006-341X".into()]),
        from: None,
        to: None,
        limit: None,
    }));
    let recording = lib.record_search(session, id, query).unwrap();
    let mut execution = lib.start_search(id).unwrap();
    drop(recording);
    during();
    let mut text = String::from("FN Clarivate Analytics Web of Science\nVR 1.0\n");
    for row in rows {
        text.push_str(&format!("PT J\n{row}\nER\n"));
    }
    text.push_str("EF\n");
    let Plan::WosKeyword(plan) = &mut execution.exact else {
        unreachable!()
    };
    plan.export = Some(wos::records::Export {
        bytes: text.into_bytes(),
        total: rows.len() as u64,
        first: 1,
        last: rows.len() as u64,
    });
    execution.execute(client, Wait::default()).await.unwrap();
    id
}

#[tokio::test]
async fn wos_occurrences_have_independent_evidence_and_select_per_candidate() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, _wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = export(
        &lib,
        session,
        &client,
        &[
            concat!(
                "UT wos:0001\nDI 10.1234/A\nPM 900\nTI First\nSN 0006-341X\n",
                "PD FEB 2\nPY 2024\nEA SEP\nEY 2023"
            ),
            "UT WOS:0001\nTI Second\nSN 0006-341X",
            "UT WOS:2\nSN 0006-341X",
            "UT invalid\nPM 901\nTI Fallback\nEI 0006-341X",
            "UT WOS:3\nTI Wrong journal\nSN 0028-0836",
            "UT WOS:4\nTI No number",
            "TI No key\nSN 0006-341X",
        ],
    )
    .await;
    let lib = Library::in_app_dir(tmp.path());
    let summary = lib.search(id).unwrap().summary;
    assert_eq!(summary.state, State::Completed);
    assert_eq!(
        (
            summary.retrieved,
            summary.valid,
            summary.confirmed,
            summary.distinct_candidates
        ),
        (7, 4, 4, 3)
    );
    let rows = lib.search_results(id, false, Page::default()).unwrap();
    assert_eq!(rows.len(), 7);
    assert_eq!(rows[0].candidate_id, rows[1].candidate_id);
    assert_eq!(rows[1].title.as_deref(), Some("Second"));
    assert!(rows[4..].iter().all(|r| r.candidate_id.is_none()));
    let raw = lib
        .search_result(rows[4].result_id)
        .unwrap()
        .evidence
        .unwrap();
    assert_eq!(raw.discovery.wos.unwrap().position, 5);
    let ids = [0, 2, 3].map(|i| rows[i].candidate_id.unwrap());
    assert_eq!(
        lib.candidate(ids[0]).unwrap().wos.as_deref(),
        Some("WOS:0001")
    );
    assert!(lib.list().unwrap().is_empty());
    let receipts = lib
        .screen(session, Decision::Selected, &ids)
        .await
        .unwrap()
        .value;
    assert_eq!(receipts[1].outcome, Outcome::InsufficientEvidence);
    let lib = Library::in_app_dir(tmp.path());
    let p = lib.get("WOS:0001").unwrap();
    assert_eq!(receipts[0].paper_id, Some(p.paper_id));
    assert_eq!(lib.get("10.1234/a").unwrap().paper_id, p.paper_id);
    assert!(
        !p.direct_identifiers
            .contains(&Identifier::Pmid("900".into()))
    );
    assert_eq!(
        p.timeline().publication_date,
        Some(EventDate::Day(2024, 2, 2))
    );
    assert_eq!(p.timeline().first_public, Some(EventDate::Month(2023, 9)));
    assert_eq!(receipts[2].paper_id, Some(lib.get("901").unwrap().paper_id));
    assert_eq!(lib.list().unwrap().len(), 2);
}

#[tokio::test]
async fn a_disputed_accession_cannot_update_a_paper_or_join_its_screening_history() {
    use crate::library::{Admission, Publication};
    let tmp = tempfile::tempdir().unwrap();
    let (client, _wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let Admission::Created(paper) = lib
        .admit(Publication {
            title: Some("Existing"),
            doi: Some("10.1234/a"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    lib.save_note(
        paper.paper_id,
        &lib.read_note(paper.paper_id).unwrap(),
        "private note",
    )
    .unwrap();
    let id = export(
        &lib,
        session,
        &client,
        &[
            "UT WOS:0001\nDI 10.1234/A\nTI First\nAB disputed\nSN 0006-341X",
            "UT WOS:0001\nDI 10.1234/b\nTI Second\nSN 0006-341X",
            "DI 10.1234/b\nTI Third\nSN 0006-341X",
            "UT WOS:4\nTI Safe\nSN 0006-341X",
        ],
    )
    .await;
    let lib = Library::in_app_dir(tmp.path());
    let summary = lib.search(id).unwrap().summary;
    assert_eq!(
        (summary.valid, summary.confirmed, summary.matched_papers),
        (4, 1, 0)
    );
    let rows = lib.search_results(id, false, Page::default()).unwrap();
    assert!(rows[..3].iter().all(|r| r.conflict.is_some()));
    let ids = rows
        .iter()
        .map(|r| r.candidate_id.unwrap())
        .collect::<Vec<_>>();
    let receipts = lib
        .screen(session, Decision::Selected, &ids)
        .await
        .unwrap()
        .value;
    assert!(
        receipts
            .split_last()
            .unwrap()
            .1
            .iter()
            .all(|r| matches!(r.outcome, Outcome::Conflict(_)))
    );
    assert_eq!(receipts.last().unwrap().outcome, Outcome::Created);
    assert_eq!(lib.get("10.1234/a").unwrap(), paper);
    assert_eq!(
        lib.read_note(paper.paper_id).unwrap().markdown,
        "private note"
    );
    assert!(lib.get("WOS:0001").is_err());
    assert_eq!(lib.list().unwrap().len(), 2);
}

#[tokio::test]
async fn a_late_bridge_reuses_the_crossref_candidate_and_its_paper_across_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let search = Uuid::new_v4();
    let (done, ()) = tokio::join!(
        lib.execute_search(session, search, query(), &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200, BATCH))).unwrap();
        }
    );
    done.unwrap();
    let candidate = lib.search_results(search, false, Page::default()).unwrap()[1]
        .candidate_id
        .unwrap();
    let paper = lib
        .screen(session, Decision::Selected, &[candidate])
        .await
        .unwrap()
        .value[0]
        .paper_id
        .unwrap();
    lib.save_note(paper, &lib.read_note(paper).unwrap(), "keep")
        .unwrap();
    lib.screen(session, Decision::Excluded, &[candidate])
        .await
        .unwrap();
    let id = export(
        &lib,
        session,
        &client,
        &[
            "UT WOS:012\nTI First\nSN 0006-341X\nAB New abstract",
            "DI 10.1234/A\nTI Second\nSN 0006-341X",
            "UT WOS:012\nDI 10.1234/A\nTI Bridge\nSN 0006-341X",
        ],
    )
    .await;
    let lib = Library::in_app_dir(tmp.path());
    let summary = lib.search(id).unwrap().summary;
    assert_eq!(
        (
            summary.confirmed,
            summary.distinct_candidates,
            summary.new_candidates
        ),
        (3, 1, 0)
    );
    assert!(
        lib.search_results(id, false, Page::default())
            .unwrap()
            .iter()
            .all(|r| r.candidate_id == Some(candidate))
    );
    assert_eq!(
        lib.candidate(candidate).unwrap().decision,
        Decision::Excluded
    );
    let saved = lib.get("WOS:012").unwrap();
    assert_eq!(saved.paper_id, paper);
    assert_eq!(
        saved.bibliography.abstract_text.unwrap().value,
        "New abstract"
    );
    assert_eq!(lib.read_note(paper).unwrap().markdown, "keep");
    assert_eq!(lib.decision_history(candidate).unwrap().len(), 2);
}

#[tokio::test]
async fn early_access_keeps_its_online_event_when_used_as_the_only_book_date() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, _wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = export(
        &lib,
        session,
        &client,
        &["UT WOS:100\nTI Early\nSN 0006-341X\nEA OCT 2022"],
    )
    .await;
    let candidate = lib.search_results(id, false, Page::default()).unwrap()[0]
        .candidate_id
        .unwrap();
    lib.screen(session, Decision::Selected, &[candidate])
        .await
        .unwrap();
    let timeline = lib.get("WOS:100").unwrap().timeline();
    assert_eq!(timeline.first_public, Some(EventDate::Month(2022, 10)));
    assert_eq!(timeline.publication_date, Some(EventDate::Month(2022, 10)));
    let dates = lib.get("WOS:100").unwrap().bibliography.dates;
    assert_eq!(dates.len(), 1);
    assert_eq!(
        dates[0].event.kind,
        crate::library::EventKind::PublishedOnline
    );
    assert_eq!(dates[0].event.label, "EA");
}

#[tokio::test]
async fn malformed_batch_counts_only_closed_rows_after_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, _wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = export(
        &lib,
        session,
        &client,
        &[
            "UT WOS:1\nTI First\nSN 0006-341X",
            "UT WOS:2\nTI Second\nSN 0006-341X\nER\nPT J\nUT WOS:3",
        ],
    )
    .await;
    let lib = Library::in_app_dir(tmp.path());
    let summary = lib.search(id).unwrap().summary;
    assert_eq!(summary.state, State::Failed);
    assert_eq!(
        summary.first_problem,
        Some(pages::Problem::WosExport(wos::records::Problem::Count))
    );
    assert_eq!(
        (summary.retrieved, summary.valid, summary.confirmed),
        (3, 0, 0)
    );
    assert!(
        lib.search_results(id, false, Page::default())
            .unwrap()
            .is_empty()
    );
    assert!(lib.candidates(session, Page::default()).unwrap().is_empty());
}

#[tokio::test]
async fn promotion_retains_the_preprint_and_ignores_an_unconfirmed_pubmed_owner() {
    use crate::library::{Admission, Metadata, Publication, PublicationType};
    let tmp = tempfile::tempdir().unwrap();
    let (client, _wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let Admission::Created(draft) = lib
        .admit(Publication {
            title: Some("Draft"),
            doi: Some("10.1234/draft"),
            published_dois: &["10.1234/formal"],
            metadata: Metadata {
                publication_type: Some(PublicationType::Preprint),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let Admission::Created(other) = lib
        .admit(Publication {
            title: Some("Other"),
            pmid: Some("777"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let id = export(
        &lib,
        session,
        &client,
        &["UT WOS:101\nTI Final\nSN 0006-341X\nDI 10.1234/formal\nPM 777"],
    )
    .await;
    let lib = Library::in_app_dir(tmp.path());
    assert_eq!(lib.search(id).unwrap().summary.matched_papers, 1);
    let saved = lib.get("WOS:101").unwrap();
    assert_eq!(saved.paper_id, draft.paper_id);
    assert_eq!(saved.title, "Final");
    assert_eq!(saved.preprints.len(), 1);
    assert_eq!(lib.get("10.1234/draft").unwrap(), saved);
    assert_eq!(lib.get("777").unwrap(), other);
}

#[tokio::test]
async fn wos_does_not_supplement_a_replacement_through_an_accession_bridge() {
    use crate::library::{Admission, Publication};
    let tmp = tempfile::tempdir().unwrap();
    let (client, _wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let admit = || {
        let Admission::Created(p) = lib
            .admit(Publication {
                title: Some("Article"),
                doi: Some("10.1234/d"),
                ..Default::default()
            })
            .unwrap()
        else {
            panic!()
        };
        p.paper_id
    };
    let old = admit();
    let id = export_during(
        &lib,
        session,
        &client,
        &[
            "UT WOS:007\nTI Earlier\nAB Not for replacement\nSN 0006-341X",
            "UT WOS:007\nDI 10.1234/d\nTI Bridge\nSN 0006-341X",
            "UT WOS:008\nTI Other\nSN 0006-341X",
        ],
        || {
            lib.delete(old, lib.delete_preview(old).unwrap().revision)
                .unwrap();
            assert_ne!(old, admit());
        },
    )
    .await;
    let rows = lib.search_results(id, false, Page::default()).unwrap();
    assert!(rows[..2].iter().all(|r| r.conflict.is_some()));
    assert!(lib.get("WOS:007").is_err());
    assert!(
        lib.get("10.1234/d")
            .unwrap()
            .bibliography
            .abstract_text
            .is_none()
    );
    assert_eq!(lib.search(id).unwrap().summary.confirmed, 1);
}
