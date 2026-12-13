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

async fn followed_journals(lib: &Library, dir: &std::path::Path, count: usize) -> Vec<String> {
    let ids: Vec<_> = (1..=count).map(|i| format!("S{i}")).collect();
    for part in ids.chunks(100) {
        let rows: Vec<_> = part
            .iter()
            .map(|id| {
                json!({
                    "id":id,"type":"journal","display_name":"Journal","issn_l":null,"issn":null
                })
            })
            .collect();
        run(
            lib,
            json!({"kind":"source_lookup","target":{"name":"Journal"},"limit":100}),
            vec![json!({"meta":{"count":rows.len()},"results":rows})],
            false,
        )
        .await;
    }
    let config: String = ids
        .iter()
        .map(|id| format!("[[sources.journals]]\nsource_id='{id}'\nname='Journal'\nissn=[]\n"))
        .collect();
    std::fs::write(dir.join("config.toml"), config).unwrap();
    ids
}

#[tokio::test]
async fn journal_ids_reject_secondary_locations_and_conflicting_copies_of_the_primary() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let ids = followed_journals(&lib, tmp.path(), 2).await;
    let mut rows: Vec<_> = (1..=9).map(article).collect();
    // Only the secondary location matches. Another row gives two incompatible
    // source IDs for the very same primary location, both in the requested set.
    rows[1]["primary_location"]["id"] = json!("doi:10.1234/other");
    rows[1]["primary_location"]["source"]["id"] = json!("S3");
    rows[2]["locations"][0]["source"]["id"] = json!("S2");
    rows[3]["primary_location"]["source"]["type"] = json!("conference");
    rows[4]["primary_location"]["version"] = json!("submittedVersion");
    rows[5]["is_paratext"] = json!(true);
    rows[6]["type"] = json!("preprint");
    rows[7]["primary_location"]["source"]["id"] = Value::Null;
    rows[8]["locations"][0]["version"] = json!("submittedVersion");
    let (result, requests) = run(
        &lib,
        json!({"kind":"openalex_keyword","scope":"journal","source_id":ids}),
        vec![json!({"meta":{"count":9},"results":rows})],
        false,
    )
    .await;
    let params: std::collections::HashMap<_, _> = requests[0].query_pairs().collect();
    assert_eq!(
        params["filter"],
        "primary_location.source.id:S1|S2,primary_location.source.type:journal,primary_location.version:!submittedVersion,type:!preprint|paratext"
    );
    let hits = lib
        .search_results(result.summary.search_id, false, Default::default())
        .unwrap();
    assert_eq!(hits.len(), 9);
    assert!(hits[0].candidate_id.is_some());
    for hit in &hits[1..] {
        assert_eq!(hit.problem, Some(Problem::OutOfScope), "{hit:?}");
        assert!(hit.candidate_id.is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn journal_ids_split_all_works_queries_in_order_and_only_sum_disjoint_parts() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let mut ids = followed_journals(&lib, tmp.path(), 101).await;
    ids.push("https://openalex.org/s1".into());
    let mut q = json!({"kind":"openalex_count","scope":"journal","source_id":ids,
        "search_exact":"learn*","from":"2024-02-29","keyword_id":["learning"],"primary_topic_id":["t1"]});
    let (count, requests) = run(
        &lib,
        q.clone(),
        vec![count_response(3), count_response(4)],
        false,
    )
    .await;
    assert_eq!(count.summary.aggregate.unwrap().work_count, Some(7));
    let predicate = |url: &reqwest::Url| {
        let params: std::collections::HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(params["corpus"], "core");
        assert_eq!(params["search.exact"], "learn*");
        params["filter"].to_string()
    };
    let parts: Vec<_> = requests.iter().map(predicate).collect();
    assert_eq!(parts.len(), 2);
    assert!(parts[0].starts_with("primary_location.source.id:S1|S2|"));
    assert!(parts[0].contains("|S100,primary_location.source.type:journal"));
    assert_eq!(
        parts[1],
        "primary_location.source.id:S101,primary_location.source.type:journal,primary_location.version:!submittedVersion,type:!preprint|paratext,from_publication_date:2024-02-29,keywords.id:learning,primary_topic.id:T1"
    );
    let mut group = q.clone();
    group["kind"] = json!("openalex_group");
    group["group_by"] = json!(["publication_year"]);
    let (group, requests) = run(
        &lib,
        group,
        vec![
            distributions(3, &[("2024", 3)], None),
            distributions(4, &[("2024", 4)], None),
        ],
        false,
    )
    .await;
    assert_eq!(requests.iter().map(predicate).collect::<Vec<_>>(), parts);
    assert_eq!(group.summary.aggregate.unwrap().work_count, Some(7));
    assert_eq!(
        lib.search_groups(group.summary.search_id, None, Default::default())
            .unwrap()[0]
            .count,
        7
    );

    let mut keyword = q.clone();
    keyword["kind"] = json!("openalex_keyword");
    keyword["limit"] = json!(4);
    let (listing, requests) = run(
        &lib,
        keyword,
        vec![
            json!({"meta":{"count":3,"next_cursor":"next"},"results":[article(1),article(2)]}),
            json!({"meta":{"count":3},"results":[article(3)]}),
            json!({"meta":{"count":4,"next_cursor":"more"},"results":[article(4)]}),
        ],
        true,
    )
    .await;
    assert_eq!(
        requests.iter().map(predicate).collect::<Vec<_>>(),
        [&parts[0], &parts[0], &parts[1]].map(String::clone)
    );
    assert_eq!(listing.summary.retrieved, 4);
    // The last row belongs to S1 in the first part, not S101 in the second.
    assert_eq!(listing.summary.valid, 3);
    assert!(listing.summary.limited);

    q["topic_id"] = json!((1..=101).map(|i| format!("T{i}")).collect::<Vec<_>>());
    let (overlapping, _) = run(&lib, q, [1, 2, 3, 4].map(count_response).to_vec(), false).await;
    assert_eq!(
        overlapping.summary.first_problem,
        Some(Problem::PossibleOverlap)
    );
    assert_eq!(overlapping.summary.aggregate.unwrap().work_count, None);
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
    for (second, id, total) in [(12, "W12", None), (12, "W13", Some(24)), (13, "W12", None)] {
        let mut other = count_response(second);
        other["results"][0]["id"] = json!(format!("https://openalex.org/{id}"));
        let (result, _) = run(&lib, query.clone(), vec![count_response(12), other], false).await;
        let s = result.summary;
        assert_eq!(
            s.state,
            if total.is_some() {
                State::Completed
            } else {
                State::Partial
            }
        );
        assert_eq!(
            s.first_problem,
            total.is_none().then_some(Problem::Duplicate)
        );
        assert_eq!(s.aggregate.unwrap().work_count, total);
        let parts = lib.search_counts(s.search_id, Default::default()).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].sample_work_id.as_deref(), Some("W12"));
        assert_eq!(parts[1].sample_work_id.as_deref(), Some(id));
        assert_eq!(
            (parts[0].work_count, parts[1].work_count),
            (Some(12), Some(second))
        );
    }
}

