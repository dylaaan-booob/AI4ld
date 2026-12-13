use super::*;
use crate::library::{Admission, Publication};
use crate::provider::fixture::*;

const HIT:&[u8] = br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/a","type":"journal-article","title":["A"],"abstract":"Summary"}}"#;

fn seed(lib: &Library) -> Uuid {
    let Admission::Created(p) = lib
        .admit(Publication {
            doi: Some("doi:10.1234/A"),
            title: Some("A"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    p.paper_id
}

#[tokio::test]
async fn complete_queries_a_missing_doi_then_reuses_its_coverage() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let (client, _wire) = controlled(tmp.path());
    let (done, _) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[
            (200, HIT),
            (200, REVERSE_EMPTY),
            (200, REVERSE_EMPTY),
            (200, OA_EMPTY),
        ],
    )
    .await;
    assert_eq!(done.state, State::Completed);
    let read = lib.completion_status(done.completion_id).unwrap();
    assert_eq!(read.attempts[0].status, LookupStatus::Matched);
    let p = lib.get("10.1234/a").unwrap();
    assert_eq!(
        p.bibliography.abstract_text.as_ref().unwrap().value,
        "Summary"
    );
    assert_eq!(
        p.bibliography.coverage[0].lookup.status,
        LookupStatus::Matched
    );
    let next = lib
        .execute_completion(paper, Mode::Complete, &client, Wait::default())
        .await
        .unwrap();
    assert_eq!(next.state, State::Completed);
    assert!(next.attempts.is_empty());
}

#[tokio::test]
async fn only_verified_empty_satisfies_a_gap_and_failed_refresh_preserves_it() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    for (body, mode, state) in [
        (&b"unknown"[..], Mode::Complete, State::Failed),
        (
            &b"Resource not found."[..],
            Mode::Complete,
            State::Completed,
        ),
        (
            &b"proxy"[..],
            Mode::Refresh(Refresh {
                doi: vec!["DOI:10.1234/A".into()],
                ..Default::default()
            }),
            State::Failed,
        ),
    ] {
        let mut replies = vec![(404, body)];
        if matches!(mode, Mode::Complete) {
            replies.push(if state == State::Completed {
                (200, OA_EMPTY)
            } else {
                (403, b"")
            });
        }
        let (summary, requests) = probe(&lib, paper, mode, &replies).await;
        assert_eq!(requests[0].path(), "/works/10.1234%2Fa");
        assert_eq!(summary.state, state);
        let p = lib.get("10.1234/a").unwrap();
        if body == b"unknown" {
            assert!(p.bibliography.coverage.is_empty());
        } else {
            assert_eq!(
                p.bibliography.coverage[0].lookup.status,
                LookupStatus::Empty
            );
            assert_eq!(p.direct_identifiers.len(), 1);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn cancelling_exact_search_keeps_the_shared_refresh_and_only_its_coverage() {
    use crate::library::search::Query;
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let (client, mut wire) = controlled(tmp.path());
    let query = Query::CrossrefExact {
        doi: vec!["10.1234/A".into()],
    };
    let mode = Mode::Refresh(Refresh {
        doi: vec!["10.1234/a".into()],
        ..Default::default()
    });
    let wait = Wait::default();
    let cancel = wait.cancel.clone();
    let search = lib.execute_search(session, id, query, &client, wait);
    let refresh = lib.execute_completion(paper, mode, &client, Wait::default());
    tokio::pin!(search, refresh);
    let (request, reply) = tokio::select! {
        biased;
        result = &mut search => panic!("early search: {result:?}"),
        result = &mut refresh => panic!("early refresh: {result:?}"),
        event = wire.recv() => event.unwrap(),
    };
    assert_eq!(
        request.url().as_str(),
        "https://api.crossref.org/works/10.1234%2Fa"
    );
    cancel.cancel();
    assert_eq!(search.await.unwrap().state, State::Cancelled);
    tokio::task::yield_now().await;
    reply
        .send(Ok(response(404, b"Resource not found.")))
        .unwrap();
    let done = tokio::select! {
        result = refresh => result.unwrap(),
        event = wire.recv() => panic!("unexpected request: {:?}", event.unwrap().0.url()),
    };
    assert_eq!(done.state, State::Completed);
    let reopened = Library::in_app_dir(tmp.path());
    assert_eq!(
        reopened.search(id).unwrap().groups[0].targets[0].status,
        LookupStatus::Cancelled
    );
    let check = reopened.completion_status(done.completion_id).unwrap();
    assert_eq!(check.attempts.len(), 1);
    assert_eq!(check.attempts[0].status, LookupStatus::Empty);
    let p = reopened.get("10.1234/a").unwrap();
    assert_eq!(p.paper_id, paper);
    assert_eq!(p.bibliography.coverage.len(), 1);
    let proof = &p.bibliography.coverage[0];
    assert_eq!(proof.source.provider, "crossref");
    assert_eq!(
        proof.lookup.target,
        LookupTarget::Direct(Identifier::Doi("10.1234/a".into()))
    );
    assert_eq!(proof.lookup.status, LookupStatus::Empty);
}

#[tokio::test]
async fn deleting_and_readmitting_the_same_doi_does_not_redirect_an_inflight_query() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let (client, mut wire) = controlled(tmp.path());
    let (done, new) = tokio::join!(
        lib.execute_completion(paper, Mode::Complete, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            lib.delete(paper, lib.delete_preview(paper).unwrap().revision)
                .unwrap();
            let new = seed(&lib);
            reply.send(Ok(response(200, HIT))).unwrap();
            new
        }
    );
    let done = done.unwrap();
    assert_eq!(done.state, State::Failed);
    assert_eq!(done.attempts[0].status, LookupStatus::Failed);
    let p = lib.get("10.1234/a").unwrap();
    assert_eq!(p.paper_id, new);
    assert!(p.bibliography.coverage.is_empty());
    assert!(p.bibliography.abstract_text.is_none());
}

use crate::library::{Metadata, PublicationType};
fn draft() -> Publication<'static> {
    Publication {
        doi: Some("10.1234/a"),
        title: Some("Draft"),
        published_dois: &["10.1234/b"],
        metadata: Metadata {
            publication_type: Some(PublicationType::Preprint),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[tokio::test]
async fn incompatible_returned_version_is_reported_without_coverage() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let Admission::Created(p) = lib.admit(draft()).unwrap() else {
        panic!()
    };
    let (done, _) = probe(
        &lib,
        p.paper_id,
        Mode::Complete,
        &[(200, HIT), (403, b""), (403, b"")],
    )
    .await;
    assert_eq!(done.state, State::Failed);
    assert!(done.attempts[0].problem.is_some());
    assert_eq!(p, lib.get("10.1234/a").unwrap());
}

#[tokio::test]
async fn promotion_during_the_request_adds_a_target_and_keeps_the_draft_and_note() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let Admission::Created(p) = lib.admit(draft()).unwrap() else {
        panic!()
    };
    let (client, mut wire) = controlled(tmp.path());
    let wait = Wait::default();
    let (done, ()) = tokio::join!(
        lib.execute_completion(p.paper_id, Mode::Complete, &client, wait.clone()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            let final_record = Publication {
                title: Some("Final"),
                doi: Some("10.1234/b"),
                metadata: Metadata {
                    publication_type: Some(PublicationType::Journal),
                    ..Default::default()
                },
                ..Default::default()
            };
            assert!(matches!(
                lib.admit(final_record).unwrap(),
                Admission::Promoted { .. }
            ));
            lib.save_note(p.paper_id, &lib.read_note(p.paper_id).unwrap(), "mine")
                .unwrap();
            reply.send(Ok(response(200,br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/a","type":"posted-content","subtype":"preprint","abstract":"Draft summary"}}"#))).unwrap();
            let (req, _) = wire.recv().await.unwrap();
            assert!(req.url().path().ends_with("10.1234%2Fb"));
            wait.cancel.cancel();
        }
    );
    let done = done.unwrap();
    let now = lib.get("10.1234/b").unwrap();
    assert_eq!(lib.read_note(p.paper_id).unwrap().markdown, "mine");
    assert!(now.bibliography.coverage.is_empty());
    assert!(now.bibliography.abstract_text.is_none());
    assert_eq!(
        now.preprints[0]
            .bibliography
            .abstract_text
            .as_ref()
            .unwrap()
            .value,
        "Draft summary"
    );
    assert_eq!(done.attempts.len(), 2);
    assert_eq!(done.attempts[1].status, LookupStatus::Cancelled);
    assert_eq!(done.state, State::Cancelled);
}

#[tokio::test]
async fn exhausted_budget_does_not_report_remaining_targets_as_attempted() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let Admission::Created(p) = lib.admit(draft()).unwrap() else {
        panic!()
    };
    lib.admit(Publication {
        title: Some("Final"),
        doi: Some("10.1234/b"),
        metadata: Metadata {
            publication_type: Some(PublicationType::Journal),
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    let (client, _) = controlled(tmp.path());
    let done = lib
        .execute_completion(
            p.paper_id,
            Mode::Complete,
            &client,
            Wait {
                deadline: Some(tokio::time::Instant::now()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(done.state, State::Failed);
    assert_eq!(done.attempts.len(), 1);
    assert!(matches!(
        done.attempts[0].problem,
        Some(Problem::Provider(crossref::Problem::Transport(
            crate::provider::Failure::BudgetExhausted
        )))
    ));
}

#[tokio::test]
async fn automatic_handoff_is_recorded_with_admission_and_only_includes_new_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let (admitted, first) = lib.admit_with_completion(draft()).unwrap();
    let Admission::Created(paper) = admitted else {
        panic!()
    };
    let first = first.unwrap();
    assert_eq!(
        lib.completion_status(first.completion_id).unwrap().delivery,
        Delivery::Recorded
    );
    drop(first);
    let history = lib
        .completion_history(paper.paper_id, crate::library::search::Page::default())
        .unwrap();
    assert_eq!(history[0].delivery, Delivery::Unconfirmed);
    assert!(lib.admit_with_completion(draft()).unwrap().1.is_none());
    let (_, pending) = lib
        .admit_with_completion(Publication {
            title: Some("Final"),
            doi: Some("10.1234/b"),
            metadata: Metadata {
                publication_type: Some(PublicationType::Journal),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    let pending = pending.unwrap();
    let status = lib.completion_status(pending.completion_id).unwrap();
    assert_eq!(status.paper_id, paper.paper_id);
    assert_eq!(
        status.current.unwrap().key,
        LookupTarget::Direct(Identifier::Doi("10.1234/b".into()))
    );
}

const WORK: &[u8] = br#"{"meta":{"count":1},"results":[{"id":"https://openalex.org/W42","title":"A","doi":"https://doi.org/10.1234/A","authorships":[],"locations_count":1,"locations":[{"id":"doi:10.1234/a","doi":"10.1234/a"}],"primary_location":{"id":"doi:10.1234/a"},"related_works":["W99"],"referenced_works":["W100"]}]}"#;
pub(in crate::library) const OA_EMPTY: &[u8] = br#"{"meta":{"count":0},"results":[]}"#;

pub(in crate::library) async fn probe(
    lib: &Library,
    paper: Uuid,
    mode: Mode,
    responses: &[(u16, &[u8])],
) -> (Summary, Vec<reqwest::Url>) {
    let (client, mut wire) = controlled(lib.path.parent().unwrap());
    let mut requests = vec![];
    let task = lib.execute_completion(paper, mode, &client, Wait::default());
    tokio::pin!(task);
    loop {
        tokio::select! {
            done=&mut task => {
                let done = done.unwrap();
                assert_eq!(requests.len(), responses.len(), "missing request after {requests:?}: {done:?}");
                return (done,requests);
            },
            event=wire.recv() => {
                let (request, reply)=event.unwrap();
                requests.push(request.url().clone());
                let (status,body)=responses.get(requests.len()-1).unwrap_or_else(|| panic!("unexpected requests {requests:?}"));
                reply.send(Ok(response(*status,body))).unwrap();
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn direct_doi_response_covers_the_work_without_following_citations() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let (done, requests) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[(404, b"Resource not found."), (200, WORK)],
    )
    .await;
    assert_eq!(done.state, State::Completed);
    assert_eq!(requests.len(), 2);
    assert!(
        requests[1]
            .query_pairs()
            .any(|(k, v)| k == "filter" && v == "doi:10.1234/a")
    );
    let p = lib.get("10.1234/a").unwrap();
    assert_eq!(p.bibliography.coverage.len(), 3);
    assert!(
        p.bibliography
            .coverage
            .iter()
            .any(|c| c.lookup.target == LookupTarget::OpenAlex("W42".into()))
    );
    assert!(
        probe(&lib, paper, Mode::Complete, &[])
            .await
            .0
            .attempts
            .is_empty()
    );
}

#[tokio::test(start_paused = true)]
async fn incomplete_work_is_checked_by_id_and_cannot_move_metadata_between_publications() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let list=br#"{"meta":{"count":1},"results":[{"id":"W42","doi":"10.1234/a","title":"A","is_authors_truncated":true}]}"#;
    let other=br#"{"id":"W42","doi":"10.1234/other","title":"B","authorships":[],"locations_count":1,"locations":[{"id":"doi:10.1234/other"}],"primary_location":{"id":"doi:10.1234/other"},"abstract_inverted_index":{"Other":[0]}}"#;
    let (done, requests) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[(404, b"Resource not found."), (200, list), (200, other)],
    )
    .await;
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[2].path(), "/works/W42");
    assert_eq!(done.attempts[1].status, LookupStatus::Partial);
    assert_eq!(done.attempts[2].status, LookupStatus::Failed);
    assert_eq!(lib.get("10.1234/a").unwrap().bibliography.coverage.len(), 1);
    let single=br#"{"id":"W42","doi":"10.1234/a","title":"A","authorships":[],"locations_count":1,"locations":[{"id":"doi:10.1234/a"}],"primary_location":{"id":"doi:10.1234/a"},"abstract_inverted_index":{"OK":[0]}}"#;
    let (done, _) = probe(&lib, paper, Mode::Complete, &[(200, list), (200, single)]).await;
    assert_eq!(done.attempts[1].status, LookupStatus::Matched);
    let p = lib.get("10.1234/a").unwrap();
    assert_eq!(p.bibliography.abstract_text.as_ref().unwrap().value, "OK");
    assert_eq!(p.bibliography.coverage.len(), 2);
}
const FINAL: &[u8] = br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/b","type":"journal-article","title":["Final"],"relation":{"has-preprint":[{"id-type":"doi","id":"10.1234/a"},{"id-type":"doi","id":"10.1234/c"}]}}}"#;
const DRAFT: &[u8] = br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/a","type":"posted-content","subtype":"preprint","abstract":"First","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/b"}],"is-version-of":[{"id-type":"doi","id":"10.1234/v"}]}}}"#;
#[tokio::test(start_paused = true)]
async fn declarations_promote_then_add_another_draft_without_platform_or_reference_expansion() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    lib.save_note(paper, &lib.read_note(paper).unwrap(), "Note")
        .unwrap();
    let second=br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/c","title":["Second"],"type":"posted-content","subtype":"preprint","abstract":"Second"}}"#;
    let (done, _) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[
            (200, DRAFT),
            (200, FINAL),
            (200, second),
            (404, b"Resource not found."),
            (200, OA_EMPTY),
            (200, OA_EMPTY),
            (200, OA_EMPTY),
            (200, PUBMED_EMPTY),
        ],
    )
    .await;
    assert_eq!(done.state, State::Completed, "{done:?}");
    let p = lib.get("10.1234/b").unwrap();
    assert_eq!(p.title, "Final");
    assert_eq!(p.paper_id, paper);
    assert_eq!(p.preprints.len(), 2);
    assert_eq!(lib.read_note(paper).unwrap().markdown, "Note");
    assert_eq!(
        p.preprints[0]
            .bibliography
            .abstract_text
            .as_ref()
            .unwrap()
            .value,
        "First"
    );
    assert_eq!(
        p.preprints[1]
            .bibliography
            .abstract_text
            .as_ref()
            .unwrap()
            .value,
        "Second"
    );
    assert!(p.bibliography.abstract_text.is_none());
    assert!(
        probe(&lib, paper, Mode::Complete, &[])
            .await
            .0
            .attempts
            .is_empty()
    );
}

#[tokio::test(start_paused = true)]
async fn verified_absence_of_a_declared_target_covers_the_probe_without_binding_the_doi() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let (done, requests) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[
            (200, DRAFT),
            (404, b"Resource not found."),
            (404, b"Resource not found."),
            (200, OA_EMPTY),
        ],
    )
    .await;
    assert_eq!(done.state, State::Completed);
    let p = lib.get("10.1234/a").unwrap();
    assert!(requests[2].path().ends_with("10.1234%2Fv"));
    assert_eq!(p.preprints[0].bibliography.coverage.len(), 4);
    for key in ["10.1234/b", "10.1234/v"] {
        assert!(lib.lookup(key).unwrap().is_none());
        assert!(
            p.preprints[0]
                .bibliography
                .coverage
                .iter()
                .any(
                    |c| c.lookup.target == LookupTarget::Direct(Identifier::Doi(key.into()))
                        && c.source.provider == "crossref"
                        && c.lookup.status == LookupStatus::Empty
                )
        );
    }
    assert!(
        probe(&lib, paper, Mode::Complete, &[])
            .await
            .0
            .attempts
            .is_empty()
    );
}

const REVERSE_EMPTY: &[u8] =
    br#"{"status":"ok","message-type":"work-list","message":{"total-results":0,"items":[]}}"#;
const FIRST_PAGE:&[u8]=br#"{"status":"ok","message-type":"work-list","message":{"total-results":2,"next-cursor":"cursor+/=","items":[{"DOI":"10.1234/d","title":["Draft D"],"type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/A"}]}}]}}"#;
#[tokio::test(start_paused = true)]
async fn formal_reverse_checks_every_page_and_keeps_coverage_on_the_query_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let second=br#"{"status":"ok","message-type":"work-list","message":{"total-results":2,"items":[{"DOI":"10.1234/e","title":["Draft E"],"type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/a"}]}}]}}"#;
    let miss = (404, b"Resource not found." as &[u8]);
    let (done, requests) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[
            (200, HIT),
            (200, FIRST_PAGE),
            (200, second),
            (200, REVERSE_EMPTY),
            miss,
            miss,
            (200, OA_EMPTY),
            (200, OA_EMPTY),
            (200, OA_EMPTY),
        ],
    )
    .await;
    assert_eq!(done.state, State::Completed, "{done:?}");
    assert!(requests[1].query_pairs().any(
        |(k, v)| k == "filter" && v == "relation.type:is-preprint-of,relation.object:10.1234/A"
    ));
    assert!(
        requests[2]
            .query_pairs()
            .any(|(k, v)| k == "cursor" && v == "cursor+/=")
    );
    let p = lib.get("10.1234/e").unwrap();
    assert_eq!(p.paper_id, paper);
    assert_eq!(p.preprints.len(), 2);
    assert!(
        p.bibliography
            .coverage
            .iter()
            .any(|c| c.lookup.purpose == "reverse" && c.lookup.status == LookupStatus::Matched)
    );
    for d in p.preprints {
        assert_eq!(d.bibliography.coverage.len(), 2);
        assert!(
            d.bibliography
                .coverage
                .iter()
                .all(|c| c.lookup.status == LookupStatus::Empty && c.lookup.purpose == "exact")
        );
    }
}

#[tokio::test(start_paused = true)]
async fn refresh_checks_each_requested_capability_once_even_across_a_promotion() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let second=br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/b","type":"journal-article","title":["Final"]}}"#;
    let (done, _) = probe(
        &lib,
        paper,
        Mode::Refresh(Refresh::default()),
        &[
            (200, DRAFT),
            (200, second),
            (200, REVERSE_EMPTY),
            (200, REVERSE_EMPTY),
            (404, b"Resource not found."),
            (200, WORK),
            (200, OA_EMPTY),
            (200, PUBMED_EMPTY),
        ],
    )
    .await;
    assert_eq!(done.state, State::Completed, "{done:?}");
    assert_eq!(done.attempts.len(), 7);
    let (again, _) = probe(
        &lib,
        paper,
        Mode::Refresh(Refresh {
            reverse: vec!["10.1234/b".into()],
            ..Default::default()
        }),
        &[(403, b""), (403, b"")],
    )
    .await;
    assert_eq!(again.state, State::Failed);
    let p = lib.get("10.1234/b").unwrap();
    assert!(
        p.bibliography
            .coverage
            .iter()
            .any(|c| c.lookup.purpose == "reverse" && c.lookup.status == LookupStatus::Empty)
    );
}

#[tokio::test(start_paused = true)]
async fn reverse_rejects_split_edges_self_links_wrong_types_competition_and_multiple_owners() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let Admission::Created(independent) = lib
        .admit(Publication {
            doi: Some("10.1234/z"),
            title: Some("Independent"),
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
    let invalid=br#"{"status":"ok","message-type":"work-list","message":{"total-results":6,"items":[
    {"DOI":"10.1234/split","type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/b"}],"is-version-of":[{"id-type":"doi","id":"10.1234/a"}]}},
    {"DOI":"10.1234/a","type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/a"}]}},
    {"DOI":"10.1234/wrong","type":"journal-article","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/a"}]}},
    {"DOI":"10.1234/target","type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/b"}]}},
    {"DOI":"10.1234/multi","type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/a"},{"id-type":"doi","id":"10.1234/b"}]}},
    {"DOI":"10.1234/z","type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/a"}]}}
    ]}}"#;
    let (done, _) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[
            (200, HIT),
            (200, invalid),
            (200, REVERSE_EMPTY),
            (200, OA_EMPTY),
        ],
    )
    .await;
    let p = lib.get("10.1234/a").unwrap();
    assert_eq!(done.state, State::Partial);
    assert!(p.preprints.is_empty());
    assert!(
        !p.bibliography
            .coverage
            .iter()
            .any(|c| c.lookup.purpose == "reverse")
    );
    assert_eq!(lib.get("10.1234/z").unwrap(), independent);
    let report = serde_json::to_value(&done.attempts[1]).unwrap().to_string();
    assert!(
        report.contains("competing_publication")
            && report.contains("multiple_owners")
            && report.contains("10.1234/b"),
        "{report}"
    );
    let (done, _) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[(200, REVERSE_EMPTY), (200, REVERSE_EMPTY)],
    )
    .await;
    assert_eq!(done.state, State::Completed);
    assert_eq!(done.attempts.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn location_only_does_not_copy_work_fields_or_expand_the_other_publication() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let list=br#"{"meta":{"count":1},"results":[{"id":"W88","doi":"10.1234/formal","title":"Formal","type":"article",
    "abstract_inverted_index":{"Formal":[0]},"authorships":[{"author":{"display_name":"Someone"}}],"cited_by_count":45,
    "locations_count":2,"locations":[{"id":"doi:10.1234/formal","doi":"10.1234/formal"},{"id":"doi:10.1234/a","doi":"10.1234/a","version":"submittedVersion","pdf_url":"https://example.org/draft.pdf"}],"primary_location":{"id":"doi:10.1234/formal"}}]}"#;
    let (done, _) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[(404, b"Resource not found."), (200, list)],
    )
    .await;
    assert_eq!(done.attempts[1].status, LookupStatus::Partial);
    let b = lib.get("10.1234/a").unwrap().bibliography;
    assert!(b.authors.is_none() && b.abstract_text.is_none() && b.citation_counts.is_empty());
    assert_eq!(
        b.discovery[0].value.locations[0].target,
        Some(Identifier::Doi("10.1234/a".into()))
    );
    assert_eq!(b.coverage.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_repeated_reverse_row_cannot_win_by_arriving_before_a_competing_declaration() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let repeated=br#"{"status":"ok","message-type":"work-list","message":{"total-results":2,"items":[{"DOI":"10.1234/d","type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/a"},{"id-type":"doi","id":"10.1234/b"}]}}]}}"#;
    let (done, _) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[
            (200, HIT),
            (200, FIRST_PAGE),
            (200, repeated),
            (200, REVERSE_EMPTY),
            (200, OA_EMPTY),
        ],
    )
    .await;
    assert_eq!(done.attempts[1].status, LookupStatus::Partial);
    assert!(lib.get("10.1234/a").unwrap().preprints.is_empty());
}

