use super::{
    Wait,
    fixture::{controlled, response},
};
use crate::library::{
    Library,
    search::{Page, Query, State},
};
use serde_json::{Value, json};
use uuid::Uuid;

#[tokio::test]
async fn concept_keyword_autocomplete_preserves_native_order_and_scope_without_creating_candidates()
{
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let session = lib.create_session(None).unwrap().session_id;
    let search = Uuid::new_v4();
    let (client, mut wire) = controlled(dir.path());
    let input = json!({"kind":"concept","vocabulary":"keyword","target":{"prefix":"machine lear"},"limit":2});
    let query: Query = serde_json::from_value(input.clone()).unwrap();
    let body = json!({
        "meta":{"count":4,"page":1,"per_page":3},
        "results":[
            {"id":"https://openalex.org/keywords/machine-learning","display_name":"machine learning","hint":"Learning from data","entity_type":"keyword"},
            {"id":"https://openalex.org/keywords/classifiers","display_name":"machine learning classifiers","entity_type":"keyword"},
            {"id":"https://openalex.org/keywords/active-learning-machine-learning","display_name":"active learning (machine learning)","entity_type":"keyword"}
        ]
    });
    let (done, ()) = tokio::join!(
        lib.execute_search(session, search, query, &client, Wait::default()),
        async {
            let (req, reply) = wire.recv().await.unwrap();
            assert_eq!(
                req.url().as_str(),
                "https://api.openalex.org/autocomplete/keywords?q=machine+lear"
            );
            reply
                .send(Ok(response(200, body.to_string().as_bytes())))
                .unwrap();
        }
    );
    assert_eq!(done.unwrap().state, State::Completed);
    let reopened = Library::in_app_dir(dir.path());
    let detail = reopened.search(search).unwrap();
    assert_eq!(serde_json::to_value(detail.query).unwrap(), input);
    assert_eq!(detail.summary.provider, "openalex");
    assert_eq!(detail.summary.kind, "concept");
    assert_eq!(detail.summary.retrieved, 3);
    assert!(detail.summary.limited);
    assert_eq!(detail.summary.valid, 2);
    assert_eq!(detail.summary.concept.unwrap().total, Some(4));
    assert_eq!(
        reopened
            .search_history(session, Page::default())
            .unwrap()
            .len(),
        1
    );
    let terms: Value =
        serde_json::to_value(reopened.search_terms(search, Page::default()).unwrap()).unwrap();
    assert_eq!(terms[0]["id"], "machine-learning");
    assert_eq!(terms[0]["vocabulary"], "keyword");
    assert_eq!(terms[0]["description"], "Learning from data");
    assert_eq!(terms[1]["id"], "classifiers");
    assert_eq!(terms[1]["label"], "machine learning classifiers");
    assert!(
        reopened
            .search_results(search, false, Page::default())
            .unwrap()
            .is_empty()
    );
    assert!(
        reopened
            .candidates(session, Page::default())
            .unwrap()
            .is_empty()
    );
}

async fn lookup(
    vocabulary: &str,
    target: Value,
    path: &str,
    status: u16,
    body: Value,
) -> (Value, Value) {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let (client, mut wire) = controlled(dir.path());
    let query =
        serde_json::from_value(json!({"kind":"concept","vocabulary":vocabulary,"target":target}))
            .unwrap();
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            let (req, reply) = tokio::time::timeout(std::time::Duration::from_secs(3), wire.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                req.url().as_str(),
                format!("https://api.openalex.org{path}")
            );
            reply
                .send(Ok(response(status, body.to_string().as_bytes())))
                .unwrap();
        }
    );
    done.unwrap();
    let detail = serde_json::to_value(lib.search(id).unwrap()).unwrap();
    let terms = serde_json::to_value(lib.search_terms(id, Page::default()).unwrap()).unwrap();
    (detail, terms)
}

fn topic() -> Value {
    json!({
        "id":"https://openalex.org/T10181","display_name":"Natural Language Processing Techniques",
        "subfield":{"id":"https://openalex.org/subfields/1702","display_name":"Artificial Intelligence"},
        "field":{"id":"https://openalex.org/fields/17","display_name":"Computer Science"},
        "domain":{"id":"https://openalex.org/domains/3","display_name":"Physical Sciences"}
    })
}

