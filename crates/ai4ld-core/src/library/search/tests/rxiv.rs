use super::*;
use crate::{
    library::{EventDate, LookupStatus},
    provider::rxiv::Server,
};
use serde_json::{Value, json};
const DOI: &str = "10.1101/2020.09.09.20191205";
fn revision(v: u32) -> Value {
    json!({"doi":DOI,"server":"medRxiv","version":v.to_string(),"date":format!("2020-09-{}",9+v),"title":format!("Title {v}"),"authors":"James, J.; Doe, A.","category":"infectious diseases","published":"10.1038/s41467-021-21444-5","abstract":if v==1 {Some("Early")}else{None}})
}
fn exact() -> Query {
    Query::RxivExact {
        server: Server::Medrxiv,
        doi: vec![DOI.into(), format!("doi:{DOI}")],
    }
}
fn details(rows: Vec<Value>) -> Value {
    json!({"messages":[{"status":"ok","category":"all"}],"collection":rows})
}
async fn search(lib: &Library, session: Uuid, query: Query, replies: Vec<(&str, Value)>) -> Search {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let id = Uuid::new_v4();
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            for (path, body) in replies {
                let (request, reply) = wire.recv().await.unwrap();
                assert_eq!(
                    request.url().as_str(),
                    format!("https://api.biorxiv.org/details/{path}")
                );
                reply
                    .send(Ok(response(200, body.to_string().as_bytes())))
                    .unwrap();
            }
        }
    );
    done.unwrap();
    lib.search(id).unwrap()
}
const PATH: &str = "medrxiv/10.1101/2020.09.09.20191205/na/json";
#[tokio::test(start_paused = true)]
async fn rxiv_exact_verifies_all_revisions_without_mixing_their_books() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let result = search(
        &lib,
        session,
        exact(),
        vec![(PATH, details(vec![revision(2), revision(1)]))],
    )
    .await;
    assert_eq!(result.groups[0].targets[0].status, LookupStatus::Matched);
    assert_eq!(result.groups[0].total, None);
    assert_eq!(
        (result.summary.valid, result.summary.distinct_candidates),
        (2, 1)
    );
    let rows = lib
        .search_results(result.summary.search_id, false, Page::default())
        .unwrap();
    lib.screen(
        session,
        Decision::Selected,
        &[rows[0].candidate_id.unwrap()],
    )
    .await
    .unwrap();
    let p = Library::in_app_dir(tmp.path()).get(DOI).unwrap();
    assert_eq!(p.title, "Title 2");
    let b = &p.bibliography;
    assert!(b.abstract_text.is_none());
    assert_eq!(b.authors.as_ref().unwrap().value, ["James, J.", "Doe, A."]);
    assert_eq!(p.preprints[0].revisions.len(), 2);
    assert_eq!(
        p.preprints[0].published_dois,
        [Identifier::Doi("10.1038/s41467-021-21444-5".into())]
    );
    assert_eq!(p.timeline().first_public, Some(EventDate::Day(2020, 9, 10)));
    assert_eq!(
        b.discovery[0].value.locations[0].url,
        format!("https://www.medrxiv.org/content/{DOI}v2")
    );
    assert_eq!(b.coverage[0].source.provider, "medrxiv");
    assert_eq!(
        lib.search_result(rows[1].result_id)
            .unwrap()
            .evidence
            .unwrap()
            .abstract_text
            .as_deref(),
        Some("Early")
    );
}
#[tokio::test(start_paused = true)]
async fn rxiv_disputed_declarations_never_assign_the_first_or_last_formal_target() {
    use crate::library::{Metadata, Publication, PublicationType};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let formal = "10.1038/s41467-021-21444-5";
    lib.admit(Publication {
        doi: Some(formal),
        title: Some("Article"),
        metadata: Metadata {
            publication_type: Some(PublicationType::Journal),
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    let before = lib.get(formal).unwrap();
    let mut other = revision(2);
    other["published"] = json!("10.1234/other");
    let result = search(
        &lib,
        session,
        exact(),
        vec![(PATH, details(vec![revision(1), other]))],
    )
    .await;
    assert_eq!(lib.get(formal).unwrap(), before);
    assert!(lib.get(DOI).is_err());
    assert_eq!(result.groups[0].targets[0].status, LookupStatus::Partial);
    let rows = lib
        .search_results(result.summary.search_id, false, Page::default())
        .unwrap();
    assert!(rows.iter().all(|r| r.conflict.is_some()));
    assert_eq!(
        lib.search_result(rows[1].result_id)
            .unwrap()
            .evidence
            .unwrap()
            .published_dois,
        ["10.1234/other"]
    );
    lib.screen(
        session,
        Decision::Selected,
        &[rows[0].candidate_id.unwrap()],
    )
    .await
    .unwrap();
    assert_eq!(lib.list().unwrap().len(), 1);
    assert_eq!(lib.get(formal).unwrap(), before);
}
#[tokio::test(start_paused = true)]
async fn rxiv_exact_distinguishes_absence_from_an_unverified_or_misdirected_response() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let empty = json!({"messages":[{"status":"no posts found"}],"collection":[]});
    let result = search(
        &lib,
        session,
        Query::RxivExact {
            server: Server::Medrxiv,
            doi: vec![DOI.into(), "10.1101/339747".into()],
        },
        vec![
            (PATH, details(vec![revision(1)])),
            ("medrxiv/10.1101/339747/na/json", empty),
        ],
    )
    .await;
    assert_eq!(result.groups[1].targets[0].status, LookupStatus::Empty);
    for (field, value) in [
        ("server", json!("bioRxiv")),
        ("server", Value::Null),
        ("doi", json!("10.1101/339747")),
        ("version", json!("0")),
        ("date", json!("2020-02-30")),
        ("published", json!(DOI)),
    ] {
        let mut wrong = revision(1);
        wrong[field] = value;
        let result = search(&lib, session, exact(), vec![(PATH, details(vec![wrong]))]).await;
        assert_eq!(result.groups[0].targets[0].status, LookupStatus::Failed);
    }
    for bad in [
        details(vec![]),
        details(vec![revision(1), revision(1)]),
        json!({"messages":[{"status":"ok","count":2}],"collection":[revision(1)]}),
        json!({"messages":[{"status":"error"}],"collection":[]}),
    ] {
        let result = search(&lib, session, exact(), vec![(PATH, bad)]).await;
        assert_eq!(result.groups[0].targets[0].status, LookupStatus::Failed);
    }
}
fn interval(limit: Option<u64>) -> Query {
    Query::RxivInterval(crate::provider::rxiv::Interval {
        server: Server::Medrxiv,
        from: "2020-09-10".into(),
        to: "2020-09-14".into(),
        category: Some("Infectious_Diseases".into()),
        limit,
    })
}
fn page(cursor: u64, rows: Vec<Value>) -> Value {
    json!({"messages":[{"status":"ok","interval":"2020-09-10:2020-09-14","category":"infectious diseases","cursor":cursor.to_string(),"count":rows.len(),"total":"5","count_new_papers":"1"}],"collection":rows})
}
const START: &str = "medrxiv/2020-09-10/2020-09-14/0/json?category=infectious_diseases";
const NEXT: &str = "medrxiv/2020-09-10/2020-09-14/2/json?category=infectious_diseases";
#[tokio::test(start_paused = true)]
async fn rxiv_interval_uses_real_cursor_and_limits_occurrences_before_filtering() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let mut wrong = revision(2);
    wrong["category"] = json!("cell biology");
    let result = search(
        &lib,
        session,
        interval(Some(3)),
        vec![
            (START, page(0, vec![revision(1), wrong])),
            (NEXT, page(2, vec![revision(3), revision(4), revision(5)])),
        ],
    )
    .await;
    assert_eq!(result.summary.state, State::Partial);
    assert_eq!(
        (
            result.summary.retrieved,
            result.summary.included,
            result.summary.valid
        ),
        (5, Some(3), 2)
    );
    assert!(result.summary.limited);
    assert_eq!(result.groups[0].total, Some(5));
    let rows = lib
        .search_results(result.summary.search_id, false, Page::default())
        .unwrap();
    assert_eq!(rows[1].problem, Some(pages::Problem::OutOfScope));
    assert_eq!(rows[2].title.as_deref(), Some("Title 3"));
    assert_eq!(rows[2].page, 1);
    assert!(
        lib.search_result(rows[2].result_id)
            .unwrap()
            .evidence
            .unwrap()
            .lookups
            .is_empty()
    );
}

#[tokio::test(start_paused = true)]
async fn rxiv_invalid_paging_or_no_progress_keeps_the_previous_page() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let first = page(0, vec![revision(1), revision(2)]);
    let mut bad_count = page(2, vec![revision(3)]);
    bad_count["messages"][0]["count"] = json!("5");
    let mut changed = page(2, vec![revision(3)]);
    changed["messages"][0]["total"] = json!("6");
    for bad in [
        bad_count,
        changed,
        first.clone(),
        page(2, vec![]),
        page(2, vec![revision(1), revision(2)]),
        json!({"messages":[{"status":"error"}],"collection":[]}),
    ] {
        let result = search(
            &lib,
            session,
            interval(None),
            vec![(START, first.clone()), (NEXT, bad)],
        )
        .await;
        assert_eq!(result.summary.state, State::Partial);
        assert_eq!(result.summary.valid, 2);
        assert_eq!(
            lib.search_results(result.summary.search_id, false, Page::default())
                .unwrap()
                .len(),
            2
        );
    }
}

