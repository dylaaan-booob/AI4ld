use super::*;
use crate::library::{Discovery, sources::SourceTarget};
use serde_json::json;

const NATURE: &[u8] = br#"{"meta":{"count":1},"results":[{"id":"https://openalex.org/S137773608","display_name":"Nature","type":"journal","issn_l":"0028-0836","issn":["0028-0836","1476-4687"]}]}"#;

fn journal<'a>(key: &'a str, issns: &'a [&'a str]) -> Publication<'a> {
    static DISCOVERY: std::sync::LazyLock<Discovery> = std::sync::LazyLock::new(Discovery::default);
    Publication {
        title: Some("Article"),
        wos: Some(key),
        issn: issns.first().copied(),
        metadata: Metadata {
            discovery: Some(&DISCOVERY),
            publication_type: Some(PublicationType::Journal),
            source_name: Some("Nature"),
            issns,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[tokio::test(start_paused = true)]
async fn source_completion_checks_an_issn_once_and_keeps_identity_separate_from_the_paper() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let record = journal("WOS:1", &["1476-4687"]);
    let (Admission::Created(paper), Some(pending)) = lib.admit_with_completion(record).unwrap()
    else {
        panic!("missing automatic source verification");
    };
    let target = lib
        .completion_status(pending.completion_id)
        .unwrap()
        .current
        .unwrap();
    assert_eq!(target.provider, "openalex");
    assert_eq!(target.purpose, "source");
    assert_eq!(
        serde_json::to_value(target.key).unwrap(),
        json!({"issn":"1476-4687"})
    );
    let (done, requests) = probe(&lib, paper.paper_id, Mode::Complete, &[(200, NATURE)]).await;
    assert_eq!(
        requests[0].as_str(),
        "https://api.openalex.org/sources?filter=issn%3A1476-4687&per_page=100"
    );
    assert_eq!(done.state, State::Completed);
    assert_eq!(done.attempts[0].status, LookupStatus::Matched);
    let reopened = Library::in_app_dir(dir.path());
    let saved = reopened.get("WOS:1").unwrap();
    assert_eq!(saved.direct_identifiers, paper.direct_identifiers);
    let book = serde_json::to_value(saved.bibliography).unwrap();
    assert_eq!(book["coverage"][0]["source"]["record_id"], "S137773608");
    assert_eq!(book["source_attribution"]["source_id"], "S137773608");
    assert_eq!(book["source_attribution"]["basis"], "issn");
    assert_eq!(
        reopened
            .known_sources(&SourceTarget::Issn("14764687".into()))
            .unwrap()
            .len(),
        1
    );
    assert!(reopened.list_sessions().unwrap().is_empty());
    let (reuse, _) = probe(&lib, paper.paper_id, Mode::Complete, &[]).await;
    assert!(reuse.attempts.is_empty());
    assert!(lib.admit_with_completion(record).unwrap().1.is_none());
}

fn add(lib: &Library, key: &str, issns: &[&str]) -> Uuid {
    let Admission::Created(paper) = lib.admit(journal(key, issns)).unwrap() else {
        panic!("article not admitted")
    };
    paper.paper_id
}

#[tokio::test(start_paused = true)]
async fn only_confirmed_empty_closes_the_gap_and_a_failed_refresh_does_not_reopen_it() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let id = add(&lib, "WOS:2", &["1476-4687"]);
    let timeout = br#"{"meta":{"count":0,"timed_out":true},"results":[]}"#;
    let (partial, _) = probe(&lib, id, Mode::Complete, &[(200, timeout)]).await;
    assert!(matches!(
        partial.attempts[0].problem,
        Some(Problem::Provider(crossref::Problem::TimedOut))
    ));
    assert!(lib.get("WOS:2").unwrap().bibliography.coverage.is_empty());
    let (empty, _) = probe(&lib, id, Mode::Complete, &[(200, OA_EMPTY)]).await;
    assert_eq!(empty.attempts[0].status, LookupStatus::Empty);
    assert_eq!(
        lib.get("WOS:2").unwrap().bibliography.coverage[0]
            .lookup
            .status,
        LookupStatus::Empty
    );
    let (failed, _) = probe(&lib, id, Mode::Refresh(Refresh::default()), &[(403, b"")]).await;
    assert_eq!(failed.state, State::Failed);
    assert!(failed.attempts[0].problem.is_some());
    assert!(
        probe(&lib, id, Mode::Complete, &[])
            .await
            .0
            .attempts
            .is_empty()
    );
}

