use super::*;
use crate::provider::fixture::*;

const BATCH: &[u8] = br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/b","title":["B"],"type":"journal-article","abstract":"Summary"},{"DOI":"10.1234/a","title":["A"]}],"total-results":2}}"#;

fn query() -> Query {
    Query::CrossrefExact {
        doi: vec![
            "10.1234/A".into(),
            "10.1234/B".into(),
            "doi:10.1234/b".into(),
        ],
    }
}

#[tokio::test]
async fn repeated_search_preserves_occurrences_and_first_discovery_in_native_order() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    for n in 0..2 {
        let id = Uuid::new_v4();
        let (done, ()) = tokio::join!(
            lib.execute_search(session, id, query(), &client, Wait::default()),
            async {
                let (_, reply) = wire.recv().await.unwrap();
                reply.send(Ok(response(200, BATCH))).unwrap();
            }
        );
        done.unwrap();
        let search = lib.search(id).unwrap();
        assert_eq!(search.summary.state, State::Completed);
        assert_eq!(search.summary.retrieved, 2);
        assert_eq!(search.summary.confirmed, 2);
        assert_eq!(search.summary.new_candidates, if n == 0 { 2 } else { 0 });
        assert!(search.summary.finished_at_ms.unwrap() >= search.summary.started_at_ms);
        assert_eq!(search.groups[0].total, Some(2));
        assert_eq!(search.groups[0].targets.len(), 2);
        let rows = lib.search_results(id, false, Page::default()).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title.as_deref(), Some("B"));
        assert_eq!(rows[1].title.as_deref(), Some("A"));
        assert_eq!(
            lib.search_results(id, true, Page::default()).unwrap().len(),
            if n == 0 { 2 } else { 0 }
        );
        assert_eq!(
            lib.search_history(session, Page::default()).unwrap().len(),
            n + 1
        );
        let candidates = lib.candidates(session, Page::default()).unwrap();
        assert_eq!(candidates.len(), 2);
        assert_eq!(Some(candidates[0].candidate_id), rows[0].candidate_id);
        assert_eq!(candidates[0].decision, Decision::Pending);
        assert_eq!(
            lib.search_result(rows[0].result_id)
                .unwrap()
                .evidence
                .unwrap()
                .abstract_text
                .as_deref(),
            Some("Summary")
        );
        assert!(lib.list().unwrap().is_empty());
    }
}

#[tokio::test]
async fn existing_paper_absorbs_evidence_and_only_current_match_changes_after_deletion() {
    use crate::library::{Admission, Publication};
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let Admission::Created(p) = lib
        .admit(Publication {
            doi: Some("10.1234/b"),
            title: Some("Earlier B"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let id = Uuid::new_v4();
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query(), &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200, BATCH))).unwrap();
        }
    );
    done.unwrap();
    let summary = lib.search(id).unwrap().summary;
    assert_eq!(summary.matched_papers, 1);
    assert_eq!(lib.list().unwrap().len(), 1);
    assert!(
        lib.get(&p.paper_id.to_string())
            .unwrap()
            .bibliography
            .abstract_text
            .is_some()
    );
    let candidate = lib.candidates(session, Page::default()).unwrap().remove(0);
    assert_eq!(candidate.paper_id, Some(p.paper_id));
    lib.delete(p.paper_id, lib.delete_preview(p.paper_id).unwrap().revision)
        .unwrap();
    let current = lib.candidate(candidate.candidate_id).unwrap();
    assert_eq!(current.paper_id, None);
    assert_eq!(
        lib.search_results(id, false, Page::default()).unwrap()[0].paper_id,
        Some(p.paper_id)
    );
    assert!(lib.list().unwrap().is_empty());
}

#[tokio::test]
async fn active_pages_survive_later_access_failure_and_keep_their_original_scope() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query(), &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200,br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/b"}],"total-results":2,"next-cursor":"abc"}}"#))).unwrap();
            let (_, reply) = wire.recv().await.unwrap();
            let running = lib.search(id).unwrap();
            assert_eq!(running.summary.state, State::Running);
            assert_eq!(running.summary.retrieved, 1);
            assert_eq!(running.groups[0].total, Some(2));
            assert_eq!(
                running.groups[0].targets[0].status,
                crate::library::LookupStatus::Partial
            );
            reply.send(Ok(response(403, b""))).unwrap();
        }
    );
    done.unwrap();
    let record = lib.search(id).unwrap();
    assert_eq!(record.summary.state, State::Partial);
    assert_eq!(record.summary.retrieved, 1);
    assert_eq!(
        record.groups[0].targets[0].key,
        pages::TargetKey::Doi("10.1234/a".into())
    );
    assert_eq!(
        record.groups[0].problems,
        [crossref::Problem::Transport(
            crate::provider::Failure::NoAccess
        )]
    );
    assert_eq!(
        lib.search_results(id, false, Page::default()).unwrap()[0]
            .doi
            .as_deref(),
        Some("10.1234/b")
    );
}

#[tokio::test]
async fn deleting_a_session_withdraws_its_search_and_late_pages_cannot_write() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query(), &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200,br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/b"}],"total-results":2,"next-cursor":"abc"}}"#))).unwrap();
            let (_, mut reply) = wire.recv().await.unwrap();
            let candidate = lib.candidates(session, Page::default()).unwrap().remove(0);
            lib.delete_session(session).unwrap();
            assert!(lib.candidate(candidate.candidate_id).is_err());
            tokio::time::timeout(std::time::Duration::from_secs(2), reply.closed())
                .await
                .unwrap();
        }
    );
    assert_eq!(done.unwrap_err().kind, ErrorKind::SearchSessionNotFound);
    assert_eq!(lib.search(id).unwrap_err().kind, ErrorKind::SearchNotFound);
    assert!(lib.list_sessions().unwrap().is_empty());
}

#[tokio::test]
async fn cancellation_preserves_the_first_page_and_marks_unfinished_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let wait = Wait::default();
    let cancel = wait.cancel.clone();
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query(), &client, wait),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200,br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/b"}],"total-results":2,"next-cursor":"abc"}}"#))).unwrap();
            let (_, mut reply) = wire.recv().await.unwrap();
            cancel.cancel();
            reply.closed().await;
        }
    );
    let summary = done.unwrap();
    assert_eq!(summary.state, State::Cancelled);
    assert_eq!(summary.valid, 1);
    let record = lib.search(id).unwrap();
    assert_eq!(
        record.groups[0].targets[0].status,
        crate::library::LookupStatus::Cancelled
    );
    assert_eq!(lib.candidates(session, Page::default()).unwrap().len(), 1);
}

#[tokio::test]
async fn distinct_publications_of_an_existing_paper_share_one_candidate() {
    use crate::library::{Admission, Publication};
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let Admission::Created(paper) = lib
        .admit(Publication {
            doi: Some("10.1234/a"),
            title: Some("Article"),
            metadata: crate::library::Metadata {
                publication_type: Some(crate::library::PublicationType::Journal),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let id = Uuid::new_v4();
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query(), &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200,br#"{"status":"ok","message-type":"work-list","message":{"items":[
                {"DOI":"10.1234/a","type":"journal-article","title":["Article"]},
                {"DOI":"10.1234/b","type":"posted-content","subtype":"preprint","title":["Preprint"],
                "relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/a"}]}}
            ],"total-results":2}}"#))).unwrap();
        }
    );
    let summary = done.unwrap();
    assert_eq!(summary.matched_papers, 1);
    assert_eq!(lib.get("10.1234/b").unwrap().paper_id, paper.paper_id);
    assert_eq!(summary.new_candidates, 1);
    assert_eq!(summary.distinct_candidates, 1);
    let rows = lib.search_results(id, false, Page::default()).unwrap();
    assert_eq!(rows[0].candidate_id, rows[1].candidate_id);
    assert_eq!(lib.candidates(session, Page::default()).unwrap().len(), 1);
}

