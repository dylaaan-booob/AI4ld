mod completion;
use super::*;
use crate::library::{ConflictReason, EventDate};
use serde_json::{Value, json};

use crossref::revisions::*;
async fn search(lib: &Library, session: Uuid, works: &[Value]) -> Vec<SearchResult> {
    let doi = works
        .iter()
        .map(|item| item["DOI"].as_str().unwrap().to_owned())
        .collect();
    search_in_order(lib, session, doi, works).await
}

async fn search_in_order(
    lib: &Library,
    session: Uuid,
    doi: Vec<String>,
    works: &[Value],
) -> Vec<SearchResult> {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let id = Uuid::new_v4();
    let body = if works.len() == 1 {
        json!({"status":"ok","message-type":"work","message":works[0]})
    } else {
        json!({"status":"ok","message-type":"work-list","message":{"items":works,"total-results":works.len()}})
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(
            session,
            id,
            Query::CrossrefExact { doi },
            &client,
            Wait::default()
        ),
        async {
            let (req, reply) = wire.recv().await.unwrap();
            assert_eq!(req.url().host_str(), Some("api.crossref.org"));
            reply
                .send(Ok(response(200, body.to_string().as_bytes())))
                .unwrap();
        }
    );
    done.unwrap();
    let rows = lib.search_results(id, false, Page::default()).unwrap();
    assert_eq!(rows.len(), works.len());
    rows
}

async fn select(lib: &Library, session: Uuid, id: Uuid) -> Receipt {
    lib.screen(session, Decision::Selected, &[id])
        .await
        .unwrap()
        .value
        .remove(0)
}

#[tokio::test]
async fn one_end_keeps_original_direction_and_assertion_without_claiming_target() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let row = search(&lib, session, &[late()]).await.remove(0);
    let evidence = lib.search_result(row.result_id).unwrap().evidence.unwrap();
    let edge = evidence
        .relations
        .iter()
        .find(|r| r.kind == "has-version")
        .unwrap();
    assert_eq!(serde_json::to_value(edge).unwrap()["asserted_by"], "object");
    assert_eq!(edge.target, EARLY);
    assert_eq!(evidence.source.record_id, LATE);
    let receipt = select(&lib, session, row.candidate_id.unwrap()).await;
    assert_eq!(receipt.outcome, Outcome::Created);
    let p = lib.get(LATE).unwrap();
    assert!(lib.lookup(EARLY).unwrap().is_none());
    assert!(
        p.bibliography
            .relations
            .iter()
            .any(|r| r.value == *edge && r.source.as_ref() == Some(&evidence.source))
    );
}

#[tokio::test]
async fn either_declaration_and_arrival_order_screen_once_before_any_admission() {
    for reverse in [false, true] {
        let mut a = early();
        let mut b = late();
        if reverse {
            b["relation"].as_object_mut().unwrap().remove("has-version");
            a["relation"] =
                json!({"is-version-of":[{"id-type":"doi","id":LATE,"asserted-by":"subject"}]});
        }
        for works in [[a.clone(), b.clone()], [b, a]] {
            let tmp = tempfile::tempdir().unwrap();
            let lib = Library::in_app_dir(tmp.path());
            let session = lib.create_session(None).unwrap().session_id;
            let rows = search(&lib, session, &works).await;
            let id = rows[0].candidate_id.unwrap();
            assert_eq!(rows[1].candidate_id, Some(id));
            assert!(lib.list().unwrap().is_empty());
            assert_eq!(select(&lib, session, id).await.outcome, Outcome::Created);
            let p = lib.get(EARLY).unwrap();
            assert_eq!(lib.get(LATE).unwrap(), p);
            assert_eq!(p.preprints.len(), 1);
            assert_eq!(p.preprints[0].direct_identifiers.len(), 2);
            assert_eq!(p.bibliography.discovery.len(), 2);
        }
    }
}

#[tokio::test]
async fn first_admission_in_another_session_reuses_the_uuid_and_newer_book() {
    for [first, second] in [[early(), late()], [late(), early()]] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let row = search(&lib, session, &[first]).await.remove(0);
        let receipt = select(&lib, session, row.candidate_id.unwrap()).await;
        lib.delete_session(session).unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let later = lib.create_session(None).unwrap().session_id;
        let row = search(&lib, later, &[second]).await.remove(0);
        assert_eq!(row.paper_id, receipt.paper_id);
        assert_eq!(
            select(&lib, later, row.candidate_id.unwrap())
                .await
                .paper_id,
            receipt.paper_id
        );
        let p = lib.get(LATE).unwrap();
        assert_eq!(p, lib.get(EARLY).unwrap());
        assert_eq!(p.title, "Later");
        assert!(p.bibliography.abstract_text.is_none());
        assert_eq!(p.timeline().first_public, None);
        assert_eq!(
            p.timeline().publication_date,
            Some(EventDate::Day(2018, 2, 19))
        );
        let revs = serde_json::to_value(&p.preprints[0].revisions).unwrap();
        assert_eq!(revs.as_array().unwrap().len(), 2);
        for doi in [EARLY, LATE] {
            assert!(
                revs.as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["doi"] == doi && r.get("version").is_none())
            );
            assert!(p.bibliography.discovery.iter().any(|fact| {
                fact.value
                    .locations
                    .iter()
                    .any(|loc| loc.target == Some(Identifier::Doi(doi.into())))
            }));
        }
        assert_eq!(
            p.preprints[0]
                .bibliography_revision
                .as_ref()
                .unwrap()
                .doi
                .as_deref(),
            Some(LATE)
        );
    }
}

#[tokio::test]
async fn roles_and_competing_publications_block_the_whole_revision_group() {
    for formal in [true, false] {
        let mut a = early();
        if formal {
            a["type"] = json!("journal-article");
        } else {
            a["relation"] = json!({"is-preprint-of":[{"id-type":"doi","id":"10.1234/rival"}]});
        }
        let expected = if formal {
            ConflictReason::IncompatibleVersion
        } else {
            ConflictReason::CompetingPublication
        };
        for works in [[a.clone(), late()], [late(), a]] {
            let tmp = tempfile::tempdir().unwrap();
            let lib = Library::in_app_dir(tmp.path());
            let session = lib.create_session(None).unwrap().session_id;
            let rows = search(&lib, session, &works).await;
            for row in rows {
                assert_eq!(row.conflict.as_ref().map(|c| &c.reason), Some(&expected));
                let receipt = select(&lib, session, row.candidate_id.unwrap()).await;
                assert!(matches!(receipt.outcome,Outcome::Conflict(c) if c.reason==expected));
            }
            assert!(lib.list().unwrap().is_empty());
        }
    }
}