#[tokio::test(start_paused = true)]
async fn declared_final_doi_confirmed_while_refreshing_still_updates_that_record_only() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let Admission::Created(p) = lib.admit(draft()).unwrap() else {
        panic!()
    };
    let (client, mut wire) = controlled(tmp.path());
    let mode = Mode::Refresh(Refresh {
        doi: vec!["10.1234/b".into()],
        ..Default::default()
    });
    let (done, ()) = tokio::join!(
        lib.execute_completion(p.paper_id, mode, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            let article = Publication {
                doi: Some("10.1234/b"),
                title: Some("Article"),
                metadata: Metadata {
                    publication_type: Some(PublicationType::Journal),
                    ..Default::default()
                },
                ..Default::default()
            };
            assert!(matches!(
                lib.admit(article).unwrap(),
                Admission::Promoted { .. }
            ));
            reply.send(Ok(response(200,br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/b","type":"journal-article","abstract":"Published abstract"}}"#))).unwrap();
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200, OA_EMPTY))).unwrap();
        }
    );
    assert_eq!(done.unwrap().state, State::Completed);
    let current = lib.get("10.1234/a").unwrap();
    assert_eq!(
        current.bibliography.abstract_text.as_ref().unwrap().value,
        "Published abstract"
    );
    assert!(current.preprints[0].bibliography.abstract_text.is_none());
}

