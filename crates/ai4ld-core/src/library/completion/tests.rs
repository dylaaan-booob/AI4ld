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
    let (client, mut wire) = controlled(tmp.path());
    let (done, ()) = tokio::join!(
        lib.execute_completion(paper, Mode::Complete, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200, HIT))).unwrap();
        }
    );
    let done = done.unwrap();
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
    let (client, mut wire) = controlled(tmp.path());
    for (body, mode, state) in [
        (&b"unknown"[..], Mode::Complete, State::Failed),
        (
            &b"Resource not found."[..],
            Mode::Complete,
            State::Completed,
        ),
        (
            &b"proxy"[..],
            Mode::Refresh {
                doi: vec!["DOI:10.1234/A".into()],
            },
            State::Failed,
        ),
    ] {
        let (summary, ()) = tokio::join!(
            lib.execute_completion(paper, mode, &client, Wait::default()),
            async {
                let (_, reply) = wire.recv().await.unwrap();
                reply.send(Ok(response(404, body))).unwrap();
            }
        );
        let summary = summary.unwrap();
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
    let (client, mut wire) = controlled(tmp.path());
    let (done, ()) = tokio::join!(
        lib.execute_completion(p.paper_id, Mode::Complete, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200, HIT))).unwrap();
        }
    );
    let done = done.unwrap();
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
