use super::*;
use serde_json::json;

async fn run(
    lib: &Library,
    query: Value,
    pages: Vec<Value>,
    key: bool,
) -> (crate::library::search::Search, Vec<reqwest::Url>) {
    let tmp = tempfile::tempdir().unwrap();
    if key {
        crate::provider::access::update_in(
            tmp.path(),
            crate::provider::Field::OpenAlexKey,
            Some("fixture".into()),
        )
        .unwrap();
    }
    let (client, mut wire) = controlled(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let mut requests = vec![];
    let (done, ()) = tokio::join!(
        lib.execute_search(
            session,
            id,
            serde_json::from_value(query).unwrap(),
            &client,
            Wait::default()
        ),
        async {
            for page in pages {
                let (req, reply) =
                    tokio::time::timeout(std::time::Duration::from_secs(3), wire.recv())
                        .await
                        .unwrap()
                        .unwrap();
                requests.push(req.url().clone());
                let mut r = response(200, b"");
                r.response.body = serde_json::to_vec(&page).unwrap().into();
                reply.send(Ok(r)).unwrap();
            }
            drop(wire);
        }
    );
    done.unwrap();
    (lib.search(id).unwrap(), requests)
}

fn article(id: usize) -> Value {
    let mut a = serde_json::from_slice::<Value>(ARTICLE).unwrap()["results"][0].take();
    a["id"] = json!(format!("W{id}"));
    a["primary_location"] = a["locations"][0].clone();
    a
}

fn journal() -> Value {
    json!({"kind":"openalex_keyword","scope":"journal","issn":["14764687"]})
}

#[tokio::test]
async fn keyword_journal_requires_the_requested_primary_source_and_non_submitted_version() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let mut rows: Vec<_> = (1..=7).map(article).collect();
    rows[1]["primary_location"]["version"] = json!("submittedVersion");
    rows[2]["primary_location"]["source"]["type"] = json!("repository");
    rows[3]["primary_location"]["source"]["issn"] = json!(["0028-0836"]);
    rows[4]["type"] = json!("preprint");
    rows[5]["type"] = json!("paratext");
    rows[6]["is_paratext"] = json!(true);
    let (result, requests) = run(
        &lib,
        journal(),
        vec![json!({"meta":{"count":7},"results":rows})],
        false,
    )
    .await;
    assert!(
        requests[0]
            .query_pairs()
            .any(|(k, v)| k == "filter" && v.contains("primary_location.source.issn:1476-4687"))
    );
    assert_eq!(result.summary.retrieved, 7);
    assert_eq!(result.summary.valid, 1);
    assert_eq!(result.summary.state, State::Completed);
    let hits = lib
        .search_results(result.summary.search_id, false, Default::default())
        .unwrap();
    assert!(hits[0].candidate_id.is_some());
    assert!(
        hits[1..]
            .iter()
            .all(|r| r.problem == Some(Problem::OutOfScope) && r.candidate_id.is_none())
    );
}

#[tokio::test]
async fn keyword_conference_selects_one_position_and_keeps_other_dois_as_clues() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join("config.toml"),
        "[sources]\nconference=['S2','S3']\nissn=['0028-0836']",
    )
    .unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let mut fallback = article(1);
    for (i, version) in [
        (2, "submittedVersion"),
        (3, "publishedVersion"),
        (2, "publishedVersion"),
    ] {
        fallback["locations"].as_array_mut().unwrap().push(json!({"id":format!("doi:10.1234/c{i}"),"version":version,"source":{"id":format!("https://openalex.org/S{i}"),"type":"conference"}}));
    }
    fallback["locations_count"] = json!(4);
    let mut primary = fallback.clone();
    primary["id"] = json!("W2");
    primary["primary_location"] = primary["locations"][3].clone();
    primary["locations"][1]["id"] = json!("draft");
    let (result, requests) = run(
        &lib,
        json!({"kind":"openalex_keyword","scope":"conference","source_id":["S2","s3"]}),
        vec![json!({"meta":{"count":3},"results":[fallback,primary,article(3)]})],
        false,
    )
    .await;
    assert!(requests[0].query_pairs().any(|(k, v)| k == "filter"
        && v.contains("locations.source.id:S2|S3")
        && !v.contains("issn")));
    assert_eq!(result.summary.valid, 2);
    let hits = lib
        .search_results(result.summary.search_id, false, Default::default())
        .unwrap();
    for (hit, doi, selected) in [(&hits[0], "10.1234/c3", 2), (&hits[1], "10.1234/c2", 3)] {
        assert_eq!(hit.doi.as_deref(), Some(doi));
        let a = lib
            .search_result(hit.result_id)
            .unwrap()
            .evidence
            .unwrap()
            .discovery
            .openalex
            .unwrap();
        assert_eq!(a.selected, Some(selected));
        assert_eq!(a.positions.len(), 4);
    }
}