#[tokio::test(start_paused = true)]
async fn interrupted_reverse_refresh_keeps_reliable_coverage_and_a_verifiable_first_page() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let (done, _) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[
            (200, HIT),
            (200, REVERSE_EMPTY),
            (200, REVERSE_EMPTY),
            (200, OA_EMPTY),
        ],
    )
    .await;
    assert_eq!(done.state, State::Completed);
    let old = lib.get("10.1234/a").unwrap().bibliography.coverage;
    let mode = Mode::Refresh(Refresh {
        reverse: vec!["10.1234/a".into()],
        ..Default::default()
    });
    let (done, requests) = probe(
        &lib,
        paper,
        mode,
        &[
            (200, FIRST_PAGE),
            (503, b"busy"),
            (503, b"busy"),
            (503, b"busy"),
            (200, REVERSE_EMPTY),
            (403, b""),
            (403, b""),
        ],
    )
    .await;
    assert_eq!(requests.len(), 7);
    assert_eq!(done.attempts[0].status, LookupStatus::Partial);
    assert_eq!(done.state, State::Partial);
    let current = lib.get("10.1234/a").unwrap();
    assert_eq!(current.bibliography.coverage, old);
    assert_eq!(current.preprints.len(), 1);
    assert!(current.preprints[0].bibliography.coverage.is_empty());
}

