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
    assert_eq!(rel.seed_work_id, "W2741809807");
    assert_eq!(rel.direction, "incoming");
    assert_eq!(rel.work_id.as_deref(), Some("W3137875885"));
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
        rows[0].raw_reference_string.as_deref(),
        Some("Unmatched text")
    );
    assert_eq!(rows[0].problem, Some(pages::Problem::MissingWork));
    assert_eq!(
        rows[1].raw_doi.as_deref(),
        Some("https://doi.org/10.1234/original")
    );
    assert_eq!(rows[1].work_id, rows[2].work_id);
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
    assert_eq!(rows[1].work_id.as_deref(), Some("W2"));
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
    assert_eq!(rel.work_id.as_deref(), Some("W3"));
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