#[tokio::test]
async fn confirmed_empty_updates_only_the_original_owner_and_has_no_discovery() {
    use crate::library::{Admission, LookupStatus, Publication};
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let item = Publication {
        doi: Some("10.1234/a"),
        title: Some("A"),
        ..Default::default()
    };
    let Admission::Created(paper) = lib.admit(item).unwrap() else {
        panic!()
    };
    for replace in [false, true] {
        let id = Uuid::new_v4();
        let single = Query::CrossrefExact {
            doi: vec!["10.1234/A".into()],
        };
        let (done, ()) = tokio::join!(
            lib.execute_search(session, id, single, &client, Wait::default()),
            async {
                let (_, reply) = wire.recv().await.unwrap();
                if replace {
                    lib.delete(
                        paper.paper_id,
                        lib.delete_preview(paper.paper_id).unwrap().revision,
                    )
                    .unwrap();
                    lib.admit(item).unwrap();
                }
                reply
                    .send(Ok(response(404, b"Resource not found.")))
                    .unwrap();
            }
        );
        let summary = done.unwrap();
        assert_eq!(summary.state, State::Completed);
        assert_eq!(summary.retrieved, 0);
        assert_eq!(summary.new_candidates, 0);
        assert_eq!(
            lib.search(id).unwrap().groups[0].targets[0].status,
            LookupStatus::Empty
        );
        let current = lib.get("10.1234/a").unwrap();
        if replace {
            assert!(current.bibliography.coverage.is_empty());
        } else {
            assert_eq!(current.bibliography.coverage.len(), 1);
            assert_eq!(
                current.bibliography.coverage[0].lookup.status,
                LookupStatus::Empty
            );
        }
    }
}

#[tokio::test]
async fn lost_executor_keeps_committed_pages_and_reports_the_interruption() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    {
        let work = lib.execute_search(session, id, query(), &client, Wait::default());
        tokio::select! {
            result = work => panic!("execution ended before the second page: {result:?}"),
            _ = async {
                let (_, reply) = wire.recv().await.unwrap();
                let first = br#"{"status":"ok","message-type":"work-list","message":{
                    "items":[{"DOI":"10.1234/b"}],"total-results":2,"next-cursor":"next"}}"#;
                reply.send(Ok(response(200, first))).unwrap();
                let _next = wire.recv().await.unwrap();
                assert_eq!(lib.search_status(id).unwrap().state, State::Running);
            } => ()
        }
    }
    let again = Library::in_app_dir(tmp.path());
    let history = again.search_history(session, Page::default()).unwrap();
    assert_eq!(history[0].state, State::Partial);
    assert_eq!(history[0].retrieved, 1);
    let search = again.search(id).unwrap();
    assert_eq!(search.summary.state, State::Partial);
    assert!(matches!(
        search.summary.execution_problem,
        Some(ExecutionProblem::ExecutorLost)
    ));
    assert_eq!(
        again.search_results(id, false, Page::default()).unwrap()[0]
            .doi
            .as_deref(),
        Some("10.1234/b")
    );
}

async fn records(lib: &Library, session: Uuid, query: Query, body: &[u8]) -> Vec<SearchResult> {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let search = Uuid::new_v4();
    let (done, ()) = tokio::join!(
        lib.execute_search(session, search, query, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200, body))).unwrap();
        }
    );
    done.unwrap();
    lib.search_results(search, false, Page::default()).unwrap()
}

#[tokio::test]
async fn screening_exclusion_survives_rediscovery_and_is_local_to_the_session() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let a = lib.create_session(None).unwrap().session_id;
    let b = lib.create_session(None).unwrap().session_id;
    let id = records(&lib, a, query(), BATCH).await[0]
        .candidate_id
        .unwrap();
    let other = records(&lib, b, query(), BATCH).await[0]
        .candidate_id
        .unwrap();
    let result = lib
        .screen(a, Decision::Excluded, &[id, id, other])
        .await
        .unwrap()
        .value;
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].candidate_id, Some(id));
    assert_eq!(result[1].outcome, Outcome::NotFound);
    records(&lib, a, query(), BATCH).await;
    assert_eq!(lib.candidate(id).unwrap().decision, Decision::Excluded);
    assert_eq!(lib.candidate(other).unwrap().decision, Decision::Pending);
    lib.screen(a, Decision::Pending, &[id]).await.unwrap();
    assert_eq!(lib.candidate(id).unwrap().decision, Decision::Pending);
    assert!(lib.list().unwrap().is_empty());
}

#[tokio::test]
async fn screening_mixed_admissions_keep_decisions_and_deleted_uuids_separate() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let rows = records(&lib,s,query(),br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/a"},{"DOI":"10.1234/b","title":["B"]}],"total-results":2}}"#).await;
    let ids: Vec<_> = rows.iter().map(|r| r.candidate_id.unwrap()).collect();
    lib.screen(s, Decision::Excluded, &ids).await.unwrap();
    let result = lib.screen(s, Decision::Selected, &ids).await.unwrap().value;
    assert_eq!(result[0].outcome, Outcome::InsufficientEvidence);
    assert_eq!(lib.candidate(ids[0]).unwrap().decision, Decision::Excluded);
    assert_eq!(result[1].outcome, Outcome::Created);
    let paper = result[1].paper_id.unwrap();
    let again = lib
        .screen(s, Decision::Selected, &ids[1..])
        .await
        .unwrap()
        .value;
    assert_eq!(again[0].outcome, Outcome::Reused);
    assert_eq!(again[0].paper_id, Some(paper));
    assert!(again[0].completion_id.is_none());
    lib.delete(paper, lib.delete_preview(paper).unwrap().revision)
        .unwrap();
    records(&lib, s, query(), BATCH).await;
    let current = lib.candidate(ids[1]).unwrap();
    assert_eq!(current.decision, Decision::Selected);
    assert_eq!(current.paper_id, None);
    let log = lib.decision_history(ids[1]).unwrap();
    assert_eq!(log[1].paper_id, Some(paper));
    assert!(!log[1].paper_exists);
    assert_eq!(log[1].result_id, rows[1].result_id);
    let new = lib
        .screen(s, Decision::Selected, &ids[1..])
        .await
        .unwrap()
        .value;
    assert_eq!(new[0].outcome, Outcome::Created);
    assert_ne!(new[0].paper_id.unwrap(), paper);
    assert_eq!(
        lib.decision_history(ids[1]).unwrap()[3].paper_id,
        new[0].paper_id
    );
    assert_eq!(
        lib.search_result(rows[1].result_id)
            .unwrap()
            .result
            .paper_id,
        None
    );
}