#[tokio::test]
async fn group_preserves_native_keys_multivalued_counts_and_the_works_predicate() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let query = json!({"kind":"openalex_group","scope":"journal","issn":["14764687"],
        "search_exact":"machin*","from":"2024-01-01","group_by":["topics.id"],"include_unknown":true});
    let page = json!({"meta":{"count":10,"groups_count":3,"per_page":25},"group_by":[
        {"key":"https://openalex.org/T25","key_display_name":"A","count":8},
        {"key":"https://openalex.org/T31","key_display_name":"A","count":7},
        {"key":"unknown","key_display_name":"unknown","count":1}
    ]});
    let (result, requests) = run(&lib, query, vec![page], false).await;
    let s = result.summary;
    assert_eq!(s.state, State::Completed);
    let agg = s.aggregate.unwrap();
    assert_eq!(
        (agg.work_count, agg.planned, agg.verified, agg.groups_count),
        (Some(10), 1, 1, Some(3))
    );
    let params = requests[0]
        .query_pairs()
        .into_owned()
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(params["group_by"], "topics.id:include_unknown");
    assert_eq!(params["corpus"], "core");
    assert_eq!(params["search.exact"], "machin*");
    assert_eq!(
        params["filter"],
        "primary_location.source.issn:1476-4687,primary_location.source.type:journal,primary_location.version:!submittedVersion,type:!preprint|paratext,from_publication_date:2024-01-01"
    );
    assert_eq!(params["per_page"], "25");
    assert_eq!(params["sort"], "count:desc");
    assert!(!params.contains_key("cursor") && !params.contains_key("select"));
    let pages = lib
        .search_group_pages(s.search_id, Default::default())
        .unwrap();
    assert_eq!(pages[0].params, params);
    assert_eq!(pages[0].groups_count, Some(3));
    let groups = lib
        .search_groups(s.search_id, None, Default::default())
        .unwrap();
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0].key, "https://openalex.org/T25");
    assert_eq!(groups[1].key, "https://openalex.org/T31");
    assert_eq!(groups[0].key_display_name, groups[1].key_display_name);
    assert_eq!(groups[1].count, 7);
    assert!(groups[2].unknown);
    assert_eq!(s.distinct_candidates, 0);
}