#[tokio::test(start_paused = true)]
async fn rxiv_revised_first_posting_can_move_first_public_later() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let result = search(
        &lib,
        session,
        exact(),
        vec![(PATH, details(vec![revision(1)]))],
    )
    .await;
    let rows = lib
        .search_results(result.summary.search_id, false, Page::default())
        .unwrap();
    lib.screen(
        session,
        Decision::Selected,
        &[rows[0].candidate_id.unwrap()],
    )
    .await
    .unwrap();
    let mut corrected = revision(1);
    corrected["date"] = json!("2020-09-11");
    search(
        &lib,
        session,
        exact(),
        vec![(PATH, details(vec![revision(2), corrected]))],
    )
    .await;
    let timeline = lib.get(DOI).unwrap().timeline();
    assert_eq!(timeline.first_public, Some(EventDate::Day(2020, 9, 11)));
    assert_eq!(
        timeline.assessments[0].first_public,
        crate::library::DateUse::CorrectedBySource
    );
    search(
        &lib,
        session,
        exact(),
        vec![(PATH, details(vec![revision(1), revision(2)]))],
    )
    .await;
    let restored = lib.get(DOI).unwrap();
    assert_eq!(
        restored.timeline().first_public,
        Some(EventDate::Day(2020, 9, 10))
    );
    assert_eq!(
        restored.bibliography.dates.len(),
        timeline.assessments.len()
    );
}