#[tokio::test]
async fn screening_version_merge_keeps_old_ids_and_decisions_but_applies_new_choices_once() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let rows = records(&lib,session,query(),br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/a","title":["Draft"],"type":"posted-content","subtype":"preprint"},{"DOI":"10.1234/b","title":["Final"],"type":"journal-article"}],"total-results":2}}"#).await;
    let a = rows[0].candidate_id.unwrap();
    let b = rows[1].candidate_id.unwrap();
    lib.screen(session, Decision::Excluded, &[a]).await.unwrap();
    let selected = lib
        .screen(session, Decision::Selected, &[b])
        .await
        .unwrap()
        .value;
    let paper = selected[0].paper_id.unwrap();
    records(&lib,session,Query::CrossrefExact{doi:vec!["10.1234/a".into()]},br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/a","title":["Draft"],"type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/b"}]}}}"#).await;
    assert_eq!(lib.candidates(session, Page::default()).unwrap().len(), 1);
    assert_eq!(lib.candidate(b).unwrap().candidate_id, a);
    assert_eq!(lib.candidate(a).unwrap().decision, Decision::Selected);
    assert_eq!(lib.candidate(b).unwrap().paper_id, Some(paper));
    assert_eq!(
        lib.search_result(rows[1].result_id)
            .unwrap()
            .result
            .candidate_id,
        Some(b)
    );
    let batch = lib
        .screen(session, Decision::Excluded, &[b, a, b])
        .await
        .unwrap()
        .value;
    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].requested_ids, [b, a]);
    assert_eq!(batch[0].candidate_id, Some(a));
    assert_eq!(lib.candidate(b).unwrap().decision, Decision::Excluded);
    let decisions = lib.decision_history(b).unwrap();
    assert_eq!(decisions.len(), 3);
    assert_eq!(decisions[0].candidate_id, a);
    assert_eq!(decisions[1].paper_id, Some(paper));
    assert_eq!(decisions[2].requested_id, b);
    assert_eq!(lib.get("10.1234/a").unwrap().paper_id, paper);
}

#[tokio::test]
async fn screening_first_publication_within_an_unselected_candidate_follows_discovery_order() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let rows=records(&lib,session,query(),br#"{"status":"ok","message-type":"work-list","message":{"items":[
        {"DOI":"10.1234/b","title":["First"],"type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/final"}]}},
        {"DOI":"10.1234/a","title":["Second"],"type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/final"}]}}
    ],"total-results":2}}"#).await;
    let candidates = lib.candidates(session, Page::default()).unwrap();
    assert_eq!(candidates.len(), 1);
    let result = lib
        .screen(
            session,
            Decision::Selected,
            &[rows[1].candidate_id.unwrap()],
        )
        .await
        .unwrap()
        .value;
    assert_eq!(result[0].outcome, Outcome::Created);
    let paper = lib.get("10.1234/a").unwrap();
    assert_eq!(paper.preprints.len(), 2);
    assert_eq!(paper.title, "First");
    assert_eq!(lib.get("10.1234/b").unwrap().paper_id, paper.paper_id);
    assert!(lib.lookup("10.1234/final").unwrap().is_none());
}

#[tokio::test]
async fn screening_competing_declarations_never_bridge_independent_candidates_or_commit_a_partial_paper()
 {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let rows=records(&lib,session,query(),br#"{"status":"ok","message-type":"work-list","message":{"items":[
        {"DOI":"10.1234/a","title":["First"],"type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/x"}]}},
        {"DOI":"10.1234/b","title":["Second"],"type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/y"}]}}
    ],"total-results":2}}"#).await;
    let a = rows[0].candidate_id.unwrap();
    lib.screen(session, Decision::Excluded, &[a]).await.unwrap();
    records(&lib,session,Query::CrossrefExact{doi:vec!["10.1234/a".into()]},br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/a","type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/y"}]}}}"#).await;
    assert_eq!(lib.candidates(session, Page::default()).unwrap().len(), 2);
    let result = lib
        .screen(session, Decision::Selected, &[a])
        .await
        .unwrap()
        .value;
    let Outcome::Conflict(c) = &result[0].outcome else {
        panic!()
    };
    assert_eq!(
        c.reason,
        crate::library::ConflictReason::CompetingPublication
    );
    assert_eq!(c.owners.len(), 3);
    assert!(c.owners.iter().all(|(_, id)| id.is_none()));
    assert_eq!(lib.candidate(a).unwrap().decision, Decision::Excluded);
    assert!(lib.list().unwrap().is_empty());
}