#[tokio::test(start_paused = true)]
async fn group_retains_three_levels_individual_limits_and_native_metrics() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let query = json!({"kind":"openalex_group","scope":"preprint",
        "group_by":["publication_year","type","apc_paid.value"],"group_sort":"cited_by_count.mean:desc","group_limit":2,"include_unknown":true});
    let body = json!({"meta":{"count":12,"groups_count":1},"group_by":[
        {"key":"2024","key_display_name":"2024","count":12,"mean_cited_by_count":3.0,
         "groups":[{"key":"https://openalex.org/types/preprint","key_display_name":"preprint","count":12,"mean_cited_by_count":3.0,
             "groups":[{"key":"-111.0","key_display_name":"-111.0","count":6,"mean_cited_by_count":5.0},
                        {"key":"45","key_display_name":"45","count":3,"mean_cited_by_count":2.0}]}]}]});
    let (result, requests) = run(&lib, query, vec![body], false).await;
    let s = result.summary;
    assert!(s.limited);
    assert_eq!(s.state, State::Completed);
    let pages = lib
        .search_group_pages(s.search_id, Default::default())
        .unwrap();
    let params = &pages[0].params;
    assert_eq!(requests.len(), 1);
    assert_eq!(params["per_page"], "2");
    assert_eq!(
        params["group_by"],
        "publication_year:include_unknown,type:include_unknown,apc_paid.value:include_unknown"
    );
    assert_eq!(params["sort"], "cited_by_count.mean:desc");
    assert!(!params.contains_key("cursor") && !pages[0].limited);
    let rows = serde_json::to_value(
        lib.search_groups(s.search_id, None, Default::default())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(rows[0]["field"], "publication_year");
    assert_eq!(rows[0]["groups_count"], 1);
    let child = &rows[0]["groups"][0];
    assert_eq!(child["groups_count"], 2);
    assert_eq!(child["limited"], true);
    assert_eq!(child["groups"][0]["field"], "apc_paid.value");
    assert_eq!(child["groups"][0]["key"], "-111.0");
    assert_eq!(child["groups"][0]["unknown"], true);
    assert_eq!(child["groups"][0]["mean_cited_by_count"], 5.0);
}

#[tokio::test]
async fn group_trims_boolean_native_rows_even_when_per_page_is_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let query = json!({"kind":"openalex_group","scope":"preprint","group_by":["has_doi"],"group_limit":1,"group_sort":"count:asc"});
    let body = json!({"meta":{"count":4383,"groups_count":2,"per_page":1},"group_by":[
        {"key":"false","key_display_name":"false","count":0},{"key":"true","key_display_name":"true","count":4383}]});
    let (result, _) = run(&lib, query, vec![body], false).await;
    let s = result.summary;
    assert_eq!(s.state, State::Completed);
    assert!(s.limited);
    assert_eq!(s.aggregate.unwrap().groups_count, Some(1));
    assert_eq!(
        lib.search_group_pages(s.search_id, Default::default())
            .unwrap()[0]
            .groups_count,
        Some(2)
    );
    let rows = lib
        .search_groups(s.search_id, None, Default::default())
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].count, 0);
    assert_eq!(rows[0].key, "false");
}

fn distributions(n: u64, rows: &[(&str, u64)], next: Option<&str>) -> Value {
    let groups = rows
        .iter()
        .map(|(k, c)| json!({"key":k,"key_display_name":k,"count":c}))
        .collect::<Vec<_>>();
    json!({"meta":{"count":n,"groups_count":groups.len(),"next_cursor":next},"group_by":groups})
}

#[tokio::test(start_paused = true)]
async fn group_walks_single_field_by_key_only_on_request_and_keeps_the_unkeyed_first_page() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let query = json!({"kind":"openalex_group","scope":"preprint","group_by":["publication_year"],"all_groups":true});
    let first = distributions(20, &[("2022", 1), ("2023", 4)], Some("abc+=="));
    let second = distributions(20, &[("2024", 15)], None);
    for keyed in [false, true] {
        let responses = if keyed {
            vec![first.clone(), second.clone()]
        } else {
            vec![first.clone()]
        };
        let (result, requests) = run(&lib, query.clone(), responses, keyed).await;
        let s = result.summary;
        assert_eq!(
            s.state,
            if keyed {
                State::Completed
            } else {
                State::Partial
            }
        );
        assert_eq!(
            s.first_problem,
            (!keyed).then_some(Problem::Transport(Failure::NoAccess))
        );
        let a = s.aggregate.unwrap();
        assert_eq!((a.work_count, a.planned, a.verified), (Some(20), 1, 1));
        assert_eq!(a.groups_count, keyed.then_some(3));
        let pages = lib
            .search_group_pages(s.search_id, Default::default())
            .unwrap();
        assert_eq!(pages.len(), 2);
        for (i, p) in pages.iter().enumerate() {
            assert_eq!(p.params["per_page"], "100");
            assert_eq!(p.params["cursor"], if i == 0 { "*" } else { "abc+==" });
            assert!(!p.params.contains_key("sort"));
            assert!(!p.params.contains_key("api_key"));
        }
        assert_eq!(requests.len(), if keyed { 2 } else { 1 });
        let rows = lib
            .search_groups(s.search_id, None, Default::default())
            .unwrap();
        assert_eq!(rows.len(), if keyed { 3 } else { 2 });
        assert_eq!(rows[0].key, "2022");
        assert_eq!(rows[0].count, 1);
        assert_eq!(rows[1].count, 4);
        assert_eq!(
            lib.search_history(s.session_id, Default::default())
                .unwrap()
                .len(),
            1
        );
    }
}