#[tokio::test]
async fn keyword_preprint_preserves_native_expression_dates_facets_sort_and_raw_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let mut preprint = article(1);
    preprint["type"] = json!("preprint");
    preprint["locations"][0]["version"] = json!("submittedVersion");
    preprint["locations"][0]["source"]["type"] = json!("repository");
    preprint["primary_location"] = preprint["locations"][0].clone();
    let expression = "(machin* OR \"neural nets\") AND NOT wom?n";
    let (result,requests)=run(&lib,json!({"kind":"openalex_keyword","scope":"preprint","search_exact":expression,
        "from":"2020-02-29","to":"2024-03-02","keyword_id":["machine-learning","biology"],"topic_id":["T10283"],"primary_topic_id":["T10284"],
        "sort":"publication_date:desc,relevance_score:asc","limit":2}),
        vec![json!({"meta":{"count":8,"next_cursor":"more"},"results":[preprint,article(2)]})],false).await;
    let pairs: std::collections::HashMap<_, _> = requests[0].query_pairs().collect();
    assert_eq!(pairs["corpus"], "core");
    assert_eq!(pairs["search.exact"], expression);
    assert!(!pairs.contains_key("search"));
    assert_eq!(pairs["sort"], "publication_date:desc,relevance_score:asc");
    assert_eq!(pairs["per_page"], "2");
    assert_eq!(
        pairs["filter"],
        "type:preprint,from_publication_date:2020-02-29,to_publication_date:2024-03-02,keywords.id:machine-learning|biology,topics.id:T10283,primary_topic.id:T10284"
    );
    assert!(result.summary.limited);
    assert_eq!(result.summary.retrieved, 2);
    assert_eq!(result.summary.valid, 1);
}

#[tokio::test]
async fn keyword_limit_debits_raw_rows_across_pages_then_groups_even_if_filtered_or_repeated() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let mut query = journal();
    query["topic_id"] = json!((1..=201).map(|i| format!("T{i}")).collect::<Vec<_>>());
    query["keyword_id"] = json!(["neuroscience", "biology"]);
    query["sort"] = json!("publication_date:desc");
    query["limit"] = json!(4);
    let mut rejected = article(2);
    rejected["type"] = json!("preprint");
    let (result, requests) = run(
        &lib,
        query,
        vec![
            json!({"meta":{"count":3,"next_cursor":"follow/+=="},"results":[article(1)]}),
            json!({"meta":{"count":3},"results":[article(1),rejected]}),
            json!({"meta":{"count":2,"next_cursor":"further"},"results":[article(1)]}),
        ],
        true,
    )
    .await;
    assert_eq!(result.summary.retrieved, 4);
    assert_eq!(result.summary.valid, 3);
    assert_eq!(result.summary.distinct_candidates, 1);
    assert_eq!(result.summary.first_problem, Some(Problem::Duplicate));
    assert!(result.summary.limited);
    assert_eq!(result.groups.len(), 3);
    assert_eq!(result.groups[2].total, None);
    assert_eq!(result.groups[2].observed_at, 0);
    for (i, (cursor, count, first)) in [
        ("*", "4", "T1"),
        ("follow/+==", "3", "T1"),
        ("*", "1", "T101"),
    ]
    .into_iter()
    .enumerate()
    {
        let pairs: std::collections::HashMap<_, _> = requests[i].query_pairs().collect();
        assert_eq!(pairs["cursor"], cursor);
        assert_eq!(pairs["per_page"], count);
        assert_eq!(pairs["sort"], "publication_date:desc");
        let filter = &pairs["filter"];
        assert!(filter.contains("keywords.id:neuroscience|biology"));
        assert!(filter.contains(&format!("topics.id:{first}|")));
        assert_eq!(
            filter
                .split("topics.id:")
                .last()
                .unwrap()
                .split('|')
                .count(),
            100
        );
    }
}