const SINGLE: &[u8] = br#"{"meta":{"count":1},"results":[{"id":"S7407053284","type":"journal","display_name":"ZGD","issn":["2698-6752"]}]}"#;

async fn install(lib: &Library, bytes: &[u8], manifest: &[u8]) {
    let (client, mut wire) = controlled(lib.path.parent().unwrap());
    let registry = lib.source_registry();
    let (outcome, ()) = tokio::join!(registry.update(&client, Wait::default()), async {
        for body in [manifest, bytes] {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200, body))).unwrap();
        }
    });
    outcome.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_newly_verified_competitor_blocks_number_only_attribution_but_keeps_the_original_probe() {
    use crate::registry::fixture::{fixture, fixture_manifest};
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let id = add(&lib, "WOS:1", &["2698-6752"]);
    let (first, _) = probe(&lib, id, Mode::Complete, &[(200, SINGLE)]).await;
    assert_eq!(first.state, State::Completed);
    let original = lib.get("WOS:1").unwrap().bibliography;
    assert_eq!(
        original.source_attribution.unwrap().source_id.as_deref(),
        Some("S7407053284")
    );
    assert_eq!(lib.list_by_source("S7407053284").unwrap()[0].paper_id, id);
    let counts = lib.source_counts().unwrap();
    assert_eq!(counts[0].name.as_deref(), Some("ZGD"));
    let file = fixture();
    install(
        &lib,
        &std::fs::read(file.path()).unwrap(),
        &serde_json::to_vec(&fixture_manifest(file.path())).unwrap(),
    )
    .await;
    let other = add(&lib, "WOS:2", &["2698-6752"]);
    let (shared, _) = probe(&lib, other, Mode::Complete, &[]).await;
    let attempt = &shared.attempts[0];
    assert_eq!(attempt.status, LookupStatus::Partial);
    assert!(attempt.problem.is_some());
    let result = attempt.source_lookup.as_ref().unwrap();
    assert_eq!(
        result.report.registry_release.as_deref(),
        Some("2026-10-14")
    );
    assert_eq!(result.report.competing_ids, ["S7407053284", "S7407061930"]);
    assert!(lib.get("WOS:2").unwrap().bibliography.coverage.is_empty());
    lib.source_registry().remove().unwrap();
    let reopened = Library::in_app_dir(dir.path());
    let current = reopened.get("WOS:1").unwrap().bibliography;
    assert_eq!(current.coverage, original.coverage);
    assert!(current.source_attribution.unwrap().source_id.is_none());
    assert!(reopened.list_by_source("S7407053284").unwrap().is_empty());
    assert_eq!(reopened.list_by_source("unresolved").unwrap().len(), 2);
    assert_eq!(reopened.source_counts().unwrap()[0].count, 2);
    let (refresh, _) = probe(
        &reopened,
        id,
        Mode::Refresh(Refresh::default()),
        &[(200, SINGLE)],
    )
    .await;
    assert_eq!(refresh.state, State::Partial);
    assert_eq!(
        reopened.get("WOS:1").unwrap().bibliography.coverage,
        original.coverage
    );
    let old = reopened.completion_status(first.completion_id).unwrap();
    assert_eq!(old.attempts[0].status, LookupStatus::Matched);
}