#[tokio::test]
async fn cites_records_incoming_works_in_order_without_default_scope() {
    use crate::provider::{openalex::Citation, pages::TargetKey};
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let query = Query::OpenAlexCitation {
        seed: TargetKey::WorkId("w2741809807".into()),
        direction: Citation::Cites,
        limit: Some(1),
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            let (r, reply) = wire.recv().await.unwrap();
            assert_eq!(r.url().path(), "/works/W2741809807");
            reply.send(Ok(response(200, br#"{"id":"https://openalex.org/W2741809807","doi":"https://doi.org/10.7717/peerj.4375"}"#))).unwrap();
            let (r, reply) = wire.recv().await.unwrap();
            let params: HashMap<_, _> = r.url().query_pairs().collect();
            assert_eq!(params["filter"], "cites:W2741809807");
            assert_eq!(params["cursor"], "*");
            assert_eq!(params["per_page"], "1");
            reply.send(Ok(response(200,br#"{"meta":{"count":30,"next_cursor":"abc"},"results":[{"id":"https://openalex.org/W3137875885","title":"Citing article","doi":"https://doi.org/10.1234/citing","referenced_works":["https://openalex.org/W2741809807"],"authorships":[],"locations":[],"locations_count":0,"is_authors_truncated":false}]}"#))).unwrap();
        }
    );
    let summary = done.unwrap();
    assert_eq!(summary.kind, "citation");
    assert!(summary.limited);
    assert_eq!((summary.retrieved, summary.new_candidates), (1, 1));
    let rel = lib.search_relations(id, Page::default()).unwrap().remove(0);
    assert_eq!(openalex_endpoints(&rel).seed_work_id, "W2741809807");
    assert_eq!(rel.direction, "incoming");
    assert_eq!(
        openalex_endpoints(&rel).work_id.as_deref(),
        Some("W3137875885")
    );
    let result = lib.search_result(rel.result_id.unwrap()).unwrap();
    assert_eq!(result.result.title.as_deref(), Some("Citing article"));
    assert_eq!(
        lib.search_history(session, Page::default()).unwrap().len(),
        1
    );
    assert!(lib.list().unwrap().is_empty());
}

#[tokio::test]
async fn raw_references_preserve_unresolved_text_and_duplicate_links_after_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let query = Query::OpenAlexCitation {
        seed: pages::TargetKey::Doi("doi:10.7717/PeerJ.4375".into()),
        direction: openalex::Citation::RawReferences,
        limit: None,
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            let (r, reply) = wire.recv().await.unwrap();
            assert_eq!(r.url().path(), "/works/doi:10.7717%2Fpeerj.4375");
            reply.send(Ok(response(200,br#"{"id":"https://openalex.org/W2741809807","doi":"https://doi.org/10.7717/peerj.4375"}"#))).unwrap();
            let (r, reply) = wire.recv().await.unwrap();
            assert_eq!(
                r.url().as_str(),
                "https://api.openalex.org/works/W2741809807/references"
            );
            reply.send(Ok(response(200,br#"{"references":[
              {"raw_reference_string":"Unmatched text","work_id":null,"raw_doi":null},
              {"raw_reference_string":null,"work_id":"https://openalex.org/W42","raw_doi":"https://doi.org/10.1234/original"},
              {"raw_reference_string":"Second line","work_id":"https://openalex.org/W42","raw_doi":null}
            ]}"#))).unwrap();
        }
    );
    let summary = done.unwrap();
    assert_eq!(summary.state, State::Completed);
    assert_eq!((summary.retrieved, summary.new_candidates), (3, 0));
    let again = Library::in_app_dir(tmp.path());
    let rows = again.search_relations(id, Page::default()).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        openalex_endpoints(&rows[0]).raw_reference_string.as_deref(),
        Some("Unmatched text")
    );
    assert_eq!(rows[0].problem, Some(pages::Problem::MissingWork));
    assert_eq!(
        openalex_endpoints(&rows[1]).raw_doi.as_deref(),
        Some("https://doi.org/10.1234/original")
    );
    assert_eq!(
        openalex_endpoints(&rows[1]).work_id,
        openalex_endpoints(&rows[2]).work_id
    );
    assert_eq!(rows[2].index, 2);
    assert!(rows.iter().all(|r| r.result_id.is_none()
        && r.direction == "outgoing"
        && r.basis == "raw_references"));
    assert!(
        again
            .search_results(id, false, Page::default())
            .unwrap()
            .is_empty()
    );
    assert!(
        again
            .candidates(session, Page::default())
            .unwrap()
            .is_empty()
    );
    again.delete_session(session).unwrap();
    assert_eq!(
        again
            .search_relations(id, Page::default())
            .unwrap_err()
            .kind,
        ErrorKind::SearchNotFound
    );
}

#[tokio::test]
async fn outgoing_resolution_keeps_original_slots_for_repeated_and_missing_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let query = Query::OpenAlexCitation {
        seed: pages::TargetKey::WorkId("W1".into()),
        direction: openalex::Citation::ReferencedWorks,
        limit: Some(4),
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200,br#"{"id":"https://openalex.org/W1","referenced_works_count":5,
                "referenced_works":["https://openalex.org/W4","https://openalex.org/W2","https://openalex.org/W4","https://openalex.org/W3","https://openalex.org/W5"]}"#))).unwrap();
            let (r, reply) = wire.recv().await.unwrap();
            let params: HashMap<_, _> = r.url().query_pairs().collect();
            assert_eq!(params["filter"], "ids.openalex:W4|W2|W3");
            assert_eq!(lib.search_relations(id, Page::default()).unwrap().len(), 4);
            assert_eq!(lib.search_status(id).unwrap().retrieved, 4);
            reply.send(Ok(response(200,br#"{"meta":{"count":2},"results":[
            {"id":"https://openalex.org/W3","title":"Three","doi":"https://doi.org/10.1234/three","authorships":[],"locations_count":1,"locations":[{"id":"doi:10.1234/three"}],"primary_location":{"id":"doi:10.1234/three"}},
            {"id":"https://openalex.org/W4","title":"Four","doi":"https://doi.org/10.1234/four","authorships":[],"locations_count":1,"locations":[{"id":"doi:10.1234/four"}],"primary_location":{"id":"doi:10.1234/four"}}
            ]}"#))).unwrap();
        }
    );
    let summary = done.unwrap();
    assert_eq!(summary.state, State::Partial);
    assert!(summary.limited);
    assert_eq!(
        (summary.retrieved, summary.valid, summary.new_candidates),
        (4, 3, 2)
    );
    let rows = lib.search_relations(id, Page::default()).unwrap();
    let counts = serde_json::to_value(&summary).unwrap();
    assert_eq!(counts["relations"], 4);
    assert_eq!(counts["unresolved_relations"], 1);
    let original = serde_json::to_value(&rows[3]).unwrap();
    assert_eq!(original["group"], 0);
    assert_eq!(original["page"], 0);
    assert_eq!(original["index"], 3);
    assert_eq!(openalex_endpoints(&rows[1]).work_id.as_deref(), Some("W2"));
    assert!(rows[1].result_id.is_none());
    assert_eq!(rows[1].problem, Some(pages::Problem::UnresolvedWork));
    let results = lib.search_results(id, false, Page::default()).unwrap();
    assert_eq!(
        results
            .iter()
            .map(|r| r.title.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["Four", "Four", "Three"]
    );
    assert_eq!(results[0].candidate_id, results[1].candidate_id);
    assert_eq!(rows[2].result_id, Some(results[1].result_id));
    assert_eq!(rows[3].result_id, Some(results[2].result_id));
    assert!(lib.list().unwrap().is_empty());
}

#[tokio::test]
async fn related_keeps_similarity_even_when_resolution_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let query = Query::OpenAlexRelated {
        seed: pages::TargetKey::WorkId("W1".into()),
        limit: None,
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200,br#"{"id":"https://openalex.org/W1","referenced_works":["https://openalex.org/W2"],"related_works":["https://openalex.org/W3"]}"#))).unwrap();
            let (req, reply) = wire.recv().await.unwrap();
            assert!(
                req.url()
                    .query_pairs()
                    .any(|(k, v)| k == "filter" && v == "ids.openalex:W3")
            );
            reply.send(Ok(response(403, b""))).unwrap();
        }
    );
    let summary = done.unwrap();
    assert_eq!(summary.state, State::Partial);
    assert_eq!(summary.kind, "related");
    let rel = Library::in_app_dir(tmp.path())
        .search_relations(id, Page::default())
        .unwrap()
        .remove(0);
    assert_eq!(rel.basis, "related_works");
    assert_eq!(rel.direction, "related");
    assert_eq!(openalex_endpoints(&rel).work_id.as_deref(), Some("W3"));
    assert_eq!(
        rel.problem,
        Some(pages::Problem::Transport(
            crate::provider::Failure::NoAccess
        ))
    );
    assert!(rel.result_id.is_none());
    assert!(lib.list().unwrap().is_empty());
}

#[tokio::test]
async fn relation_seed_requires_the_requested_work_or_top_level_doi() {
    use pages::{Problem, TargetKey};
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    for (seed, problem) in [
        (TargetKey::WorkId("W1".into()), Problem::UnexpectedWork),
        (
            TargetKey::Doi("10.48550/arxiv.1102.1523".into()),
            Problem::UnexpectedDoi,
        ),
    ] {
        let id = Uuid::new_v4();
        let query = Query::OpenAlexRelated { seed, limit: None };
        let (done, ()) = tokio::join!(
            lib.execute_search(session, id, query, &client, Wait::default()),
            async {
                let (_, reply) = wire.recv().await.unwrap();
                reply.send(Ok(response(200,br#"{"id":"https://openalex.org/W2146292423","doi":"https://doi.org/10.1109/mcse.2011.37",
                "locations":[{"doi":"https://doi.org/10.48550/arxiv.1102.1523"}],"related_works":[]}"#))).unwrap();
            }
        );
        let summary = done.unwrap();
        assert_eq!(summary.state, State::Failed);
        assert_eq!(summary.first_problem, Some(problem));
        assert!(
            lib.search_relations(id, Page::default())
                .unwrap()
                .is_empty()
        );
    }
    assert!(lib.candidates(session, Page::default()).unwrap().is_empty());
}

#[tokio::test]
async fn deleting_session_during_related_resolution_prevents_late_discovery() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let query = Query::OpenAlexRelated {
        seed: pages::TargetKey::WorkId("W1".into()),
        limit: None,
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200,br#"{"id":"https://openalex.org/W1","related_works":["https://openalex.org/W3"]}"#))).unwrap();
            let (_, reply) = wire.recv().await.unwrap();
            assert_eq!(lib.search_relations(id, Page::default()).unwrap().len(), 1);
            lib.delete_session(session).unwrap();
            let _=reply.send(Ok(response(200,br#"{"meta":{"count":1},"results":[{"id":"https://openalex.org/W3","title":"Late"}]}"#)));
        }
    );
    assert_eq!(done.unwrap_err().kind, ErrorKind::SearchSessionNotFound);
    assert_eq!(
        lib.search_relations(id, Page::default()).unwrap_err().kind,
        ErrorKind::SearchNotFound
    );
    assert!(lib.list().unwrap().is_empty());
}

#[tokio::test]
async fn empty_relation_list_preserves_the_verified_seed_from_a_doi() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let query = Query::OpenAlexRelated {
        seed: pages::TargetKey::Doi("10.1234/abc".into()),
        limit: None,
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200,br#"{"id":"https://openalex.org/W1","doi":"https://doi.org/10.1234/abc","related_works":[]}"#))).unwrap();
        }
    );
    assert_eq!(done.unwrap().state, State::Completed);
    let search = lib.search(id).unwrap();
    assert_eq!(search.groups[0].total, Some(0));
    let seed = &search.groups[0].targets[0];
    assert_eq!(seed.key, pages::TargetKey::WorkId("W1".into()));
    assert_eq!(seed.status, crate::library::LookupStatus::Matched);
    assert!(
        lib.search_relations(id, Page::default())
            .unwrap()
            .is_empty()
    );
}

fn work_query() -> Query {
    Query::OpenAlexExact {
        work_id: vec!["W1".into()],
        doi: vec![],
    }
}

const WORK:&[u8]=br#"{"meta":{"count":1},"results":[{"id":"W1","title":"Article","doi":"10.1234/a","type":"article","authorships":[],"locations_count":1,"primary_location":{"id":"doi:10.1234/a","source":{"type":"journal"}},"locations":[{"id":"doi:10.1234/a","source":{"type":"journal"}}]}]}"#;

#[tokio::test]
async fn screening_keeps_admission_and_automatic_responsibility_when_no_executor_can_accept_it() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let id = records(&lib, s, work_query(), WORK).await[0]
        .candidate_id
        .unwrap();
    let result = lib.screen(s, Decision::Selected, &[id]).await.unwrap();
    let paper = result.value[0].paper_id.unwrap();
    assert_eq!(result.warnings.len(), 1);
    let completion = result.value[0].completion_id.unwrap();
    assert_eq!(lib.candidate(id).unwrap().decision, Decision::Selected);
    let again = lib.screen(s, Decision::Selected, &[id]).await.unwrap();
    assert_eq!(again.value[0].paper_id, Some(paper));
    assert!(again.value[0].completion_id.is_none());
    lib.delete_session(s).unwrap();
    let history = lib.completion_history(paper, Page::default()).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].completion_id, completion);
    assert_eq!(
        history[0].delivery,
        crate::library::completion::Delivery::Blocked
    );
    assert!(history[0].delivery_cause.is_some());
    assert_eq!(lib.get("10.1234/a").unwrap().paper_id, paper);
}

#[tokio::test]
async fn screening_rediscovery_promotes_an_excluded_paper_and_only_schedules_new_targets() {
    use crate::library::{Admission, Metadata, Publication, PublicationType};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let draft = lib
        .admit(Publication {
            doi: Some("10.1234/draft"),
            title: Some("Draft"),
            metadata: Metadata {
                publication_type: Some(PublicationType::Preprint),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    let Admission::Created(paper) = draft else {
        panic!()
    };
    let id = records(&lib, s, work_query(), WORK).await[0]
        .candidate_id
        .unwrap();
    lib.screen(s, Decision::Excluded, &[id]).await.unwrap();
    lib.admit(Publication {
        doi: Some("10.1234/draft"),
        published_dois: &["10.1234/a"],
        metadata: Metadata {
            publication_type: Some(PublicationType::Preprint),
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    for _ in 0..2 {
        records(&lib, s, work_query(), WORK).await;
        assert_eq!(lib.candidate(id).unwrap().decision, Decision::Excluded);
        let updated = lib.get("10.1234/a").unwrap();
        assert_eq!(updated.paper_id, paper.paper_id);
        assert_eq!(updated.title, "Article");
        let tasks = lib
            .completion_history(paper.paper_id, Page::default())
            .unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(
            tasks[0].current.as_ref().unwrap().key,
            crate::library::LookupTarget::Direct(Identifier::Doi("10.1234/a".into()))
        );
    }
}

const CLUE: &[u8] = br#"{"meta":{"count":1},"results":[{"id":"W1","title":"Article"}]}"#;
#[tokio::test]
async fn screening_verifies_a_work_clue_once_without_changing_its_original_search() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let rows = records(&lib, s, work_query(), CLUE).await;
    let id = rows[0].candidate_id.unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let (done, ()) = tokio::join!(
        lib.verify_candidate(s, id, &client, Wait::default()),
        async {
            let (req, reply) = wire.recv().await.unwrap();
            assert!(
                req.url()
                    .query_pairs()
                    .any(|(k, v)| k == "filter" && v == "ids.openalex:W1")
            );
            reply.send(Ok(response(200, WORK))).unwrap();
        }
    );
    assert_eq!(done.unwrap(), None);
    let selected = lib
        .screen(s, Decision::Selected, &[id])
        .await
        .unwrap()
        .value;
    assert_eq!(selected[0].outcome, Outcome::Created);
    assert_eq!(lib.candidate(id).unwrap().doi.as_deref(), Some("10.1234/a"));
    assert_eq!(lib.search_history(s, Page::default()).unwrap().len(), 1);
    assert!(
        lib.search_result(rows[0].result_id)
            .unwrap()
            .evidence
            .unwrap()
            .doi
            .is_none()
    );
}

#[tokio::test]
async fn screening_never_borrows_the_work_primary_doi_for_a_conference_clue() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let rows=records(&lib,s,work_query(),br#"{"meta":{"count":1},"results":[{"id":"W1","title":"Article","authorships":[],"locations_count":1,"primary_location":{"source":{"id":"S1","type":"conference"}},"locations":[{"source":{"id":"S1","type":"conference"}}]}]}"#).await;
    let id = rows[0].candidate_id.unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let (done, ()) = tokio::join!(
        lib.verify_candidate(s, id, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200, WORK))).unwrap();
        }
    );
    done.unwrap();
    assert!(lib.candidate(id).unwrap().doi.is_none());
    assert!(lib.list().unwrap().is_empty());
}

#[tokio::test]
async fn screening_deletion_withdraws_a_waiting_verification() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let id = records(&lib, s, work_query(), CLUE).await[0]
        .candidate_id
        .unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let (done, ()) = tokio::join!(
        lib.verify_candidate(s, id, &client, Wait::default()),
        async {
            let (_, mut reply) = wire.recv().await.unwrap();
            lib.delete_session(s).unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(2), reply.closed())
                .await
                .unwrap();
        }
    );
    assert_eq!(done.unwrap_err().kind, ErrorKind::SearchSessionNotFound);
    assert!(lib.list().unwrap().is_empty());
    assert!(lib.candidate(id).is_err());
}

#[tokio::test]
async fn screening_failed_verification_is_an_item_problem_and_leaves_the_decision_intact() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let clue = records(&lib, s, work_query(), CLUE).await[0]
        .candidate_id
        .unwrap();
    let known = records(&lib, s, query(), BATCH).await[0]
        .candidate_id
        .unwrap();
    lib.screen(s, Decision::Excluded, &[clue]).await.unwrap();
    let result = lib
        .screen(s, Decision::Selected, &[clue, known])
        .await
        .unwrap()
        .value;
    assert_eq!(result[0].outcome, Outcome::VerificationUnavailable);
    assert_eq!(lib.candidate(clue).unwrap().decision, Decision::Excluded);
    assert_eq!(result[1].outcome, Outcome::Created);
}