#[tokio::test(start_paused = true)]
async fn rxiv_cross_page_competition_does_not_bind_a_known_article() {
    use crate::library::{Metadata, Publication, PublicationType};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let formal = "10.1038/s41467-021-21444-5";
    lib.admit(Publication {
        doi: Some(formal),
        title: Some("Article"),
        metadata: Metadata {
            publication_type: Some(PublicationType::Journal),
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    let before = lib.get(formal).unwrap();
    let mut other = revision(3);
    other["published"] = json!("10.1234/other");
    let result = search(
        &lib,
        session,
        interval(Some(3)),
        vec![
            (START, page(0, vec![revision(1), revision(2)])),
            (NEXT, page(2, vec![other])),
        ],
    )
    .await;
    assert_eq!(lib.get(formal).unwrap(), before);
    assert!(lib.get(DOI).is_err());
    assert_eq!(result.summary.state, State::Partial);
    assert_eq!(result.summary.confirmed, 0);
    let rows = lib
        .search_results(result.summary.search_id, false, Page::default())
        .unwrap();
    assert!(rows.iter().all(|r| r.conflict.is_some()));
    assert_eq!(rows[2].page, 1);
}

#[tokio::test(start_paused = true)]
async fn rxiv_publication_evidence_remains_attached_to_its_own_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let mut older = revision(1);
    older["published"] = json!("NA");
    older["category"] = json!("genetics");
    let result = search(
        &lib,
        session,
        exact(),
        vec![(PATH, details(vec![older, revision(2)]))],
    )
    .await;
    let rows = lib
        .search_results(result.summary.search_id, false, Page::default())
        .unwrap();
    lib.screen(
        session,
        Decision::Selected,
        &[rows[0].candidate_id.unwrap()],
    )
    .await
    .unwrap();
    let paper = lib.get(DOI).unwrap();
    let discovery = serde_json::to_value(&paper.bibliography.discovery).unwrap();
    assert_eq!(discovery[0]["value"]["rxiv"]["published"], "NA");
    assert_eq!(discovery[0]["value"]["rxiv"]["category"], "genetics");
    assert_eq!(
        discovery[1]["value"]["rxiv"]["published"],
        "10.1038/s41467-021-21444-5"
    );
    assert_eq!(discovery[1]["value"]["version"], "v2");
}

#[tokio::test(start_paused = true)]
async fn rxiv_conflict_with_an_existing_declaration_blocks_the_entire_revision_group() {
    use crate::library::{Metadata, Publication, PublicationType};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    lib.admit(Publication {
        doi: Some(DOI),
        title: Some("Previous"),
        published_dois: &["10.1234/other"],
        metadata: Metadata {
            publication_type: Some(PublicationType::Preprint),
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    let before = lib.get(DOI).unwrap();
    let mut first = revision(1);
    first["published"] = json!("NA");
    let result = search(
        &lib,
        session,
        exact(),
        vec![(PATH, details(vec![first, revision(2)]))],
    )
    .await;
    assert_eq!(lib.get(DOI).unwrap(), before);
    assert_eq!(result.summary.confirmed, 0);
}
