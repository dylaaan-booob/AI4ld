use super::fixture::*;
use super::*;

#[tokio::test(start_paused = true)]
async fn distribution_cooldown_survives_restart_and_does_not_block_openalex() {
    use crate::library::{
        Library,
        sources::{SourceLookup, SourceStatus, SourceTarget},
    };
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(tmp.path());
    let registry = library.source_registry();
    let (client, mut wire) = controlled(tmp.path());
    let (limited, ()) = tokio::join!(registry.check(&client, Wait::default()), async {
        let (_, reply) = wire.recv().await.unwrap();
        let mut response = response(429, b"");
        response
            .headers
            .insert("retry-after", "300".parse().unwrap());
        reply.send(Ok(response)).unwrap();
    });
    assert_eq!(limited.unwrap_err().cause.as_deref(), Some("service_limit"));
    drop(client);
    let (client, mut wire) = controlled(tmp.path());
    assert_eq!(
        registry
            .update(&client, Wait::default())
            .await
            .unwrap_err()
            .cause
            .as_deref(),
        Some("service_limit")
    );
    let lookup = SourceLookup {
        target: SourceTarget::Id("S137773608".into()),
        limit: 1,
    };
    let (result, ()) = tokio::join!(
        library.lookup_sources(&lookup, &client, Wait::default()),
        async {
            let (request, reply) = wire.recv().await.unwrap();
            assert_eq!(request.url().host_str(), Some("api.openalex.org"));
            reply.send(Ok(response(404, b""))).unwrap();
        }
    );
    assert_eq!(result.unwrap().report.status, SourceStatus::Empty);
}

