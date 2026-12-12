use super::*;
use crate::library::{
    LookupStatus, LookupTarget,
    completion::{
        Mode, Problem, Refresh,
        tests::{OA_EMPTY, probe},
    },
};

const MIDDLE: &str = "10.26434/chemrxiv.5901226.v2";
const ARTICLE: &str = "10.1021/acsinfecdis.9b00099";

fn key(doi: &str) -> LookupTarget {
    LookupTarget::Direct(Identifier::Doi(doi.into()))
}

fn hit(work: Value) -> Vec<u8> {
    json!({"status":"ok","message-type":"work","message":work})
        .to_string()
        .into_bytes()
}

fn refresh(doi: &str) -> Mode {
    Mode::Refresh(Refresh {
        doi: vec![doi.into()],
        ..Default::default()
    })
}

#[tokio::test(start_paused = true)]
async fn new_declaration_follows_a_cycle_once_and_keeps_the_failed_article_retryable() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let row = search(&lib, s, &[early()]).await.remove(0);
    let id = select(&lib, s, row.candidate_id.unwrap())
        .await
        .paper_id
        .unwrap();
    let mut back = early();
    back["relation"] = json!({"is-version-of":[{"id-type":"doi","id":LATE,"asserted-by":"subject"},{"id-type":"doi","id":LATE.to_uppercase()}]});
    search(&lib, s, std::slice::from_ref(&back)).await;
    search(&lib, s, &[back]).await;
    let mut history = lib.completion_history(id, Page::default()).unwrap();
    assert_eq!(history.len(), 2);
    let increment = history.pop().unwrap();
    assert_eq!(increment.current.unwrap().key, key(LATE));
    assert!(lib.lookup(LATE).unwrap().is_none());
    let (done, _) = probe(
        &lib,
        id,
        increment.mode,
        &[(200, &hit(late())), (404, b"proxy"), (200, OA_EMPTY)],
    )
    .await;
    assert_eq!(done.state, State::Partial, "{done:?}");
    assert_eq!(done.attempts[0].status, LookupStatus::Matched);
    assert_eq!(done.attempts[1].target.key, key(ARTICLE));
    assert_eq!(done.attempts[1].status, LookupStatus::Failed);
    assert_eq!(done.attempts[2].target.provider, "openalex");
    assert_eq!(done.attempts[2].target.key, key(LATE));
    let p = lib.get(LATE).unwrap();
    assert_eq!(p.paper_id, id);
    assert_eq!(p.title, "Later");
    assert!(p.bibliography.abstract_text.is_none());
    assert_eq!(p.preprints.len(), 1);
    assert_eq!(lib.search_history(s, Page::default()).unwrap().len(), 3);
    let (retry, _) = probe(
        &lib,
        id,
        Mode::Complete,
        &[(404, b"Resource not found."), (200, OA_EMPTY)],
    )
    .await;
    assert_eq!(retry.state, State::Completed);
    assert_eq!(retry.attempts[0].target.key, key(ARTICLE));
    assert_eq!(retry.attempts[1].target.provider, "openalex");
    assert_eq!(retry.attempts[1].target.key, key(EARLY));
    assert!(
        probe(&lib, id, Mode::Complete, &[])
            .await
            .0
            .attempts
            .is_empty()
    );
    let (forced, _) = probe(&lib, id, refresh(LATE), &[(200, &hit(late()))]).await;
    assert_eq!(forced.state, State::Completed);
    assert_eq!(forced.attempts[0].target.key, key(LATE));
}

#[tokio::test(start_paused = true)]
async fn competing_revisions_and_unverified_responses_leave_the_same_endpoint_retryable() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let mut source = late();
    source["version"] = json!(3);
    let row = search(&lib, s, &[source]).await.remove(0);
    let id = select(&lib, s, row.candidate_id.unwrap())
        .await
        .paper_id
        .unwrap();
    let before = lib.get(LATE).unwrap();
    let mut rival = early();
    rival["relation"] = json!({"is-preprint-of":[{"id-type":"doi","id":"10.1234/rival"}]});
    let mut numbered = early();
    numbered["version"] = json!("v3");
    for (work, reason) in [
        (rival, Some(ConflictReason::CompetingPublication)),
        (numbered, Some(ConflictReason::IncompatibleVersion)),
        (
            json!({"DOI":EARLY,"type":"journal-article","title":["Article"]}),
            Some(ConflictReason::IncompatibleVersion),
        ),
        (json!({"DOI":EARLY,"title":["Unconfirmed"]}), None),
        (late(), None),
    ] {
        let (rejected, _) = probe(&lib, id, refresh(EARLY), &[(200, &hit(work))]).await;
        assert_ne!(rejected.state, State::Completed);
        let problem = rejected.attempts[0].problem.as_ref().unwrap();
        if let Some(reason) = reason {
            assert!(
                matches!(problem,Problem::Conflict(c) if c.reason==reason),
                "{rejected:?}"
            );
        }
        assert!(lib.lookup(EARLY).unwrap().is_none());
        assert_eq!(lib.get(LATE).unwrap(), before);
    }
    let (done, _) = probe(
        &lib,
        id,
        Mode::Complete,
        &[
            (404, b"Resource not found."),
            (200, &hit(early())),
            (200, OA_EMPTY),
            (200, OA_EMPTY),
        ],
    )
    .await;
    assert_eq!(done.state, State::Completed);
    assert_eq!(lib.get(EARLY).unwrap().paper_id, id);
    assert_eq!(lib.get(LATE).unwrap().title, "Later");
}

