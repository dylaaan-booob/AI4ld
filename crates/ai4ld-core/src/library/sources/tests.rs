use super::*;
use crate::provider::{Wait, fixture::*};

const NATURE: &str = r#"{"id":"https://openalex.org/S137773608","display_name":"Nature","type":"journal","issn_l":"0028-0836","issn":["0028-0836","1476-4687"],"host_organization":"https://openalex.org/P4310319908","host_organization_name":"Nature Portfolio","alternate_titles":[],"ids":{"openalex":"https://openalex.org/S137773608","issn_l":"0028-0836","issn":["0028-0836","1476-4687"]}}"#;

#[tokio::test]
async fn nature_by_id_is_a_durable_source_without_a_session_or_paper() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let lookup = SourceLookup {
        target: SourceTarget::Id("https://openalex.org/s137773608".into()),
        limit: 25,
    };
    let (done, ()) = tokio::join!(
        lib.lookup_sources(&lookup, &client, Wait::default()),
        async {
            let (request, reply) = wire.recv().await.unwrap();
            assert_eq!(
                request.url().as_str(),
                "https://api.openalex.org/sources/S137773608"
            );
            reply.send(Ok(response(200, NATURE.as_bytes()))).unwrap();
        }
    );
    let result = done.unwrap();
    assert_eq!(result.report.status, SourceStatus::Confirmed);
    let reopened = Library::in_app_dir(tmp.path());
    let known = reopened.known_sources(&lookup.target).unwrap();
    assert_eq!(known, result.sources);
    let item = &known[0];
    assert_eq!(item.observation.provider, "openalex");
    assert_eq!(item.observation.record_id, "S137773608");
    assert!(item.observation.observed_at > 0);
    assert_eq!(item.source.kind, "journal");
    assert_eq!(item.source.name, "Nature");
    assert_eq!(item.source.publisher.as_deref(), Some("Nature Portfolio"));
    assert_eq!(item.source.issn_l.as_deref(), Some("0028-0836"));
    assert_eq!(item.source.issns, ["0028-0836", "1476-4687"]);
    assert!(reopened.list_sessions().unwrap().is_empty());
    assert!(reopened.list().unwrap().is_empty());
}

use serde_json::{Value, json};

// OpenAlex Sources 2026-10-14 (CC0), projected by Allfold 336f47f2.
const ZGD: &str = r#"{"id":"https://openalex.org/S7407053284","display_name":"ZGD","type":"journal","issn_l":"2698-6752","issn":["2698-6752"]}"#;
const ZFG: &str = r#"{"id":"https://openalex.org/S7407061930","display_name":"Zeitschrift für Geographiedidaktik","type":"journal","issn_l":"2198-4298","issn":["2198-4298","2698-6752"]}"#;
fn native(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[tokio::test]
async fn a_shared_issn_keeps_both_identities_despite_display_limit_and_later_single_hit() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lookup = SourceLookup {
        target: SourceTarget::Issn("26986752".into()),
        limit: 1,
    };
    for rows in [vec![native(ZGD), native(ZFG)], vec![native(ZFG)]] {
        let lib = Library::in_app_dir(tmp.path());
        let (done, ()) = tokio::join!(
            lib.lookup_sources(&lookup, &client, Wait::default()),
            async {
                let (request, reply) = wire.recv().await.unwrap();
                assert_eq!(request.url().path(), "/sources");
                assert_eq!(
                    request.url().query(),
                    Some("filter=issn%3A2698-6752&per_page=100")
                );
                let body = json!({"meta":{"count":rows.len()},"results":rows});
                reply
                    .send(Ok(response(200, body.to_string().as_bytes())))
                    .unwrap();
            }
        );
        let results = done.unwrap();
        assert_eq!(results.report.total, Some(rows.len() as u64));
        assert_eq!(results.report.status, SourceStatus::Ambiguous);
        assert!(results.report.limited);
        assert_eq!(results.sources.len(), 1);
        assert_eq!(results.report.competing_ids, ["S7407053284", "S7407061930"]);
        if rows.len() == 1 {
            assert_eq!(results.report.previously_known, ["S7407053284"]);
        } else {
            assert!(results.report.previously_known.is_empty());
        }
        let known = lib.known_sources(&lookup.target).unwrap();
        assert_eq!(known.len(), 2);
        assert!(known.iter().any(|s| s.source.name == "ZGD"));
        assert!(
            known
                .iter()
                .any(|s| s.source.name == "Zeitschrift für Geographiedidaktik")
        );
    }
}