#[tokio::test]
async fn declaration_cannot_relabel_an_existing_article_or_merge_owners() {
    for [first, other] in [
        [
            json!({"type":"journal-article","DOI":EARLY,"title":["Article"]}),
            late(),
        ],
        [
            late(),
            json!({"type":"journal-article","DOI":EARLY,"title":["Article"]}),
        ],
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let found = search(&lib, session, &[first]).await.remove(0);
        let id = select(&lib, session, found.candidate_id.unwrap())
            .await
            .paper_id
            .unwrap();
        let before = lib.get(&id.to_string()).unwrap();
        let next = lib.create_session(None).unwrap().session_id;
        let row = search(&lib, next, &[other]).await.remove(0);
        assert_eq!(
            row.conflict.map(|c| c.reason),
            Some(ConflictReason::IncompatibleVersion)
        );
        assert!(matches!(
            select(&lib, next, row.candidate_id.unwrap()).await.outcome,
            Outcome::Conflict(_)
        ));
        assert_eq!(lib.get(&id.to_string()).unwrap(), before);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum AdmissionTiming {
    AlreadySelected,
    FirstSelection,
    Replaced,
}

async fn delayed_response(first: Value, delayed: Value, timing: AdmissionTiming) {
    let known = first["DOI"].as_str().unwrap();
    let requested = delayed["DOI"].as_str().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let original = search(&lib, s, std::slice::from_ref(&first)).await[0]
        .candidate_id
        .unwrap();
    let old = if timing == AdmissionTiming::FirstSelection {
        None
    } else {
        Some(select(&lib, s, original).await.paper_id.unwrap())
    };
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let (client, mut wire) = controlled(tmp.path());
    let (done, before) = tokio::join!(
        lib.execute_search(
            session,
            id,
            Query::CrossrefExact {
                doi: vec![requested.into()]
            },
            &client,
            Wait::default()
        ),
        async {
            let (req, reply) = wire.recv().await.unwrap();
            assert_eq!(
                req.url().path(),
                format!("/works/{}", requested.replace('/', "%2F"))
            );
            let lib = Library::in_app_dir(tmp.path());
            if timing == AdmissionTiming::Replaced {
                let old = old.unwrap();
                lib.delete(old, lib.delete_preview(old).unwrap().revision)
                    .unwrap();
            }
            if timing != AdmissionTiming::AlreadySelected {
                let new = select(&lib, s, original).await.paper_id.unwrap();
                assert_ne!(old, Some(new));
            }
            let current = lib.get(known).unwrap().paper_id;
            assert!(lib.lookup(requested).unwrap().is_none());
            lib.save_note(current, &lib.read_note(current).unwrap(), "Current")
                .unwrap();
            let before = lib.get(known).unwrap();
            assert_eq!(
                lib.completion_history(current, Page::default())
                    .unwrap()
                    .len(),
                1
            );
            let body = json!({"status":"ok","message-type":"work","message":delayed});
            reply
                .send(Ok(response(200, body.to_string().as_bytes())))
                .unwrap();
            before
        }
    );
    done.unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let row = lib
        .search_results(id, false, Page::default())
        .unwrap()
        .remove(0);
    let evidence = lib.search_result(row.result_id).unwrap().evidence.unwrap();
    assert_eq!(evidence.source.record_id, requested);
    for (kind, links) in delayed["relation"].as_object().into_iter().flatten() {
        assert!(
            evidence
                .relations
                .iter()
                .any(|e| e.kind == *kind && e.target == links[0]["id"])
        );
    }
    let current = before.paper_id;
    assert_eq!(lib.get(known).unwrap().paper_id, current);
    assert_eq!(lib.read_note(current).unwrap().markdown, "Current");
    if timing == AdmissionTiming::Replaced {
        assert_eq!(
            row.conflict.as_ref().map(|c| &c.reason),
            Some(&ConflictReason::TargetMismatch)
        );
        assert_eq!(row.paper_id, None);
        assert!(
            row.conflict
                .unwrap()
                .owners
                .contains(&(Identifier::Doi(known.into()), Some(current)))
        );
        assert!(lib.lookup(requested).unwrap().is_none());
        assert_eq!(lib.get(known).unwrap(), before);
        assert_eq!(
            lib.completion_history(current, Page::default())
                .unwrap()
                .len(),
            1
        );
        let history = lib.decision_history(original).unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].paper_id, old);
        assert!(!history[0].paper_exists);
        assert_eq!(history[1].paper_id, Some(current));
        assert!(history[1].paper_exists);
        let candidate = row.candidate_id.unwrap();
        let receipt = select(&lib, session, candidate).await;
        assert!(
            matches!(receipt.outcome, Outcome::Conflict(c) if c.reason == ConflictReason::TargetMismatch)
        );
        assert!(receipt.completion_id.is_none());
        assert_eq!(
            lib.candidate(candidate).unwrap().match_status,
            MatchStatus::Conflict
        );
        assert_eq!(lib.get(known).unwrap(), before);
        assert!(lib.lookup(requested).unwrap().is_none());
        // A fresh request can supply the same declaration without reviving the stale occurrence.
        let fresh = search(&lib, session, &[delayed]).await;
        assert_eq!(fresh[0].paper_id, Some(current));
        assert_eq!(lib.candidate(candidate).unwrap().paper_id, Some(current));
        assert_eq!(
            select(&lib, session, candidate).await.paper_id,
            Some(current)
        );
        assert!(
            lib.search_result(row.result_id)
                .unwrap()
                .result
                .conflict
                .is_some()
        );
    } else {
        assert_eq!(row.conflict, None);
        assert_eq!(row.paper_id, Some(current));
        assert_eq!(lib.get(requested).unwrap().paper_id, current);
    }
}

#[tokio::test]
async fn delayed_response_cannot_follow_a_declaration_to_a_replacement_uuid() {
    use AdmissionTiming::*;
    delayed_response(late(), early(), Replaced).await;
    delayed_response(early(), late(), Replaced).await;
    delayed_response(early(), late(), FirstSelection).await;
}

#[tokio::test]
async fn delayed_publication_checks_the_owner_without_blocking_a_first_selection() {
    const ARTICLE: &str = "10.1234/formal";
    let article = json!({"DOI": ARTICLE, "type":"journal-article","title":["Article"]});
    let mut draft = early();
    draft["relation"] = json!({"is-preprint-of":[{"id-type":"doi","id":ARTICLE}]});
    let mut reverse = article.clone();
    reverse["relation"] = json!({"has-preprint":[{"id-type":"doi","id":EARLY}]});
    use AdmissionTiming::*;
    for timing in [AlreadySelected, FirstSelection, Replaced] {
        delayed_response(article.clone(), draft.clone(), timing).await;
        delayed_response(early(), reverse.clone(), timing).await;
        // The incoming record can also be silent, or share only the unbound article DOI.
        delayed_response(reverse.clone(), early(), timing).await;
        delayed_response(draft.clone(), article.clone(), timing).await;
        let mut sibling = draft.clone();
        sibling["DOI"] = json!("10.1234/sibling");
        delayed_response(sibling, draft.clone(), timing).await;
    }
}

#[tokio::test]
async fn a_replacement_newly_declaring_the_requested_preprint_cannot_receive_a_late_reply() {
    const ARTICLE: &str = "10.1234/formal";
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let mut article = json!({"DOI": ARTICLE, "type":"journal-article","title":["Article"]});
    let original = search(&lib, s, std::slice::from_ref(&article)).await[0]
        .candidate_id
        .unwrap();
    let old = select(&lib, s, original).await.paper_id.unwrap();
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let (client, mut wire) = controlled(tmp.path());
    let query = Query::CrossrefExact {
        doi: vec![EARLY.into()],
    };
    let (done, before) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            lib.delete(old, lib.delete_preview(old).unwrap().revision)
                .unwrap();
            let replacement = select(&lib, s, original).await.paper_id.unwrap();
            assert_ne!(old, replacement);
            article["relation"] = json!({"has-preprint":[{"id-type":"doi","id":EARLY}]});
            assert_eq!(
                search(&lib, s, &[article]).await[0].paper_id,
                Some(replacement)
            );
            let before = lib.get(ARTICLE).unwrap();
            assert!(lib.lookup(EARLY).unwrap().is_none());
            let body = json!({"status":"ok","message-type":"work","message":early()});
            reply
                .send(Ok(response(200, body.to_string().as_bytes())))
                .unwrap();
            before
        }
    );
    done.unwrap();
    let row = lib
        .search_results(id, false, Page::default())
        .unwrap()
        .remove(0);
    assert_eq!(
        row.conflict.map(|c| c.reason),
        Some(ConflictReason::TargetMismatch)
    );
    assert!(lib.lookup(EARLY).unwrap().is_none());
    assert_eq!(lib.get(ARTICLE).unwrap(), before);
}

#[tokio::test]
async fn a_late_has_preprint_doi_cannot_promote_a_replaced_native_arxiv_record() {
    use crate::library::{Admission, NativePreprint, Publication};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let draft = Publication {
        preprint: Some(NativePreprint::Arxiv("1706.03762")),
        title: Some("Draft"),
        ..Default::default()
    };
    let Admission::Created(old) = lib.admit(draft).unwrap() else {
        panic!()
    };
    let id = Uuid::new_v4();
    let (client, mut wire) = controlled(tmp.path());
    let query = Query::CrossrefExact {
        doi: vec!["10.1234/formal".into()],
    };
    let (done, before) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            lib.delete(
                old.paper_id,
                lib.delete_preview(old.paper_id).unwrap().revision,
            )
            .unwrap();
            let Admission::Created(new) = lib.admit(draft).unwrap() else {
                panic!()
            };
            assert_ne!(old.paper_id, new.paper_id);
            let body = json!({"status":"ok","message-type":"work","message":{
                "DOI":"10.1234/formal","type":"journal-article","title":["Article"],
                "relation":{"has-preprint":[{"id-type":"doi","id":"10.48550/arXiv.1706.03762"}]}
            }});
            reply
                .send(Ok(response(200, body.to_string().as_bytes())))
                .unwrap();
            new
        }
    );
    done.unwrap();
    assert!(lib.lookup("10.1234/formal").unwrap().is_none());
    assert_eq!(lib.get("1706.03762").unwrap(), before);
    let row = lib
        .search_results(id, false, Page::default())
        .unwrap()
        .remove(0);
    assert_eq!(
        row.conflict.map(|c| c.reason),
        Some(ConflictReason::TargetMismatch)
    );
}