#[tokio::test]
async fn screening_rechecks_live_owners_for_promotion_supplement_and_conflict_in_one_batch() {
    use crate::library::{Admission, Metadata, Publication, PublicationType};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let rows=records(&lib,s,Query::CrossrefExact{doi:vec!["10.1234/a".into(),"10.1234/b".into(),"10.1234/c".into()]},br#"{"status":"ok","message-type":"work-list","message":{"items":[
        {"DOI":"10.1234/a","title":["Formal"],"type":"journal-article","relation":{"has-preprint":[{"id-type":"doi","id":"10.1234/x"}]}},
        {"DOI":"10.1234/b","title":["Conflict"],"type":"journal-article","relation":{"has-preprint":[{"id-type":"doi","id":"10.1234/y"}]}},
        {"DOI":"10.1234/c","title":["Supplement"],"type":"journal-article","abstract":"New abstract"}
    ],"total-results":3}}"#).await;
    let seed = |doi, kind| {
        let Admission::Created(p) = lib
            .admit(Publication {
                doi: Some(doi),
                title: Some("Existing"),
                metadata: Metadata {
                    publication_type: Some(kind),
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap()
        else {
            panic!()
        };
        p.paper_id
    };
    let x = seed("10.1234/x", PublicationType::Preprint);
    let y = seed("10.1234/y", PublicationType::Preprint);
    let b = seed("10.1234/b", PublicationType::Journal);
    let c = seed("10.1234/c", PublicationType::Journal);
    let ids = rows
        .iter()
        .map(|r| r.candidate_id.unwrap())
        .collect::<Vec<_>>();
    let result = lib.screen(s, Decision::Selected, &ids).await.unwrap().value;
    assert_eq!(result[0].outcome, Outcome::Promoted);
    assert_eq!(result[0].paper_id, Some(x));
    let Outcome::Conflict(ref conflict) = result[1].outcome else {
        panic!()
    };
    assert_eq!(
        conflict.reason,
        crate::library::ConflictReason::MultipleOwners
    );
    assert_eq!(
        conflict
            .owners
            .iter()
            .filter_map(|(_, id)| *id)
            .collect::<Vec<_>>(),
        [b, y]
    );
    assert_eq!(lib.candidate(ids[1]).unwrap().decision, Decision::Pending);
    assert!(
        lib.get("10.1234/b")
            .unwrap()
            .bibliography
            .coverage
            .is_empty()
    );
    assert_eq!(result[2].outcome, Outcome::Supplemented);
    assert_eq!(result[2].paper_id, Some(c));
}

#[tokio::test]
async fn screening_verifies_the_unique_conference_position_even_if_the_primary_record_changed() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let rows=records(&lib,s,work_query(),br#"{"meta":{"count":1},"results":[{"id":"W1","title":"Article","authorships":[],"locations_count":1,"primary_location":{"source":{"id":"S1","type":"conference"}},"locations":[{"source":{"id":"S1","type":"conference"}}]}]}"#).await;
    let id = rows[0].candidate_id.unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let (done, ()) = tokio::join!(
        lib.verify_candidate(s, id, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200,br#"{"meta":{"count":1},"results":[{"id":"W1","title":"Article","type":"article","doi":"10.1234/a","authorships":[],"locations_count":2,"primary_location":{"id":"doi:10.1234/a","source":{"type":"journal"}},"locations":[{"id":"doi:10.1234/a","source":{"type":"journal"}},{"doi":"10.1234/b","version":"publishedVersion","source":{"type":"conference","id":"S1"}}]}]}"#))).unwrap();
        }
    );
    assert_eq!(done.unwrap(), None);
    assert_eq!(lib.candidate(id).unwrap().doi.as_deref(), Some("10.1234/b"));
    let selected = lib
        .screen(s, Decision::Selected, &[id])
        .await
        .unwrap()
        .value;
    assert_eq!(
        selected[0].paper_id,
        Some(lib.get("10.1234/b").unwrap().paper_id)
    );
    assert!(lib.lookup("10.1234/a").unwrap().is_none());
}

#[tokio::test]
async fn screening_distinguishes_unresolved_clues_from_unmatched_and_live_identities() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let clue = records(&lib, s, work_query(), CLUE).await[0]
        .candidate_id
        .unwrap();
    let direct = records(&lib, s, work_query(), WORK).await[0]
        .candidate_id
        .unwrap();
    assert_eq!(
        lib.candidate(clue).unwrap().match_status,
        MatchStatus::CluesOnly
    );
    assert_eq!(
        lib.candidate(direct).unwrap().match_status,
        MatchStatus::Unmatched
    );
    lib.screen(s, Decision::Selected, &[direct]).await.unwrap();
    assert_eq!(
        lib.candidate(direct).unwrap().match_status,
        MatchStatus::Matched
    );
    assert_eq!(
        lib.candidate(clue).unwrap().match_status,
        MatchStatus::CluesOnly
    );
}

#[tokio::test]
async fn screening_promotion_can_merge_a_saved_batch_during_admission() {
    for draft_first in [false, true] {
        use crate::library::{Metadata, Publication, PublicationType};
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let rows=records(&lib,session,query(),br#"{"status":"ok","message-type":"work-list","message":{"items":[
        {"DOI":"10.1234/a","title":["Unclassified"]},
        {"DOI":"10.1234/b","title":["Final"],"type":"journal-article","relation":{"has-preprint":[{"id-type":"doi","id":"10.1234/a"}]}}
    ],"total-results":2}}"#).await;
        let a = rows[0].candidate_id.unwrap();
        let b = rows[1].candidate_id.unwrap();
        assert_ne!(a, b);
        lib.admit(Publication {
            title: Some("Draft"),
            doi: Some("10.1234/a"),
            metadata: Metadata {
                publication_type: Some(PublicationType::Preprint),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
        let requested = if draft_first { [a, b] } else { [b, a] };
        let result = lib
            .screen(session, Decision::Selected, &requested)
            .await
            .unwrap()
            .value;
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].requested_ids, requested);
        assert_eq!(result[0].candidate_id, Some(a));
        assert_eq!(result[0].outcome, Outcome::Promoted);
        assert_eq!(lib.candidate(b).unwrap().decision, Decision::Selected);
        assert_eq!(lib.decision_history(b).unwrap().len(), 1);
        assert_eq!(
            result[0].paper_id,
            Some(lib.get("10.1234/b").unwrap().paper_id)
        );
        let completion = lib
            .completion_status(result[0].completion_id.unwrap())
            .unwrap();
        assert_eq!(completion.paper_id, result[0].paper_id.unwrap());
        assert_eq!(
            result[0].delivery,
            Some(crate::library::completion::Delivery::Blocked)
        );
    }
}