#[tokio::test(start_paused = true)]
async fn only_a_complete_number_probe_can_be_reused_for_another_record() {
    use crate::library::sources::SourceLookup;
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let (client, mut wire) = controlled(dir.path());
    let truncated = String::from_utf8_lossy(NATURE).replace("\"count\":1", "\"count\":2");
    let lookup = SourceLookup {
        target: SourceTarget::Issn("14764687".into()),
        limit: 1,
    };
    let (partial, ()) = tokio::join!(
        lib.lookup_sources(&lookup, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200, truncated.as_bytes()))).unwrap();
        }
    );
    assert_eq!(partial.unwrap().sources.len(), 1);
    let one = add(&lib, "WOS:1", &["1476-4687"]);
    let (checked, requests) = probe(&lib, one, Mode::Complete, &[(200, NATURE)]).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(checked.state, State::Completed);
    let two = add(&lib, "WOS:2", &["1476-4687"]);
    let (reuse, _) = probe(&lib, two, Mode::Complete, &[]).await;
    assert_eq!(reuse.state, State::Completed);
    assert_eq!(
        reuse.attempts[0].target.version,
        Identifier::Wos("WOS:2".into())
    );
    assert_eq!(
        serde_json::to_value(&reuse).unwrap()["attempts"][0]["source_lookup"]["route"],
        "known"
    );
    assert_eq!(
        lib.get("WOS:1").unwrap().bibliography.coverage,
        lib.get("WOS:2").unwrap().bibliography.coverage
    );
    let three = add(&lib, "WOS:3", &["0028-0836"]);
    let (_, requests) = probe(&lib, three, Mode::Complete, &[(200, NATURE)]).await;
    assert_eq!(requests.len(), 1);
    let (_, requests) = probe(
        &lib,
        two,
        Mode::Refresh(Refresh::default()),
        &[(200, NATURE)],
    )
    .await;
    assert_eq!(requests.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn an_incompatible_kind_and_number_disagreement_cannot_confirm_a_journal() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let id = add(&lib, "WOS:1", &["1476-4687"]);
    let conference = String::from_utf8_lossy(NATURE).replace("\"journal\"", "\"conference\"");
    let (mismatch, _) = probe(&lib, id, Mode::Complete, &[(200, conference.as_bytes())]).await;
    assert!(matches!(
        mismatch.attempts[0].problem,
        Some(Problem::SourceConflict)
    ));
    assert!(lib.get("WOS:1").unwrap().bibliography.coverage.is_empty());

    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let id = add(&lib, "WOS:2", &["1476-4687", "2698-6752"]);
    let (done, _) = probe(&lib, id, Mode::Complete, &[(200, NATURE), (200, SINGLE)]).await;
    assert_eq!(done.state, State::Partial);
    assert!(matches!(
        done.attempts[1].problem,
        Some(Problem::SourceConflict)
    ));
    let book = lib.get("WOS:2").unwrap().bibliography;
    assert_eq!(book.coverage.len(), 1);
    let resolution = book.source_attribution.unwrap();
    assert!(resolution.source_id.is_none());
    assert_eq!(resolution.candidate_ids, ["S137773608", "S7407053284"]);
}

#[tokio::test(start_paused = true)]
async fn a_damaged_registry_reports_the_failed_target_without_claiming_an_empty_lookup() {
    use crate::registry::fixture::{fixture, fixture_manifest};
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let file = fixture();
    install(
        &lib,
        &std::fs::read(file.path()).unwrap(),
        &serde_json::to_vec(&fixture_manifest(file.path())).unwrap(),
    )
    .await;
    std::fs::write(dir.path().join("openalex-sources.sqlite"), b"truncated").unwrap();
    let id = add(&lib, "WOS:1", &["1476-4687"]);
    let (failed, _) = probe(&lib, id, Mode::Complete, &[]).await;
    assert_eq!(failed.state, State::Failed);
    assert!(matches!(
        failed.attempts[0].problem,
        Some(Problem::Provider(crossref::Problem::InvalidRegistry))
    ));
    assert!(lib.get("WOS:1").unwrap().bibliography.coverage.is_empty());
    lib.source_registry().remove().unwrap();
    let (retry, _) = probe(&lib, id, Mode::Complete, &[(200, NATURE)]).await;
    assert_eq!(retry.state, State::Completed);
}