#[tokio::test]
async fn keyword_encoded_length_splits_the_or_dimension_without_losing_any_conjunct() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let mut query = journal();
    query["search"] = json!("神经".repeat(420));
    query["keyword_id"] = json!(
        (1..=6)
            .map(|i| format!("{}-{i}", "a".repeat(100)))
            .collect::<Vec<_>>()
    );
    query["primary_topic_id"] = json!(["T11", "T12"]);
    let empty = json!({"meta":{"count":0},"results":[]});
    let (result, requests) = run(&lib, query, vec![empty.clone(), empty], false).await;
    assert_eq!(result.summary.state, State::Completed);
    assert_eq!(result.summary.retrieved, 0);
    assert!(!result.summary.empty_scope);
    let mut ids = vec![];
    for req in requests {
        assert!(req.as_str().len() <= 8190);
        let pairs: std::collections::HashMap<_, _> = req.query_pairs().collect();
        assert_eq!(pairs["search"], "神经".repeat(420));
        let filter = &pairs["filter"];
        assert!(filter.contains("primary_topic.id:T11|T12"));
        assert!(filter.contains("primary_location.source.issn:1476-4687"));
        ids.extend(
            filter
                .split("keywords.id:")
                .nth(1)
                .unwrap()
                .split(',')
                .next()
                .unwrap()
                .split('|')
                .map(|v| v.chars().last().unwrap()),
        );
    }
    assert_eq!(ids, ['1', '2', '3', '4', '5', '6']);
}

#[tokio::test]
async fn keyword_partial_pages_keep_every_observation_and_the_reason_for_stopping() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let mut query = journal();
    query["search"] = json!("Should we ditch impact factors?");
    let first = json!({"meta":{"count":3,"next_cursor":"a"},"results":[article(1)]});
    let mut truncated = article(1);
    truncated["locations_count"] = json!(2);
    for (pages, key, problem, count) in [
        (
            vec![first.clone()],
            false,
            Problem::Transport(Failure::NoAccess),
            1,
        ),
        (
            vec![
                first.clone(),
                json!({"meta":{"count":3,"next_cursor":"a"},"results":[article(2)]}),
            ],
            true,
            Problem::NoProgress,
            2,
        ),
        (
            vec![
                first.clone(),
                json!({"meta":{"count":2},"results":[article(2)]}),
            ],
            true,
            Problem::TotalChanged,
            2,
        ),
        (
            vec![
                first.clone(),
                json!({"meta":{"count":3,"timed_out":true},"results":[article(2)]}),
            ],
            true,
            Problem::TimedOut,
            2,
        ),
        (
            vec![first, json!({"meta":{"count":3},"results":null})],
            true,
            Problem::InvalidResponse,
            1,
        ),
        (
            vec![json!({"meta":{"count":1},"results":[truncated]})],
            true,
            Problem::IncompleteWork,
            1,
        ),
    ] {
        let (history, requests) = run(&lib, query.clone(), pages, key).await;
        assert!(
            requests
                .iter()
                .all(|req| !req.query_pairs().any(|(k, _)| k == "sort"))
        );
        assert_eq!(history.summary.state, State::Partial, "{problem:?}");
        assert_eq!(history.summary.retrieved, count);
        assert_eq!(history.summary.first_problem, Some(problem));
        assert_eq!(
            lib.search_results(history.summary.search_id, false, Default::default())
                .unwrap()
                .len(),
            count as usize
        );
    }
}