#[tokio::test]
async fn screening_competing_claims_during_rediscovery() {
    use crate::library::{Metadata, Publication, PublicationType};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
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
    let q = || Query::CrossrefExact {
        doi: vec!["10.1234/a".into()],
    };
    let a=records(&lib,s,q(),br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/a","title":["Draft"],"type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/c"}]}}}"#).await[0].candidate_id.unwrap();
    let second = records(&lib,s,q(),br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/a","title":["Draft"],"type":"posted-content","subtype":"preprint","relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/b"}]}}}"#).await;
    assert!(second[0].conflict.is_some());
    assert_eq!(second[0].paper_id, None);
    assert_eq!(lib.original_results(a).unwrap().len(), 2);
    assert_eq!(
        lib.candidate(a).unwrap().match_status,
        MatchStatus::Conflict
    );
    assert!(
        lib.lookup("10.1234/a").unwrap().is_none(),
        "conflicting draft was actually bound to b"
    );
}

#[tokio::test]
async fn secondary_location_doi_is_partial_without_empty_coverage() {
    use crate::library::{LookupStatus, Metadata, Publication, PublicationType};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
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
    let q = Query::OpenAlexExact {
        work_id: vec![],
        doi: vec!["10.1234/a".into(), "10.1234/b".into()],
    };
    let rows=records(&lib,s,q,br#"{"meta":{"count":1},"results":[{"id":"W1","title":"Article","type":"article","doi":"10.1234/a","authorships":[],"locations_count":2,"primary_location":{"id":"doi:10.1234/a","source":{"type":"journal"}},"locations":[{"id":"doi:10.1234/a","source":{"type":"journal"}},{"id":"doi:10.1234/b","version":"publishedVersion","source":{"type":"conference","id":"S1"}}]}]}"#).await;
    let search = lib.search(rows[0].search_id).unwrap();
    let target = &search.groups[0].targets[1];
    assert_eq!(target.status, LookupStatus::Partial);
    assert_eq!(target.location_matches[0].index, 1);
    assert!(
        lib.get("10.1234/b")
            .unwrap()
            .bibliography
            .coverage
            .is_empty()
    );
}

#[tokio::test]
async fn verifying_an_older_clue_keeps_the_latest_occurrence_after_merge() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let clue = records(&lib, session, work_query(), CLUE).await.remove(0);
    let newer = records(&lib, session, Query::CrossrefExact {doi: vec!["10.1234/a".into()]},
        br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/a","title":["Later article"],"type":"journal-article"}}"#).await.remove(0);
    let id = clue.candidate_id.unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let (done, ()) = tokio::join!(
        lib.verify_candidate(session, id, &client, Wait::default()),
        async {
            wire.recv()
                .await
                .unwrap()
                .1
                .send(Ok(response(200, WORK)))
                .unwrap();
        }
    );
    assert_eq!(done.unwrap(), None);
    let current = lib.candidate(newer.candidate_id.unwrap()).unwrap();
    assert_eq!(current.candidate_id, id);
    assert_eq!(current.latest_result, newer.result_id);
    assert_eq!(
        lib.candidate_evidence(id).unwrap().title.as_deref(),
        Some("Later article")
    );
}

#[tokio::test]
async fn screening_reselect_after_deletion() {
    use crate::library::{Metadata, Publication, PublicationType};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let rows = records(&lib,s,query(),br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/a","title":["Draft"],"type":"posted-content","subtype":"preprint"},{"DOI":"10.1234/b","title":["Final"],"type":"journal-article"}],"total-results":2}}"#).await;
    let a = rows[0].candidate_id.unwrap();
    let b = rows[1].candidate_id.unwrap();
    let id = lib.screen(s, Decision::Selected, &[b]).await.unwrap().value[0]
        .paper_id
        .unwrap();
    lib.admit(Publication {
        title: Some("Draft"),
        doi: Some("10.1234/a"),
        published_dois: &["10.1234/b"],
        metadata: Metadata {
            publication_type: Some(PublicationType::Preprint),
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        lib.candidate(a).unwrap().candidate_id,
        lib.candidate(b).unwrap().candidate_id
    );
    lib.save_note(id, &lib.read_note(id).unwrap(), "Old note")
        .unwrap();
    lib.delete(id, lib.delete_preview(id).unwrap().revision)
        .unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let result = lib.screen(s, Decision::Selected, &[b]).await.unwrap().value;
    assert_eq!(result[0].outcome, Outcome::Created);
    let new = result[0].paper_id.unwrap();
    assert_ne!(id, new);
    assert_eq!(lib.get("10.1234/a").unwrap().paper_id, new);
    assert_eq!(lib.get("10.1234/b").unwrap().paper_id, new);
    assert!(lib.read_note(new).unwrap().markdown.is_empty());
    assert!(!lib.decision_history(a).unwrap()[0].paper_exists);
    assert!(
        lib.search_result(rows[0].result_id)
            .unwrap()
            .evidence
            .unwrap()
            .published_dois
            .is_empty()
    );
}

#[tokio::test]
async fn a_later_store_failure_reports_settled_receipts_warnings_and_failed_id() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let rows = records(
        &lib,
        session,
        query(),
        br#"{"status":"ok","message-type":"work-list","message":{"items":[
        {"DOI":"10.1234/a","title":["First"]},{"DOI":"10.1234/b","title":["Second"]}
    ],"total-results":2}}"#,
    )
    .await;
    let a = rows[0].candidate_id.unwrap();
    let b = rows[1].candidate_id.unwrap();
    Connection::open(&lib.path)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER reject_second BEFORE INSERT ON screening_decisions
         WHEN EXISTS(SELECT 1 FROM screening_decisions)
         BEGIN SELECT RAISE(ABORT,'second decision rejected'); END;",
        )
        .unwrap();
    let err = lib
        .screen(session, Decision::Selected, &[a, b])
        .await
        .err()
        .unwrap();
    let report = serde_json::to_value(err).unwrap();
    assert_eq!(report["failed_id"], b.to_string());
    assert_eq!(report["session_id"], session.to_string());
    assert_eq!(
        report["settled"][0]["paper_id"],
        lib.get("10.1234/a").unwrap().paper_id.to_string()
    );
    assert_eq!(report["settled"][0]["requested_ids"][0], a.to_string());
    assert_eq!(report["settled"][0]["delivery"], "blocked");
    assert_eq!(
        report["warnings"][0]["completion_id"],
        report["settled"][0]["completion_id"]
    );
    assert!(
        report["cause"]
            .as_str()
            .unwrap()
            .contains("second decision rejected")
    );
    assert_eq!(lib.candidate(a).unwrap().decision, Decision::Selected);
    assert_eq!(lib.candidate(b).unwrap().decision, Decision::Pending);
    assert!(lib.lookup("10.1234/b").unwrap().is_none());
}

#[tokio::test]
async fn local_search_failure_retains_committed_pages_and_its_cause() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let (client, mut wire) = controlled(tmp.path());
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query(), &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200,br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/a"}],"total-results":2,"next-cursor":"next"}}"#))).unwrap();
            let (_, reply) = wire.recv().await.unwrap();
            Connection::open(&lib.path)
                .unwrap()
                .execute_batch(
                    "CREATE TRIGGER reject_page BEFORE INSERT ON search_results
                 BEGIN SELECT RAISE(ABORT,'rejected page'); END;",
                )
                .unwrap();
            reply.send(Ok(response(200,br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/b"}],"total-results":2}}"#))).unwrap();
        }
    );
    assert!(done.is_err());
    let status = Library::in_app_dir(tmp.path()).search_status(id).unwrap();
    assert_eq!(status.state, State::Partial);
    assert_eq!(status.retrieved, 1);
    assert_eq!(
        lib.search_results(id, false, Page::default())
            .unwrap()
            .len(),
        1
    );
    assert!(
        serde_json::to_value(status.execution_problem).unwrap()["local_failure"]
            .as_str()
            .unwrap()
            .contains("rejected page")
    );
    assert!(status.finished_at_ms.is_some());
}

mod pmlr;

fn openalex_endpoints(relation: &pages::Relation) -> &openalex::Endpoints {
    match &relation.native {
        pages::RelationEvidence::OpenAlex(e) => e,
        _ => panic!("expected OpenAlex endpoints"),
    }
}

#[tokio::test]
async fn opencitations_references_retain_both_endpoints_until_explicit_doi_lookup() {
    use serde_json::{json, to_value};
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let query = serde_json::from_value(json!({
        "kind": "opencitations_citation", "seed": {"doi":"doi:10.7717/PeerJ-CS.421"},
        "direction":"references"
    }))
    .unwrap();
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            let (req, reply) = wire.recv().await.unwrap();
            assert_eq!(
                req.url().path(),
                "/index/v2/references/doi:10.7717%2Fpeerj-cs.421"
            );
            // Index v2 response to 10.7717/peerj-cs.421, first row.
            reply
                .send(Ok(response(200, opencitations::REFERENCES_SAMPLE)))
                .unwrap();
        }
    );
    let summary = done.unwrap();
    assert_eq!(summary.state, State::Completed);
    assert_eq!(
        (
            summary.relations,
            summary.unresolved_relations,
            summary.valid,
            summary.distinct_candidates
        ),
        (1, 1, 0, 0)
    );
    let lib = Library::in_app_dir(tmp.path());
    assert!(lib.list().unwrap().is_empty());
    assert!(
        lib.search_results(id, false, Page::default())
            .unwrap()
            .is_empty()
    );
    assert!(lib.candidates(session, Page::default()).unwrap().is_empty());
    let history = || to_value(lib.search_relations(id, Page::default()).unwrap()).unwrap();
    let before = history();
    let r = &before[0];
    assert_eq!(r["direction"], "outgoing");
    assert_eq!(r["oci"], "06101801781-06101802023");
    assert_eq!(
        r["citing"]["identifiers"][2],
        json!({"namespace":"openalex","value":"W3134956838"})
    );
    assert_eq!(
        r["cited"]["identifiers"][2]["value"],
        "10.7287/peerj.preprints.26727v1"
    );
    assert_eq!(r["creation"], "2021-03-10");
    assert_eq!(r["timespan"], "P2Y5M21D");
    assert_eq!(r["journal_sc"], true);
    assert_eq!(r["author_sc"], false);
    let doi = r["cited"]["identifiers"][3]["value"].as_str().unwrap();
    let exact = Query::CrossrefExact {
        doi: vec![doi.into()],
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, Uuid::new_v4(), exact, &client, Wait::default()),
        async {
            let (req, reply) = wire.recv().await.unwrap();
            assert_eq!(req.url().path(), "/works/10.7717%2Fpeerj-cs.163");
            reply.send(Ok(response(200,br#"{"status":"ok","message-type":"work","message":{"DOI":"10.7717/peerj-cs.163","type":"journal-article","title":["Article"]}}"#))).unwrap();
        }
    );
    assert_eq!(done.unwrap().new_candidates, 1);
    assert_eq!(history(), before);
    assert_eq!(
        lib.search_history(session, Page::default()).unwrap().len(),
        2
    );
    assert!(wire.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn opencitations_incoming_validates_seed_and_keeps_unresolved_slots_under_limit() {
    use serde_json::{json, to_value};
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    for (seed, path) in [
        (
            json!({"doi":"10.7717/PeerJ-CS.421"}),
            "doi:10.7717%2Fpeerj-cs.421",
        ),
        (json!({"pmid":"33817056"}), "pmid:33817056"),
        (json!({"omid":"br/06101801781"}), "omid:br%2F06101801781"),
    ] {
        let id = Uuid::new_v4();
        let query = serde_json::from_value(json!({
            "kind":"opencitations_citation","direction":"citations", "seed":seed,"limit":5
        }))
        .unwrap();
        let (done, ()) = tokio::join!(
            lib.execute_search(session, id, query, &client, Wait::default()),
            async {
                let (req, reply) = wire.recv().await.unwrap();
                assert_eq!(req.url().path(), format!("/index/v2/citations/{path}"));
                reply.send(Ok(response(200,br#"[
                  {"oci":"060264249-06101801781","citing":"omid:br/060264249 doi:10.48366/r109904","cited":"omid:br/06101801781 doi:10.7717/peerj-cs.421 pmid:33817056","creation":"2021","timespan":"P0Y","journal_sc":"","author_sc":"no"},
                  {"oci":"060264249-06101801781","citing":"omid:br/060264249","cited":"omid:br/06101801781 doi:10.7717/peerj-cs.421 pmid:33817056"},
                  {"oci":"06101801781-060264249","citing":"omid:br/06101801781 doi:10.7717/peerj-cs.421 pmid:33817056","cited":"omid:br/060264249"},
                  {"oci":"0610123-06101801781","citing":"","cited":"omid:br/06101801781 doi:10.7717/peerj-cs.421 pmid:33817056"},
                  null,
                  {"oci":"06103952512-06101801781","citing":"omid:br/06103952512","cited":"omid:br/06101801781 doi:10.7717/peerj-cs.421 pmid:33817056"}
                ]"#))).unwrap();
            }
        );
        let summary = done.unwrap();
        assert_eq!(summary.state, State::Partial);
        assert_eq!(
            (
                summary.retrieved,
                summary.relations,
                summary.unresolved_relations,
                summary.valid
            ),
            (5, 5, 5, 0)
        );
        assert!(summary.limited);
        let detail = lib.search(id).unwrap();
        assert_eq!(detail.groups[0].total, Some(6));
        assert_eq!(to_value(detail.query).unwrap()["seed"], seed);
        let rows = to_value(lib.search_relations(id, Page::default()).unwrap()).unwrap();
        assert_eq!(rows[0]["direction"], "incoming");
        assert_eq!(rows[0]["creation"], "2021");
        assert_eq!(rows[0]["author_sc"], false);
        assert!(rows[0]["journal_sc"].is_null());
        assert_eq!(rows[1]["problem"], "duplicate");
        assert_eq!(rows[2]["problem"], "unexpected_seed");
        assert_eq!(rows[3]["problem"], "missing_endpoint");
        assert_eq!(rows[4]["problem"], "invalid_response");
        assert_eq!(
            lib.search_relations(
                id,
                Page {
                    offset: 4,
                    limit: 1
                }
            )
            .unwrap()[0]
                .index,
            4
        );
    }
}

#[tokio::test(start_paused = true)]
async fn opencitations_only_a_successful_array_can_confirm_an_empty_search() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    for (status, body) in [
        (404, b"[]".as_slice()),
        (200, br#"{"error":"unavailable"}"#),
        (200, br#"[{"error":"invalid identifier"}]"#),
        (200, b"<html>maintenance</html>"),
        (200, b""),
        (200, b"[1,null,{}]"),
        (200, b"[]"),
    ] {
        let id = Uuid::new_v4();
        let query = Query::OpenCitationsCitation {
            seed: opencitations::Seed::Omid("br/06101801781".into()),
            direction: opencitations::Direction::References,
            limit: None,
        };
        let (done, ()) = tokio::join!(
            lib.execute_search(session, id, query, &client, Wait::default()),
            async {
                if status == 200 && body == b"[]" {
                    wire.recv()
                        .await
                        .unwrap()
                        .1
                        .send(Ok(response(503, b"down")))
                        .unwrap();
                }
                wire.recv()
                    .await
                    .unwrap()
                    .1
                    .send(Ok(response(status, body)))
                    .unwrap();
            }
        );
        let summary = done.unwrap();
        let group = &lib.search(id).unwrap().groups[0];
        if status == 200 && body == b"[]" {
            assert_eq!(summary.state, State::Completed);
            assert_eq!(group.total, Some(0));
        } else {
            assert_eq!(summary.state, State::Failed);
            assert_eq!(group.total, None);
            assert!(summary.first_problem.is_some());
        }
        assert_eq!(summary.relations, 0);
    }
}

#[tokio::test]
async fn opencitations_outgoing_never_accepts_reversed_seeds_or_malformed_claims_as_verified() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let query = Query::OpenCitationsCitation {
        seed: opencitations::Seed::Pmid("33817056".into()),
        direction: opencitations::Direction::References,
        limit: None,
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            wire.recv()
                .await
                .unwrap()
                .1
                .send(Ok(response(
                    200,
                    br#"[
                {"oci":"06101802023-06101801781","cited":"pmid:33817056","citing":"pmid:33816816"},
                {"oci":"bad","citing":"pmid:33817056","cited":"pmid:33816816"},
                {"citing":"pmid:33817056","cited":"pmid:33816816"},
                {"oci":"06101801781-06101802023","citing":"pmid:33817056","cited":"pmid:33816816"},
                {"error":"upstream unavailable"}
            ]"#,
                )))
                .unwrap();
        }
    );
    assert_eq!(done.unwrap().state, State::Partial);
    use pages::Problem::*;
    let rows = lib.search_relations(id, Page::default()).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.problem).collect::<Vec<_>>(),
        [
            Some(UnexpectedSeed),
            Some(InvalidResponse),
            Some(MissingOci),
            None,
            Some(InvalidResponse)
        ]
    );
}
mod arxiv;
mod crossref_revisions;
mod europe_pmc;
mod pubmed;
mod rxiv;
mod wos_records;
