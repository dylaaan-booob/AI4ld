mod completion;
use super::*;
use crate::library::{ConflictReason, EventDate};
use serde_json::{Value, json};

use crossref::revisions::*;
async fn search(lib: &Library, session: Uuid, works: &[Value]) -> Vec<SearchResult> {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let id = Uuid::new_v4();
    let doi = works
        .iter()
        .map(|item| item["DOI"].as_str().unwrap().to_owned())
        .collect();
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

#[tokio::test]
async fn delayed_response_cannot_follow_a_declaration_to_a_replacement_uuid() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let original = search(&lib, s, &[late()])
        .await
        .remove(0)
        .candidate_id
        .unwrap();
    let old = select(&lib, s, original).await.paper_id.unwrap();
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let (client, mut wire) = controlled(tmp.path());
    let (done, replacement) = tokio::join!(
        lib.execute_search(
            session,
            id,
            Query::CrossrefExact {
                doi: vec![EARLY.into()]
            },
            &client,
            Wait::default()
        ),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            lib.delete(old, lib.delete_preview(old).unwrap().revision)
                .unwrap();
            let replacement = select(&lib, s, original).await.paper_id.unwrap();
            assert_ne!(old, replacement);
            let body = json!({"status":"ok","message-type":"work","message":early()});
            reply
                .send(Ok(response(200, body.to_string().as_bytes())))
                .unwrap();
            replacement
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
    assert_eq!(lib.get(LATE).unwrap().paper_id, replacement);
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