#[tokio::test]
async fn late_discovery_unites_old_candidates_and_preserves_their_decisions() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let mut b = late();
    b["relation"] = json!({"is-supplement-to":[{"id-type":"doi","id":EARLY}],
        "is-version-of":[{"id-type":"doi","id":LATE}],"is-review-of":[{"id-type":"doi","id":EARLY}]});
    b["reference"] = json!([{"DOI":EARLY}]);
    let rows = search(&lib, s, &[early(), b]).await;
    let a = rows[0].candidate_id.unwrap();
    let b = rows[1].candidate_id.unwrap();
    assert_ne!(a, b);
    lib.screen(s, Decision::Excluded, &[b]).await.unwrap();
    let receipt = select(&lib, s, a).await;
    search(&lib, s, &[late()]).await;
    let current = lib.candidate(b).unwrap();
    assert_eq!(current.candidate_id, a);
    assert_eq!(current.decision, Decision::Selected);
    assert_eq!(current.paper_id, receipt.paper_id);
    assert_eq!(lib.original_results(b).unwrap(), [rows[1].result_id]);
    assert_eq!(lib.decision_history(b).unwrap().len(), 2);
    let r = lib
        .screen(s, Decision::Selected, &[b, a])
        .await
        .unwrap()
        .value;
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].requested_ids, [b, a]);
    assert_eq!(r[0].paper_id, receipt.paper_id);
    assert_eq!(lib.get(LATE).unwrap().title, "Later");
    assert!(
        !lib.search_result(rows[1].result_id)
            .unwrap()
            .evidence
            .unwrap()
            .relations
            .iter()
            .any(|r| r.kind == "has-version")
    );
}

#[tokio::test]
async fn historical_candidate_keeps_the_verified_binding_after_deletion_and_readmission() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let mut b = late();
    b["relation"] = json!({});
    let rows = search(&lib, s, &[early(), b]).await;
    let a = rows[0].candidate_id.unwrap();
    let b = rows[1].candidate_id.unwrap();
    let prior = select(&lib, s, a).await.paper_id.unwrap();
    let next = lib.create_session(None).unwrap().session_id;
    search(&lib, next, &[late()]).await;
    assert_eq!(lib.candidate(b).unwrap().candidate_id, a);
    lib.delete_session(next).unwrap();
    lib.delete(prior, lib.delete_preview(prior).unwrap().revision)
        .unwrap();
    let after = select(&lib, s, b).await;
    assert_eq!(after.outcome, Outcome::Created);
    assert_ne!(after.paper_id, Some(prior));
    assert_eq!(lib.get(EARLY).unwrap(), lib.get(LATE).unwrap());
    let history = lib.decision_history(a).unwrap();
    assert_eq!(history[0].paper_id, Some(prior));
    assert!(!history[0].paper_exists);
    assert_eq!(history[1].paper_id, after.paper_id);
}

#[tokio::test]
async fn overlapping_or_missing_postings_do_not_decide_order_but_explicit_numbers_do() {
    for (date, numbered) in [
        (Value::Null, false),
        (json!([[2018]]), false),
        (json!([[2017]]), true),
    ] {
        let mut a = early();
        let mut b = late();
        b["posted"]["date-parts"] = date;
        b["issued"] = json!({"date-parts":[[2025]]});
        if numbered {
            a["version"] = json!("v1");
            b["version"] = json!(3);
        }
        for works in [[a.clone(), b.clone()], [b, a]] {
            let tmp = tempfile::tempdir().unwrap();
            let lib = Library::in_app_dir(tmp.path());
            let s = lib.create_session(None).unwrap().session_id;
            let rows = search(&lib, s, &works).await;
            let receipt = select(&lib, s, rows[0].candidate_id.unwrap()).await;
            assert_eq!(receipt.outcome, Outcome::Created);
            let p = lib.get(EARLY).unwrap();
            let later = numbered || works[0]["DOI"] == LATE;
            assert_eq!(p.title, if later { "Later" } else { "Early" });
            assert_eq!(p.bibliography.abstract_text.is_none(), later);
            if numbered {
                assert_eq!(
                    p.preprints[0]
                        .bibliography_revision
                        .as_ref()
                        .unwrap()
                        .version,
                    "v3"
                );
            }
        }
    }
}

#[tokio::test]
async fn one_revision_number_cannot_acquire_competing_dois() {
    let mut a = early();
    let mut b = late();
    a["version"] = json!("1");
    b["version"] = json!("v1");
    for same_batch in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let rows = if same_batch {
            search(&lib, s, &[a.clone(), b.clone()]).await
        } else {
            let first = search(&lib, s, std::slice::from_ref(&a)).await;
            select(&lib, s, first[0].candidate_id.unwrap()).await;
            search(
                &lib,
                lib.create_session(None).unwrap().session_id,
                std::slice::from_ref(&b),
            )
            .await
        };
        assert!(rows.iter().all(|r| r.conflict.is_some()));
        assert!(lib.lookup(LATE).unwrap().is_none());
    }
}

#[tokio::test]
async fn connecting_two_owned_dois_refuses_the_whole_alias_set() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = || lib.create_session(None).unwrap().session_id;
    let mut b = late();
    b["relation"] = json!({});
    let s = session();
    let rows = search(&lib, s, &[early(), b]).await;
    for row in rows {
        assert_eq!(
            select(&lib, s, row.candidate_id.unwrap()).await.outcome,
            Outcome::Created
        );
    }
    let p = lib.get(EARLY).unwrap();
    let q = lib.get(LATE).unwrap();
    assert_ne!(p.paper_id, q.paper_id);
    let mut incoming = late();
    incoming["relation"]["has-version"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id-type":"doi","id":"10.1234/third"}));
    let s = session();
    let rows=search(&lib,s,&[json!({"DOI":"10.1234/third","type":"posted-content","subtype":"preprint","title":["Third"]}),incoming]).await;
    for row in rows {
        assert_eq!(
            row.conflict.map(|c| c.reason),
            Some(ConflictReason::MultipleOwners)
        );
        assert!(matches!(
            select(&lib, s, row.candidate_id.unwrap()).await.outcome,
            Outcome::Conflict(_)
        ));
    }
    assert!(lib.lookup("10.1234/third").unwrap().is_none());
    assert_eq!(lib.get(EARLY).unwrap(), p);
    assert_eq!(lib.get(LATE).unwrap(), q);
}

#[tokio::test]
async fn repeated_targets_keep_each_asserting_crossref_record() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let mut third = late();
    third["DOI"] = json!("10.1234/third");
    third["URL"] = json!("https://doi.org/10.1234/third");
    let rows = search(&lib, s, &[early(), late(), third]).await;
    assert_eq!(
        select(&lib, s, rows[0].candidate_id.unwrap()).await.outcome,
        Outcome::Created
    );
    let p = lib.get(EARLY).unwrap();
    assert_eq!(p.preprints[0].revisions.len(), 3);
    for key in [LATE, "10.1234/third"] {
        assert!(p.bibliography.relations.iter().any(
            |fact| fact.value.target == EARLY && fact.source.as_ref().unwrap().record_id == key
        ));
    }
}

#[tokio::test]
async fn later_posting_cannot_override_an_explicit_first_revision_number() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let mut b = late();
    b["version"] = json!(1);
    let rows = search(&lib, s, &[early(), b]).await;
    assert_eq!(
        select(&lib, s, rows[0].candidate_id.unwrap()).await.outcome,
        Outcome::Created
    );
    let p = lib.get(LATE).unwrap();
    assert_eq!(p.title, "Early");
}

const PPR1: &str = "PPR:PPR36064";
const PPR3: &str = "PPR:PPR97325";

async fn native(lib: &Library, session: Uuid, row: Value) -> SearchResult {
    let key = format!("PPR:{}", row["id"].as_str().unwrap());
    let reply = json!({"hitCount":1,"resultList":{"result":[row]}});
    let search = super::europe_pmc::search(lib, session, &[&key], &[reply]).await;
    lib.search_results(search.summary.search_id, false, Page::default())
        .unwrap()
        .remove(0)
}