#[tokio::test(start_paused = true)]
async fn selected_refresh_follows_new_targets_but_leaves_unrelated_old_gaps_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let mode = Mode::Refresh(Refresh {
        doi: vec!["10.1234/a".into()],
        ..Default::default()
    });
    let (done, requests) = probe(
        &lib,
        paper,
        mode,
        &[(200, HIT), (200, REVERSE_EMPTY), (200, REVERSE_EMPTY)],
    )
    .await;
    assert_eq!(done.state, State::Completed);
    assert_eq!(requests.len(), 3);
    assert_eq!(done.attempts[1].target.purpose, "reverse");
    let (next, _) = probe(&lib, paper, Mode::Complete, &[(200, OA_EMPTY)]).await;
    assert_eq!(next.attempts.len(), 1);
    assert_eq!(next.attempts[0].target.provider, "openalex");
}

#[tokio::test(start_paused = true)]
async fn a_native_preprint_identity_is_not_a_crossref_doi_target() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let article=br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/a","type":"journal-article","title":["A"],"relation":{"has-preprint":[{"id-type":"doi","id":"10.48550/arXiv.2301.01001"}]}}}"#;
    let (done, _) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[
            (200, article),
            (200, REVERSE_EMPTY),
            (200, REVERSE_EMPTY),
            (200, OA_EMPTY),
            (200, PUBMED_EMPTY),
            (200, arxiv::EMPTY),
        ],
    )
    .await;
    assert_eq!(done.state, State::Completed);
    assert_eq!(done.attempts.last().unwrap().target.provider, "arxiv");
    assert_eq!(
        lib.get("10.1234/a").unwrap().bibliography.has_preprints[0].value,
        Identifier::Arxiv("2301.01001".into())
    );
    let doi = "10.48550/arxiv.2301.01001";
    assert_eq!(
        lib.get("10.1234/a").unwrap().bibliography.relations[0]
            .value
            .target,
        doi
    );
    assert!(lib.lookup(doi).unwrap().is_none());
    lib.admit(Publication {
        title: Some("Draft"),
        doi: Some(doi),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(lib.get("arxiv:2301.01001").unwrap().paper_id, paper);
    assert_eq!(lib.get(doi).unwrap().paper_id, paper);
    let (next, _) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[(200, OA_EMPTY), (200, arxiv::EMPTY)],
    )
    .await;
    assert_eq!(next.attempts.len(), 2);
    assert_eq!(next.attempts[1].target.provider, "arxiv");
    assert_eq!(next.attempts[0].target.provider, "openalex");
    assert_eq!(
        next.attempts[0].target.key,
        LookupTarget::Direct(Identifier::Doi(doi.into()))
    );
}