#[tokio::test]
async fn a_linking_issn_must_also_be_a_search_number_to_match() {
    let mut row = native(NATURE);
    row["issn_l"] = json!("1476-4687");
    row["issn"] = json!(["0028-0836"]);
    let conflicting = row.clone();
    for field in ["issn", "issn_l"] {
        row["ids"][field] = row[field].clone();
    }
    let linking_only = row.clone();
    row["issn"] = json!(["0028-0836", "1476-4687"]);
    row["ids"]["issn"] = row["issn"].clone();
    for (source, problems) in [
        (conflicting, vec![Problem::InvalidResponse]),
        (linking_only, vec![Problem::OutOfScope]),
        (row, vec![]),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (client, mut wire) = controlled(tmp.path());
        let lib = Library::in_app_dir(tmp.path());
        let lookup = SourceLookup {
            target: SourceTarget::Issn("1476-4687".into()),
            limit: 25,
        };
        let (done, ()) = tokio::join!(
            lib.lookup_sources(&lookup, &client, Wait::default()),
            async {
                let (req, reply) = wire.recv().await.unwrap();
                assert_eq!(
                    req.url().query(),
                    Some("filter=issn%3A1476-4687&per_page=100")
                );
                let body = json!({"meta":{"count":1},"results":[source]});
                reply
                    .send(Ok(response(200, body.to_string().as_bytes())))
                    .unwrap();
            }
        );
        let result = done.unwrap();
        assert_eq!(result.report.problems, problems, "{source}");
        let known = lib
            .known_sources(&SourceTarget::Id("S137773608".into()))
            .unwrap();
        if problems.is_empty() {
            assert_eq!(result.report.status, SourceStatus::Confirmed);
            assert_eq!(result.sources.len(), 1);
            assert_eq!(known, result.sources);
        } else {
            assert_eq!(result.report.status, SourceStatus::Incomplete);
            assert!(result.sources.is_empty() && known.is_empty());
        }
    }
}

#[tokio::test]
async fn only_an_intact_exact_response_can_confirm_a_source_or_absence() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let id = SourceTarget::Id("S137773608".into());
    let issn = SourceTarget::Issn("1476-4687".into());
    let mut wrong = native(NATURE);
    wrong["ids"]["openalex"] = json!("https://openalex.org/S123");
    let empty = json!({"meta":{"count":0},"results":[]});
    let mut timeout = empty.clone();
    timeout["meta"]["timed_out"] = json!(true);
    for (target, status, body, expected, count) in [
        (id.clone(), 404, Value::Null, SourceStatus::Empty, 0),
        (id.clone(), 200, wrong, SourceStatus::Incomplete, 0),
        (id.clone(), 200, native(ZGD), SourceStatus::Incomplete, 0),
        (issn.clone(), 404, empty.clone(), SourceStatus::Failed, 0),
        (issn.clone(), 200, empty, SourceStatus::Empty, 0),
        (issn.clone(), 200, timeout, SourceStatus::Incomplete, 0),
        (
            issn.clone(),
            200,
            json!({"meta":{"count":2},"results":[native(NATURE)]}),
            SourceStatus::Incomplete,
            1,
        ),
        (
            issn.clone(),
            200,
            json!({"meta":{"count":2},"results":[native(NATURE),native(NATURE)]}),
            SourceStatus::Incomplete,
            1,
        ),
        (
            issn.clone(),
            200,
            json!({"results":[native(NATURE)]}),
            SourceStatus::Incomplete,
            1,
        ),
        (
            issn,
            200,
            json!({"meta":{"count":1},"results":[native(NATURE)]}),
            SourceStatus::Confirmed,
            1,
        ),
    ] {
        let lookup = SourceLookup { target, limit: 25 };
        let (done, ()) = tokio::join!(
            lib.lookup_sources(&lookup, &client, Wait::default()),
            async {
                let (_, reply) = wire.recv().await.unwrap();
                reply
                    .send(Ok(response(status, body.to_string().as_bytes())))
                    .unwrap();
            }
        );
        let result = done.unwrap();
        assert_eq!(result.report.status, expected, "{body}");
        assert_eq!(result.sources.len(), count, "{body}");
        assert_eq!(
            result.report.problems.is_empty(),
            matches!(expected, SourceStatus::Confirmed | SourceStatus::Empty)
        );
    }
    assert!(
        lib.known_sources(&SourceTarget::Id("S7407053284".into()))
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn names_are_discovery_clues_and_both_historical_aliases_and_homonyms_are_searchable() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let lookup = SourceLookup {
        target: SourceTarget::Name("Old Title".into()),
        limit: 2,
    };
    let rows = json!([
        {"id":"https://openalex.org/S10","display_name":"Reviews","type":"book series","issn":null,"issn_l":null,"alternate_titles":["Old Title"],"abbreviated_title":"Rev."},
        {"id":"https://openalex.org/S11","display_name":"Reviews","type":"journal","issn":["2698-6752"],"issn_l":"2698-6752"}
    ]);
    let (done, ()) = tokio::join!(
        lib.lookup_sources(&lookup, &client, Wait::default()),
        async {
            let (request, reply) = wire.recv().await.unwrap();
            assert_eq!(
                request.url().as_str(),
                "https://api.openalex.org/sources?search=Old+Title&per_page=2"
            );
            reply
                .send(Ok(response(
                    200,
                    json!({"meta":{"count":12},"results":rows})
                        .to_string()
                        .as_bytes(),
                )))
                .unwrap();
        }
    );
    let result = done.unwrap();
    assert_eq!(result.report.status, SourceStatus::Discovery);
    assert_eq!(result.report.total, Some(12));
    assert!(result.report.limited);
    assert_eq!(result.sources[0].source.kind, "book series");
    assert_eq!(result.sources[1].source.kind, "journal");
    for key in [" old   TITLE ", "Rev."] {
        let known = lib.known_sources(&SourceTarget::Name(key.into())).unwrap();
        assert_eq!(known.len(), 1);
        assert_eq!(known[0].source.id, "S10");
    }
    assert_eq!(
        lib.known_sources(&SourceTarget::Name("Reviews".into()))
            .unwrap()
            .len(),
        2
    );
}