#[tokio::test]
async fn keyword_relevance_walk_records_skip_risk_even_when_counts_match() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let mut query = journal();
    query["search"] = json!("genetics");
    let (history, requests) = run(
        &lib,
        query,
        vec![
            json!({"meta":{"count":2,"next_cursor":"continue"},"results":[article(1)]}),
            json!({"meta":{"count":2},"results":[article(2)]}),
        ],
        true,
    )
    .await;
    assert!(
        requests
            .iter()
            .all(|u| !u.query_pairs().any(|(k, _)| k == "sort"))
    );
    assert_eq!(
        serde_json::to_value(&history).unwrap()["groups"][0]["relevance_paging_risk"],
        true
    );
    assert_eq!(history.summary.retrieved, 2);
}

#[tokio::test]
async fn count_uses_keyword_predicates_without_retrieving_bibliographies_or_candidates() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let expression = "(machin* OR \"neural nets\") AND NOT wom?n";
    let query = json!({"kind":"openalex_count", "scope":"preprint", "search_exact":expression,
        "from":"2020-02-29","to":"2024-03-02","keyword_id":["machine-learning","biology"],
        "topic_id":["T10283"],"primary_topic_id":["T10284"]});
    let (result, requests) = run(&lib,query,
        vec![json!({"meta":{"count":123456,"per_page":1,"timed_out":false},"results":[{"id":"https://openalex.org/W1"}]})],false).await;
    let s = result.summary;
    assert_eq!(s.kind, "count");
    assert_eq!(s.state, State::Completed);
    assert_eq!(
        serde_json::to_value(&s).unwrap()["aggregate"]["work_count"],
        123456
    );
    assert_eq!(s.retrieved, 0);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path(), "/works");
    let pairs: std::collections::HashMap<_, _> = requests[0].query_pairs().collect();
    assert_eq!(pairs["corpus"], "core");
    assert_eq!(pairs["search.exact"], expression);
    assert_eq!(pairs["per_page"], "1");
    assert_eq!(pairs["select"], "id");
    assert!(!pairs.contains_key("cursor"));
    assert_eq!(
        pairs["filter"],
        "type:preprint,from_publication_date:2020-02-29,to_publication_date:2024-03-02,keywords.id:machine-learning|biology,topics.id:T10283,primary_topic.id:T10284"
    );
    assert!(
        lib.search_results(s.search_id, false, Default::default())
            .unwrap()
            .is_empty()
    );
    assert!(
        lib.candidates(s.session_id, Default::default())
            .unwrap()
            .is_empty()
    );
}

fn count_response(total: u64) -> Value {
    let results = if total > 0 {
        json!([{"id":format!("https://openalex.org/W{total}")}])
    } else {
        json!([])
    };
    json!({"meta":{"count":total,"per_page":1},"results":results})
}