#[tokio::test(start_paused = true)]
async fn cancelled_and_late_replies_neither_claim_a_rival_identity_nor_update_a_replacement() {
    use crate::library::{Admission, Publication};
    for replace in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let candidate = search(&lib, s, &[late()]).await[0].candidate_id.unwrap();
        let id = select(&lib, s, candidate).await.paper_id.unwrap();
        let before = lib.get(LATE).unwrap();
        let (client, mut wire) = controlled(tmp.path());
        let wait = Wait::default();
        let (cancelled, ()) = tokio::join!(
            lib.execute_completion(id, refresh(EARLY), &client, wait.clone()),
            async {
                let (req, _reply) = wire.recv().await.unwrap();
                assert_eq!(req.url().path(), "/works/10.26434%2Fchemrxiv.5901226.v1");
                wait.cancel.cancel();
            }
        );
        assert_eq!(cancelled.unwrap().state, State::Cancelled);
        assert_eq!(lib.get(LATE).unwrap(), before);
        let (client, mut wire) = controlled(tmp.path());
        let (done, other) = tokio::join!(
            lib.execute_completion(id, refresh(EARLY), &client, Wait::default()),
            async {
                let (_, reply) = wire.recv().await.unwrap();
                let lib = Library::in_app_dir(tmp.path());
                let other = if replace {
                    lib.delete(id, lib.delete_preview(id).unwrap().revision)
                        .unwrap();
                    select(&lib, s, candidate).await.paper_id.unwrap()
                } else {
                    let Admission::Created(other) = lib
                        .admit(Publication {
                            doi: Some(EARLY),
                            title: Some("Not yet classified"),
                            ..Default::default()
                        })
                        .unwrap()
                    else {
                        panic!()
                    };
                    other.paper_id
                };
                lib.save_note(other, &lib.read_note(other).unwrap(), "Other")
                    .unwrap();
                reply.send(Ok(response(200, &hit(early())))).unwrap();
                other
            }
        );
        let done = done.unwrap();
        assert_ne!(id, other);
        assert_eq!(lib.read_note(other).unwrap().markdown, "Other");
        if replace {
            assert!(matches!(
                done.attempts[0].problem,
                Some(Problem::TargetLost)
            ));
            assert_eq!(lib.get(LATE).unwrap().paper_id, other);
            assert!(lib.lookup(EARLY).unwrap().is_none());
        } else {
            assert!(
                matches!(&done.attempts[0].problem,Some(Problem::Conflict(c)) if c.reason==ConflictReason::MultipleOwners),
                "{done:?}"
            );
            assert_eq!(lib.get(EARLY).unwrap().paper_id, other);
            assert_eq!(lib.get(LATE).unwrap(), before);
        }
    }
}