#[tokio::test(start_paused = true)]
async fn native_members_replace_doi_placeholders_only_for_their_own_revisions() {
    for ppr_first in [false, true] {
        for later_first in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let lib = Library::in_app_dir(tmp.path());
            let session = || lib.create_session(None).unwrap().session_id;
            let mut owner = None;
            for native_source in [ppr_first, !ppr_first] {
                for later in [later_first, !later_first] {
                    let s = session();
                    let row = if native_source {
                        native(&lib, s, ppr(later)).await
                    } else {
                        search(&lib, s, &[if later { late() } else { early() }])
                            .await
                            .remove(0)
                    };
                    assert!(row.conflict.is_none(), "{:?}", row.conflict);
                    assert_eq!(row.paper_id, owner);
                    if owner.is_none() {
                        owner = select(&lib, s, row.candidate_id.unwrap()).await.paper_id;
                    }
                }
            }
            let p = lib.get(PPR1).unwrap();
            assert_eq!(p.paper_id, owner.unwrap());
            assert_eq!(p, lib.get(PPR3).unwrap());
            assert_eq!(p, lib.get(EARLY).unwrap());
            assert_eq!(p, lib.get(LATE).unwrap());
            assert_eq!(p.preprints.len(), 1);
            let draft = &p.preprints[0];
            assert_eq!(draft.revisions.len(), 3, "{:?}", draft.revisions);
            for (key, number, doi) in [
                (PPR1, "v1", Some(EARLY)),
                ("PPR:PPR97290", "v2", None),
                (PPR3, "v3", Some(LATE)),
            ] {
                let revision = draft
                    .revisions
                    .iter()
                    .find(|r| r.record == Identifier::EuropePmc(key.into()))
                    .unwrap();
                assert_eq!(revision.version, number);
                assert_eq!(revision.doi.as_deref(), doi);
                if key == PPR3 {
                    assert_eq!(draft.bibliography_revision.as_ref(), Some(revision));
                }
            }
            assert_eq!(p.title, if ppr_first { "PPR97325" } else { "Later" });
            assert!(p.bibliography.abstract_text.is_none());
            assert_eq!(p.timeline().first_public, Some(EventDate::Day(2018, 2, 19)));
            assert_eq!(p.bibliography.coverage.len(), 4);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn conflicting_numbers_and_keys_cannot_bind_partial_aliases_in_either_order() {
    for ppr_first in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = || lib.create_session(None).unwrap().session_id;
        let mut newer = late();
        newer["version"] = json!(1);
        let mut id = None;
        for native_source in [ppr_first, !ppr_first] {
            let s = session();
            let row = if native_source {
                native(&lib, s, ppr(false)).await
            } else {
                search(&lib, s, std::slice::from_ref(&newer))
                    .await
                    .remove(0)
            };
            if id.is_none() {
                id = select(&lib, s, row.candidate_id.unwrap()).await.paper_id;
            } else {
                assert_eq!(
                    row.conflict.map(|c| c.reason),
                    Some(ConflictReason::IncompatibleVersion)
                );
                assert!(matches!(
                    select(&lib, s, row.candidate_id.unwrap()).await.outcome,
                    Outcome::Conflict(_)
                ));
            }
        }
        assert!(
            lib.lookup(if ppr_first { LATE } else { EARLY })
                .unwrap()
                .is_none()
        );
        assert_eq!(lib.lookup(PPR1).unwrap().is_some(), ppr_first);
    }
}

#[tokio::test(start_paused = true)]
async fn established_native_correspondence_refuses_swapped_or_competing_members() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = || lib.create_session(None).unwrap().session_id;
    let s = session();
    let rows = search(&lib, s, &[late(), early()]).await;
    select(&lib, s, rows[0].candidate_id.unwrap()).await;
    native(&lib, session(), ppr(true)).await;
    let paper = lib.get(LATE).unwrap();
    for (id, doi) in [("PPR97325", EARLY), ("PPR36064", LATE), ("PPR99999", EARLY)] {
        let mut row = ppr(false);
        row["id"] = json!(id);
        row["doi"] = json!(doi);
        if id == "PPR97325" {
            row["versionNumber"] = json!(3);
        }
        let result = native(&lib, session(), row).await;
        assert!(result.conflict.is_some(), "{id} {doi}");
        assert_eq!(lib.get(LATE).unwrap(), paper);
    }
}

const ARTICLE: &str = "10.1021/acsinfecdis.9b00099";
const OTHER: &str = "10.1234/another";

fn published(mut work: Value) -> Value {
    work["relation"] = json!({"is-preprint-of":[{"id-type":"doi","id":ARTICLE}]});
    work
}

#[tokio::test]
async fn later_revision_evidence_collapses_only_the_related_drafts_before_or_after_promotion() {
    for formal_first in [true, false] {
        for early_first in [true, false] {
            let tmp = tempfile::tempdir().unwrap();
            let lib = Library::in_app_dir(tmp.path());
            let session = || lib.create_session(None).unwrap().session_id;
            let s = session();
            let article = json!({"DOI":ARTICLE,"type":"journal-article","title":["Article"],
                "published":{"date-parts":[[2019,7]]}});
            let other = published(
                json!({"DOI":OTHER,"title":["Independent"],"type":"posted-content","subtype":"preprint"}),
            );
            let mut works = [published(early()), published(late())];
            if !early_first {
                works.reverse();
            }
            let mut works = Vec::from(works);
            works.push(other);
            if formal_first {
                works.insert(0, article.clone());
            }
            let rows = search(&lib, s, &works).await;
            let candidate = rows[0].candidate_id.unwrap();
            let id = select(&lib, s, candidate).await.paper_id.unwrap();
            lib.save_note(id, &lib.read_note(id).unwrap(), "Keep")
                .unwrap();
            let original = lib.get(EARLY).unwrap();
            assert_eq!(original.preprints.len(), 3);
            let result = search(&lib, session(), &[late()]).await.remove(0);
            assert!(result.conflict.is_none(), "{:?}", result.conflict);
            let updated = lib.get(EARLY).unwrap();
            assert_eq!(updated.preprints.len(), 2);
            assert_eq!(updated.preprints[1], original.preprints[2]);
            assert_eq!(updated.preprints[0].title.as_deref(), Some("Later"));
            assert_eq!(updated.preprints[0].revisions.len(), 2);
            assert_eq!(updated.preprints[0].bibliography.coverage.len(), 2);
            assert!(updated.preprints[0].bibliography.abstract_text.is_none());
            assert_eq!(
                updated.title,
                if formal_first { "Article" } else { "Later" }
            );
            if !formal_first {
                assert_eq!(
                    search(&lib, session(), &[article]).await[0].paper_id,
                    Some(id)
                );
            }
            let paper = lib.get(ARTICLE).unwrap();
            assert_eq!(paper.title, "Article");
            assert_eq!(
                paper.timeline().publication_date,
                Some(EventDate::Month(2019, 7))
            );
            assert_eq!(paper.paper_id, id);
            for key in [EARLY, LATE, OTHER] {
                assert_eq!(lib.get(key).unwrap(), paper);
            }
            assert_eq!(lib.read_note(id).unwrap().markdown, "Keep");
            assert_eq!(
                lib.decision_history(candidate).unwrap()[0].paper_id,
                Some(id)
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn delayed_declaration_rechecks_existing_revision_numbers_before_collapse() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = || lib.create_session(None).unwrap().session_id;
    let s = session();
    let mut a = published(early());
    let mut b = published(late());
    a["version"] = json!("1");
    b["version"] = json!("v1");
    let first = search(&lib, s, &[a, b]).await;
    select(&lib, s, first[0].candidate_id.unwrap()).await;
    let before = lib.get(EARLY).unwrap();
    assert_eq!(before.preprints.len(), 2);
    let row = search(&lib, session(), &[late()]).await.remove(0);
    assert_eq!(
        row.conflict.map(|c| c.reason),
        Some(ConflictReason::IncompatibleVersion)
    );
    assert_eq!(lib.get(LATE).unwrap(), before);
}

#[tokio::test(start_paused = true)]
async fn native_version_list_can_identify_releases_of_two_published_drafts() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = || lib.create_session(None).unwrap().session_id;
    let s = session();
    let first = search(&lib, s, &[published(early()), published(late())]).await;
    let id = select(&lib, s, first[0].candidate_id.unwrap())
        .await
        .paper_id;
    let mut one = ppr(false);
    one["versionList"] = Value::Null;
    assert_eq!(native(&lib, session(), one).await.paper_id, id);
    assert_eq!(lib.get(EARLY).unwrap().preprints.len(), 2);
    let row = native(&lib, session(), ppr(true)).await;
    assert!(row.conflict.is_none(), "{:?}", row.conflict);
    let p = lib.get(PPR3).unwrap();
    assert_eq!(p.preprints.len(), 1);
    assert_eq!(p.preprints[0].revisions.len(), 3);
    assert_eq!(
        p.preprints[0]
            .bibliography_revision
            .as_ref()
            .unwrap()
            .record,
        Identifier::EuropePmc(PPR3.into())
    );
    assert_eq!(p.bibliography.coverage.len(), 4);
    assert!(p.bibliography.abstract_text.is_none());
}

#[tokio::test]
async fn two_declarations_to_an_unbound_revision_need_that_revisions_own_evidence() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = || lib.create_session(None).unwrap().session_id;
    let s = session();
    let middle = "10.26434/chemrxiv.5901226.v2";
    let mut second = late();
    second["DOI"] = json!(middle);
    second["URL"] = json!(format!("https://doi.org/{middle}"));
    second["title"] = json!(["Middle"]);
    second["posted"]["date-parts"] = json!([[2019, 3, 11]]);
    let first = search(&lib, s, &[late()]).await;
    let id = select(&lib, s, first[0].candidate_id.unwrap())
        .await
        .paper_id;
    assert_eq!(search(&lib, session(), &[second]).await[0].paper_id, id);
    assert_eq!(lib.get(middle).unwrap().preprints.len(), 2);
    assert!(lib.lookup(EARLY).unwrap().is_none());
    let result = search(&lib, session(), &[early()]).await.remove(0);
    assert!(result.conflict.is_none(), "{:?}", result.conflict);
    let p = lib.get(EARLY).unwrap();
    assert_eq!(p.preprints.len(), 1);
    assert_eq!(p.preprints[0].revisions.len(), 3);
    assert_eq!(p.title, "Later");
    assert_eq!(p.bibliography.coverage.len(), 3);
}

#[tokio::test(start_paused = true)]
async fn comparable_release_numbers_outrank_postings_and_preserve_native_date_corrections() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = || lib.create_session(None).unwrap().session_id;
    let s = session();
    let row = native(&lib, s, ppr(false)).await;
    select(&lib, s, row.candidate_id.unwrap()).await;
    let mut newer = late();
    newer["version"] = json!("3");
    newer["posted"]["date-parts"] = json!([[2018, 2]]);
    assert!(
        search(&lib, session(), &[newer]).await[0]
            .conflict
            .is_none()
    );
    let p = lib.get(EARLY).unwrap();
    assert_eq!(p.title, "Later");
    assert!(p.bibliography.abstract_text.is_none());
    let mut corrected = ppr(true);
    corrected["versionList"]["version"][0]["firstPublishDate"] = json!("2018-02-23");
    native(&lib, session(), corrected).await;
    native(&lib, session(), ppr(false)).await;
    let p = lib.get(PPR3).unwrap();
    assert_eq!(p.timeline().first_public, Some(EventDate::Day(2018, 2, 23)));
    assert_eq!(p.preprints[0].revisions.len(), 3);
    assert_eq!(p.title, "Later");
}