use crate::library::search::{Page, Query, State};
use uuid::Uuid;

#[tokio::test]
async fn a_source_search_saves_one_frozen_investigation_step_with_no_screening_work() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let lookup = SourceLookup {
        target: SourceTarget::Issn("26986752".into()),
        limit: 1,
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(
            session,
            id,
            Query::SourceLookup(lookup.clone()),
            &client,
            Wait::default()
        ),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply
                .send(Ok(response(
                    200,
                    json!({"meta":{"count":2},"results":[native(ZGD),native(ZFG)]})
                        .to_string()
                        .as_bytes(),
                )))
                .unwrap();
        }
    );
    assert_eq!(done.unwrap().state, State::Completed);
    let lib = Library::in_app_dir(tmp.path());
    let saved = lib.search(id).unwrap();
    let summary = saved.summary;
    assert_eq!(summary.kind, "source_lookup");
    assert_eq!(summary.provider, "openalex");
    assert_eq!(summary.retrieved, 2);
    assert_eq!(
        summary.source_lookup.unwrap().status,
        SourceStatus::Ambiguous
    );
    assert!(summary.finished_at_ms.unwrap() >= summary.started_at_ms);
    assert_eq!(
        serde_json::to_value(saved.query).unwrap()["target"]["issn"],
        "26986752"
    );
    assert_eq!(
        lib.search_sources(
            id,
            Page {
                offset: 1,
                limit: 1
            }
        )
        .unwrap()[0]
            .source
            .id,
        "S7407061930"
    );
    assert!(
        lib.search_results(id, false, Page::default())
            .unwrap()
            .is_empty()
    );
    assert!(lib.candidates(session, Page::default()).unwrap().is_empty());
    assert_eq!(
        lib.search_history(session, Page::default()).unwrap().len(),
        1
    );
    lib.delete_session(session).unwrap();
    assert!(lib.search_sources(id, Page::default()).is_err());
    assert_eq!(lib.known_sources(&lookup.target).unwrap().len(), 2);
}

#[tokio::test]
async fn partial_issn_results_keep_valid_rows_without_confirming_the_whole_lookup() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let lookup = SourceLookup {
        target: SourceTarget::Issn("2698-6752".into()),
        limit: 1,
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(
            session,
            id,
            Query::SourceLookup(lookup),
            &client,
            Wait::default()
        ),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            let body = json!({"meta":{"count":1,"page":2,"per_page":1},"results":[native(ZFG)]});
            reply
                .send(Ok(response(200, body.to_string().as_bytes())))
                .unwrap();
        }
    );
    let summary = done.unwrap();
    assert_eq!(summary.state, State::Partial);
    assert_eq!(
        summary.source_lookup.unwrap().status,
        SourceStatus::Incomplete
    );
    assert_eq!(
        lib.search_sources(id, Page::default()).unwrap()[0]
            .source
            .id,
        "S7407061930"
    );
}

#[tokio::test]
async fn a_linking_number_is_evidence_by_id_but_not_an_issn_match() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let lookup = SourceLookup {
        target: SourceTarget::Id("S1".into()),
        limit: 25,
    };
    let (done, ()) = tokio::join!(
        lib.lookup_sources(&lookup, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200,br#"{"id":"S1","type":"journal","display_name":"Example","issn_l":"2698-6752","issn":null}"#))).unwrap();
        }
    );
    let results = done.unwrap();
    assert_eq!(results.report.status, SourceStatus::Confirmed);
    assert_eq!(
        results.sources[0].source.issn_l.as_deref(),
        Some("2698-6752")
    );
    assert!(results.sources[0].source.issns.is_empty());
    assert!(
        lib.known_sources(&SourceTarget::Issn("2698-6752".into()))
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn an_institution_host_is_not_a_publisher() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let lookup = SourceLookup {
        target: SourceTarget::Name("Repository".into()),
        limit: 25,
    };
    let (done, ()) = tokio::join!(
        lib.lookup_sources(&lookup, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200,br#"{"meta":{"count":2},"results":[
           {"id":"S1","type":"repository","display_name":"Repository A","host_organization":"https://openalex.org/I1","host_organization_name":"University"},
           {"id":"S2","type":"repository","display_name":"Repository B","host_organization":"https://openalex.org/P2","host_organization_name":"Press"}
        ]}"#))).unwrap();
        }
    );
    let results = done.unwrap();
    assert_eq!(results.sources[0].source.publisher, None);
    assert_eq!(
        results.sources[1].source.publisher.as_deref(),
        Some("Press")
    );
}