#[tokio::test(start_paused = true)]
async fn a_shared_source_response_cannot_cover_a_cancelled_or_readmitted_paper() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let (client, mut wire) = controlled(dir.path());
    let first = add(&lib, "WOS:1", &["1476-4687"]);
    let second = add(&lib, "WOS:2", &["1476-4687"]);
    let third = add(&lib, "WOS:3", &["1476-4687"]);
    let wait = Wait::default();
    let cancel = wait.cancel.clone();
    let (lost, cancelled, valid, replacement) = tokio::join!(
        lib.execute_completion(first, Mode::Complete, &client, Wait::default()),
        lib.execute_completion(second, Mode::Complete, &client, wait),
        lib.execute_completion(third, Mode::Complete, &client, Wait::default()),
        async {
            let (request, reply) = wire.recv().await.unwrap();
            assert_eq!(request.url().path(), "/sources");
            cancel.cancel();
            lib.delete(first, lib.delete_preview(first).unwrap().revision)
                .unwrap();
            let replacement = add(&lib, "WOS:1", &["1476-4687"]);
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            assert!(wire.try_recv().is_err());
            reply.send(Ok(response(200, NATURE))).unwrap();
            replacement
        }
    );
    assert!(matches!(
        lost.unwrap().attempts[0].problem,
        Some(Problem::TargetLost)
    ));
    assert_eq!(cancelled.unwrap().state, State::Cancelled);
    assert_eq!(valid.unwrap().state, State::Completed);
    let new = lib.get("WOS:1").unwrap();
    assert_eq!(new.paper_id, replacement);
    assert_ne!(first, replacement);
    assert!(new.bibliography.coverage.is_empty());
    assert!(lib.get("WOS:2").unwrap().bibliography.coverage.is_empty());
    assert_eq!(lib.get("WOS:3").unwrap().bibliography.coverage.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn an_older_source_type_conflict_cannot_be_erased_by_a_later_single_result() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let id = add(&lib, "WOS:1", &["1476-4687"]);
    let conference = String::from_utf8_lossy(NATURE).replace("\"journal\"", "\"conference\"");
    let (wrong, _) = probe(&lib, id, Mode::Complete, &[(200, conference.as_bytes())]).await;
    assert!(matches!(
        wrong.attempts[0].problem,
        Some(Problem::SourceConflict)
    ));
    let (later, _) = probe(
        &lib,
        id,
        Mode::Refresh(Refresh::default()),
        &[(200, NATURE)],
    )
    .await;
    assert!(matches!(
        later.attempts[0].problem,
        Some(Problem::SourceConflict)
    ));
    let record = lib.get("WOS:1").unwrap().bibliography;
    assert!(record.coverage.is_empty());
    assert!(record.source_attribution.unwrap().source_id.is_none());
}

#[tokio::test(start_paused = true)]
async fn adding_an_observed_number_only_schedules_the_new_uncovered_target() {
    use crate::library::Observation;
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let source = Observation {
        provider: "journal".into(),
        record_id: "A".into(),
        observed_at: 1,
    };
    let article = Publication {
        wos: Some("WOS:4"),
        title: Some("Article"),
        source: Some(&source),
        metadata: Metadata {
            source_name: Some("Nature"),
            publication_type: Some(PublicationType::Journal),
            ..Default::default()
        },
        ..Default::default()
    };
    let (Admission::Created(paper), None) = lib.admit_with_completion(article).unwrap() else {
        panic!("name-only evidence caused a request")
    };
    let first = Publication {
        issn: Some("14764687"),
        ..article
    };
    let (_, Some(verify)) = lib.admit_with_completion(first).unwrap() else {
        panic!("missing first verification")
    };
    let mode = lib.completion_status(verify.completion_id).unwrap().mode;
    assert_eq!(
        probe(&lib, paper.paper_id, mode, &[(403, b"")])
            .await
            .0
            .state,
        State::Failed
    );
    assert!(lib.admit_with_completion(first).unwrap().1.is_none());
    let other = Publication {
        issn: Some("0028-0836"),
        ..article
    };
    let (_, Some(verify)) = lib.admit_with_completion(other).unwrap() else {
        panic!("missing second verification")
    };
    let mode = lib.completion_status(verify.completion_id).unwrap().mode;
    let (done, urls) = probe(&lib, paper.paper_id, mode, &[(200, NATURE)]).await;
    assert_eq!(urls.len(), 1);
    assert_eq!(
        urls[0].query(),
        Some("filter=issn%3A0028-0836&per_page=100")
    );
    assert_eq!(done.state, State::Completed);
    assert!(
        lib.get("WOS:4")
            .unwrap()
            .bibliography
            .source_attribution
            .unwrap()
            .source_id
            .is_none()
    );
    let (_, urls) = probe(&lib, paper.paper_id, Mode::Complete, &[(200, NATURE)]).await;
    assert_eq!(
        urls[0].query(),
        Some("filter=issn%3A1476-4687&per_page=100")
    );
    assert_eq!(
        lib.get("WOS:4")
            .unwrap()
            .bibliography
            .source_attribution
            .unwrap()
            .source_id
            .as_deref(),
        Some("S137773608")
    );
}