// Crossref's article names two distinct DOIs. Both reference an earlier
// release whose own registration says nothing about either of them.
#[tokio::test(start_paused = true)]
async fn automatic_completion_joins_two_preprints_only_after_the_common_revision_is_verified() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let row = search(&lib, s, &[late()]).await.remove(0);
    let receipt = select(&lib, s, row.candidate_id.unwrap()).await;
    let id = receipt.paper_id.unwrap();
    let auto = lib
        .completion_status(receipt.completion_id.unwrap())
        .unwrap();
    lib.save_note(id, &lib.read_note(id).unwrap(), "Keep")
        .unwrap();
    let article = json!({"DOI":ARTICLE,"type":"journal-article","title":["Article"],"abstract":"Published",
        "relation":{"has-preprint":[{"id-type":"doi","id":LATE,"asserted-by":"object"},{"id-type":"doi","id":MIDDLE,"asserted-by":"object"}]}});
    let mut middle = late();
    middle["DOI"] = json!(MIDDLE);
    middle["URL"] = json!(format!("https://doi.org/{MIDDLE}"));
    middle["posted"]["date-parts"] = json!([[2019, 3, 11]]);
    let (partial, _) = probe(
        &lib,
        id,
        auto.mode,
        &[
            (200, &hit(article)),
            (200, &hit(middle)),
            (404, b"proxy"),
            (200, OA_EMPTY),
            (200, OA_EMPTY),
            (403, b""),
        ],
    )
    .await;
    assert_eq!(partial.state, State::Partial, "{partial:?}");
    assert_eq!(partial.attempts[2].target.key, key(EARLY));
    assert_eq!(partial.attempts[2].status, LookupStatus::Failed);
    assert_eq!(partial.attempts[5].target.key, key(MIDDLE));
    assert_eq!(partial.attempts[5].status, LookupStatus::Failed);
    assert_eq!(lib.get(ARTICLE).unwrap().preprints.len(), 2);
    assert!(lib.lookup(EARLY).unwrap().is_none());
    let (done, _) = probe(
        &lib,
        id,
        refresh(EARLY),
        &[(200, &hit(early())), (200, OA_EMPTY)],
    )
    .await;
    assert_eq!(done.state, State::Completed, "{done:?}");
    assert_eq!(done.attempts[1].target.key, key(EARLY));
    assert_eq!(done.attempts[1].target.provider, "openalex");
    let (retry, _) = probe(&lib, id, Mode::Complete, &[(200, OA_EMPTY)]).await;
    assert_eq!(retry.attempts[0].target.key, key(MIDDLE));
    let p = lib.get(ARTICLE).unwrap();
    assert_eq!(p.paper_id, id);
    assert_eq!(p.title, "Article");
    assert_eq!(p.preprints.len(), 1);
    let draft = &p.preprints[0];
    assert_eq!(draft.revisions.len(), 3);
    assert_eq!(
        draft.bibliography_revision.as_ref().unwrap().doi.as_deref(),
        Some(LATE)
    );
    for target in [EARLY, MIDDLE, LATE] {
        assert_eq!(lib.get(target).unwrap(), p);
        assert!(
            draft
                .bibliography
                .coverage
                .iter()
                .any(|c| c.source.provider == "crossref"
                    && c.lookup.target == key(target)
                    && c.lookup.status == LookupStatus::Matched)
        );
    }
    assert_eq!(lib.read_note(id).unwrap().markdown, "Keep");
    assert!(
        probe(&lib, id, Mode::Complete, &[])
            .await
            .0
            .attempts
            .is_empty()
    );
}

#[tokio::test(start_paused = true)]
async fn crossref_revision_hit_does_not_cover_a_native_sibling_or_fill_a_newer_abstract() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let row = search(&lib, s, &[late()]).await.remove(0);
    let id = select(&lib, s, row.candidate_id.unwrap())
        .await
        .paper_id
        .unwrap();
    native(&lib, s, ppr(true)).await;
    let (done, _) = probe(
        &lib,
        id,
        refresh(EARLY),
        &[(200, &hit(early())), (200, OA_EMPTY)],
    )
    .await;
    assert_eq!(done.state, State::Completed, "{done:?}");
    let p = lib.get(EARLY).unwrap();
    assert!(p.bibliography.abstract_text.is_none());
    assert_eq!(p.title, "Later");
    let core = json!({"hitCount":1,"resultList":{"result":[ppr(false)]}}).to_string();
    let (remaining, _) = probe(
        &lib,
        id,
        Mode::Complete,
        &[
            (200, core.as_bytes()),
            (403, b""),
            (404, b"Resource not found."),
            (200, OA_EMPTY),
        ],
    )
    .await;
    assert_eq!(remaining.state, State::Partial, "{remaining:?}");
    for (attempt, key) in remaining.attempts.iter().zip([PPR1, "PPR:PPR97290"]) {
        assert_eq!(attempt.target.provider, "europe_pmc");
        assert_eq!(attempt.target.purpose, "core");
        assert_eq!(
            attempt.target.key,
            LookupTarget::Direct(Identifier::EuropePmc(key.into()))
        );
    }
    assert_eq!(remaining.attempts[0].status, LookupStatus::Matched);
    assert_eq!(remaining.attempts[1].status, LookupStatus::Failed);
    let p = lib.get(PPR1).unwrap();
    assert_eq!(p.paper_id, id);
    assert_eq!(p.preprints[0].revisions.len(), 3);
    assert_eq!(p.title, "Later");
    assert!(p.bibliography.abstract_text.is_none());
}