#[tokio::test]
async fn count_sums_disjoint_primary_topics_and_keeps_request_counts_in_one_search() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let mut topics = (1..=101).map(|i| format!("T{i}")).collect::<Vec<_>>();
    topics.push("https://openalex.org/T1".into());
    let query = json!({"kind":"openalex_count","scope":"journal","issn":["00280836","14764687"],
        "search":"deep learning","primary_topic_id":topics});
    let (result, requests) = run(
        &lib,
        query,
        vec![count_response(11), count_response(37)],
        false,
    )
    .await;
    let s = result.summary;
    assert_eq!(s.state, State::Completed);
    assert_eq!(s.aggregate.unwrap().work_count, Some(48));
    assert_eq!(
        lib.search_history(s.session_id, Default::default())
            .unwrap()
            .len(),
        1
    );
    assert_eq!(requests.len(), 2);
    let parts = lib.search_counts(s.search_id, Default::default()).unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].work_count, Some(11));
    assert_eq!(parts[1].work_count, Some(37));
    for (part, request) in parts.iter().zip(&requests) {
        assert_eq!(part.params, request.query_pairs().into_owned().collect());
        assert_eq!(part.params["search"], "deep learning");
        assert!(part.params["filter"].starts_with("primary_location.source.issn:0028-0836|1476-4687,primary_location.source.type:journal,primary_location.version:!submittedVersion,type:!preprint|paratext,primary_topic.id:"));
        assert!(part.observed_at_ms > 0);
        assert_eq!(part.problem, None);
    }
    assert!(parts[0].params["filter"].ends_with("|T100"));
    assert!(parts[1].params["filter"].ends_with("primary_topic.id:T101"));
}

#[tokio::test]
async fn count_keeps_the_total_unknown_for_overlapping_issns_locations_and_terms() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let sources = (1..=101).map(|i| format!("S{i}")).collect::<Vec<_>>();
    std::fs::write(
        tmp.path().join("config.toml"),
        format!("[sources]\nconference={sources:?}"),
    )
    .unwrap();
    // The two verified Nature numbers fall on opposite sides of the OR limit.
    let mut numbers = vec!["0028-0836".to_owned()];
    numbers.extend(
        (1..)
            .filter_map(|i| normalize_issn(&format!("{i:08}")))
            .take(99),
    );
    numbers.push("1476-4687".into());
    let keywords = (1..=101)
        .map(|i| format!("keyword-{i}"))
        .collect::<Vec<_>>();
    let topics = (1..=101).map(|i| format!("T{i}")).collect::<Vec<_>>();
    for (query, last) in [
        (
            json!({"kind":"openalex_count","scope":"journal","issn":numbers}),
            "primary_location.source.issn:1476-4687",
        ),
        (
            json!({"kind":"openalex_count","scope":"conference","source_id":sources}),
            "locations.source.id:S101",
        ),
        (
            json!({"kind":"openalex_count","scope":"preprint","keyword_id":keywords}),
            "keywords.id:keyword-101",
        ),
        (
            json!({"kind":"openalex_count","scope":"preprint","topic_id":topics}),
            "topics.id:T101",
        ),
    ] {
        let (result, requests) = run(
            &lib,
            query,
            vec![count_response(11), count_response(3)],
            false,
        )
        .await;
        let s = result.summary;
        assert_eq!(s.state, State::Partial);
        let agg = serde_json::to_value(s.aggregate).unwrap();
        assert!(agg["work_count"].is_null());
        assert_eq!(agg["possible_overlap"], true);
        assert_eq!(agg["verified"], 2);
        assert_eq!(requests.len(), 2);
        assert!(
            requests[1]
                .query_pairs()
                .any(|(k, v)| k == "filter" && v.contains(last))
        );
        let parts = lib.search_counts(s.search_id, Default::default()).unwrap();
        assert_eq!(parts[0].work_count, Some(11));
        assert_eq!(parts[1].work_count, Some(3));
    }
}

#[tokio::test(start_paused = true)]
async fn count_multi_axis_split_tests_only_nonempty_intersections_for_overlap() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let keywords = (1..=101).map(|i| format!("letter-{i}")).collect::<Vec<_>>();
    let primary = (1..=101).map(|i| format!("T{i}")).collect::<Vec<_>>();
    let query = json!({"kind":"openalex_count","scope":"preprint","keyword_id":keywords,"primary_topic_id":primary});
    for (counts, expected) in [
        ([3, 0, 0, 9], Some(12)),
        ([3, 0, 9, 0], None),
        ([0, 0, 0, 0], Some(0)),
    ] {
        let (result, requests) = run(
            &lib,
            query.clone(),
            counts.map(count_response).to_vec(),
            false,
        )
        .await;
        let aggregate = result.summary.aggregate.unwrap();
        assert_eq!(aggregate.work_count, expected);
        assert_eq!(aggregate.verified, 4);
        assert_eq!(aggregate.possible_overlap, expected.is_none());
        let mut covered = std::collections::HashSet::new();
        for request in requests {
            let filter = request
                .query_pairs()
                .find(|(k, _)| k == "filter")
                .unwrap()
                .1;
            assert!(filter.starts_with("type:preprint,keywords.id:"));
            covered.insert((
                filter.contains("keywords.id:letter-101,"),
                filter.ends_with("primary_topic.id:T101"),
            ));
        }
        assert_eq!(covered.len(), 4);
    }
}