#[tokio::test]
async fn access_reloads_between_requests_and_never_enters_the_url() {
    let app = tempfile::tempdir().unwrap();
    let (coordinator, mut wire) = controlled(app.path());
    for key in ["first", "second"] {
        access::update_in(app.path(), Field::OpenAlexKey, Some(key.into())).unwrap();
        let (result, ()) = tokio::join!(
            coordinator.execute(Request::OpenAlexWork("W123".into()), Wait::default()),
            async {
                let (request, reply) = wire.recv().await.unwrap();
                assert_eq!(
                    request.url().as_str(),
                    "https://api.openalex.org/works/W123"
                );
                assert_eq!(request.headers()["authorization"], format!("Bearer {key}"));
                assert!(request.headers()["authorization"].is_sensitive());
                reply
                    .send(Ok(response(200, br#"{"id":"https://openalex.org/W123"}"#)))
                    .unwrap();
            }
        );
        assert_eq!(result.unwrap().status, 200);
    }
}

#[tokio::test(start_paused = true)]
async fn only_app_credentials_select_access_and_keyless_paging_fails_locally() {
    let app = tempfile::tempdir().unwrap();
    let (c, mut wire) = controlled(app.path());
    for params in [
        vec![("cursor".into(), "abc".into())],
        vec![("api_key".into(), "bad".into())],
    ] {
        let result = tokio::time::timeout(
            std::time::Duration::from_millis(10),
            c.execute(Request::OpenAlexWorks(params), Wait::default()),
        )
        .await;
        assert!(matches!(
            result,
            Ok(Err(Failure::NoAccess | Failure::InvalidRequest))
        ));
    }
    access::update_in(
        app.path(),
        Field::CrossrefMailto,
        Some("test@example.org".into()),
    )
    .unwrap();
    for plus in [false, true] {
        if plus {
            access::update_in(app.path(), Field::CrossrefKey, Some("test".into())).unwrap();
        }
        let (result, ()) = tokio::join!(
            c.execute(
                Request::CrossrefDoi("10.1234/a?b#c".into()),
                Wait::default()
            ),
            async {
                let (request, reply) = wire.recv().await.unwrap();
                assert_eq!(request.url().path(), "/works/10.1234%2Fa%3Fb%23c");
                if plus {
                    assert_eq!(request.headers()["crossref-api-key"], "Bearer test");
                    assert!(request.url().query().is_none());
                } else {
                    assert_eq!(request.url().query(), Some("mailto=test%40example.org"));
                }
                reply.send(Ok(response(403, b"forbidden"))).unwrap();
            }
        );
        assert_eq!(result, Err(Failure::NoAccess));
    }
}

use tokio::time::{Duration, timeout};
fn doi(id: &str) -> Request {
    Request::CrossrefDoi(format!("10.1234/{id}"))
}
fn list() -> Request {
    Request::CrossrefWorks(vec![(
        "filter".into(),
        "doi:10.1234/A,doi:10.1234/B".into(),
    )])
}

#[tokio::test(start_paused = true)]
async fn crossref_pool_concurrency_and_request_kind_rates_follow_response() {
    let app = tempfile::tempdir().unwrap();
    let (c, mut wire) = controlled(app.path());
    let run = |request| {
        let c = c.clone();
        tokio::spawn(async move { c.execute(request, Wait::default()).await })
    };
    let first = run(doi("a"));
    let (_, a) = wire.recv().await.unwrap();
    let second = run(list());
    assert!(timeout(Duration::from_secs(1), wire.recv()).await.is_err());
    a.send(Ok(response(200, b"{}"))).unwrap();
    let (_, b) = wire.recv().await.unwrap();
    let mut result = response(200, b"{}");
    for (name, value) in [
        ("x-rate-limit-limit", "2"),
        ("x-rate-limit-interval", "6s"),
        ("x-concurrency-limit", "2"),
    ] {
        result.headers.insert(name, value.parse().unwrap());
    }
    b.send(Ok(result)).unwrap();
    second.await.unwrap().unwrap();
    let start = Instant::now();
    let third = run(list());
    let fourth = run(doi("b"));
    let (request, d) = wire.recv().await.unwrap();
    assert_eq!(request.url().path(), "/works/10.1234%2Fb");
    assert_eq!(start.elapsed(), Duration::ZERO);
    let (_, c) = wire.recv().await.unwrap();
    assert_eq!(start.elapsed(), Duration::from_secs(3));
    c.send(Ok(response(200, b"{}"))).unwrap();
    d.send(Ok(response(200, b"{}"))).unwrap();
    for handle in [first, third, fourth] {
        handle.await.unwrap().unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn exact_consumers_cancel_expire_disconnect_and_succeed_independently() {
    let app = tempfile::tempdir().unwrap();
    let (c, mut wire) = controlled(app.path());
    let run = |wait| {
        let c = c.clone();
        tokio::spawn(async move { c.execute(doi("shared"), wait).await })
    };
    let token = CancellationToken::new();
    let first = run(Wait {
        cancel: token.clone(),
        ..Wait::default()
    });
    let (_, reply) = wire.recv().await.unwrap();
    let second = run(Wait {
        deadline: Some(Instant::now() + Duration::from_secs(1)),
        ..Wait::default()
    });
    let disconnected = run(Wait::default());
    let survivor = run(Wait::default());
    tokio::task::yield_now().await;
    token.cancel();
    disconnected.abort();
    assert_eq!(
        timeout(Duration::from_secs(1), first)
            .await
            .unwrap()
            .unwrap(),
        Err(Failure::Cancelled)
    );
    assert_eq!(second.await.unwrap(), Err(Failure::BudgetExhausted));
    reply.send(Ok(response(200, b"saved"))).unwrap();
    assert_eq!(survivor.await.unwrap().unwrap().body, "saved");
    assert!(wire.try_recv().is_err());
    let fresh = run(Wait::default());
    wire.recv()
        .await
        .unwrap()
        .1
        .send(Ok(response(200, b"new")))
        .unwrap();
    assert_eq!(fresh.await.unwrap().unwrap().body, "new");
}

#[tokio::test(start_paused = true)]
async fn local_queue_wait_is_excluded_from_execution_time_but_counts_towards_deadline() {
    let app = tempfile::tempdir().unwrap();
    let (c, mut wire) = controlled(app.path());
    let run = |id, wait| {
        let c = c.clone();
        tokio::spawn(async move { c.execute(doi(id), wait).await })
    };
    let first = run("a", Wait::default());
    let (_, reply) = wire.recv().await.unwrap();
    let mut result = response(200, b"{}");
    result
        .headers
        .insert("x-rate-limit-limit", "1".parse().unwrap());
    result
        .headers
        .insert("x-rate-limit-interval", "120s".parse().unwrap());
    reply.send(Ok(result)).unwrap();
    first.await.unwrap().unwrap();
    let start = Instant::now();
    let second = run("b", Wait::default());
    let third = run(
        "c",
        Wait {
            deadline: Some(start + Duration::from_secs(5)),
            ..Wait::default()
        },
    );
    assert_eq!(third.await.unwrap(), Err(Failure::BudgetExhausted));
    let (request, reply) = wire.recv_within(Duration::from_secs(121)).await.unwrap();
    assert_eq!(request.url().path(), "/works/10.1234%2Fb");
    assert_eq!(start.elapsed(), Duration::from_secs(120));
    assert_eq!(
        timeout(Duration::from_secs(121), second)
            .await
            .unwrap()
            .unwrap(),
        Err(Failure::BudgetExhausted)
    );
    assert!(reply.is_closed());
}

#[tokio::test(start_paused = true)]
async fn local_admission_is_bounded_and_released_by_cancelled_waiters() {
    let app = tempfile::tempdir().unwrap();
    let (c, mut wire) = controlled(app.path());
    let token = CancellationToken::new();
    let mut tasks = vec![];
    for _ in 0..300 {
        let c = c.clone();
        let wait = Wait {
            cancel: token.clone(),
            ..Wait::default()
        };
        tasks.push(tokio::spawn(async move { c.execute(doi("a"), wait).await }));
    }
    let (_, mut original) = wire.recv().await.unwrap();
    tokio::task::yield_now().await;
    assert_eq!(
        timeout(Duration::from_secs(1), c.execute(doi("b"), Wait::default()))
            .await
            .unwrap(),
        Err(Failure::LocalResource)
    );
    token.cancel();
    for t in tasks {
        assert!(matches!(
            t.await.unwrap(),
            Err(Failure::Cancelled | Failure::LocalResource)
        ));
    }
    original.closed().await;
    let (out, ()) = tokio::join!(c.execute(doi("other"), Wait::default()), async {
        wire.recv()
            .await
            .unwrap()
            .1
            .send(Ok(response(200, b"{}")))
            .unwrap();
    });
    out.unwrap();
}

#[tokio::test(start_paused = true)]
async fn retry_after_seconds_and_http_date_survive_restart_and_do_not_block_other_providers() {
    for delay in [
        "3".to_owned(),
        httpdate::fmt_http_date(std::time::SystemTime::now() + Duration::from_secs(5)),
    ] {
        let app = tempfile::tempdir().unwrap();
        let (c, mut wire) = controlled(app.path());
        let wait = Wait {
            deadline: Some(Instant::now() + Duration::from_millis(250)),
            ..Wait::default()
        };
        let (out, ()) = tokio::join!(c.execute(doi("first"), wait), async {
            let mut result = response(429, b"rate limit");
            result.headers.insert("retry-after", delay.parse().unwrap());
            wire.recv().await.unwrap().1.send(Ok(result)).unwrap();
        });
        assert_eq!(out, Err(Failure::BudgetExhausted));
        drop(c);
        let (c, mut wire) = controlled(app.path());
        let start = Instant::now();
        let (out, openalex, ()) = tokio::join!(
            c.execute(doi("new"), Wait::default()),
            c.execute(Request::OpenAlexWork("W123".into()), Wait::default()),
            async {
                let (request, reply) = wire.recv().await.unwrap();
                assert_eq!(request.url().host_str(), Some("api.openalex.org"));
                assert_eq!(start.elapsed(), Duration::ZERO);
                reply.send(Ok(response(200, b"{}"))).unwrap();
                let (_, reply) = wire.recv().await.unwrap();
                assert!(start.elapsed() >= Duration::from_secs(if delay == "3" { 2 } else { 3 }));
                reply.send(Ok(response(200, b"{}"))).unwrap();
            }
        );
        out.unwrap();
        openalex.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn openalex_special_search_limits_are_additional_and_not_daily_budgets() {
    let app = tempfile::tempdir().unwrap();
    let (c, mut wire) = controlled(app.path());
    let start = Instant::now();
    for (request, elapsed) in [
        (
            Request::OpenAlexWorks(vec![(
                "filter".into(),
                "topics.id:T1|T2|T3|T4|T5|T6|T7|T8|T9|T10|T11".into(),
            )]),
            0,
        ),
        (
            Request::OpenAlexWorks(vec![(
                "search".into(),
                "a AND b AND c AND d AND e AND f OR g".into(),
            )]),
            100,
        ),
        (Request::OpenAlexWork("W1".into()), 200),
        (
            Request::OpenAlexWorks(vec![(
                "filter".into(),
                "primary_topic.id:T1|T2|T3|T4|T5|T6|T7|T8|T9|T10|T11".into(),
            )]),
            1000,
        ),
        (
            Request::OpenAlexWorks(vec![(
                "search".into(),
                "a AND b AND c AND d AND e AND f OR h".into(),
            )]),
            1100,
        ),
    ] {
        let (result, ()) = tokio::join!(c.execute(request, Wait::default()), async {
            let (_, reply) = wire.recv().await.unwrap();
            assert_eq!(start.elapsed(), Duration::from_millis(elapsed));
            let mut result = response(200, b"{}");
            result
                .headers
                .insert("x-ratelimit-limit", "500".parse().unwrap());
            reply.send(Ok(result)).unwrap();
        });
        result.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn daily_limits_and_inflight_results_are_bound_to_the_active_openalex_credential() {
    let app = tempfile::tempdir().unwrap();
    let (c, mut wire) = controlled(app.path());
    let start = |key: &str| {
        access::update_in(app.path(), Field::OpenAlexKey, Some(key.into())).unwrap();
        let c = c.clone();
        tokio::spawn(async move {
            c.execute(Request::OpenAlexWork("W123".into()), Wait::default())
                .await
        })
    };
    let a = start("first-key");
    let (_, first) = wire.recv().await.unwrap();
    let b = start("second-key");
    let (_, second) = timeout(Duration::from_secs(1), wire.recv())
        .await
        .unwrap()
        .unwrap();
    let mut exhausted = response(429, br#"{"reason":"daily_budget"}"#);
    exhausted
        .headers
        .insert("x-ratelimit-reset", "7200".parse().unwrap());
    first.send(Ok(exhausted)).unwrap();
    second.send(Ok(response(200, b"{}"))).unwrap();
    assert_eq!(
        timeout(Duration::from_secs(1), a).await.unwrap().unwrap(),
        Err(Failure::ServiceLimit)
    );
    b.await.unwrap().unwrap();
    assert_eq!(
        start("first-key").await.unwrap(),
        Err(Failure::ServiceLimit)
    );
    assert!(wire.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn retry_transient_failures_only_and_share_service_outages_across_endpoints() {
    let app = tempfile::tempdir().unwrap();
    let (c, mut wire) = controlled(app.path());
    let start = Instant::now();
    let (out, list_out, ()) = tokio::join!(
        c.execute(doi("one"), Wait::default()),
        async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            c.execute(list(), Wait::default()).await
        },
        async {
            let (_, reply) = wire.recv().await.unwrap();
            let mut unavailable = response(503, b"");
            unavailable
                .headers
                .insert("retry-after", "4".parse().unwrap());
            reply.send(Ok(unavailable)).unwrap();
            for _ in 0..2 {
                let (request, reply) = wire.recv().await.unwrap();
                assert!(start.elapsed() >= Duration::from_secs(4));
                if request.url().query().is_some() {
                    reply.send(Ok(response(400, b"invalid query"))).unwrap();
                } else {
                    reply.send(Err(Failure::Network)).unwrap();
                }
            }
            wire.recv()
                .await
                .unwrap()
                .1
                .send(Ok(response(200, b"success")))
                .unwrap();
        }
    );
    assert_eq!(out.unwrap().body, "success");
    assert_eq!(list_out, Err(Failure::Http(400)));
    let (exhausted, ()) = tokio::join!(c.execute(doi("two"), Wait::default()), async {
        for _ in 0..3 {
            wire.recv()
                .await
                .unwrap()
                .1
                .send(Err(Failure::Network))
                .unwrap();
        }
    });
    assert_eq!(exhausted, Err(Failure::Network));
    assert!(wire.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn stalled_connection_retries_within_the_original_budget_and_remains_cancellable() {
    let app = tempfile::tempdir().unwrap();
    // Stall in connection setup while keeping the actual HTTP client and
    // retry policy. No external resolver or network is involved.
    struct Stalled(tokio::sync::mpsc::UnboundedSender<()>);
    impl reqwest::dns::Resolve for Stalled {
        fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
            self.0.send(()).unwrap();
            Box::pin(std::future::pending())
        }
    }
    let (attempt, mut attempts) = tokio::sync::mpsc::unbounded_channel();
    let builder = Client::builder()
        .no_proxy()
        .dns_resolver(Arc::new(Stalled(attempt)));
    let c = Coordinator(Arc::new(
        Shared::with_client(app.path().to_owned(), builder).unwrap(),
    ));
    let wait = Wait::default();
    let cancel = wait.cancel.clone();
    let started = Instant::now();
    let request = c.execute(list(), wait);
    tokio::pin!(request);
    tokio::select! {
        result = &mut request => panic!("no retry before {result:?}"),
        () = async {
            attempts.recv().await.unwrap();
            attempts.recv().await.unwrap();
        } => {
            assert!(started.elapsed() < BUDGET);
            cancel.cancel();
            assert_eq!(request.await,Err(Failure::Cancelled));
        }
    }
    let deadline = Instant::now() + Duration::from_secs(1);
    let short = Wait {
        deadline: Some(deadline),
        ..Wait::default()
    };
    assert_eq!(
        c.execute(doi("another"), short).await,
        Err(Failure::BudgetExhausted)
    );
    assert!(Instant::now() < deadline + Duration::from_secs(1));
}

#[tokio::test(start_paused = true)]
async fn opencitations_uses_native_auth_and_one_ip_lane_even_after_token_changes() {
    let app = tempfile::tempdir().unwrap();
    let (c, mut wire) = controlled(app.path());
    access::update_in(
        app.path(),
        Field::CrossrefMailto,
        Some("a@example.org".into()),
    )
    .unwrap();
    access::update_in(app.path(), Field::OpenAlexKey, Some("other".into())).unwrap();
    let mut last = None;
    for key in [None, Some("first"), Some("second")] {
        access::update_in(app.path(), Field::OpenCitationsToken, key.map(String::from)).unwrap();
        let (done, ()) = tokio::join!(
            c.execute(
                Request::OpenCitations(
                    opencitations::Direction::References,
                    "omid:br/06101801781".into()
                ),
                Wait::default()
            ),
            async {
                let (req, reply) = wire.recv().await.unwrap();
                assert_eq!(
                    req.url().as_str(),
                    "https://api.opencitations.net/index/v2/references/omid:br%2F06101801781"
                );
                assert_eq!(
                    req.headers()
                        .get("authorization")
                        .map(|v| v.to_str().unwrap()),
                    key
                );
                assert!(!req.headers().contains_key("crossref-api-key"));
                if key.is_some() {
                    assert!(req.headers()["authorization"].is_sensitive());
                }
                if let Some(prev) = last {
                    assert!(Instant::now().duration_since(prev) >= Duration::from_secs(1) / 3);
                }
                last = Some(Instant::now());
                reply.send(Ok(response(200, b"[]"))).unwrap();
            }
        );
        assert_eq!(done.unwrap().status, 200);
    }
}

#[tokio::test(start_paused = true)]
async fn opencitations_retry_after_survives_restart_and_keeps_crossref_available() {
    use opencitations::Direction;
    let app = tempfile::tempdir().unwrap();
    let (c, mut wire) = controlled(app.path());
    let request = |direction| Request::OpenCitations(direction, "pmid:33817056".into());
    let (out, ()) = tokio::join!(
        c.execute(request(Direction::References), Wait::default()),
        async {
            let mut result = response(429, b"rate limit");
            result.headers.insert("retry-after", "120".parse().unwrap());
            wire.recv().await.unwrap().1.send(Ok(result)).unwrap();
        }
    );
    assert_eq!(out, Err(Failure::ServiceLimit));
    drop(c);
    let (c, mut wire) = controlled(app.path());
    access::update_in(app.path(), Field::OpenCitationsToken, Some("new".into())).unwrap();
    assert_eq!(
        c.execute(request(Direction::Citations), Wait::default())
            .await,
        Err(Failure::ServiceLimit)
    );
    let (out, ()) = tokio::join!(c.execute(doi("example"), Wait::default()), async {
        let (req, reply) = wire.recv().await.unwrap();
        assert_eq!(req.url().host_str(), Some("api.crossref.org"));
        assert!(!req.headers().contains_key("authorization"));
        reply.send(Ok(response(200, b"{}"))).unwrap();
    });
    assert!(out.is_ok());
}

#[tokio::test(start_paused = true)]
async fn incoming_relations_keep_native_page_and_result_links_across_cursors() {
    use crate::library::{
        Library,
        search::{Page, Query},
    };
    let app = tempfile::tempdir().unwrap();
    access::update_in(app.path(), Field::OpenAlexKey, Some("fixture-only".into())).unwrap();
    let (client, mut wire) = controlled(app.path());
    let lib = Library::in_app_dir(app.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = uuid::Uuid::new_v4();
    let query = Query::OpenAlexCitation {
        seed: pages::TargetKey::WorkId("W1".into()),
        direction: openalex::Citation::Cites,
        limit: None,
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            for body in [
                br#"{"id":"https://openalex.org/W1"}"#.as_slice(),
                br#"{"meta":{"count":2,"next_cursor":"next"},"results":[{"id":"https://openalex.org/W2","title":"Two","doi":"10.1234/two","referenced_works":["https://openalex.org/W1"]}]}"#,
                br#"{"meta":{"count":2},"results":[{"id":"https://openalex.org/W3","title":"Three","doi":"10.1234/three","referenced_works":["https://openalex.org/W1"]}]}"#,
            ]{
                wire.recv().await.unwrap().1.send(Ok(response(200,body))).unwrap();
            }
        }
    );
    assert_eq!(done.unwrap().relations, 2);
    let rows = lib.search_relations(id, Page::default()).unwrap();
    for (i, title) in ["Two", "Three"].into_iter().enumerate() {
        assert_eq!(
            (rows[i].group, rows[i].page, rows[i].index),
            (0, i, i as u64)
        );
        let result = lib.search_result(rows[i].result_id.unwrap()).unwrap();
        assert_eq!(result.result.title.as_deref(), Some(title));
    }
}

#[tokio::test(start_paused = true)]
async fn arxiv_exact_shares_only_identical_targets_and_serializes_every_revision() {
    let app = tempfile::tempdir().unwrap();
    access::update_in(app.path(), Field::CrossrefKey, Some("private".into())).unwrap();
    let (c, mut wire) = controlled(app.path());
    let run = |key: &str, wait| {
        let c = c.clone();
        let query = Request::ArxivExact(key.into());
        tokio::spawn(async move { c.execute(query, wait).await })
    };
    let wait = Wait::default();
    let old = run("1706.03762v1", wait.clone());
    let (request, reply) = wire.recv().await.unwrap();
    assert_eq!(
        request.url().as_str(),
        "https://export.arxiv.org/api/query?id_list=1706.03762v1"
    );
    assert!(!request.headers().contains_key("crossref-api-key"));
    let subscriber = run("1706.03762v1", Wait::default());
    let timeout_wait = Wait {
        deadline: Some(Instant::now() + Duration::from_secs(1)),
        ..Default::default()
    };
    let expiring = run("1706.03762v1", timeout_wait);
    let latest = run("1706.03762", Wait::default());
    assert_eq!(expiring.await.unwrap(), Err(Failure::BudgetExhausted));
    wait.cancel.cancel();
    assert_eq!(old.await.unwrap(), Err(Failure::Cancelled));
    assert!(timeout(Duration::from_secs(4), wire.recv()).await.is_err());
    reply.send(Ok(response(200, b"v1"))).unwrap();
    assert_eq!(subscriber.await.unwrap().unwrap().body, "v1");
    let (request, reply) = wire.recv().await.unwrap();
    let start = Instant::now();
    assert_eq!(request.url().query(), Some("id_list=1706.03762"));
    reply.send(Ok(response(200, b"v7"))).unwrap();
    assert_eq!(latest.await.unwrap().unwrap().body, "v7");
    let next = run("1706.03762v2", Wait::default());
    let (_, reply) = wire.recv().await.unwrap();
    assert!(start.elapsed() >= Duration::from_secs(3));
    reply.send(Ok(response(200, b"v2"))).unwrap();
    assert_eq!(next.await.unwrap().unwrap().body, "v2");
}

#[tokio::test(start_paused = true)]
async fn arxiv_keyword_has_no_credentials_and_never_shares_an_inflight_feed() {
    let app = tempfile::tempdir().unwrap();
    let (c, mut wire) = controlled(app.path());
    let invalid = Request::ArxivKeyword(vec![("api_key".into(), "bad".into())]);
    assert_eq!(
        timeout(Duration::from_secs(1), c.execute(invalid, Wait::default())).await,
        Ok(Err(Failure::InvalidRequest))
    );
    let launch = || {
        let c = c.clone();
        let request = Request::ArxivKeyword(vec![("search_query".into(), "cat:cs.LG".into())]);
        tokio::spawn(async move { c.execute(request, Wait::default()).await })
    };
    let first = launch();
    let (_, reply) = wire.recv().await.unwrap();
    let second = launch();
    assert!(timeout(Duration::from_secs(4), wire.recv()).await.is_err());
    reply.send(Ok(response(200, b"first"))).unwrap();
    assert_eq!(first.await.unwrap().unwrap().body, "first");
    let (_, reply) = timeout(Duration::from_secs(1), wire.recv())
        .await
        .unwrap()
        .unwrap();
    reply.send(Ok(response(200, b"second"))).unwrap();
    assert_eq!(second.await.unwrap().unwrap().body, "second");
}

#[tokio::test(start_paused = true)]
async fn pubmed_form_exact_shares_only_equivalent_requests_and_keeps_subscribers_independent() {
    let app = tempfile::tempdir().unwrap();
    let (c, mut wire) = controlled(app.path());
    let query = |id: &str| Request::Pubmed(pubmed::Utility::Fetch(id.to_owned()));
    let cancel = Wait::default();
    access::update_in(app.path(), Field::NcbiKey, Some("fixture+one".into())).unwrap();
    let (a, b, d, ()) = tokio::join!(
        c.execute(query("1"), cancel.clone()),
        c.execute(query("1"), Wait::default()),
        c.execute(query("2"), Wait::default()),
        async {
            let mut replies = Vec::new();
            for _ in 0..2 {
                let (req, tx) = wire.recv().await.unwrap();
                assert_eq!(req.method(), "POST");
                assert_eq!(
                    req.url().as_str(),
                    "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/efetch.fcgi"
                );
                assert_eq!(
                    req.headers()["content-type"],
                    "application/x-www-form-urlencoded"
                );
                let body = std::str::from_utf8(req.body().unwrap().as_bytes().unwrap()).unwrap();
                assert!(body.contains("api_key=fixture%2Bone"));
                replies.push((body.contains("id=1"), tx));
            }
            cancel.cancel.cancel();
            access::update_in(app.path(), Field::NcbiKey, Some("fixture-two".into())).unwrap();
            let (other, ()) = tokio::join!(c.execute(query("1"), Wait::default()), async {
                let (req, tx) = wire.recv().await.unwrap();
                assert!(
                    std::str::from_utf8(req.body().unwrap().as_bytes().unwrap())
                        .unwrap()
                        .contains("api_key=fixture-two")
                );
                tx.send(Ok(response(302, b""))).unwrap();
            });
            assert_eq!(other, Err(Failure::Http(302)));
            for (one, tx) in replies {
                tx.send(Ok(response(200, if one { b"1" } else { b"2" })))
                    .unwrap();
            }
        }
    );
    assert_eq!(a, Err(Failure::Cancelled));
    assert_eq!(b.unwrap().body, "1");
    assert_eq!(d.unwrap().body, "2");
}

#[tokio::test(start_paused = true)]
async fn pubmed_keyed_traffic_counts_towards_anonymous_ip_limit_and_persists_cooldown() {
    let app = tempfile::tempdir().unwrap();
    let (c, mut wire) = controlled(app.path());
    let query = || Request::Pubmed(pubmed::Utility::Fetch("31452104".into()));
    let start = Instant::now();
    for i in 0..4 {
        let keyed = i < 3;
        access::update_in(app.path(), Field::NcbiKey, keyed.then(|| "fixture".into())).unwrap();
        let (result, ()) = tokio::join!(c.execute(query(), Wait::default()), async {
            let (req, tx) = wire.recv().await.unwrap();
            let mut reply = response(200, b"");
            if keyed {
                assert!((100 * i..=103 * i).contains(&start.elapsed().as_millis()));
            } else {
                assert_eq!(req.method(), "GET");
                assert!(!req.url().as_str().contains("api_key"));
                assert!(start.elapsed().as_millis() >= 1000);
                reply.response.status = 429;
                reply.headers.insert("retry-after", "120".parse().unwrap());
            }
            tx.send(Ok(reply)).unwrap();
        });
        if !keyed {
            assert_eq!(result, Err(Failure::ServiceLimit));
        }
    }
    let (c, _wire) = controlled(app.path());
    assert_eq!(
        c.execute(query(), Wait::default()).await,
        Err(Failure::ServiceLimit)
    );
}

#[tokio::test(start_paused = true)]
async fn rxiv_servers_share_pacing_and_retry_after_but_not_responses() {
    use rxiv::Server::{Biorxiv, Medrxiv};
    let app = tempfile::tempdir().unwrap();
    let (c, mut wire) = controlled(app.path());
    let query = |server| Request::RxivExact(server, "10.1101/339747".into());
    let run = |server, wait| {
        let c = c.clone();
        tokio::spawn(async move { c.execute(query(server), wait).await })
    };
    let wait = Wait::default();
    let cancelled = run(Biorxiv, wait.clone());
    let (bio, answer) = wire.recv().await.unwrap();
    let start = Instant::now();
    let other = run(Biorxiv, Wait::default());
    let different = run(Medrxiv, Wait::default());
    assert!(
        timeout(Duration::from_millis(200), wire.recv())
            .await
            .is_err()
    );
    wait.cancel.cancel();
    assert_eq!(cancelled.await.unwrap(), Err(Failure::Cancelled));
    assert_eq!(bio.url().path(), "/details/biorxiv/10.1101/339747/na/json");
    answer.send(Ok(response(200, b"bio"))).unwrap();
    assert_eq!(other.await.unwrap().unwrap().body, "bio");
    let (med, answer) = wire.recv().await.unwrap();
    assert!(start.elapsed() >= Duration::from_secs(1));
    assert_eq!(med.url().path(), "/details/medrxiv/10.1101/339747/na/json");
    let mut result = response(429, b"rate limit");
    result.headers.insert("retry-after", "120".parse().unwrap());
    answer.send(Ok(result)).unwrap();
    assert_eq!(different.await.unwrap(), Err(Failure::ServiceLimit));
    drop(c);
    let (c, _wire) = controlled(app.path());
    let range = rxiv::Interval {
        server: Biorxiv,
        from: "2025-01-01".into(),
        to: "2025-02-01".into(),
        category: None,
        limit: None,
    };
    assert_eq!(
        c.execute(Request::RxivInterval(range, 0), Wait::default())
            .await,
        Err(Failure::ServiceLimit)
    );
}

#[tokio::test(start_paused = true)]
async fn identical_source_lookups_share_a_keyed_request_but_cancel_independently() {
    use crate::library::{
        Library,
        search::{Query, State},
        sources::{SourceLookup, SourceStatus, SourceTarget},
    };
    let app = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(app.path());
    access::update_in(app.path(), Field::OpenAlexKey, Some("fixture-key".into())).unwrap();
    let lookup = SourceLookup {
        target: SourceTarget::Issn("0028-0836".into()),
        limit: 1,
    };
    let lib = Library::in_app_dir(app.path());
    let session = lib.create_session(None).unwrap().session_id;
    let search = uuid::Uuid::new_v4();
    let wait = Wait::default();
    let cancel = wait.cancel.clone();
    let (cancelled, done, ()) = tokio::join!(
        lib.execute_search(
            session,
            search,
            Query::SourceLookup(lookup.clone()),
            &client,
            wait
        ),
        lib.lookup_sources(&lookup, &client, Wait::default()),
        async {
            let (request, reply) = wire.recv().await.unwrap();
            assert_eq!(
                request.url().as_str(),
                "https://api.openalex.org/sources?filter=issn%3A0028-0836&per_page=100"
            );
            assert!(request.headers()["authorization"].is_sensitive());
            assert_eq!(request.headers()["authorization"], "Bearer fixture-key");
            cancel.cancel();
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(wire.try_recv().is_err());
            reply.send(Ok(response(200,br#"{"meta":{"count":1},"results":[{"id":"https://openalex.org/S137773608","display_name":"Nature","type":"journal","issn_l":"0028-0836","issn":["0028-0836","1476-4687"]}]}"#))).unwrap();
        }
    );
    assert_eq!(cancelled.unwrap().state, State::Cancelled);
    assert_eq!(done.unwrap().report.status, SourceStatus::Confirmed);
    assert!(
        lib.search_sources(search, Default::default())
            .unwrap()
            .is_empty()
    );
    assert!(
        !serde_json::to_string(&lib.search(search).unwrap())
            .unwrap()
            .contains("fixture-key")
    );
}

#[tokio::test(start_paused = true)]
async fn publisher_lookup_requires_its_own_grant_and_exact_doi() {
    use super::publisher::Access;
    use crate::library::PdfPlatform;
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = super::fixture::controlled(tmp.path());
    let doi = "10.1234/AbC";
    let mut access = Access::default();
    assert!(access.metadata("ieeexplore.ieee.org", doi).is_none());
    access.ieee = Some("synthetic");
    assert!(access.metadata("link.springer.com", doi).is_none());
    access.springer = Some("other");
    assert!(access.metadata("www.nature.com", doi).is_none());
    for (host, expected, by_doi) in [
        (
            "ieeexplore.ieee.org",
            "https://ieeexploreapi.ieee.org/api/v1/search/articles?doi=10.1234%2FAbC&apikey=synthetic",
            false,
        ),
        (
            "ieeexplore.ieee.org",
            "https://ieeexploreapi.ieee.org/api/v1/articles/doi/10.1234%2FAbC?apikey=synthetic",
            true,
        ),
        (
            "link.springer.com",
            "https://api.springernature.com/meta/v2/json?q=doi%3A10.1234%2FAbC&api_key=other",
            false,
        ),
    ] {
        access.ieee_doi_metadata = by_doi;
        let lookup = access.metadata(host, doi).unwrap();
        let request = Request::Publisher(lookup.clone());
        assert!(!format!("{request:?}").contains("synthetic"));
        let (response, ()) = tokio::join!(client.execute(request, Wait::default()), async {
            let (request, reply) = wire.recv().await.unwrap();
            assert_eq!(request.url().as_str(), expected);
            let rows=br#"{
               "articles":[{"doi":"10.1234/other","article_number":12345},{"doi":"10.1234/ABC","article_number":7654321,"pdf_url":"https://example.org/ieee"}],
               "records":[{"doi":"10.1234/other","url":[{"format":"pdf","value":"https://example.org/wrong"}]},{"doi":"10.1234/abc","url":[{"format":"html","value":"https://example.org/page"},{"format":"PDF","value":"https://example.org/springer"}]}]
            }"#;
            reply.send(Ok(super::fixture::response(200, rows))).unwrap();
        });
        let facts = lookup.observation(response.unwrap()).unwrap();
        assert_eq!(facts.locations.len(), 1);
        if host == "link.springer.com" {
            assert_eq!(facts.locations[0].url, "https://example.org/springer");
        } else {
            assert_eq!(facts.platform, Some(PdfPlatform::Ieee("7654321".into())));
            assert_eq!(facts.locations[0].url, "https://example.org/ieee");
        }
    }
}
