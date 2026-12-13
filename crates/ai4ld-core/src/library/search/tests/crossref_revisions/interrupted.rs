use super::*;
use crate::{library::LookupStatus, provider::Failure};

const THIRD: &str = "10.1234/third";
const MISSING: &str = "10.1234/missing";
const OTHER: &str = "10.1234/other";
const CONTROL: &str = "10.1234/control";

fn first_page(works: &[Value]) -> String {
    json!({"status":"ok","message-type":"work-list","message":{
        "items":works,"total-results":works.len()+1,"next-cursor":"next"
    }})
    .to_string()
}

#[tokio::test(start_paused = true)]
async fn interrupted_batch_only_applies_groups_independent_of_the_missing_target() {
    for stop in [
        Failure::NoAccess,
        Failure::Cancelled,
        Failure::BudgetExhausted,
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        for doi in [EARLY, OTHER] {
            let row = search(&lib, s, &[release(doi, 1, None)]).await.remove(0);
            select(&lib, s, row.candidate_id.unwrap()).await;
        }
        let before = lib.get(EARLY).unwrap();
        let control = lib.get(OTHER).unwrap().paper_id;
        let mut third = release(THIRD, 3, Some(LATE));
        third["relation"]["is-version-of"] = json!([{"id-type":"doi","id":MISSING}]);
        let works = [
            release(LATE, 2, Some(EARLY)),
            third,
            release(CONTROL, 2, Some(OTHER)),
        ];
        let query = Query::CrossrefExact {
            doi: [LATE, THIRD, CONTROL, MISSING].map(String::from).into(),
        };
        let id = Uuid::new_v4();
        let (client, mut wire) = controlled(tmp.path());
        let wait = Wait {
            deadline: Some(tokio::time::Instant::now() + std::time::Duration::from_secs(5)),
            ..Default::default()
        };
        let cancel = wait.cancel.clone();
        let (done, ()) = tokio::join!(lib.execute_search(s, id, query, &client, wait), async {
            let (_, reply) = wire.recv().await.unwrap();
            reply
                .send(Ok(response(200, first_page(&works).as_bytes())))
                .unwrap();
            let (_, mut reply) = wire.recv().await.unwrap();
            if stop == Failure::NoAccess {
                reply.send(Ok(response(403, b""))).unwrap();
            } else {
                if stop == Failure::Cancelled {
                    cancel.cancel();
                }
                reply.closed().await;
            }
        });
        let done = done.unwrap();
        assert_eq!(
            done.state,
            if stop == Failure::Cancelled {
                State::Cancelled
            } else {
                State::Partial
            }
        );
        assert_eq!(done.first_problem, Some(pages::Problem::Transport(stop)));
        let lib = Library::in_app_dir(tmp.path());
        let history = lib.search(id).unwrap();
        assert_eq!(
            history.groups[0].targets[3].status,
            if stop == Failure::Cancelled {
                LookupStatus::Cancelled
            } else {
                LookupStatus::Partial
            }
        );
        assert_eq!(lib.get(CONTROL).unwrap().paper_id, control);
        assert_eq!(lib.get(EARLY).unwrap(), before);
        assert_eq!(done.confirmed, 1);
        let rows = lib.search_results(id, false, Page::default()).unwrap();
        assert_eq!(rows.len(), 3);
        for row in &rows[..2] {
            let conflict = row.conflict.as_ref().unwrap();
            assert_eq!(conflict.reason, ConflictReason::IncompleteEvidence);
            assert_eq!(conflict.owners, [(Identifier::Doi(MISSING.into()), None)]);
            assert!(row.paper_id.is_none());
            assert!(lib.search_result(row.result_id).unwrap().evidence.is_some());
            let receipt = select(&lib, s, row.candidate_id.unwrap()).await;
            assert!(matches!(receipt.outcome, Outcome::Conflict(_)));
            assert!(receipt.completion_id.is_none());
        }
        assert_eq!(lib.get(EARLY).unwrap(), before);
    }
}