#[tokio::test(start_paused = true)]
async fn local_completion_failure_retains_the_prior_attempt_and_the_failed_target() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let (client, mut wire) = controlled(tmp.path());
    let (done, ()) = tokio::join!(
        lib.execute_completion(paper, Mode::Complete, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply
                .send(Ok(response(404, b"Resource not found.")))
                .unwrap();
            let (_, reply) = wire.recv().await.unwrap();
            Connection::open(&lib.path)
                .unwrap()
                .execute_batch(
                    "CREATE TRIGGER reject_revision BEFORE UPDATE ON papers
                 BEGIN SELECT RAISE(ABORT,'rejected revision'); END;",
                )
                .unwrap();
            reply.send(Ok(response(200, OA_EMPTY))).unwrap();
        }
    );
    assert!(done.is_err());
    let status = Library::in_app_dir(tmp.path())
        .completion_history(paper, Default::default())
        .unwrap()
        .remove(0);
    assert_eq!(status.state, State::Partial);
    assert_eq!(status.attempts.len(), 1);
    assert_eq!(status.attempts[0].target.provider, "crossref");
    assert_eq!(status.current.unwrap().provider, "openalex");
    assert!(
        serde_json::to_value(status.execution_problem).unwrap()["local_failure"]
            .as_str()
            .unwrap()
            .contains("rejected revision")
    );
    assert!(status.finished_at_ms.is_some());
}

#[tokio::test(start_paused = true)]
async fn reverse_spelling_variants_share_one_verified_target() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let Admission::Created(p) = lib
        .admit(Publication {
            title: Some("Article"),
            doi: Some("https://doi.org/10.1364/oe.572415"),
            metadata: Metadata {
                publication_type: Some(PublicationType::Journal),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let upper=br#"{"status":"ok","message-type":"work-list","message":{"total-results":2,"items":[
      {"DOI":"10.1234/p1","type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1364/OE.572415"}]}},
      {"DOI":"10.1234/p2","type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1364/oe.572415"}]}}
    ]}}"#;
    let refresh = || {
        Mode::Refresh(Refresh {
            reverse: vec!["10.1364/oe.572415".into()],
            ..Default::default()
        })
    };
    let miss = (404, b"Resource not found." as &[u8]);
    let (done, requests) = probe(
        &lib,
        p.paper_id,
        refresh(),
        &[
            (200, REVERSE_EMPTY),
            (200, upper),
            miss,
            miss,
            (200, OA_EMPTY),
            (200, OA_EMPTY),
        ],
    )
    .await;
    assert_eq!(done.attempts[0].status, LookupStatus::Matched);
    assert_eq!(requests.len(), 6);
    assert_eq!(lib.get("10.1364/OE.572415").unwrap().preprints.len(), 2);
    let (done, requests) = probe(&lib, p.paper_id, refresh(), &[(200, upper), (200, upper)]).await;
    assert_eq!(requests.len(), 2);
    assert_eq!(done.state, State::Completed);
    assert_eq!(done.attempts.len(), 1);
    let old = lib.get("10.1364/oe.572415").unwrap().bibliography.coverage;
    let (done, _) = probe(
        &lib,
        p.paper_id,
        refresh(),
        &[(200, REVERSE_EMPTY), (403, b"")],
    )
    .await;
    assert_eq!(done.attempts[0].status, LookupStatus::Partial);
    assert!(done.attempts[0].problem.is_some());
    assert_eq!(
        lib.get("10.1364/oe.572415").unwrap().bibliography.coverage,
        old
    );
}

#[tokio::test(start_paused = true)]
async fn reverse_competing_targets_across_spellings_cannot_bind_the_draft() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let good=br#"{"status":"ok","message-type":"work-list","message":{"total-results":1,"items":[{"DOI":"10.1234/d","type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/A"}]}}]}}"#;
    let wrong=br#"{"status":"ok","message-type":"work-list","message":{"total-results":1,"items":[{"DOI":"10.1234/d","type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/b"}],"is-version-of":[{"id-type":"doi","id":"10.1234/a"}]}}]}}"#;
    let (done, _) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[(200, HIT), (200, good), (200, wrong), (200, OA_EMPTY)],
    )
    .await;
    assert_eq!(done.attempts[1].status, LookupStatus::Partial);
    assert!(lib.get("10.1234/a").unwrap().preprints.is_empty());
}

#[tokio::test(start_paused = true)]
async fn reverse_reuses_mixed_case_refresh_selectors_once_even_if_exact_returns_lowercase() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let Admission::Created(p) = lib
        .admit(Publication {
            title: Some("Article"),
            doi: Some("10.1234/ab"),
            metadata: Metadata {
                publication_type: Some(PublicationType::Journal),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let exact=br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/ab","type":"journal-article","title":["Article"]}}"#;
    let mode = Mode::Refresh(Refresh {
        doi: vec!["10.1234/Ab".into()],
        reverse: vec!["10.1234/ab".into()],
        ..Default::default()
    });
    let (done, requests) = probe(
        &lib,
        p.paper_id,
        mode,
        &[
            (200, exact),
            (200, REVERSE_EMPTY),
            (200, REVERSE_EMPTY),
            (200, REVERSE_EMPTY),
        ],
    )
    .await;
    assert_eq!(done.attempts.len(), 2);
    let filters: Vec<_> = requests
        .iter()
        .flat_map(|r| r.query_pairs())
        .filter(|(k, _)| k == "filter")
        .map(|(_, v)| v.split("relation.object:").last().unwrap().to_owned())
        .collect();
    assert_eq!(filters, ["10.1234/ab", "10.1234/Ab", "10.1234/AB"]);
    assert!(
        lib.get("10.1234/ab")
            .unwrap()
            .bibliography
            .doi_spellings
            .contains(&"10.1234/Ab".to_string())
    );
}

#[tokio::test(start_paused = true)]
async fn reverse_keeps_verified_drafts_after_another_spelling_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let good=br#"{"status":"ok","message-type":"work-list","message":{"total-results":1,"items":[{"DOI":"10.1234/d","type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/A"}]}}]}}"#;
    let (done, _) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[
            (200, HIT),
            (403, b""),
            (200, good),
            (404, b"Resource not found."),
            (200, OA_EMPTY),
            (200, OA_EMPTY),
        ],
    )
    .await;
    assert_eq!(done.state, State::Partial);
    assert_eq!(done.attempts[1].status, LookupStatus::Partial);
    assert!(done.attempts[1].problem.is_some());
    let saved = lib.get("10.1234/d").unwrap();
    assert_eq!(saved.paper_id, paper);
    assert!(
        !saved
            .bibliography
            .coverage
            .iter()
            .any(|c| c.lookup.purpose == "reverse")
    );
}

const PUBMED_XML: &[u8] = include_bytes!("../../provider/samples/pubmed.xml");
const PUBMED_IDS: &[u8] = br#"{"esearchresult":{"count":"1","retstart":"0","idlist":["123"]}}"#;
const PUBMED_SUMMARY:&[u8]=br#"{"result":{"uids":["123"],"123":{"uid":"123","pubtype":["Journal Article"],"title":"Testing markers","fulljournalname":"Example","issn":"1064-3745","essn":"1940-6029","articleids":[{"idtype":"pubmed","value":"123"},{"idtype":"doi","value":"10.1234/Example"}]}}}"#;
const PUBMED_EMPTY: &[u8] = br#"{"esearchresult":{"count":"0","retstart":"0","idlist":[]}}"#;