#[tokio::test]
async fn concept_keyword_detail_preserves_aliases_and_weighted_topic_paths() {
    let mut primary = topic();
    primary["score"] = json!(0.4553);
    let uri = "https://openalex.org/keywords/machine-translation";
    let (detail, terms) = lookup(
        "keyword",
        json!({"id":uri}),
        "/keywords/machine-translation",
        200,
        json!({
            "id":uri,"display_name":"machine translation","description":"Automatic translation.",
            "display_name_alternatives":["computer translation","MT"],"ids":{"openalex":uri},
            "primary_topic":primary,"topics":[primary]
        }),
    )
    .await;
    assert_eq!(detail["state"], "completed");
    assert_eq!(detail["query"]["target"]["id"], uri);
    assert_eq!(terms[0]["id"], "machine-translation");
    assert_eq!(terms[0]["uri"], uri);
    assert_eq!(terms[0]["aliases"], json!(["computer translation", "MT"]));
    assert_eq!(terms[0]["description"], "Automatic translation.");
    assert_eq!(
        terms[0]["primary_topic"]["id"],
        "https://openalex.org/T10181"
    );
    let linked = &terms[0]["topics"][0];
    assert_eq!(linked["score"], 0.4553);
    assert_eq!(linked["subfield"]["label"], "Artificial Intelligence");
    assert_eq!(linked["field"]["id"], "https://openalex.org/fields/17");
    assert_eq!(linked["domain"]["label"], "Physical Sciences");
}

fn topic_detail() -> Value {
    let mut row = topic();
    row["description"] = json!("A research topic.");
    row["ids"] = json!({"openalex":"https://openalex.org/T10181"});
    row["keywords"] = json!([{"id":"https://openalex.org/keywords/machine-translation","display_name":"machine translation","score":0.4553}]);
    row["legacy_keywords"] = json!("Statistical Machine Translation; Neural Machine Translation");
    row["siblings"] = json!([{"id":"https://openalex.org/T10028","display_name":"Topic Modeling"}]);
    row
}

#[tokio::test]
async fn concept_topic_detail_separates_siblings_scored_keywords_and_descriptive_phrases() {
    let (detail, terms) = lookup(
        "topic",
        json!({"id":"t10181"}),
        "/topics/T10181",
        200,
        topic_detail(),
    )
    .await;
    assert_eq!(detail["state"], "completed");
    assert_eq!(detail["query"]["target"]["id"], "t10181");
    let term = &terms[0];
    assert_eq!(term["id"], "T10181");
    assert_eq!(
        term["keywords"][0]["id"],
        "https://openalex.org/keywords/machine-translation"
    );
    assert_eq!(term["keywords"][0]["score"], 0.4553);
    assert_eq!(
        term["legacy_keywords"],
        "Statistical Machine Translation; Neural Machine Translation"
    );
    assert_eq!(term["aliases"], json!([]));
    assert_eq!(term["siblings"][0]["label"], "Topic Modeling");
    assert_eq!(term["domain"]["id"], "https://openalex.org/domains/3");
    assert_eq!(term["field"]["label"], "Computer Science");
    assert_eq!(term["subfield"]["label"], "Artificial Intelligence");
}

#[tokio::test]
async fn concept_details_require_the_requested_identity_and_distinguish_absence_from_bad_data() {
    for (vocab, id, path, uri, wrong, not_found) in [
        (
            "topic",
            "T10181",
            "/topics/T10181",
            "https://openalex.org/T10181",
            "https://openalex.org/T10028",
            "Topic T10181 not found",
        ),
        (
            "keyword",
            "machine-learning",
            "/keywords/machine-learning",
            "https://openalex.org/keywords/machine-learning",
            "https://openalex.org/keywords/biology",
            "Keyword machine-learning not found",
        ),
    ] {
        for (status, body, problem) in [
            (404, json!({"error":"Not Found","message":not_found}), None),
            (
                404,
                json!({"error":"Not Found","message":"Work W123 not found"}),
                Some("invalid_response"),
            ),
            (
                200,
                json!({"id":wrong,"display_name":"Other item"}),
                Some("unexpected_term"),
            ),
            (
                200,
                json!({"id":uri,"display_name":"Right label","ids":{"openalex":wrong}}),
                Some("unexpected_term"),
            ),
            (
                200,
                json!({"id":uri,"display_name":" "}),
                Some("invalid_response"),
            ),
            (
                200,
                json!({"id":"https://example.org/T10181","display_name":"Wrong host"}),
                Some("unexpected_term"),
            ),
            (
                200,
                json!({"id":uri,"entity_type":"concept","display_name":"Other vocabulary"}),
                Some("unexpected_term"),
            ),
            (200, json!({"message":"Unknown"}), Some("invalid_response")),
        ] {
            let (detail, terms) = lookup(vocab, json!({"id":id}), path, status, body).await;
            assert_eq!(terms, json!([]), "{detail}");
            assert_eq!(detail["first_problem"], json!(problem), "{detail}");
            assert_eq!(
                detail["state"],
                if problem.is_some() {
                    "failed"
                } else {
                    "completed"
                }
            );
            if problem.is_none() {
                assert_eq!(detail["concept"]["total"], 0);
                assert_eq!(detail["retrieved"], 0);
            }
        }
    }
}