#[tokio::test(start_paused = true)]
async fn group_never_advances_past_unreliable_or_stalled_cursor_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let query = json!({"kind":"openalex_group","scope":"preprint","group_by":["publication_year"],"all_groups":true});
    let first = distributions(20, &[("2022", 2), ("2023", 3)], Some("next"));
    for (bad, problem) in [
        (
            distributions(21, &[("2024", 1)], None),
            Problem::TotalChanged,
        ),
        (distributions(20, &[("2023", 3)], None), Problem::Duplicate),
        (distributions(20, &[("2020", 1)], None), Problem::NoProgress),
        (distributions(20, &[], Some("next2")), Problem::NoProgress),
        (
            distributions(20, &[("2024", 2)], Some("next")),
            Problem::NoProgress,
        ),
        (
            distributions(20, &[("2024", 2)], Some("*")),
            Problem::NoProgress,
        ),
        (
            json!({"meta":{"count":20,"groups_count":1,"next_cursor":null},"group_by":[]}),
            Problem::InvalidResponse,
        ),
        (
            json!({"meta":{"count":20,"groups_count":null},"group_by":[]}),
            Problem::InvalidResponse,
        ),
        (
            json!({"meta":{"count":20,"timed_out":true,"groups_count":0},"group_by":[]}),
            Problem::TimedOut,
        ),
    ] {
        let (result, _) = run(&lib, query.clone(), vec![first.clone(), bad], true).await;
        let s = result.summary;
        assert_eq!(s.state, State::Partial);
        assert_eq!(s.first_problem, Some(problem));
        let a = s.aggregate.unwrap();
        assert_eq!(a.groups_count, None);
        assert_eq!(
            a.work_count,
            (problem != Problem::TotalChanged).then_some(20)
        );
        assert_eq!(
            lib.search_group_pages(s.search_id, Default::default())
                .unwrap()[1]
                .problem,
            Some(problem)
        );
        let rows = lib
            .search_groups(s.search_id, None, Default::default())
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].count, 2);
    }
}