#[tokio::test(start_paused = true)]
async fn count_preserves_verified_parts_when_a_later_response_cannot_confirm_its_total() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let topics = (1..=201).map(|i| format!("T{i}")).collect::<Vec<_>>();
    let query = json!({"kind":"openalex_count","scope":"preprint","primary_topic_id":topics});
    for (bad, problem) in [
        (
            json!({"meta":{"count":0,"timed_out":true},"results":[]}),
            Problem::TimedOut,
        ),
        (
            json!({"meta":{"count":0,"timed_out":"false"},"results":[]}),
            Problem::InvalidResponse,
        ),
        (
            json!({"meta":{"count":-1},"results":[]}),
            Problem::InvalidResponse,
        ),
        (
            json!({"meta":{"count":1.2},"results":[]}),
            Problem::InvalidResponse,
        ),
        (
            json!({"meta":{"count":"0"},"results":[]}),
            Problem::InvalidResponse,
        ),
        (
            json!({"meta":{"count":0},"results":[{"id":"W1"}]}),
            Problem::InvalidResponse,
        ),
        (
            json!({"meta":{"count":1},"results":[]}),
            Problem::InvalidResponse,
        ),
        (
            json!({"meta":{"count":1},"results":[{"id":"S1"}]}),
            Problem::InvalidResponse,
        ),
        (json!({"meta":{},"results":[]}), Problem::InvalidResponse),
    ] {
        let (result, _) = run(&lib, query.clone(), vec![count_response(0), bad], false).await;
        let s = result.summary;
        assert_eq!(s.state, State::Partial);
        assert_eq!(s.first_problem, Some(problem));
        let aggregate = s.aggregate.unwrap();
        assert_eq!(aggregate.work_count, None);
        assert_eq!((aggregate.planned, aggregate.verified), (3, 1));
        let parts = lib.search_counts(s.search_id, Default::default()).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].work_count, Some(0));
        assert_eq!(parts[1].work_count, None);
        assert_eq!(parts[1].problem, Some(problem));
    }
}