#[tokio::test(start_paused = true)]
async fn lost_batch_rechecks_the_selected_chain_only_after_reopening() {
    for number in [1, 3] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let initial = search(&lib, s, &[release(EARLY, 1, None)]).await[0]
            .candidate_id
            .unwrap();
        let other = search(&lib, s, &[release(OTHER, 1, None)]).await[0]
            .candidate_id
            .unwrap();
        select(&lib, s, other).await;
        let separate = lib.get(OTHER).unwrap();
        let (client, mut wire) = controlled(tmp.path());
        let query = Query::CrossrefExact {
            doi: [THIRD, LATE, CONTROL, MISSING].map(String::from).into(),
        };
        let id = Uuid::new_v4();
        tokio::select! {
            result = lib.execute_search(s,id,query,&client,Wait::default()) => panic!("{result:?}"),
            _ = async {
                let (_,reply) = wire.recv().await.unwrap();
                let page = first_page(&[release(THIRD,number,Some(LATE)),release(LATE,2,Some(EARLY)),release(CONTROL,2,Some(OTHER))]);
                reply.send(Ok(response(200,page.as_bytes()))).unwrap();
                let _next = wire.recv().await.unwrap();
            } => ()
        }
        let lib = Library::in_app_dir(tmp.path());
        let summary = lib
            .search_history(s, Page::default())
            .unwrap()
            .pop()
            .unwrap();
        assert!(matches!(
            summary.execution_problem,
            Some(ExecutionProblem::ExecutorLost)
        ));
        assert_eq!(summary.state, State::Partial);
        let rows = lib.search_results(id, false, Page::default()).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(lib.get(OTHER).unwrap(), separate);
        let other_row = rows[2].candidate_id.unwrap();
        let owner = select(&lib, s, initial).await.paper_id.unwrap();
        let before = lib.get(EARLY).unwrap();
        let receipt = select(&lib, s, rows[0].candidate_id.unwrap()).await;
        if number == 1 {
            let bridge = select(&lib, s, rows[1].candidate_id.unwrap()).await;
            assert!(
                matches!(bridge.outcome,Outcome::Conflict(ref c) if c.reason==ConflictReason::IncompatibleVersion),
                "{bridge:?}"
            );
            assert!(
                matches!(receipt.outcome,Outcome::Conflict(ref c) if c.reason==ConflictReason::IncompatibleVersion),
                "{receipt:?}"
            );
            assert_eq!(lib.get(EARLY).unwrap(), before);
            assert!(lib.lookup(THIRD).unwrap().is_none());
            assert!(receipt.completion_id.is_none());
        } else {
            assert_eq!(receipt.outcome, Outcome::Supplemented);
            assert_eq!(receipt.paper_id, Some(owner));
            assert_eq!(lib.get(LATE).unwrap().paper_id, owner);
            assert_eq!(lib.get(THIRD).unwrap().paper_id, owner);
            assert!(receipt.completion_id.is_some());
        }
        assert_eq!(lib.get(OTHER).unwrap(), separate);
        assert_eq!(
            lib.candidate(other_row).unwrap().decision,
            Decision::Pending
        );
        assert!(lib.lookup(CONTROL).unwrap().is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn lost_publication_claim_cannot_supplement_a_replacement() {
    for before_loss in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let archive = lib.create_session(None).unwrap().session_id;
        let session = lib.create_session(None).unwrap().session_id;
        let article = json!({"DOI": ARTICLE, "type":"journal-article","title":["Article"]});
        let original = search(&lib, archive, &[article]).await[0]
            .candidate_id
            .unwrap();
        let old = select(&lib, archive, original).await.paper_id.unwrap();
        let replace = || async {
            lib.delete(old, lib.delete_preview(old).unwrap().revision)
                .unwrap();
            assert_ne!(select(&lib, archive, original).await.paper_id.unwrap(), old);
        };
        let id = Uuid::new_v4();
        let (client, mut wire) = controlled(tmp.path());
        let query = Query::CrossrefExact {
            doi: vec![EARLY.into(), MISSING.into()],
        };
        tokio::select! {
            result = lib.execute_search(session,id,query,&client,Wait::default()) => panic!("{result:?}"),
            _ = async {
                let (_,reply) = wire.recv().await.unwrap();
                let mut b = early();
                b["relation"] = json!({"is-preprint-of":[{"id-type":"doi","id":ARTICLE}]});
                reply.send(Ok(response(200,first_page(&[b]).as_bytes()))).unwrap();
                let _next = wire.recv().await.unwrap();
                if before_loss { replace().await; }
            } => ()
        }
        let reopened = Library::in_app_dir(tmp.path());
        assert!(matches!(
            reopened.search(id).unwrap().summary.execution_problem,
            Some(ExecutionProblem::ExecutorLost)
        ));
        if !before_loss {
            replace().await;
        }
        let before = reopened.get(ARTICLE).unwrap();
        let row = reopened
            .search_results(id, false, Page::default())
            .unwrap()
            .remove(0);
        let receipt = select(&reopened, session, row.candidate_id.unwrap()).await;
        assert!(
            matches!(receipt.outcome,Outcome::Conflict(ref c) if c.reason==ConflictReason::TargetMismatch && c.owners==[(Identifier::Doi(ARTICLE.into()),Some(before.paper_id))]),
            "{receipt:?}"
        );
        assert!(receipt.completion_id.is_none());
        assert_eq!(reopened.get(ARTICLE).unwrap(), before);
        assert!(reopened.lookup(EARLY).unwrap().is_none());
        assert_eq!(
            reopened
                .search_result(row.result_id)
                .unwrap()
                .evidence
                .unwrap()
                .relations[0]
                .target,
            ARTICLE
        );
    }
}

async fn stopped_after_first_page(
    tmp: &std::path::Path,
    lib: &Library,
    s: Uuid,
    works: &[Value],
    lost: bool,
) -> Vec<SearchResult> {
    let (client, mut wire) = controlled(tmp);
    let id = Uuid::new_v4();
    let query = Query::CrossrefExact {
        doi: [ARTICLE, OTHER, MISSING].map(String::from).into(),
    };
    let mut run = Box::pin(lib.execute_search(s, id, query, &client, Wait::default()));
    tokio::select! {
        result = &mut run => panic!("{result:?}"),
        _ = async {
            let (_,reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200,first_page(works).as_bytes()))).unwrap();
            let (_,next) = wire.recv().await.unwrap();
            if !lost { next.send(Ok(response(403,b""))).unwrap(); }
        } => ()
    }
    if lost {
        drop(run);
    } else {
        run.await.unwrap();
    }
    let reopened = Library::in_app_dir(tmp);
    let state = reopened.search_status(id).unwrap();
    assert_eq!(state.state, State::Partial);
    assert_eq!(
        matches!(
            state.execution_problem,
            Some(ExecutionProblem::ExecutorLost)
        ),
        lost
    );
    reopened.search_results(id, false, Page::default()).unwrap()
}