#[tokio::test(start_paused = true)]
async fn group_local_winners_cannot_exclude_an_unseen_global_leader() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let topics = (1..=101).map(|i| format!("T{i}")).collect::<Vec<_>>();
    // Each part contains a different winner at 10 and the same runner-up T3 at 9.
    // T3 wins with 18 globally but is absent from both native top-one results.
    for (filter, problem, total) in [
        ("primary_topic_id", Problem::PossiblyTruncated, Some(38)),
        ("topic_id", Problem::PossibleOverlap, None),
    ] {
        let mut q = json!({"kind":"openalex_group","scope":"preprint","group_by":["topics.id"],"group_limit":1});
        q[filter] = json!(&topics);
        let (result, requests) = run(
            &lib,
            q,
            vec![
                distributions(19, &[("T1", 10)], None),
                distributions(19, &[("T2", 10)], None),
            ],
            false,
        )
        .await;
        let s = result.summary;
        assert_eq!(s.state, State::Partial);
        assert_eq!(s.first_problem, Some(problem));
        assert!(s.limited);
        let a = s.aggregate.unwrap();
        assert_eq!(
            (a.work_count, a.groups_count, a.planned, a.verified),
            (total, None, 2, 2)
        );
        assert_eq!(a.possible_overlap, total.is_none());
        assert_eq!(requests.len(), 2);
        assert!(requests.iter().all(
            |r| r.query_pairs().any(|(k, v)| k == "per_page" && v == "1")
                && !r.query_pairs().any(|(k, _)| k == "cursor" || k == "select")
        ));
        assert!(
            lib.search_groups(s.search_id, None, Default::default())
                .unwrap()
                .is_empty()
        );
        for part in [1, 2] {
            let rows = lib
                .search_groups(s.search_id, Some(part), Default::default())
                .unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].key, format!("T{part}"));
            assert_eq!(rows[0].count, 10);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn group_combines_only_complete_consistent_key_paths_and_orders_by_combined_count() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let topics = (1..=101).map(|i| format!("T{i}")).collect::<Vec<_>>();
    let base = json!({"kind":"openalex_group","scope":"preprint","primary_topic_id":topics,"group_limit":3,"group_by":["publication_year","topics.id"]});
    let by_year = |winner: &str, label: &str| {
        json!({"meta":{"count":19,"groups_count":1},"group_by":[
        {"key":"2024","key_display_name":"2024","count":19,"groups":[
          {"key":winner,"key_display_name":"A","count":10},
          {"key":"T3","key_display_name":label,"count":9}]}]})
    };
    for (limit, label, problem) in [
        (3, "X", None),
        (2, "X", Some(Problem::PossiblyTruncated)),
        (3, "Z", Some(Problem::InvalidResponse)),
    ] {
        let mut q = base.clone();
        q["group_limit"] = json!(limit);
        let (result, _) = run(
            &lib,
            q,
            vec![by_year("T1", "X"), by_year("T2", label)],
            false,
        )
        .await;
        let s = result.summary;
        assert_eq!(s.first_problem, problem);
        let a = s.aggregate.unwrap();
        assert_eq!(a.work_count, Some(38));
        let rows = lib
            .search_groups(s.search_id, None, Default::default())
            .unwrap();
        if problem.is_none() {
            assert_eq!(a.groups_count, Some(1));
            assert_eq!(rows[0].count, 38);
            assert_eq!(rows[0].groups_count, Some(3));
            assert_eq!(rows[0].groups[0].key, "T3");
            assert_eq!(rows[0].groups[0].count, 18);
            assert_ne!(rows[0].groups[1].key, rows[0].groups[2].key);
        } else {
            assert!(rows.is_empty());
            assert_eq!(s.state, State::Partial);
            assert_eq!(a.groups_count, None);
        }
        assert_eq!(
            lib.search_groups(s.search_id, Some(2), Default::default())
                .unwrap()[0]
                .groups[1]
                .key_display_name,
            label
        );
    }
}

#[tokio::test(start_paused = true)]
async fn group_requires_native_page_size_order_and_valid_child_evidence() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let query = json!({"kind":"openalex_group","scope":"preprint","group_by":["publication_year","type"],"group_limit":2});
    let body = json!({"meta":{"count":7,"per_page":2,"groups_count":1},"group_by":[
        {"key":"2024","key_display_name":"2024","count":7,
            "groups":[{"key":"type1","key_display_name":"a","count":5},{"key":"type2","key_display_name":"b","count":2}]}]});
    for (path, value) in [
        ("/meta/per_page", json!(1)),
        ("/group_by/0/groups/0/count", json!(1)),
        ("/group_by/0/groups/0/count", json!(8)),
        ("/group_by/0/groups/1/key", json!("type1")),
        ("/group_by/0/groups/0/key", json!("")),
        ("/group_by/0/groups", Value::Null),
    ] {
        let mut invalid = body.clone();
        *invalid.pointer_mut(path).unwrap() = value;
        let (result, _) = run(&lib, query.clone(), vec![invalid], false).await;
        assert_eq!(result.summary.state, State::Failed, "{path}");
        assert!(matches!(
            result.summary.first_problem,
            Some(Problem::InvalidResponse | Problem::Duplicate)
        ));
    }
    let empty = json!({"meta":{"count":0,"groups_count":null},"group_by":[]});
    let (result, _) = run(&lib, query, vec![empty], false).await;
    let a = result.summary.aggregate.unwrap();
    assert_eq!((a.work_count, a.groups_count), (Some(0), Some(0)));
}