#[tokio::test(start_paused = true)]
async fn a_later_direct_source_skips_new_probes_but_keeps_the_verified_number_refreshable() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let id = add(&lib, "WOS:1", &["1476-4687"]);
    let _ = probe(&lib, id, Mode::Complete, &[(200, NATURE)]).await;
    let with_id = Publication {
        source_id: Some("S137773608"),
        ..journal("WOS:1", &["1476-4687", "0028-0836"])
    };
    assert!(lib.admit_with_completion(with_id).unwrap().1.is_none());
    let refresh = Mode::Refresh(Refresh {
        source_issn: vec!["14764687".into()].into(),
        ..Default::default()
    });
    let (done, urls) = probe(&lib, id, refresh, &[(200, NATURE)]).await;
    assert_eq!(done.state, State::Completed);
    assert_eq!(urls.len(), 1);
    assert_eq!(
        lib.get("WOS:1")
            .unwrap()
            .bibliography
            .source_attribution
            .unwrap()
            .basis,
        crate::library::SourceBasis::Direct
    );
}

#[tokio::test(start_paused = true)]
async fn source_completion_supplies_the_first_journal_numbers_to_subsequent_searches() {
    for (position, broken) in [(false, false), (true, false), (false, true), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("config.toml"),
            "[[sources.journals]]\nsource_id='S137773608'\nname='Nature'\nissn=[]\n",
        )
        .unwrap();
        let lib = Library::in_app_dir(dir.path());
        if broken {
            std::fs::write(dir.path().join("config.toml"), "[broken").unwrap();
        }
        let checked = if position {
            let work = br#"{"meta":{"count":1},"results":[{
        "id":"https://openalex.org/W1","title":"Article","doi":"https://doi.org/10.1234/a","type":"article",
        "authorships":[],"is_authors_truncated":false,"locations_count":1,"primary_location":{"id":"doi:10.1234/a","doi":"10.1234/a","source":{"type":"journal"}},
        "locations":[{"id":"doi:10.1234/a","doi":"10.1234/a","version":"publishedVersion",
        "source":{"display_name":"Nature","type":"journal","id":"S137773608","issn":["0028-0836","1476-4687"]}}]}]}"#;
            probe(
                &lib,
                seed(&lib),
                Mode::Complete,
                &[
                    (200, HIT),
                    (200, REVERSE_EMPTY),
                    (200, REVERSE_EMPTY),
                    (200, work),
                ],
            )
            .await
            .0
        } else {
            let id = add(&lib, "WOS:9", &["1476-4687"]);
            probe(&lib, id, Mode::Complete, &[(200, NATURE)]).await.0
        };
        assert_eq!(checked.state, State::Completed, "{checked:?}");
        let reopened = Library::in_app_dir(dir.path());
        let saved = reopened.completion_status(checked.completion_id).unwrap();
        assert_eq!(saved.state, State::Completed);
        assert!(saved.execution_problem.is_none());
        if broken {
            let report = serde_json::to_value(saved).unwrap();
            assert_eq!(report["preference_warning"]["kind"], "config");
            assert!(!report.to_string().contains("[broken"));
            continue;
        }
        let session = reopened.create_session(None).unwrap().session_id;
        let qid = Uuid::new_v4();
        let query =
            serde_json::from_value(json!({"kind":"openalex_keyword","scope":"journal"})).unwrap();
        let (client, _wire) = controlled(dir.path());
        let wait = Wait::default();
        wait.cancel.cancel();
        reopened
            .execute_search(session, qid, query, &client, wait)
            .await
            .unwrap();
        let detail = serde_json::to_value(reopened.search(qid).unwrap()).unwrap();
        assert_eq!(
            detail["effective_scope"]["issn"],
            json!(["0028-0836", "1476-4687"]),
            "position={position}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn an_unseen_competitor_blocks_issn_attribution_and_reuse_until_a_complete_recheck() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let id = add(&lib, "WOS:1", &["2698-6752"]);
    probe(&lib, id, Mode::Complete, &[(200, SINGLE)]).await;
    let partial = String::from_utf8_lossy(SINGLE).replace("\"count\":1", "\"count\":2");
    let (done, _) = probe(
        &lib,
        id,
        Mode::Refresh(Refresh::default()),
        &[(200, partial.as_bytes())],
    )
    .await;
    assert_eq!(done.attempts[0].status, LookupStatus::Partial);
    let book = lib.get("WOS:1").unwrap().bibliography;
    assert_eq!(book.coverage.len(), 1);
    assert!(book.source_attribution.unwrap().source_id.is_none());
    let second = add(&lib, "WOS:2", &["2698-6752"]);
    let (_, requests) = probe(&lib, second, Mode::Complete, &[(200, SINGLE)]).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(lib.list_by_source("S7407053284").unwrap().len(), 2);
}