#[tokio::test]
async fn concept_topic_suggestions_keep_verified_rows_without_mistaking_incomplete_pages_for_no_matches()
 {
    let valid = json!({"id":"https://openalex.org/T10181","display_name":"Natural Language Processing Techniques","entity_type":"topic","short_id":"topics/T10181","filter_key":"topics.id"});
    let mut conflict = valid.clone();
    conflict["short_id"] = json!("topics/T10028");
    let mismatch = json!({"id":"https://openalex.org/keywords/biology","display_name":"Biology","entity_type":"keyword"});
    let target = json!({"prefix":"natural lang"});
    let path = "/autocomplete/topics?q=natural+lang";
    let (detail, terms) = lookup(
        "topic",
        target.clone(),
        path,
        200,
        json!({"meta":{"count":5,"per_page":5,"page":1},"results":[mismatch,valid,conflict,valid]}),
    )
    .await;
    assert_eq!(detail["state"], "partial");
    assert_eq!(detail["retrieved"], 4);
    assert_eq!(terms.as_array().unwrap().len(), 1);
    assert_eq!(terms[0]["id"], "T10181");
    let problems = detail["concept"]["problems"].as_array().unwrap();
    for problem in ["possibly_truncated", "unexpected_term", "duplicate"] {
        assert!(problems.contains(&json!(problem)), "{detail}");
    }
    for body in [
        json!({"meta":{"count":1,"page":1,"per_page":10},"results":[]}),
        json!({"meta":{"count":0,"page":1,"per_page":10,"timed_out":true},"results":[]}),
        json!({"meta":{"count":0,"page":2,"per_page":10},"results":[]}),
        json!({"meta":{"count":0}}),
        json!({"results":[]}),
    ] {
        let (detail, terms) = lookup("topic", target.clone(), path, 200, body).await;
        assert_eq!(detail["state"], "failed", "{detail}");
        assert_eq!(terms, json!([]));
    }
    let (detail, terms) = lookup(
        "topic",
        target,
        path,
        200,
        json!({"meta":{"count":0,"page":1,"per_page":10},"results":[]}),
    )
    .await;
    assert_eq!(detail["state"], "completed");
    assert_eq!(terms, json!([]));
}

#[tokio::test]
async fn concept_partial_detail_retains_verified_relationships_and_marks_missing_fields() {
    let mut row = topic_detail();
    row["keywords"].as_array_mut().unwrap().push(
        json!({"id":"https://openalex.org/T10028","display_name":"Not a keyword","score":0.9}),
    );
    row["field"]["id"] = json!("https://openalex.org/domains/3");
    row["siblings"] =
        json!([{"id":"https://openalex.org/keywords/language","display_name":"Not a sibling"}]);
    row.as_object_mut().unwrap().remove("description");
    let (detail, terms) = lookup(
        "topic",
        json!({"id":"https://openalex.org/T10181"}),
        "/topics/T10181",
        200,
        row,
    )
    .await;
    assert_eq!(detail["state"], "partial", "{detail}");
    assert_eq!(detail["first_problem"], "incomplete_term");
    let term = &terms[0];
    assert_eq!(term["id"], "T10181");
    assert_eq!(term["keywords"].as_array().unwrap().len(), 1);
    assert_eq!(term["siblings"], json!([]));
    assert_eq!(term["subfield"]["label"], "Artificial Intelligence");
    assert!(term.get("field").is_none());
    for key in ["keywords", "field", "description", "siblings"] {
        assert!(
            term["incomplete_fields"]
                .as_array()
                .unwrap()
                .contains(&json!(key)),
            "{term}"
        );
    }
    let (detail,terms)=lookup("keyword",json!({"id":"biology"}),"/keywords/biology",200,json!({
        "id":"https://openalex.org/keywords/biology","display_name":"Biology","description":"Study of life",
        "display_name_alternatives":["Life science",null],"topics":[{},{"id":"https://openalex.org/T10181","display_name":"NLP","score":9}]
    })).await;
    assert_eq!(detail["state"], "partial");
    assert_eq!(terms[0]["aliases"], json!(["Life science"]));
    assert_eq!(terms[0]["topics"][0]["id"], "https://openalex.org/T10181");
    assert!(terms[0]["topics"][0].get("score").is_none());
}