#[tokio::test(start_paused = true)]
async fn group_cancelling_or_expiring_a_continuation_preserves_committed_pages() {
    use crate::provider::{Field, access};
    for failure in [Failure::Cancelled, Failure::BudgetExhausted] {
        let tmp = tempfile::tempdir().unwrap();
        access::update_in(tmp.path(), Field::OpenAlexKey, Some("fixture".into())).unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let (client, mut wire) = controlled(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let id = Uuid::new_v4();
        let query=serde_json::from_value(json!({"kind":"openalex_group","scope":"preprint","group_by":["publication_year"],"all_groups":true})).unwrap();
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
                    .send(Ok(response(
                        200,
                        distributions(30, &[("2022", 10)], Some("next"))
                            .to_string()
                            .as_bytes(),
                    )))
                    .unwrap();
                let (request, _reply) = wire.recv().await.unwrap();
                assert_eq!(request.headers()["authorization"], "Bearer fixture");
                assert!(!request.url().as_str().contains("fixture"));
                let reopened = Library::in_app_dir(tmp.path());
                assert_eq!(reopened.search_status(id).unwrap().state, State::Running);
                assert_eq!(
                    reopened
                        .search_groups(id, None, Default::default())
                        .unwrap()[0]
                        .count,
                    10
                );
                if failure == Failure::Cancelled {
                    cancel.cancel();
                } else {
                    tokio::time::advance(std::time::Duration::from_secs(6)).await;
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
        let a = s.aggregate.unwrap();
        assert_eq!((a.work_count, a.groups_count), (Some(30), None));
        let pages = lib.search_group_pages(id, Default::default()).unwrap();
        assert_eq!(pages[1].problem, s.first_problem);
        assert!(!serde_json::to_string(&pages).unwrap().contains("fixture"));
        assert_eq!(
            lib.search_groups(id, None, Default::default()).unwrap()[0].key,
            "2022"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn group_repeated_work_keys_contradict_the_disjoint_plan_even_below_the_top_level() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let topics = (1..=101).map(|i| format!("T{i}")).collect::<Vec<_>>();
    let q = json!({"kind":"openalex_group","scope":"preprint","primary_topic_id":topics,"group_by":["publication_year","ids.openalex"]});
    let part = |k: &str| {
        json!({"meta":{"count":1,"groups_count":1},"group_by":[{
        "key":k,"key_display_name":k,"count":1,"groups":[{"key":"https://openalex.org/W42","key_display_name":"Title","count":1}]}]})
    };
    let (result, _) = run(&lib, q, vec![part("2022"), part("2023")], false).await;
    let s = result.summary;
    assert_eq!(s.first_problem, Some(Problem::Duplicate));
    let a = s.aggregate.unwrap();
    assert!(a.possible_overlap);
    assert_eq!((a.work_count, a.groups_count), (None, None));
    for n in [1, 2] {
        let rows = lib
            .search_groups(s.search_id, Some(n), Default::default())
            .unwrap();
        assert_eq!(rows[0].groups[0].key, "https://openalex.org/W42");
    }
}

#[tokio::test(start_paused = true)]
async fn group_never_promotes_a_short_page_with_an_unexpected_continuation_to_a_complete_distribution()
 {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let topics = (1..=101).map(|i| format!("T{i}")).collect::<Vec<_>>();
    let q = json!({"kind":"openalex_group","scope":"preprint","primary_topic_id":topics,"group_by":["topics.id"]});
    let (result, requests) = run(
        &lib,
        q,
        vec![
            distributions(19, &[("T1", 10)], Some("more")),
            distributions(19, &[("T2", 10)], None),
        ],
        false,
    )
    .await;
    let s = result.summary;
    assert_eq!(requests.len(), 2);
    assert_eq!(s.first_problem, Some(Problem::PossiblyTruncated));
    let a = s.aggregate.unwrap();
    assert_eq!((a.work_count, a.groups_count), (Some(38), None));
    assert!(
        lib.search_group_pages(s.search_id, Default::default())
            .unwrap()[0]
            .limited
    );
}

#[tokio::test(start_paused = true)]
async fn group_one_boolean_bucket_can_hide_the_global_winner() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let topics = (1..=101).map(|i| format!("T{i}")).collect::<Vec<_>>();
    for (field, limit, second, limited) in [
        ("has_doi", 1, vec![("false", 11)], [true, true]),
        ("is_retracted", 1, vec![("false", 19)], [true, true]),
        ("has_doi", 25, vec![("false", 11)], [false, true]),
        (
            "has_doi",
            25,
            vec![("false", 11), ("true", 8)],
            [false, false],
        ),
    ] {
        let q = json!({"kind":"openalex_group","scope":"preprint","primary_topic_id":topics,"group_by":[field],"group_limit":limit});
        let mut parts = vec![
            distributions(10, &[("true", 10)], None),
            distributions(19, &second, None),
        ];
        for part in &mut parts {
            part["meta"]["per_page"] = json!(limit);
        }
        let (result, _) = run(&lib, q, parts, false).await;
        let s = result.summary;
        let pages = lib
            .search_group_pages(s.search_id, Default::default())
            .unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!(
            [pages[0].limited, pages[1].limited],
            limited,
            "{field}, {limit}"
        );
        let a = s.aggregate.unwrap();
        assert_eq!(a.work_count, Some(29));
        let rows = lib
            .search_groups(s.search_id, Some(2), Default::default())
            .unwrap();
        assert_eq!(rows.len(), second.len());
        assert_eq!(rows[0].count, second[0].1);
        let global = lib
            .search_groups(s.search_id, None, Default::default())
            .unwrap();
        if limited.contains(&true) {
            assert_eq!(s.first_problem, Some(Problem::PossiblyTruncated));
            assert_eq!(s.state, State::Partial);
            assert_eq!(a.groups_count, None);
            assert!(global.is_empty());
        } else {
            assert_eq!(s.state, State::Completed);
            assert_eq!(a.groups_count, Some(2));
            assert_eq!(global.len(), 2);
            assert_eq!(global[0].key, "true");
            assert_eq!(global[1].key, "false");
            assert_eq!((global[0].count, global[1].count), (18, 11));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn group_preserves_native_means_without_ranking_across_disjoint_parts() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let topics = (1..=101).map(|i| format!("T{i}")).collect::<Vec<_>>();
    let q = json!({"kind":"openalex_group","scope":"preprint","primary_topic_id":topics,
        "group_by":["publication_year"],"group_sort":"cited_by_count.mean:desc"});
    let part = |count, mean| {
        let mut page = distributions(count, &[("2024", count)], None);
        page["group_by"][0]["mean_cited_by_count"] = json!(mean);
        page
    };
    let (result, _) = run(&lib, q, vec![part(2, 5.0), part(3, 1.0)], false).await;
    let s = result.summary;
    assert_eq!(s.first_problem, Some(Problem::UnconfirmedRanking));
    assert_eq!(s.state, State::Partial);
    assert!(!s.limited);
    let a = s.aggregate.unwrap();
    assert_eq!((a.work_count, a.groups_count), (Some(5), None));
    assert!(
        lib.search_groups(s.search_id, None, Default::default())
            .unwrap()
            .is_empty()
    );
    for (part, mean) in [(1, 5.0), (2, 1.0)] {
        let rows = lib
            .search_groups(s.search_id, Some(part), Default::default())
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].metric["mean_cited_by_count"], mean);
    }
}

#[tokio::test(start_paused = true)]
async fn group_conflicting_primary_keys_invalidate_the_total_but_preserve_the_parts() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let topics = (1..=101).map(|i| format!("T{i}")).collect::<Vec<_>>();
    let journals = followed_journals(&lib, tmp.path(), 101).await;
    for (q, key) in [
        (
            json!({"kind":"openalex_group","scope":"preprint","primary_topic_id":topics,"group_by":["primary_topic.id"]}),
            "https://openalex.org/T1",
        ),
        (
            json!({"kind":"openalex_group","scope":"journal","source_id":journals,"group_by":["primary_location.source.id"]}),
            "https://openalex.org/S1",
        ),
    ] {
        let (result, _) = run(
            &lib,
            q,
            vec![
                distributions(2, &[(key, 2)], None),
                distributions(3, &[(key, 3)], None),
            ],
            false,
        )
        .await;
        let s = result.summary;
        assert_eq!(s.first_problem, Some(Problem::OutOfScope));
        assert_eq!(s.state, State::Partial);
        let a = s.aggregate.unwrap();
        assert_eq!((a.work_count, a.groups_count), (None, None));
        assert!(
            lib.search_groups(s.search_id, None, Default::default())
                .unwrap()
                .is_empty()
        );
        for part in [1, 2] {
            assert_eq!(
                lib.search_groups(s.search_id, Some(part), Default::default())
                    .unwrap()[0]
                    .key,
                key
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn group_native_key_sort_respects_numeric_order_and_direction() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    for (field, sort, keys, valid) in [
        ("publication_year", "key:asc", ["2025", "2024"], false),
        ("publication_year", "key:desc", ["2024", "2025"], false),
        ("cited_by_count", "key:asc", ["9", "10"], true),
        ("cited_by_count", "key:desc", ["10", "9"], true),
    ] {
        let q = json!({"kind":"openalex_group","scope":"preprint","group_by":[field],"group_sort":sort});
        let (result, _) = run(
            &lib,
            q,
            vec![distributions(7, &[(keys[0], 3), (keys[1], 4)], None)],
            false,
        )
        .await;
        assert_eq!(
            result.summary.first_problem,
            (!valid).then_some(Problem::InvalidResponse)
        );
    }
}

#[tokio::test(start_paused = true)]
async fn group_cursor_unknown_does_not_mask_a_reversed_year() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let q = json!({"kind":"openalex_group","scope":"preprint","group_by":["publication_year"],"all_groups":true,"include_unknown":true});
    let (result, _) = run(
        &lib,
        q,
        vec![
            distributions(7, &[("2025", 3)], Some("next")),
            distributions(7, &[("-111", 1), ("2024", 3)], None),
        ],
        true,
    )
    .await;
    assert_eq!(result.summary.first_problem, Some(Problem::NoProgress));
    assert_eq!(result.summary.state, State::Partial);
}

#[tokio::test(start_paused = true)]
async fn group_cursor_compares_known_text_keys_across_unknown_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let q = json!({"kind":"openalex_group","scope":"journal","issn":["00280836"],
        "group_by":["type"],"all_groups":true,"include_unknown":true});
    for split in [1, 2] {
        for (last, problem) in [("review", None), ("article", Some(Problem::NoProgress))] {
            let keys = [("editorial", 3), ("unknown", 1), (last, 3)];
            let (result, requests) = run(
                &lib,
                q.clone(),
                vec![
                    distributions(7, &keys[..split], Some("next")),
                    distributions(7, &keys[split..], None),
                ],
                true,
            )
            .await;
            let s = result.summary;
            assert_eq!(requests.len(), 2);
            let pages = lib
                .search_group_pages(s.search_id, Default::default())
                .unwrap();
            assert_eq!(pages.len(), 2);
            assert_eq!(pages[0].problem, None);
            assert_eq!(pages[1].params["cursor"], "next");
            assert_eq!(pages[1].problem, problem);
            assert_eq!(s.first_problem, problem);
            assert_eq!(
                s.state,
                if problem.is_some() {
                    State::Partial
                } else {
                    State::Completed
                }
            );
            let rows = lib
                .search_groups(s.search_id, None, Default::default())
                .unwrap();
            let retained = if problem.is_some() { split } else { 3 };
            assert_eq!(rows.len(), retained);
            for (row, (key, count)) in rows.iter().zip(keys) {
                assert_eq!(row.key, key);
                assert_eq!(row.count, count);
                assert_eq!(row.unknown, key == "unknown");
            }
        }
    }
}

#[tokio::test]
async fn journal_linking_number_alone_neither_matches_nor_enters_the_library_number_index() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let mut row = article(1);
    for entry in ["/primary_location/source", "/locations/0/source"] {
        let source = row.pointer_mut(entry).unwrap();
        source["issn"] = Value::Null;
        source["issn_l"] = json!("1476-4687");
    }
    let page = json!({"meta":{"count":1},"results":[row]});
    let (result, _) = run(&lib, journal(), vec![page.clone()], false).await;
    assert_eq!(result.summary.valid, 0);
    lib.admit(Publication {
        doi: Some("10.1234/a"),
        title: Some("Original"),
        ..Default::default()
    })
    .unwrap();
    let session = lib.create_session(None).unwrap().session_id;
    search(
        &lib,
        session,
        query(&["W1"], &[]),
        &[(200, &serde_json::to_vec(&page).unwrap())],
    )
    .await;
    let paper = lib.get("10.1234/a").unwrap();
    assert_eq!(
        paper.bibliography.publication_sources[0].value.issns[0].role,
        IssnRole::Linking
    );
    assert!(paper.bibliography.issns.is_empty());
    assert!(
        lib.source_scopes(&paper).unwrap()[0]
            .observed_issn
            .is_empty()
    );
    assert!(
        lib.known_sources(&crate::library::sources::SourceTarget::Issn(
            "1476-4687".into()
        ))
        .unwrap()
        .is_empty()
    );
}

#[tokio::test]
async fn competing_journals_for_one_primary_location_cannot_supply_a_current_imprint() {
    let mut row = article(1);
    for (path, id) in [
        ("/primary_location", "S7407053284"),
        ("/locations/0", "S7407061930"),
    ] {
        row.pointer_mut(path).unwrap()["source"] =
            json!({"id":id,"type":"journal","display_name":"ZGD","issn":["2698-6752"]});
    }
    let page = json!({"meta":{"count":1},"results":[row]});
    for q in [
        json!({"kind":"openalex_keyword","scope":"journal","issn":["2698-6752"]}),
        serde_json::to_value(query(&["W1"], &[])).unwrap(),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let (result, _) = run(&lib, q, vec![page.clone()], false).await;
        let session = result.summary.session_id;
        let candidate = lib.candidates(session, Default::default()).unwrap()[0].candidate_id;
        lib.screen(
            session,
            crate::library::search::Decision::Selected,
            &[candidate],
        )
        .await
        .unwrap();
        lib.delete_session(session).unwrap();
        let b = lib.get("10.1234/a").unwrap().bibliography;
        let attribution = b.source_attribution.unwrap();
        assert_eq!(attribution.candidate_ids, ["S7407053284", "S7407061930"]);
        assert!(attribution.source_id.is_none());
        assert!(b.source_id.is_none() && b.source_name.is_none());
        assert!(b.volume.is_none() && b.issue.is_none() && b.pages.is_none());
        assert_eq!(b.publication_sources.len(), 2);
        assert_eq!(lib.list_by_source("unresolved").unwrap().len(), 1);
    }
}