#[tokio::test(start_paused = true)]
async fn own_native_posting_orders_an_unnumbered_crossref_revision_in_both_directions() {
    for ppr_first in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = || lib.create_session(None).unwrap().session_id;
        for first in [true, false] {
            let s = session();
            let row = if ppr_first == first {
                let mut one = ppr(false);
                one["versionList"] = Value::Null;
                native(&lib, s, one).await
            } else {
                search(&lib, s, &[late()]).await.remove(0)
            };
            if first {
                select(&lib, s, row.candidate_id.unwrap()).await;
            }
        }
        let p = lib.get(EARLY).unwrap();
        assert_eq!(p.title, "Later");
        assert_eq!(p.preprints[0].revisions.len(), 2);
        assert_eq!(p.timeline().first_public, Some(EventDate::Day(2018, 2, 19)));
    }
}

#[tokio::test(start_paused = true)]
async fn an_unobserved_revision_cannot_also_be_another_preprints_formal_target() {
    for ppr_first in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        for first in [true, false] {
            let s = lib.create_session(None).unwrap().session_id;
            let row = if ppr_first == first {
                native(&lib,s,json!({"source":"PPR","id":"PPR12345","doi":OTHER,"title":"Other",
                    "commentCorrectionList":{"commentCorrection":[{"type":"Preprint of","doi":EARLY}]}})).await
            } else {
                search(&lib, s, &[late()]).await.remove(0)
            };
            if first {
                assert_eq!(
                    select(&lib, s, row.candidate_id.unwrap()).await.outcome,
                    Outcome::Created
                );
            } else {
                assert_eq!(
                    row.conflict.map(|c| c.reason),
                    Some(ConflictReason::IncompatibleVersion)
                );
                assert!(matches!(
                    select(&lib, s, row.candidate_id.unwrap()).await.outcome,
                    Outcome::Conflict(_)
                ));
            }
        }
        assert!(lib.lookup(EARLY).unwrap().is_none());
        assert!(
            lib.lookup(if ppr_first { LATE } else { OTHER })
                .unwrap()
                .is_none()
        );
    }
}

#[tokio::test(start_paused = true)]
async fn conflicting_roles_in_one_session_block_both_unselected_candidates() {
    for ppr_first in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let mut ids = Vec::new();
        for first in [true, false] {
            let row = if ppr_first == first {
                native(&lib,s,json!({"source":"PPR","id":"PPR12345","title":"Other",
                    "commentCorrectionList":{"commentCorrection":[{"type":"Preprint of","doi":EARLY}]}})).await
            } else {
                search(&lib, s, &[late()]).await.remove(0)
            };
            ids.push(row.candidate_id.unwrap());
        }
        for id in ids {
            assert!(
                matches!(select(&lib,s,id).await.outcome,Outcome::Conflict(c) if c.reason==ConflictReason::IncompatibleVersion)
            );
        }
        assert!(lib.list().unwrap().is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn the_same_doi_retains_its_book_when_the_native_number_becomes_known() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let row = search(&lib, s, &[early()]).await.remove(0);
    select(&lib, s, row.candidate_id.unwrap()).await;
    let before = lib.get(EARLY).unwrap();
    native(&lib, s, ppr(false)).await;
    let p = lib.get(PPR1).unwrap();
    assert_eq!(p.title, before.title);
    assert_eq!(
        p.bibliography.abstract_text,
        before.bibliography.abstract_text
    );
    assert_eq!(
        p.preprints[0]
            .bibliography_revision
            .as_ref()
            .unwrap()
            .version,
        "v1"
    );
    assert_eq!(p.bibliography.coverage.len(), 2);
}

fn release(doi: &str, number: u32, target: Option<&str>) -> Value {
    let mut work = json!({"type":"posted-content","subtype":"preprint","DOI":doi,"version":number,"title":[doi]});
    if let Some(target) = target {
        work["relation"] = json!({"has-version":[{"id-type":"doi","id":target}]});
    }
    work
}

#[tokio::test]
async fn duplicate_numbers_block_the_connected_group_before_any_alias_is_written() {
    const THIRD: &str = "10.1234/third";
    const OTHER: &str = "10.1234/other";
    for (target, number) in [(EARLY, 2), (LATE, 1)] {
        for reverse in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let lib = Library::in_app_dir(tmp.path());
            let s = lib.create_session(None).unwrap().session_id;
            let row = search(&lib, s, &[release(EARLY, 1, None)]).await.remove(0);
            let original = row.candidate_id.unwrap();
            select(&lib, s, original).await;
            let before = lib.get(EARLY).unwrap();
            let mut works = [
                release(LATE, 2, Some(EARLY)),
                release(THIRD, number, Some(target)),
            ];
            if reverse {
                works.reverse()
            }
            let rows = search(
                &lib,
                s,
                &[works[0].clone(), release(OTHER, 2, None), works[1].clone()],
            )
            .await;
            for row in [&rows[0], &rows[2]] {
                assert_eq!(
                    row.conflict.as_ref().map(|c| &c.reason),
                    Some(&ConflictReason::IncompatibleVersion)
                );
                let id = row.candidate_id.unwrap();
                assert_ne!(id, original);
                assert!(matches!(
                    select(&lib, s, id).await.outcome,
                    Outcome::Conflict(_)
                ));
            }
            assert_ne!(rows[0].candidate_id, rows[2].candidate_id);
            assert_eq!(
                lib.candidate(original).unwrap().decision,
                Decision::Selected
            );
            assert_eq!(lib.get(EARLY).unwrap(), before);
            assert_eq!(
                select(&lib, s, rows[1].candidate_id.unwrap()).await.outcome,
                Outcome::Created
            );
        }
    }
}