#[tokio::test(start_paused = true)]
async fn competing_claims_on_existing_revisions_are_checked_together_after_loss() {
    for lost in [false, true] {
        for draft in [None, Some(EARLY), Some(LATE)] {
            let tmp = tempfile::tempdir().unwrap();
            let lib = Library::in_app_dir(tmp.path());
            let archive = lib.create_session(None).unwrap().session_id;
            let key = search(
                &lib,
                archive,
                &[release(EARLY, 1, None), release(LATE, 2, Some(EARLY))],
            )
            .await[0]
                .candidate_id
                .unwrap();
            let owner = select(&lib, archive, key).await.paper_id.unwrap();
            assert_eq!(lib.get(LATE).unwrap().paper_id, owner);
            let before = lib.get(EARLY).unwrap();
            let s = lib.create_session(None).unwrap().session_id;
            let (works, reason) = if let Some(target) = draft {
                (
                    [formal_claim(ARTICLE, EARLY), formal_claim(OTHER, target)],
                    ConflictReason::CompetingPublication,
                )
            } else {
                (
                    [
                        release(ARTICLE, 3, Some(EARLY)),
                        release(OTHER, 3, Some(LATE)),
                    ],
                    ConflictReason::IncompatibleVersion,
                )
            };
            let rows = stopped_after_first_page(tmp.path(), &lib, s, &works, lost).await;
            let lib = Library::in_app_dir(tmp.path());
            assert_eq!(lib.get(EARLY).unwrap(), before);
            for row in rows {
                let receipt = select(&lib, s, row.candidate_id.unwrap()).await;
                assert!(
                    matches!(receipt.outcome, Outcome::Conflict(ref c) if c.reason == reason),
                    "{lost}/{draft:?}: {receipt:?}"
                );
                assert!(receipt.completion_id.is_none());
                assert_eq!(lib.get(EARLY).unwrap(), before);
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn lost_competition_also_checks_prior_revisions_of_an_unselected_candidate() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let initial = search(
        &lib,
        s,
        &[release(EARLY, 1, None), release(LATE, 2, Some(EARLY))],
    )
    .await;
    assert_eq!(initial[0].candidate_id, initial[1].candidate_id);
    let works = [
        release(ARTICLE, 3, Some(EARLY)),
        release(OTHER, 3, Some(LATE)),
    ];
    let rows = stopped_after_first_page(tmp.path(), &lib, s, &works, true).await;
    let lib = Library::in_app_dir(tmp.path());
    let receipt = select(&lib, s, rows[0].candidate_id.unwrap()).await;
    assert!(
        matches!(receipt.outcome, Outcome::Conflict(ref c) if c.reason == ConflictReason::IncompatibleVersion),
        "{receipt:?}"
    );
    assert!(lib.list().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_unresolved_reverse_claim_cannot_block_a_later_verified_promotion() {
    for lost in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let archive = lib.create_session(None).unwrap().session_id;
        let key = search(&lib, archive, &[release(EARLY, 1, None)]).await[0]
            .candidate_id
            .unwrap();
        let owner = select(&lib, archive, key).await.paper_id.unwrap();
        let s = lib.create_session(None).unwrap().session_id;
        let mut claim = formal_claim(ARTICLE, EARLY);
        claim["relation"]["has-preprint"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id-type":"doi","id":MISSING}));
        let rows =
            stopped_after_first_page(tmp.path(), &lib, s, &[claim, release(OTHER, 1, None)], lost)
                .await;
        let lib = Library::in_app_dir(tmp.path());
        let receipt = select(&lib, s, rows[0].candidate_id.unwrap()).await;
        assert!(
            matches!(receipt.outcome,Outcome::Conflict(ref c) if c.reason==ConflictReason::IncompleteEvidence),
            "{receipt:?}"
        );
        assert!(lib.lookup(ARTICLE).unwrap().is_none());
        assert_eq!(
            select(&lib, s, rows[1].candidate_id.unwrap()).await.outcome,
            Outcome::Created
        );
        let hit = search(&lib, s, &[formal_claim(CONTROL, EARLY)])
            .await
            .remove(0);
        assert_eq!(hit.paper_id, Some(owner));
        assert_eq!(
            lib.get(EARLY).unwrap().primary_identity,
            Identifier::Doi(CONTROL.into())
        );
    }
}