#[tokio::test(start_paused = true)]
async fn concept_shared_detail_retry_has_independent_histories_and_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    super::access::update_in(
        dir.path(),
        super::Field::OpenAlexKey,
        Some("fixture-key".into()),
    )
    .unwrap();
    let lib = Library::in_app_dir(dir.path());
    let session = lib.create_session(None).unwrap().session_id;
    let (client, mut wire) = controlled(dir.path());
    let query = |id: &str| {
        serde_json::from_value(json!({"kind":"concept","vocabulary":"topic","target":{"id":id}}))
            .unwrap()
    };
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let wait = Wait::default();
    let cancel = wait.cancel.clone();
    let (cancelled, done, ()) = tokio::join!(
        lib.execute_search(session, first, query("T10181"), &client, wait),
        lib.execute_search(
            session,
            second,
            query("https://openalex.org/T10181"),
            &client,
            Wait::default()
        ),
        async {
            let (request, reply) = wire.recv().await.unwrap();
            assert_eq!(
                request.url().as_str(),
                "https://api.openalex.org/topics/T10181"
            );
            assert_eq!(request.headers()["authorization"], "Bearer fixture-key");
            assert!(request.headers()["authorization"].is_sensitive());
            cancel.cancel();
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            assert!(wire.try_recv().is_err());
            reply.send(Ok(response(503, b""))).unwrap();
            let (retry, reply) =
                tokio::time::timeout(std::time::Duration::from_secs(3), wire.recv())
                    .await
                    .unwrap()
                    .unwrap();
            assert_eq!(retry.url(), request.url());
            reply
                .send(Ok(response(200, topic_detail().to_string().as_bytes())))
                .unwrap();
        }
    );
    assert_eq!(cancelled.unwrap().state, State::Cancelled);
    assert_eq!(done.unwrap().state, State::Completed);
    assert!(lib.search_terms(first, Page::default()).unwrap().is_empty());
    assert_eq!(lib.search_terms(second, Page::default()).unwrap().len(), 1);
    assert_eq!(
        lib.search_history(session, Page::default()).unwrap().len(),
        2
    );
    for id in [first, second] {
        assert!(
            !serde_json::to_string(&lib.search(id).unwrap())
                .unwrap()
                .contains("fixture-key")
        );
    }
}

#[tokio::test]
async fn concept_missing_related_topic_level_preserves_the_verified_part_of_the_path() {
    let mut linked = topic();
    linked["score"] = json!(0.4553);
    linked.as_object_mut().unwrap().remove("domain");
    let row = json!({
        "id":"https://openalex.org/keywords/machine-translation","display_name":"machine translation",
        "description":"Automatic translation.","display_name_alternatives":["MT"],
        "primary_topic":linked,"topics":[linked]
    });
    let (detail, terms) = lookup(
        "keyword",
        json!({"id":"machine-translation"}),
        "/keywords/machine-translation",
        200,
        row,
    )
    .await;
    assert_eq!(detail["state"], "partial");
    let missing = terms[0]["incomplete_fields"].as_array().unwrap();
    assert!(missing.contains(&json!("primary_topic")));
    assert!(missing.contains(&json!("topics")));
    assert_eq!(terms[0]["topics"][0]["field"]["label"], "Computer Science");
    assert!(terms[0]["primary_topic"].get("domain").is_none());
}