#[tokio::test]
async fn two_reverse_matches_block_the_whole_page_component() {
    const LAST: &str = "10.1234/last";
    for reverse in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = || lib.create_session(None).unwrap().session_id;
        for (key, target) in [(EARLY, LATE), (OTHER, LAST)] {
            let s = session();
            let row = search(&lib, s, &[release(key, 1, Some(target))])
                .await
                .remove(0);
            assert_eq!(
                select(&lib, s, row.candidate_id.unwrap()).await.outcome,
                Outcome::Created
            );
        }
        let p = lib.get(EARLY).unwrap();
        let q = lib.get(OTHER).unwrap();
        let s = session();
        let mut works = [release(LATE, 2, Some(LAST)), release(LAST, 3, None)];
        if reverse {
            works.reverse()
        }
        for row in search(&lib, s, &works).await {
            assert_eq!(
                row.conflict.map(|c| c.reason),
                Some(ConflictReason::MultipleOwners)
            );
            let id = row.candidate_id.unwrap();
            assert_eq!(
                lib.candidate(id).unwrap().match_status,
                MatchStatus::Conflict
            );
            assert!(matches!(
                select(&lib, s, id).await.outcome,
                Outcome::Conflict(_)
            ));
        }
        assert_eq!(lib.get(EARLY).unwrap(), p);
        assert_eq!(lib.get(OTHER).unwrap(), q);
    }
}

#[tokio::test]
async fn unbound_target_conflicts_are_symmetric_without_linking_independent_claims() {
    for same_page in [false, true] {
        for reverse in [false, true] {
            for (mut other, conflict) in [
                (release(OTHER, 1, Some(LATE)), true),
                (release(OTHER, 2, Some(LATE)), false),
                (release(OTHER, 2, None), true),
            ] {
                if other.get("relation").is_none() {
                    other["relation"] = json!({"is-preprint-of":[{"id-type":"doi","id":LATE}]});
                }
                let tmp = tempfile::tempdir().unwrap();
                let lib = Library::in_app_dir(tmp.path());
                let s = lib.create_session(None).unwrap().session_id;
                let mut works = [release(EARLY, 1, Some(LATE)), other];
                if reverse {
                    works.reverse()
                }
                let mut rows = vec![];
                for chunk in works.chunks(if same_page { 2 } else { 1 }) {
                    rows.extend(search(&lib, s, chunk).await);
                }
                let a = rows[0].candidate_id.unwrap();
                let b = rows[1].candidate_id.unwrap();
                assert_ne!(a, b);
                if conflict {
                    assert!(rows[1].conflict.is_some());
                    if same_page {
                        assert!(rows[0].conflict.is_some());
                    }
                    for id in [a, b] {
                        assert_eq!(
                            lib.candidate(id).unwrap().match_status,
                            MatchStatus::Conflict
                        );
                        assert!(matches!(
                            select(&lib, s, id).await.outcome,
                            Outcome::Conflict(_)
                        ));
                    }
                    assert!(lib.list().unwrap().is_empty());
                } else {
                    assert_eq!(
                        lib.candidate(a).unwrap().match_status,
                        MatchStatus::Unmatched
                    );
                    assert_eq!(select(&lib, s, a).await.outcome, Outcome::Created);
                    assert_eq!(
                        lib.candidate(b).unwrap().match_status,
                        MatchStatus::Unmatched
                    );
                }
                assert!(lib.lookup(LATE).unwrap().is_none());
            }
        }
    }
}