#[tokio::test(start_paused = true)]
async fn pubmed_missing_journal_abstract_discovers_pmid_then_fetches_only_the_missing_capability() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let Admission::Created(p) = lib
        .admit(Publication {
            title: Some("Test"),
            doi: Some("10.1234/example"),
            metadata: Metadata {
                publication_type: Some(PublicationType::Journal),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let mode = || {
        Mode::Refresh(Refresh {
            pubmed_doi: vec!["10.1234/example".into()].into(),
            ..Default::default()
        })
    };
    let (done, requests) = probe(
        &lib,
        p.paper_id,
        mode(),
        &[
            (200, PUBMED_IDS),
            (200, PUBMED_SUMMARY),
            (200, PUBMED_XML),
            (200, NO_MED),
            (200, OA_EMPTY),
            (200, OA_EMPTY),
        ],
    )
    .await;
    assert_eq!(done.state, State::Completed);
    assert!(
        requests[0]
            .query_pairs()
            .any(|(k, v)| k == "term" && v == "\"10.1234/example\"[aid]")
    );
    assert_eq!(requests.len(), 6);
    assert_eq!(
        requests[4].query(),
        Some("filter=issn%3A1064-3745&per_page=100")
    );
    assert_eq!(
        requests[5].query(),
        Some("filter=issn%3A1940-6029&per_page=100")
    );
    assert_eq!(done.attempts[2].target.purpose, "reverse");
    assert_eq!(done.attempts[0].target.purpose, "confirm_doi");
    assert_eq!(done.attempts[0].satisfied[0].purpose, "summary");
    assert_eq!(done.attempts[1].target.purpose, "efetch");
    let paper = lib.get("pmid:123").unwrap();
    assert_eq!(paper.paper_id, p.paper_id);
    assert_eq!(paper.bibliography.coverage.len(), 6);
    assert_eq!(
        paper
            .bibliography
            .coverage
            .iter()
            .filter(|c| c.lookup.purpose != "source")
            .count(),
        4
    );
    assert!(
        paper
            .bibliography
            .coverage
            .iter()
            .filter(|c| c.lookup.purpose == "source")
            .all(|c| c.lookup.status == LookupStatus::Empty)
    );
    let sources = &paper.bibliography.publication_sources;
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].source.as_ref().unwrap().record_id, "123");
    assert_eq!(
        sources[0].value.issns[0].role,
        crate::library::IssnRole::Print
    );
    assert_eq!(
        sources[0].value.issns[1].role,
        crate::library::IssnRole::Electronic
    );
    assert_eq!(
        sources[1].value.issns[1].role,
        crate::library::IssnRole::Linking
    );
    let (done, requests) = probe(
        &lib,
        p.paper_id,
        Mode::Refresh(Refresh {
            pubmed_summary: vec!["123".into()].into(),
            ..Default::default()
        }),
        &[(200, PUBMED_SUMMARY)],
    )
    .await;
    assert_eq!(requests.len(), 1);
    assert!(requests[0].path().ends_with("/esummary.fcgi"));
    assert_eq!(done.attempts[0].status, LookupStatus::Matched);
    assert!(done.attempts[0].satisfied.is_empty());
    let (done,requests)=probe(&lib,p.paper_id,mode(),&[(200,PUBMED_IDS),(200,br#"{"result":{"uids":["123"],"123":{"uid":"123","articleids":[],"pubtype":["Journal Article"]}}}"#),(200,PUBMED_XML)]).await;
    assert_eq!(requests.len(), 3);
    assert_eq!(done.attempts.len(), 1);
    assert_eq!(done.attempts[0].satisfied.len(), 2);
}

#[tokio::test(start_paused = true)]
async fn pubmed_checks_work_pmid_against_own_doi_even_with_abstract_and_keeps_conflicts_unbound() {
    const WORK_WITH_ID:&[u8]=br#"{"meta":{"count":1},"results":[{"id":"W7","title":"Article","type":"article","doi":"10.1234/example","ids":{"pmid":"123"},"authorships":[],"locations_count":1,"primary_location":{"id":"doi:10.1234/example","source":{"type":"journal"}},"locations":[{"id":"doi:10.1234/example","source":{"type":"journal"}}]}]}"#;
    const CONFLICT:&[u8]=br#"<PubmedArticleSet><PubmedArticle><MedlineCitation><PMID>123</PMID><Article><ELocationID EIdType="doi">10.1234/wrong</ELocationID></Article></MedlineCitation><PubmedData><ArticleIdList><ArticleId IdType="pmc">PMC567</ArticleId></ArticleIdList></PubmedData></PubmedArticle></PubmedArticleSet>"#;
    for (body, ok) in [(PUBMED_XML, true), (CONFLICT, false)] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let Admission::Created(p) = lib
            .admit(Publication {
                title: Some("Old title"),
                doi: Some("10.1234/example"),
                metadata: Metadata {
                    publication_type: Some(PublicationType::Journal),
                    abstract_text: Some("Abstract"),
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap()
        else {
            panic!()
        };
        let mode = Mode::Refresh(Refresh {
            openalex_doi: vec!["10.1234/example".into()],
            ..Default::default()
        });
        let mut replies = vec![(200, WORK_WITH_ID), (200, body)];
        if ok {
            replies.extend([(200, NO_MED), (200, OA_EMPTY)]);
        }
        let (done, requests) = probe(&lib, p.paper_id, mode, &replies).await;
        assert_eq!(requests.len(), if ok { 4 } else { 2 });
        if ok {
            assert_eq!(requests[3].path(), "/sources");
            assert_eq!(
                requests[3].query(),
                Some("filter=issn%3A1940-6029&per_page=100")
            );
        }
        assert!(requests[1].path().ends_with("/efetch.fcgi"));
        assert_eq!(
            done.state,
            if ok { State::Completed } else { State::Partial }
        );
        assert_eq!(
            lib.lookup("pmid:123").unwrap().map(|p| p.paper_id),
            ok.then_some(p.paper_id)
        );
        assert_eq!(lib.lookup("PMC567").unwrap().is_some(), ok);
        assert!(lib.lookup("10.1234/wrong").unwrap().is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn pubmed_only_a_confirmed_zero_for_the_requested_aid_closes_the_gap() {
    // Entrez's JSON for a quoted, absent article identifier, including its warning.
    const ABSENT:&[u8]=br#"{"esearchresult":{"count":"0","retmax":"0","retstart":"0","idlist":[],"translationset":[],"querytranslation":"\"10.1234/ai4ld-no-record-xyz\"[aid]","warninglist":{"phrasesignored":[],"quotedphrasesnotfound":["\"10.1234/ai4ld-no-record-xyz\"[aid]"],"outputmessages":["No items found."]}}}"#;
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let query = "10.1234/ai4ld-no-record-xyz";
    let Admission::Created(p) = lib
        .admit(Publication {
            title: Some("Example"),
            doi: Some(query),
            metadata: Metadata {
                publication_type: Some(PublicationType::Journal),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let mode = || {
        Mode::Refresh(Refresh {
            pubmed_doi: vec![query.into()].into(),
            ..Default::default()
        })
    };
    let rewritten = br#"{"esearchresult":{"count":"0","retstart":"0","idlist":[],"querytranslation":"\"10.1234/other\"[aid]"}}"#;
    let (done, _) = probe(&lib, p.paper_id, mode(), &[(200, rewritten)]).await;
    assert_eq!(done.attempts[0].status, LookupStatus::Failed);
    assert!(lib.get(query).unwrap().bibliography.coverage.is_empty());
    let (done, _) = probe(&lib, p.paper_id, mode(), &[(200, ABSENT)]).await;
    assert_eq!(done.attempts[0].status, LookupStatus::Empty);
    let (done,_)=probe(&lib,p.paper_id,mode(),&[(200,br#"{"esearchresult":{"count":"0","retstart":"0","idlist":[],"warninglist":{"quotedphrasesnotfound":["other"]}}}"#)]).await;
    assert_eq!(done.attempts[0].status, LookupStatus::Failed);
    assert_eq!(
        lib.get(query).unwrap().bibliography.coverage[0]
            .lookup
            .status,
        LookupStatus::Empty
    );
    let (done, requests) = probe(
        &lib,
        p.paper_id,
        Mode::Complete,
        &[(403, b""), (403, b""), (403, b""), (403, b"")],
    )
    .await;
    assert_eq!(done.state, State::Failed);
    assert!(
        requests
            .iter()
            .all(|r| r.host_str() != Some("eutils.ncbi.nlm.nih.gov"))
    );
}

#[tokio::test(start_paused = true)]
async fn pubmed_late_efetch_cannot_write_to_a_readmitted_pmid() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let add = || {
        let Admission::Created(p) = lib
            .admit(Publication {
                title: Some("Seed"),
                pmid: Some("123"),
                ..Default::default()
            })
            .unwrap()
        else {
            panic!()
        };
        p.paper_id
    };
    let id = add();
    let (client, mut wire) = controlled(tmp.path());
    let (done, new) = tokio::join!(
        lib.execute_completion(id, Mode::Complete, &client, Wait::default()),
        async {
            let (req, reply) = wire.recv().await.unwrap();
            assert!(req.url().path().ends_with("/efetch.fcgi"));
            lib.delete(id, lib.delete_preview(id).unwrap().revision)
                .unwrap();
            let new = add();
            reply.send(Ok(response(200, PUBMED_XML))).unwrap();
            new
        }
    );
    assert!(matches!(
        done.unwrap().attempts[0].problem,
        Some(Problem::TargetLost)
    ));
    let p = lib.get("pmid:123").unwrap();
    assert_eq!(p.paper_id, new);
    assert!(p.bibliography.coverage.is_empty());
    assert!(lib.lookup("PMC567").unwrap().is_none());
}

#[tokio::test(start_paused = true)]
async fn europe_pmc_incremental_sibling_core_has_separate_coverage_and_targeted_refresh() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let Admission::Created(p) = lib
        .admit(Publication {
            title: Some("Old"),
            europe_pmc: Some("PPR:PPR1"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let first=br#"{"hitCount":1,"resultList":{"result":[{"source":"PPR","id":"PPR1","title":"Original","versionNumber":"1","versionList":{"version":[{"source":"PPR","id":"PPR2","versionNumber":2}]}}]}}"#;
    let (done, requests) = probe(
        &lib,
        p.paper_id,
        Mode::Complete,
        &[(200, first), (404, b"")],
    )
    .await;
    assert_eq!(done.state, State::Partial);
    assert_eq!(done.attempts[0].target.purpose, "core");
    assert!(
        requests[1]
            .query_pairs()
            .any(|(k, v)| k == "query" && v == "(SRC:PPR AND EXT_ID:PPR2)")
    );
    assert_eq!(lib.get("PPR:PPR2").unwrap().bibliography.coverage.len(), 1);
    let latest=br#"{"hitCount":1,"resultList":{"result":[{"source":"PPR","id":"PPR2","title":"Latest","versionNumber":"2"}]}}"#;
    let (done, _) = probe(&lib, p.paper_id, Mode::Complete, &[(200, latest)]).await;
    assert_eq!(done.state, State::Completed);
    assert_eq!(lib.get("PPR:PPR1").unwrap().title, "Latest");
    let (_, requests) = probe(&lib, p.paper_id, Mode::Complete, &[]).await;
    assert!(requests.is_empty());
    let (done, _) = probe(
        &lib,
        p.paper_id,
        Mode::Refresh(Refresh {
            europe: Box::new(EuropePmcRefresh {
                europe_pmc: vec!["ppr:PPR1".into()],
                ..Default::default()
            }),
            ..Default::default()
        }),
        &[(200, first)],
    )
    .await;
    assert_eq!(done.attempts.len(), 1);
    assert_eq!(done.state, State::Completed);
    assert_eq!(lib.get("PPR:PPR1").unwrap().title, "Latest");
}

#[tokio::test(start_paused = true)]
async fn europe_pmc_verifies_a_work_pmcid_against_the_same_publication() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = seed(&lib);
    let work=br#"{"meta":{"count":1},"results":[{"id":"https://openalex.org/W42","title":"A","doi":"https://doi.org/10.1234/A","ids":{"pmcid":"https://www.ncbi.nlm.nih.gov/pmc/articles/PMC42"},"authorships":[],"locations_count":1,"locations":[{"id":"doi:10.1234/a","doi":"10.1234/a"}],"primary_location":{"id":"doi:10.1234/a"}}]}"#;
    let mismatch=br#"{"hitCount":1,"resultList":{"result":[{"source":"PMC","id":"PMC42","doi":"10.1234/b"}]}}"#;
    let (done, requests) = probe(
        &lib,
        paper,
        Mode::Complete,
        &[(404, b"Resource not found."), (200, work), (200, mismatch)],
    )
    .await;
    assert_eq!(done.state, State::Partial);
    assert!(requests.iter().any(|r| {
        r.query_pairs()
            .any(|(k, v)| k == "query" && v == "(SRC:PMC AND EXT_ID:PMC42)")
    }));
    assert!(lib.lookup("PMC42").unwrap().is_none());
    let good=br#"{"hitCount":1,"resultList":{"result":[{"source":"PMC","id":"PMC42","doi":"10.1234/A","abstractText":"Additional"}]}}"#;
    let (done, _) = probe(&lib, paper, Mode::Complete, &[(200, good)]).await;
    assert_eq!(done.state, State::Completed);
    assert_eq!(lib.get("PMC42").unwrap().paper_id, paper);
    assert_eq!(
        lib.get("PMC:PMC42")
            .unwrap()
            .bibliography
            .abstract_text
            .as_ref()
            .unwrap()
            .value,
        "Additional"
    );
    let (_, requests) = probe(&lib, paper, Mode::Complete, &[]).await;
    assert!(requests.is_empty());
}

#[tokio::test(start_paused = true)]
async fn europe_pmc_late_core_cannot_move_to_a_recreated_paper() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let admit = || {
        let Admission::Created(p) = lib
            .admit(Publication {
                title: Some("Old"),
                europe_pmc: Some("PPR:PPR1"),
                ..Default::default()
            })
            .unwrap()
        else {
            panic!()
        };
        p
    };
    let old = admit();
    let (client, mut wire) = controlled(tmp.path());
    let (done, new) = tokio::join!(
        lib.execute_completion(old.paper_id, Mode::Complete, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            lib.delete(
                old.paper_id,
                lib.delete_preview(old.paper_id).unwrap().revision,
            )
            .unwrap();
            let new = admit();
            reply.send(Ok(response(200,br#"{"hitCount":1,"resultList":{"result":[{"source":"PPR","id":"PPR1","title":"Stale","versionNumber":"1"}]}}"#))).unwrap();
            new
        }
    );
    let done = done.unwrap();
    assert!(matches!(
        done.attempts[0].problem,
        Some(Problem::TargetLost)
    ));
    assert_eq!(new, lib.get("PPR:PPR1").unwrap());
}

#[tokio::test(start_paused = true)]
async fn europe_pmc_reverse_pmid_owns_relation_coverage_and_fetches_only_declared_ppr_books() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let Admission::Created(p) = lib
        .admit(Publication {
            pmid: Some("123"),
            title: Some("Article"),
            metadata: Metadata {
                publication_type: Some(PublicationType::Journal),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let mode = || {
        Mode::Refresh(Refresh {
            europe: Box::new(EuropePmcRefresh {
                europe_pmc_reverse: vec!["123".into()],
                ..Default::default()
            }),
            ..Default::default()
        })
    };
    let article=br#"{"hitCount":1,"resultList":{"result":[{"source":"MED","id":"123","journalTitle":"Journal","commentCorrectionList":{"commentCorrection":[{"type":"Preprint in","source":"PPR","id":"PPR1","note":"CrossRef Pre-print loader"}]}}]}}"#;
    let draft=br#"{"hitCount":1,"resultList":{"result":[{"source":"PPR","id":"PPR1","title":"First draft","versionNumber":1}]}}"#;
    let (done, requests) = probe(&lib, p.paper_id, mode(), &[(200, article), (200, draft)]).await;
    assert_eq!(done.state, State::Completed);
    assert_eq!(requests.len(), 2);
    assert!(
        requests[0]
            .query_pairs()
            .any(|(k, v)| k == "query" && v == "(SRC:MED AND EXT_ID:123)")
    );
    assert!(
        requests[1]
            .query_pairs()
            .any(|(k, v)| k == "query" && v == "(SRC:PPR AND EXT_ID:PPR1)")
    );
    let updated = lib.get("PPR:PPR1").unwrap();
    assert_eq!(updated.title, "Article");
    assert_eq!(updated.preprints[0].title.as_deref(), Some("First draft"));
    assert!(
        updated
            .bibliography
            .coverage
            .iter()
            .any(|c| c.lookup.purpose == "reverse"
                && c.lookup.target == LookupTarget::Direct(Identifier::Pmid("123".into())))
    );
    assert_eq!(updated.preprints[0].bibliography.coverage.len(), 1);
    assert_eq!(
        updated.preprints[0].bibliography.coverage[0].lookup.purpose,
        "core"
    );
    let (done, requests) = probe(&lib, p.paper_id, mode(), &[(200, article)]).await;
    assert_eq!(done.state, State::Completed);
    assert_eq!(requests.len(), 1);
}

const NO_MED: &[u8] = br#"{"hitCount":0,"resultList":{"result":[]}}"#;
#[tokio::test(start_paused = true)]
async fn europe_pmc_reverse_distinguishes_empty_missing_fields_and_transport_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let Admission::Created(p) = lib
        .admit(Publication {
            pmid: Some("123"),
            title: Some("Article"),
            metadata: Metadata {
                publication_type: Some(PublicationType::Journal),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let mode = || {
        Mode::Refresh(Refresh {
            europe: Box::new(EuropePmcRefresh {
                europe_pmc_reverse: vec!["123".into()],
                ..Default::default()
            }),
            ..Default::default()
        })
    };
    let incomplete=br#"{"hitCount":1,"resultList":{"result":[{"source":"MED","id":"123","journalTitle":"Journal"}]}}"#;
    for (reply, expected) in [
        ((200, incomplete.as_slice()), LookupStatus::Partial),
        ((200, NO_MED), LookupStatus::Empty),
        ((403, b"".as_slice()), LookupStatus::Failed),
    ] {
        let (done, _) = probe(&lib, p.paper_id, mode(), &[reply]).await;
        assert_eq!(done.attempts[0].status, expected);
        let paper = lib.get("pmid:123").unwrap();
        let cov = &paper.bibliography.coverage;
        assert!(
            cov.iter()
                .any(|c| c.lookup.purpose == "core" && c.lookup.status == LookupStatus::Matched)
        );
        assert_eq!(
            cov.iter()
                .any(|c| c.lookup.purpose == "reverse" && c.lookup.status == LookupStatus::Empty),
            expected != LookupStatus::Partial
        );
    }
}

const RX_DOI: &str = "10.1101/339747";
const RX_META:&[u8]=br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1101/339747","title":["Study"],"type":"posted-content","subtype":"preprint","resource":{"primary":{"URL":"https://www.biorxiv.org/content/10.1101/339747v3"}}}}"#;
const RX_DETAILS:&[u8]=br#"{"messages":[{"status":"ok","category":"all"}],"collection":[{"doi":"10.1101/339747","server":"bioRxiv","version":"3","date":"2019-02-07","title":"Newest","category":"genetics","published":"NA"},{"doi":"10.1101/339747","server":"bioRxiv","version":"1","date":"2018-01-21","title":"Early","category":"genetics","published":"NA"}]}"#;

#[tokio::test(start_paused = true)]
async fn rxiv_completion_waits_for_platform_evidence_then_reuses_native_coverage() {
    use crate::library::{Metadata, PublicationType};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let Admission::Created(p) = lib
        .admit(Publication {
            title: Some("Study"),
            doi: Some(RX_DOI),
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
    let (_, first) = probe(
        &lib,
        p.paper_id,
        Mode::Complete,
        &[(403, b""), (200, OA_EMPTY)],
    )
    .await;
    assert_eq!(first.len(), 2);
    let (done, requests) = probe(
        &lib,
        p.paper_id,
        Mode::Complete,
        &[(200, RX_META), (200, RX_DETAILS)],
    )
    .await;
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[1].path(),
        "/details/biorxiv/10.1101/339747/na/json"
    );
    assert_eq!(done.state, State::Completed);
    let book = lib.get(RX_DOI).unwrap();
    assert_eq!(book.title, "Newest");
    assert_eq!(book.preprints[0].revisions.len(), 2);
    let (done, _) = probe(&lib, p.paper_id, Mode::Complete, &[]).await;
    assert!(done.attempts.is_empty());
}

#[tokio::test(start_paused = true)]
async fn rxiv_refresh_checks_only_its_server_and_follows_new_publication() {
    use crate::library::NativePreprint;
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let Admission::Created(p) = lib
        .admit(Publication {
            title: Some("Study"),
            doi: Some(RX_DOI),
            preprint: Some(NativePreprint::Biorxiv { version: Some("1") }),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let mode = || {
        Mode::Refresh(Refresh {
            rxiv: Box::new(RxivRefresh {
                biorxiv: vec![RX_DOI.into()],
                ..Default::default()
            }),
            ..Default::default()
        })
    };
    for (status, body) in [
        (404, b"" as &[u8]),
        (200, br#"{"messages":[{"status":"ok"}],"collection":[]}"#),
    ] {
        let (summary, _) = probe(&lib, p.paper_id, mode(), &[(status, body)]).await;
        assert_eq!(summary.state, State::Failed);
        assert!(lib.get(RX_DOI).unwrap().bibliography.coverage.is_empty());
    }
    let published=br#"{"messages":[{"status":"ok","category":"all"}],"collection":[{"doi":"10.1101/339747","server":"bioRxiv","version":"4","date":"2019-02-15","title":"Revised","category":"genetics","published":"10.1234/a"}]}"#;
    let (done, requests) = probe(
        &lib,
        p.paper_id,
        mode(),
        &[(200, published), (200, HIT), (200, OA_EMPTY)],
    )
    .await;
    assert_eq!(
        requests[0].path(),
        "/details/biorxiv/10.1101/339747/na/json"
    );
    assert_eq!(
        done.attempts[1].target.key,
        LookupTarget::Direct(Identifier::Doi("10.1234/a".into()))
    );
    assert_eq!(done.state, State::Completed);
    let promoted = lib.get("10.1234/a").unwrap();
    assert_eq!(promoted.paper_id, p.paper_id);
    assert_eq!(promoted.title, "A");
    assert_eq!(promoted.preprints[0].title.as_deref(), Some("Revised"));
}

mod source;