#[tokio::test(start_paused = true)]
async fn count_commits_before_waiting_for_the_next_request_and_retains_access_failures() {
    for failure in [
        Failure::Cancelled,
        Failure::BudgetExhausted,
        Failure::NoAccess,
        Failure::ServiceLimit,
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let (client, mut wire) = controlled(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let id = Uuid::new_v4();
        let topics = (1..=101).map(|i| format!("T{i}")).collect::<Vec<_>>();
        let query = serde_json::from_value(
            json!({"kind":"openalex_count","scope":"preprint","primary_topic_id":topics}),
        )
        .unwrap();
        let wait = Wait {
            deadline: Some(tokio::time::Instant::now() + std::time::Duration::from_secs(5)),
            ..Default::default()
        };
        let cancel = wait.cancel.clone();
        let (done, ()) = tokio::join!(
            lib.execute_search(session, id, query, &client, wait),
            async {
                let (_, reply) = wire.recv().await.unwrap();
                reply
                    .send(Ok(response(200, count_response(12).to_string().as_bytes())))
                    .unwrap();
                let (_, reply) = wire.recv().await.unwrap();
                let reopened = Library::in_app_dir(tmp.path());
                assert_eq!(reopened.search_status(id).unwrap().state, State::Running);
                assert_eq!(
                    reopened.search_counts(id, Default::default()).unwrap()[0].work_count,
                    Some(12)
                );
                match failure {
                    Failure::Cancelled => cancel.cancel(),
                    Failure::BudgetExhausted => {
                        tokio::time::advance(std::time::Duration::from_secs(6)).await
                    }
                    Failure::NoAccess => reply.send(Ok(response(403, b""))).unwrap(),
                    Failure::ServiceLimit => {
                        let mut limited = response(429, b"");
                        limited
                            .headers
                            .insert("retry-after", "3600".parse().unwrap());
                        reply.send(Ok(limited)).unwrap();
                    }
                    _ => unreachable!(),
                }
            }
        );
        let s = done.unwrap();
        assert_eq!(
            s.state,
            if failure == Failure::Cancelled {
                State::Cancelled
            } else {
                State::Partial
            }
        );
        assert_eq!(s.first_problem, Some(Problem::Transport(failure)));
        assert_eq!(s.aggregate.unwrap().work_count, None);
        let parts = lib.search_counts(id, Default::default()).unwrap();
        assert_eq!(parts[0].work_count, Some(12));
        assert_eq!(parts[1].problem, Some(Problem::Transport(failure)));
    }
}

#[tokio::test(start_paused = true)]
async fn count_reopens_as_partial_after_executor_loss_even_with_zero_verified_matches() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let (client, mut wire) = controlled(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let topics = (1..=101).map(|i| format!("T{i}")).collect::<Vec<_>>();
    let query = serde_json::from_value(
        json!({"kind":"openalex_count","scope":"preprint","primary_topic_id":topics}),
    )
    .unwrap();
    tokio::select! {
        result=lib.execute_search(session,id,query,&client,Wait::default())=>panic!("unexpected settlement: {result:?}"),
        _=async{
            let (_,reply)=wire.recv().await.unwrap();
            reply.send(Ok(response(200,count_response(0).to_string().as_bytes()))).unwrap();
            wire.recv().await.unwrap()
        }=>{}
    }
    let reopened = Library::in_app_dir(tmp.path());
    let s = reopened.search_status(id).unwrap();
    assert_eq!(s.state, State::Partial);
    assert_eq!(s.aggregate.unwrap().work_count, None);
    assert_eq!(
        reopened.search_counts(id, Default::default()).unwrap()[0].work_count,
        Some(0)
    );
}

#[tokio::test]
async fn count_does_not_accept_keyword_row_limits_or_sorting() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let (client, _wire) = controlled(tmp.path());
    for (name, value) in [
        ("limit", json!(1)),
        ("sort", json!("publication_date:desc")),
    ] {
        let mut query = json!({"kind":"openalex_count","scope":"journal","issn":[]});
        query[name] = value;
        let error = lib
            .execute_search(
                session,
                Uuid::new_v4(),
                serde_json::from_value(query).unwrap(),
                &client,
                Wait::default(),
            )
            .await
            .unwrap_err();
        assert_eq!(error.kind, crate::ErrorKind::InvalidQuery);
    }
    assert!(
        lib.search_history(session, Default::default())
            .unwrap()
            .is_empty()
    );
}

#[tokio::test(start_paused = true)]
async fn count_cannot_sum_distinct_primary_topics_when_the_same_work_is_observed_twice() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let topics = (1..=101).map(|i| format!("T{i}")).collect::<Vec<_>>();
    let query = json!({"kind":"openalex_count","scope":"preprint","primary_topic_id":topics});
    let (result, _) = run(
        &lib,
        query,
        vec![count_response(12), count_response(12)],
        false,
    )
    .await;
    let s = result.summary;
    assert_eq!(s.state, State::Partial);
    assert_eq!(s.first_problem, Some(Problem::Duplicate));
    assert_eq!(s.aggregate.unwrap().work_count, None);
    assert_eq!(
        lib.search_counts(s.search_id, Default::default())
            .unwrap()
            .len(),
        2
    );
}