#[tokio::test]
async fn stored_declarations_participate_in_page_validation_across_sessions() {
    for siblings in [false, true] {
        for reverse in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let lib = Library::in_app_dir(tmp.path());
            let session = || lib.create_session(None).unwrap().session_id;
            let s = session();
            let mut a = published(release(EARLY, 1, None));
            let (b, c) = if siblings {
                a["relation"]["has-version"] =
                    json!([{"id-type":"doi","id":LATE},{"id-type":"doi","id":OTHER}]);
                (release(LATE, 2, None), release(OTHER, 2, None))
            } else {
                let mut c = release(OTHER, 3, Some(LATE));
                c["relation"]["is-preprint-of"] = json!([{"id-type":"doi","id":"10.1234/rival"}]);
                (release(LATE, 2, Some(EARLY)), c)
            };
            let row = search(&lib, s, &[a]).await.remove(0);
            select(&lib, s, row.candidate_id.unwrap()).await;
            lib.delete_session(s).unwrap();
            let before = lib.get(EARLY).unwrap();
            let s = session();
            let mut works = [b, c];
            if reverse {
                works.reverse();
            }
            for result in search(&lib, s, &works).await {
                assert!(result.conflict.is_some(), "siblings={siblings}");
                assert!(matches!(
                    select(&lib, s, result.candidate_id.unwrap()).await.outcome,
                    Outcome::Conflict(_)
                ));
            }
            assert_eq!(lib.get(EARLY).unwrap(), before);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn distinct_native_numbers_can_confirm_verified_revision_dois_without_a_shared_list() {
    for self_only in [true, false] {
        for later_first in [true, false] {
            let tmp = tempfile::tempdir().unwrap();
            let lib = Library::in_app_dir(tmp.path());
            let session = || lib.create_session(None).unwrap().session_id;
            let s = session();
            let rows = search(&lib, s, &[early(), late()]).await;
            let id = select(&lib, s, rows[0].candidate_id.unwrap())
                .await
                .paper_id
                .unwrap();
            for later in [later_first, !later_first] {
                let mut p = ppr(later);
                p["versionList"] = if self_only {
                    json!({"version":[p["versionList"]["version"][if later {2} else {0}]]})
                } else {
                    Value::Null
                };
                let row = native(&lib, session(), p).await;
                assert!(row.conflict.is_none(), "{:?}", row.conflict);
                assert_eq!(row.paper_id, Some(id));
            }
            let p = lib.get(PPR1).unwrap();
            assert_eq!(lib.get(PPR3).unwrap(), p);
            assert_eq!(p.preprints.len(), 1);
            assert_eq!(p.preprints[0].revisions.len(), 2);
            for (doi, version) in [(EARLY, 3), (LATE, 3), (EARLY, 4)] {
                let competitor = json!({"source":"PPR","id":"PPR99999","doi":doi,
                    "versionNumber":version,"title":"Competitor"});
                let row = native(&lib, session(), competitor).await;
                assert!(row.conflict.is_some());
                assert_eq!(lib.get(PPR1).unwrap(), p);
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn later_order_evidence_reselects_an_already_observed_book() {
    for mode in ["ppr", "number", "posted"] {
        for reverse in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let lib = Library::in_app_dir(tmp.path());
            let s = lib.create_session(None).unwrap().session_id;
            let mut a = early();
            let mut b = late();
            a["posted"] = Value::Null;
            if mode != "posted" {
                b["posted"] = Value::Null;
            }
            if mode == "number" {
                b["version"] = json!(3);
            }
            b["author"] = json!([{"given":"New","family":"Author"}]);
            let mut works = [a, b];
            if reverse {
                works.reverse();
            }
            let rows = search(&lib, s, &works).await;
            let id = select(&lib, s, rows[0].candidate_id.unwrap())
                .await
                .paper_id
                .unwrap();
            lib.delete_session(s).unwrap();
            assert_eq!(
                lib.get(LATE).unwrap().title,
                if reverse { "Later" } else { "Early" }
            );
            let lib = Library::in_app_dir(tmp.path());
            if mode == "ppr" {
                for later in [!reverse, reverse] {
                    let s = lib.create_session(None).unwrap().session_id;
                    let mut native_work = ppr(later);
                    if later {
                        native_work["abstractText"] = json!("Later findings");
                    }
                    assert_eq!(native(&lib, s, native_work).await.paper_id, Some(id));
                    lib.delete_session(s).unwrap();
                }
            } else {
                let s = lib.create_session(None).unwrap().session_id;
                let mut refresh = early();
                if mode == "number" {
                    refresh["version"] = json!(1);
                }
                assert_eq!(search(&lib, s, &[refresh]).await[0].paper_id, Some(id));
            }
            let p = lib.get(EARLY).unwrap();
            assert_eq!(p.title, "Later", "{mode} {reverse}");
            assert_eq!(
                p.bibliography.title_source.as_ref().unwrap().record_id,
                LATE
            );
            assert_eq!(
                p.bibliography.authors.as_ref().unwrap().value,
                ["New Author"]
            );
            assert_eq!(
                p.bibliography
                    .abstract_text
                    .as_ref()
                    .map(|f| f.value.as_str()),
                (mode == "ppr").then_some("Later findings")
            );
            assert_eq!(
                p.preprints[0]
                    .bibliography_revision
                    .as_ref()
                    .unwrap()
                    .doi
                    .as_deref(),
                Some(LATE)
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn competing_numbers_block_the_batch_across_pages_and_native_filters() {
    const THIRD: &str = "10.1234/third";
    // A comma forces a singleton request. Keep this control in every query.
    const CONTROL: &str = "10.1234/one,two";
    for (split, separate) in [(false, false), (true, false), (false, true)] {
        for reverse in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let lib = Library::in_app_dir(tmp.path());
            let s = lib.create_session(None).unwrap().session_id;
            let original = search(&lib, s, &[release(EARLY, 1, None)]).await[0]
                .candidate_id
                .unwrap();
            let owner = select(&lib, s, original).await.paper_id.unwrap();
            lib.save_note(owner, &lib.read_note(owner).unwrap(), "Keep")
                .unwrap();
            let before = lib.get(EARLY).unwrap();
            let history = || {
                serde_json::to_value(lib.completion_history(owner, Page::default()).unwrap())
                    .unwrap()
            };
            let previous = history();
            let mut works = vec![release(LATE, 2, Some(EARLY)), release(THIRD, 1, Some(LATE))];
            if reverse {
                works.reverse();
            }
            works.insert(if separate { 1 } else { 2 }, release(CONTROL, 2, None));
            let query = Query::CrossrefExact {
                doi: works
                    .iter()
                    .map(|v| v["DOI"].as_str().unwrap().into())
                    .collect(),
            };
            let id = Uuid::new_v4();
            let (client, mut wire) = controlled(tmp.path());
            let (done, ()) = tokio::join!(
                lib.execute_search(s, id, query, &client, Wait::default()),
                async {
                    for (i, chunk) in works
                        .chunks(if split || separate { 1 } else { 2 })
                        .enumerate()
                    {
                        let (request, reply) = wire.recv().await.unwrap();
                        let body = if separate || chunk[0]["DOI"] == CONTROL {
                            assert!(request.url().query_pairs().all(|(key, _)| key != "cursor"));
                            json!({"status":"ok","message-type":"work","message":chunk[0]})
                        } else {
                            assert!(
                                request.url().query_pairs().any(|(k, v)| k == "cursor"
                                    && v == if i == 0 { "*" } else { "next" })
                            );
                            let mut body = json!({"status":"ok","message-type":"work-list","message":{"items":chunk,"total-results":2}});
                            if split && i == 0 {
                                body["message"]["next-cursor"] = json!("next");
                            }
                            body
                        };
                        reply
                            .send(Ok(response(200, body.to_string().as_bytes())))
                            .unwrap();
                    }
                }
            );
            let done = done.unwrap();
            let rows = lib.search_results(id, false, Page::default()).unwrap();
            assert_eq!(rows.len(), 3);
            assert_eq!(done.confirmed, 1);
            assert_eq!(done.distinct_candidates, 3);
            assert_eq!(done.matched_papers, 0);
            assert!(done.first_delivery_problem.is_none());
            assert_eq!(
                lib.search(id).unwrap().groups.len(),
                if separate { 3 } else { 2 }
            );
            for (i, (row, work)) in rows.iter().zip(&works).enumerate() {
                let position = if separate {
                    (i, 0, 0)
                } else if i == 2 {
                    (1, 0, 0)
                } else if split {
                    (0, i, 0)
                } else {
                    (0, 0, i)
                };
                assert_eq!((row.group, row.page, row.index), position);
                let evidence = lib.search_result(row.result_id).unwrap().evidence.unwrap();
                assert_eq!(evidence.source.record_id, work["DOI"]);
                let candidate = row.candidate_id.unwrap();
                assert_ne!(candidate, original);
                if work["DOI"] == CONTROL {
                    assert_eq!(select(&lib, s, candidate).await.outcome, Outcome::Created);
                } else {
                    assert_eq!(
                        evidence.relations[0].target,
                        work["relation"]["has-version"][0]["id"]
                    );
                    assert_eq!(
                        row.conflict.as_ref().unwrap().reason,
                        ConflictReason::IncompatibleVersion
                    );
                    assert!(matches!(
                        select(&lib, s, candidate).await.outcome,
                        Outcome::Conflict(_)
                    ));
                }
            }
            assert_eq!(lib.get(EARLY).unwrap(), before);
            assert!(lib.lookup(LATE).unwrap().is_none());
            assert!(lib.lookup(THIRD).unwrap().is_none());
            assert_eq!(lib.read_note(owner).unwrap().markdown, "Keep");
            assert_eq!(
                lib.candidate(original).unwrap().decision,
                Decision::Selected
            );
            assert_eq!(lib.decision_history(original).unwrap().len(), 1);
            assert_eq!(history(), previous);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_complete_chain_rechecks_the_live_owner_even_when_the_bridge_arrives_last() {
    const THIRD: &str = "10.1234/third";
    for reverse in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let original = search(&lib, s, &[release(EARLY, 1, None)]).await[0]
            .candidate_id
            .unwrap();
        let mut works = [release(LATE, 2, Some(EARLY)), release(THIRD, 3, Some(LATE))];
        if reverse {
            works.reverse();
        }
        let id = Uuid::new_v4();
        let query = Query::CrossrefExact {
            doi: vec![LATE.into(), THIRD.into()],
        };
        let (client, mut wire) = controlled(tmp.path());
        let (done, owner) = tokio::join!(
            lib.execute_search(s, id, query, &client, Wait::default()),
            async {
                let (_, reply) = wire.recv().await.unwrap();
                let page = json!({"status":"ok","message-type":"work-list","message":{"items":[works[0]],"total-results":2,"next-cursor":"next"}});
                reply
                    .send(Ok(response(200, page.to_string().as_bytes())))
                    .unwrap();
                let (_, reply) = wire.recv().await.unwrap();
                let initial = lib.search_results(id, false, Page::default()).unwrap()[0]
                    .candidate_id
                    .unwrap();
                assert_ne!(initial, original);
                assert_eq!(
                    select(&lib, s, initial).await.outcome,
                    Outcome::SearchInProgress
                );
                let owner = select(&lib, s, original).await.paper_id.unwrap();
                assert!(lib.lookup(LATE).unwrap().is_none());
                assert!(lib.lookup(THIRD).unwrap().is_none());
                let page = json!({"status":"ok","message-type":"work-list","message":{"items":[works[1]],"total-results":2}});
                reply
                    .send(Ok(response(200, page.to_string().as_bytes())))
                    .unwrap();
                owner
            }
        );
        let done = done.unwrap();
        let paper = lib.get(EARLY).unwrap();
        assert_eq!(lib.get(THIRD).unwrap(), paper);
        assert_eq!(lib.get(LATE).unwrap(), paper);
        assert_eq!(paper.title, THIRD);
        assert_eq!(done.distinct_candidates, 1);
        assert_eq!(done.new_candidates, 0);
        for row in lib.search_results(id, false, Page::default()).unwrap() {
            assert_eq!(row.paper_id, Some(owner));
            assert_eq!(row.candidate_id, Some(original));
            assert!(!row.first);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_publication_role_conflict_protects_the_entire_revision_chain() {
    for reverse in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let original = search(&lib, s, &[release(EARLY, 1, None)]).await[0]
            .candidate_id
            .unwrap();
        select(&lib, s, original).await;
        let before = lib.get(EARLY).unwrap();
        let mut bridge = release(LATE, 2, Some(EARLY));
        bridge["relation"]["is-preprint-of"] = json!([{"id-type":"doi","id":ARTICLE}]);
        let mut works = [bridge, release(ARTICLE, 3, None)];
        if reverse {
            works.reverse();
        }
        let rows = search(&lib, s, &works).await;
        for row in rows {
            assert_eq!(
                row.conflict.map(|c| c.reason),
                Some(ConflictReason::IncompatibleVersion)
            );
            assert!(matches!(
                select(&lib, s, row.candidate_id.unwrap()).await.outcome,
                Outcome::Conflict(_)
            ));
        }
        assert_eq!(lib.get(EARLY).unwrap(), before);
        assert!(lib.lookup(ARTICLE).unwrap().is_none());
        assert!(lib.lookup(LATE).unwrap().is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn a_withdrawn_batch_cannot_rejoin_candidates_on_later_independent_hits() {
    const THIRD: &str = "10.1234/third";
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let original = search(&lib, s, &[release(EARLY, 1, None)]).await[0]
        .candidate_id
        .unwrap();
    let old = select(&lib, s, original).await.paper_id.unwrap();
    let id = Uuid::new_v4();
    let (client, mut wire) = controlled(tmp.path());
    let query = Query::CrossrefExact {
        doi: vec![LATE.into(), THIRD.into()],
    };
    let (done, before) = tokio::join!(
        lib.execute_search(s, id, query, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            let page = json!({"status":"ok","message-type":"work-list","message":{"items":[release(LATE,2,Some(EARLY))],"total-results":2,"next-cursor":"next"}});
            reply
                .send(Ok(response(200, page.to_string().as_bytes())))
                .unwrap();
            let (_, reply) = wire.recv().await.unwrap();
            lib.delete(old, lib.delete_preview(old).unwrap().revision)
                .unwrap();
            let new = select(&lib, s, original).await.paper_id.unwrap();
            assert_ne!(new, old);
            let before = lib.get(EARLY).unwrap();
            let page = json!({"status":"ok","message-type":"work-list","message":{"items":[release(THIRD,3,Some(LATE))],"total-results":2}});
            reply
                .send(Ok(response(200, page.to_string().as_bytes())))
                .unwrap();
            before
        }
    );
    assert_eq!(done.unwrap().confirmed, 0);
    let rows = lib.search_results(id, false, Page::default()).unwrap();
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_eq!(
            row.conflict.as_ref().unwrap().reason,
            ConflictReason::TargetMismatch
        );
        let receipt = select(&lib, s, row.candidate_id.unwrap()).await;
        assert!(
            matches!(receipt.outcome,Outcome::Conflict(c) if c.reason==ConflictReason::TargetMismatch)
        );
        assert!(receipt.completion_id.is_none());
    }
    // No new relation in either reply. A withdrawn reverse index would join B and C.
    for (i, key) in [LATE, THIRD].into_iter().enumerate() {
        let hit = search(&lib, s, &[release(key, i as u32 + 2, None)])
            .await
            .remove(0);
        assert_eq!(hit.candidate_id, rows[i].candidate_id);
        assert_eq!(
            select(&lib, s, hit.candidate_id.unwrap()).await.outcome,
            Outcome::Created
        );
    }
    assert_ne!(
        lib.get(LATE).unwrap().paper_id,
        lib.get(THIRD).unwrap().paper_id
    );
    assert_eq!(lib.get(EARLY).unwrap(), before);
}
mod interrupted;

fn formal_claim(doi: &str, draft: &str) -> Value {
    json!({"DOI":doi,"type":"journal-article","title":[doi],"relation":{"has-preprint":[{"id-type":"doi","id":draft}]}})
}

#[tokio::test(start_paused = true)]
async fn competing_articles_cannot_promote_an_existing_preprint_in_another_session() {
    for reverse in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let archive = lib.create_session(None).unwrap().session_id;
        let key = search(&lib, archive, &[release(EARLY, 1, None)]).await[0]
            .candidate_id
            .unwrap();
        select(&lib, archive, key).await;
        let before = lib.get(EARLY).unwrap();
        let session = lib.create_session(None).unwrap().session_id;
        let mut works = [ARTICLE, OTHER].map(|doi| formal_claim(doi, EARLY));
        if reverse {
            works.reverse();
        }
        let rows = search(&lib, session, &works).await;
        assert_eq!(
            lib.get(EARLY).unwrap().primary_identity,
            before.primary_identity
        );
        for row in rows {
            assert_eq!(
                row.conflict.map(|c| c.reason),
                Some(ConflictReason::CompetingPublication)
            );
            let receipt = select(&lib, session, row.candidate_id.unwrap()).await;
            assert!(
                matches!(receipt.outcome, Outcome::Conflict(c) if c.reason == ConflictReason::CompetingPublication)
            );
            assert!(receipt.completion_id.is_none());
        }
        assert_eq!(lib.get(EARLY).unwrap(), before);
    }
}

#[tokio::test(start_paused = true)]
async fn first_discovery_counts_the_final_candidate_when_the_bridge_arrives_last() {
    const THIRD: &str = "10.1234/third";
    for existing in [false, true] {
        for reverse in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let lib = Library::in_app_dir(tmp.path());
            let s = lib.create_session(None).unwrap().session_id;
            let mut works = vec![
                release(EARLY, 1, None),
                release(THIRD, 3, Some(LATE)),
                release(LATE, 2, Some(EARLY)),
            ];
            let original = if existing {
                let id = search(&lib, s, &[works.remove(0)]).await[0].candidate_id;
                works.reverse();
                id
            } else {
                None
            };
            let targets = works
                .iter()
                .map(|w| w["DOI"].as_str().unwrap().to_owned())
                .collect();
            if reverse {
                works.reverse();
            }
            let rows = search_in_order(&lib, s, targets, &works).await;
            let id = rows[0].search_id;
            let lib = Library::in_app_dir(tmp.path());
            let summary = lib.search_status(id).unwrap();
            let first = lib.search_results(id, true, Page::default()).unwrap();
            assert_eq!(
                (
                    summary.distinct_candidates,
                    summary.new_candidates,
                    first.len()
                ),
                (1, u64::from(!existing), usize::from(!existing))
            );
            let candidates = lib.candidates(s, Page::default()).unwrap();
            assert_eq!(candidates.len(), 1);
            let current = candidates[0].candidate_id;
            if existing {
                assert_eq!(original, Some(current));
            }
            assert_eq!(rows.len(), works.len());
            for (i, row) in rows.iter().enumerate() {
                assert_eq!(row.candidate_id, Some(current));
                assert_eq!(row.first, !existing && i == 0);
            }
            let owner = select(&lib, s, current).await.paper_id.unwrap();
            for doi in [EARLY, LATE, THIRD] {
                assert_eq!(lib.get(doi).unwrap().paper_id, owner);
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn reverse_claims_respect_native_revision_groups_and_independent_papers() {
    for shared in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let archive = lib.create_session(None).unwrap().session_id;
        for later in [false, true] {
            let row = if shared {
                native(&lib, archive, ppr(later)).await
            } else {
                let doi = if later { LATE } else { EARLY };
                search(&lib, archive, &[release(doi, 1, None)])
                    .await
                    .remove(0)
            };
            select(&lib, archive, row.candidate_id.unwrap()).await;
        }
        let early = lib.get(EARLY).unwrap();
        let late = lib.get(LATE).unwrap();
        assert_eq!(early.paper_id == late.paper_id, shared);
        if shared {
            let s = lib.create_session(None).unwrap().session_id;
            let same_number = search(
                &lib,
                s,
                &[
                    release(ARTICLE, 4, Some(EARLY)),
                    release(OTHER, 4, Some(LATE)),
                ],
            )
            .await;
            assert!(
                same_number.iter().all(|r| matches!(
                    r.conflict.as_ref().map(|c| &c.reason),
                    Some(ConflictReason::IncompatibleVersion)
                )),
                "{same_number:?}"
            );
            assert_eq!(lib.get(EARLY).unwrap(), early);
        }
        let s = lib.create_session(None).unwrap().session_id;
        let rows = search(
            &lib,
            s,
            &[formal_claim(ARTICLE, EARLY), formal_claim(OTHER, LATE)],
        )
        .await;
        if shared {
            assert!(rows.iter().all(|r| matches!(
                r.conflict.as_ref().map(|c| &c.reason),
                Some(ConflictReason::CompetingPublication)
            )));
            assert_eq!(lib.get(EARLY).unwrap(), early);
        } else {
            assert_eq!(lib.get(ARTICLE).unwrap().paper_id, early.paper_id);
            assert_eq!(lib.get(OTHER).unwrap().paper_id, late.paper_id);
        }
    }
}
