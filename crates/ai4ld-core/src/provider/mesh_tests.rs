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

fn query(target: Value, limit: Option<u32>) -> Query {
    serde_json::from_value(
        json!({"kind":"concept","vocabulary":"descriptor","target":target,"limit":limit}),
    )
    .unwrap()
}

#[tokio::test]
async fn mesh_prefix_preserves_order_rejects_other_namespaces_and_never_uses_ncbi_credentials() {
    let dir = tempfile::tempdir().unwrap();
    super::access::update_in(dir.path(), super::Field::NcbiKey, Some("test-key".into())).unwrap();
    let lib = Library::in_app_dir(dir.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let (client, mut wire) = controlled(dir.path());
    let input = query(json!({"prefix":"Pyrin"}), Some(3));
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, input, &client, Wait::default()),
        async {
            let (req, reply) = wire.recv().await.unwrap();
            assert_eq!(
                req.url().as_str(),
                "https://id.nlm.nih.gov/mesh/lookup/descriptor?label=Pyrin&match=startswith&limit=3"
            );
            assert_eq!(req.method(), "GET");
            assert!(!req.headers().contains_key("authorization"));
            assert!(req.body().is_none());
            let body = json!([
                {"resource":"http://id.nlm.nih.gov/mesh/D000071198", "label":"Pyrin"},
                {"resource":"http://id.nlm.nih.gov/mesh/Q000008", "label":"wrong"},
                {"resource":"https://id.nlm.nih.gov/mesh/D000071196", "label":"Pyrin Domain"}
            ]);
            reply
                .send(Ok(response(200, body.to_string().as_bytes())))
                .unwrap();
        }
    );
    let done = done.unwrap();
    assert_eq!(done.state, State::Partial);
    assert_eq!(done.provider, "mesh");
    assert_eq!(done.retrieved, 3);
    assert!(done.limited);
    let report = done.concept.unwrap();
    assert_eq!(report.total, None);
    assert_eq!(
        serde_json::to_value(report.problems).unwrap(),
        json!(["unexpected_term"])
    );
    let terms = serde_json::to_value(lib.search_terms(id, Page::default()).unwrap()).unwrap();
    assert_eq!(terms[0]["id"], "D000071198");
    assert_eq!(terms[0]["provider"], "mesh");
    assert!(
        terms[0]["attribution"]
            .as_str()
            .unwrap()
            .contains("National Library of Medicine")
    );
    assert_eq!(terms[1]["label"], "Pyrin Domain");
    assert_eq!(terms.as_array().unwrap().len(), 2);
    assert!(lib.candidates(session, Page::default()).unwrap().is_empty());
}

// Reduced NLM MeSH RDF examples. Historical samples, no endorsement by NLM.
fn asthma() -> [Value; 4] {
    [
        json!({
            "@id":"http://id.nlm.nih.gov/mesh/D001249",
            "@type":"http://id.nlm.nih.gov/mesh/vocab#TopicalDescriptor",
            "identifier":"D001249", "label":{"@language":"en","@value":"Asthma"},
            "preferredConcept":"http://id.nlm.nih.gov/mesh/M0001885",
            "preferredTerm":"http://id.nlm.nih.gov/mesh/T003741",
            "broaderDescriptor":["http://id.nlm.nih.gov/mesh/D001982","http://id.nlm.nih.gov/mesh/D008173"],
            "treeNumber":"http://id.nlm.nih.gov/mesh/C08.127.108",
            "allowableQualifier":"http://id.nlm.nih.gov/mesh/Q000097",
            "seeAlso":"http://id.nlm.nih.gov/mesh/D018927"
        }),
        json!({
            "descriptor":"http://id.nlm.nih.gov/mesh/D001249",
            "terms":[
                {"resource":"http://id.nlm.nih.gov/mesh/T003741","label":"Asthma","preferred":true},
                {"resource":"http://id.nlm.nih.gov/mesh/T003743","label":"Bronchial Asthma","preferred":false}
            ],
            "qualifiers":[{"resource":"http://id.nlm.nih.gov/mesh/Q000097","label":"blood"}],
            "seealso":[{"resource":"http://id.nlm.nih.gov/mesh/D018927","label":"Anti-Asthmatic Agents"}]
        }),
        json!({
            "@id":"http://id.nlm.nih.gov/mesh/M0001885",
            "@type":"http://id.nlm.nih.gov/mesh/vocab#Concept",
            "identifier":"M0001885", "scopeNote":{"@language":"en","@value":"A form of bronchial disorder..."}
        }),
        json!({"head":{"vars":["descriptor","narrower"]},"results":{"bindings":[{
            "descriptor":{"type":"uri","value":"http://id.nlm.nih.gov/mesh/D001249"},
            "narrower":{"type":"uri","value":"http://id.nlm.nih.gov/mesh/D059366"}
        }]}}),
    ]
}

async fn detail(id: &str, replies: [Value; 4]) -> (Value, Value) {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let session = lib.create_session(None).unwrap().session_id;
    let search = Uuid::new_v4();
    let (client, mut wire) = controlled(dir.path());
    let input = query(json!({"id":id}), None);
    let mut last = None;
    let run = lib.execute_search(session, search, input, &client, Wait::default());
    tokio::pin!(run);
    loop {
        tokio::select! {
            done=&mut run => {
                done.unwrap();
                break;
            }
            request=wire.recv()=> {
                let (req, reply) = request.unwrap();
                let now=tokio::time::Instant::now();
                if let Some(last)=last { assert!(now.duration_since(last).as_secs()>=1); }
                last=Some(now);
                let url=req.url();
                assert_eq!(url.origin().ascii_serialization(),"https://id.nlm.nih.gov");
                let index=match url.path() {
                    "/mesh/D001249.json"=>0,
                    "/mesh/lookup/details"=> {
                        assert_eq!(url.query(), Some("descriptor=D001249"));
                        1
                    },
                    "/mesh/M0001885.json"=>2,
                    "/mesh/sparql"=> {
                        let q:std::collections::HashMap<_,_>=url.query_pairs().collect();
                        assert_eq!(q["format"],"JSON");
                        assert!(q["query"].contains("<http://id.nlm.nih.gov/mesh/D001249>"));
                        assert!(q["query"].contains("?narrower <http://id.nlm.nih.gov/mesh/vocab#broaderDescriptor> ?descriptor"));
                        3
                    }
                    _ => panic!("unexpected request {url}")
                };
                let body=&replies[index];
                let status=if body.is_null(){404}else{200};
                reply.send(Ok(response(status,body.to_string().as_bytes()))).unwrap();
            }
        }
    }
    let reopened = Library::in_app_dir(dir.path());
    assert_eq!(
        reopened
            .search_history(session, Page::default())
            .unwrap()
            .len(),
        1
    );
    let summary = serde_json::to_value(reopened.search(search).unwrap()).unwrap();
    let terms =
        serde_json::to_value(reopened.search_terms(search, Page::default()).unwrap()).unwrap();
    (summary, terms)
}

#[tokio::test(start_paused = true)]
async fn mesh_descriptor_retains_qualified_terms_hierarchy_and_the_preferred_concepts_scope() {
    let uri = "https://id.nlm.nih.gov/mesh/D001249";
    let (summary, terms) = detail(uri, asthma()).await;
    assert_eq!(summary["state"], "completed", "{summary}");
    assert_eq!(summary["query"]["target"]["id"], uri);
    assert_eq!(summary["retrieved"], 1);
    let item = &terms[0];
    assert_eq!(item["label"], "Asthma");
    assert_eq!(item["preferred_term"], "http://id.nlm.nih.gov/mesh/T003741");
    assert_eq!(item["terms"][1]["preferred"], false);
    assert_eq!(item["aliases"], json!(["Bronchial Asthma"]));
    assert_eq!(item["qualifiers"][0]["label"], "blood");
    assert_eq!(item["related"][0]["label"], "Anti-Asthmatic Agents");
    assert_eq!(
        item["tree_numbers"],
        json!(["http://id.nlm.nih.gov/mesh/C08.127.108"])
    );
    assert_eq!(item["broader"][1], "http://id.nlm.nih.gov/mesh/D008173");
    assert_eq!(item["narrower"][0], "http://id.nlm.nih.gov/mesh/D059366");
    assert_eq!(
        item["preferred_concept"],
        "http://id.nlm.nih.gov/mesh/M0001885"
    );
    assert_eq!(item["scope_note"], "A form of bronchial disorder...");
}

#[tokio::test(start_paused = true)]
async fn mesh_rejects_a_different_record_even_with_the_requested_label() {
    for (key, wrong) in [
        ("@id", "http://id.nlm.nih.gov/mesh/D001250"),
        ("@id", "https://example.org/mesh/D001249"),
        ("identifier", "D001250"),
        ("@type", "http://id.nlm.nih.gov/mesh/vocab#Concept"),
    ] {
        let mut rows = asthma();
        rows[0][key] = json!(wrong);
        let (summary, terms) = detail("D001249", rows).await;
        assert_eq!(summary["state"], "failed");
        assert_eq!(summary["concept"]["problems"], json!(["unexpected_term"]));
        assert_eq!(terms, json!([]));
    }
}

#[tokio::test(start_paused = true)]
async fn mesh_failure_of_one_link_preserves_independently_verified_details() {
    for (index, key, wrong, missing) in [
        (
            1,
            "descriptor",
            "http://id.nlm.nih.gov/mesh/D001250",
            "terms",
        ),
        (
            2,
            "@id",
            "http://id.nlm.nih.gov/mesh/M0001886",
            "scope_note",
        ),
        (2, "identifier", "M0001886", "scope_note"),
        (
            2,
            "@type",
            "http://id.nlm.nih.gov/mesh/vocab#Term",
            "scope_note",
        ),
        (2, "", "", "scope_note"),
        (3, "", "", "narrower"),
        (
            3,
            "descriptor",
            "https://id.nlm.nih.gov/mesh/D001250",
            "narrower",
        ),
    ] {
        let mut rows = asthma();
        if key.is_empty() {
            rows[index] = Value::Null;
        } else if index == 3 {
            rows[3]["results"]["bindings"][0][key]["value"] = json!(wrong);
        } else {
            rows[index][key] = json!(wrong);
        }
        let (summary, terms) = detail("http://id.nlm.nih.gov/mesh/D001249", rows).await;
        assert_eq!(summary["state"], "partial", "{summary}");
        let problems = summary["concept"]["problems"].as_array().unwrap();
        assert!(problems.contains(&json!(if key.is_empty() {
            "invalid_response"
        } else {
            "unexpected_term"
        })));
        let t = &terms[0];
        assert_eq!(t["id"], "D001249");
        assert!(
            t["incomplete_fields"]
                .as_array()
                .unwrap()
                .contains(&json!(missing))
        );
        if index == 1 {
            assert_eq!(t["aliases"], json!([]));
            assert_eq!(
                t["qualifiers"][0]["uri"],
                "http://id.nlm.nih.gov/mesh/Q000097"
            );
            assert!(t["qualifiers"][0]["label"].is_null());
            assert!(t["related"][0]["label"].is_null());
        } else {
            assert_eq!(t["qualifiers"][0]["label"], "blood");
        }
        assert_eq!(t["scope_note"].is_string(), index != 2);
        assert_eq!(t["narrower"][0].is_string(), index != 3);
    }
}

#[tokio::test(start_paused = true)]
async fn mesh_mixed_links_keep_only_verified_neighbors_and_explain_omissions() {
    let mut rows = asthma();
    rows[0]["broaderDescriptor"][1] = json!("https://example.org/mesh/D008173");
    rows[0]["narrowerDescriptor"] = json!("http://id.nlm.nih.gov/mesh/D055963");
    rows[0]["treeNumber"] = json!([
        "http://id.nlm.nih.gov/mesh/C08.127.108",
        "http://id.nlm.nih.gov/mesh/D001249"
    ]);
    rows[0]["preferredConcept"] = json!("https://elsewhere.example/mesh/M0001885");
    rows[1]["terms"][1]["resource"] = json!("http://id.nlm.nih.gov/mesh/Q000097");
    rows[1]["qualifiers"][0]["resource"] = json!("http://id.nlm.nih.gov/mesh/D001249");
    rows[1].as_object_mut().unwrap().remove("seealso");
    let (summary, terms) = detail("D001249", rows).await;
    let t = &terms[0];
    assert_eq!(summary["state"], "partial");
    assert_eq!(t["terms"].as_array().unwrap().len(), 1);
    assert_eq!(t["aliases"], json!([]));
    assert!(t["preferred_concept"].is_null());
    assert_eq!(
        t["tree_numbers"],
        json!(["http://id.nlm.nih.gov/mesh/C08.127.108"])
    );
    assert_eq!(t["broader"], json!(["http://id.nlm.nih.gov/mesh/D001982"]));
    assert_eq!(t["narrower"], json!(["http://id.nlm.nih.gov/mesh/D055963"]));
    assert_eq!(
        t["qualifiers"][0]["uri"],
        "http://id.nlm.nih.gov/mesh/Q000097"
    );
    assert!(t["qualifiers"][0]["label"].is_null());
    assert_eq!(t["related"][0]["uri"], "http://id.nlm.nih.gov/mesh/D018927");
    for field in [
        "scope_note",
        "terms",
        "qualifiers",
        "related",
        "tree_numbers",
        "broader",
    ] {
        assert!(
            t["incomplete_fields"]
                .as_array()
                .unwrap()
                .contains(&json!(field)),
            "{t}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn mesh_shared_verification_respects_cancellation_and_persistent_cooling_without_blocking_pubmed()
 {
    use super::{Failure, Request, pubmed::Utility};
    use tokio::time::{Duration, Instant, timeout};
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let session = lib.create_session(None).unwrap().session_id;
    let (client, mut wire) = controlled(dir.path());
    let wait = Wait::default();
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let (cancelled, partial, ()) = tokio::join!(
        lib.execute_search(
            session,
            first,
            query(json!({"id":"D001249"}), None),
            &client,
            wait.clone()
        ),
        lib.execute_search(
            session,
            second,
            query(json!({"id":"https://id.nlm.nih.gov/mesh/D001249"}), None),
            &client,
            Wait::default()
        ),
        async {
            let rows = asthma();
            for (i, path) in [
                "/mesh/D001249.json",
                "/mesh/lookup/details",
                "/mesh/M0001885.json",
            ]
            .into_iter()
            .enumerate()
            {
                let (req, tx) = wire.recv().await.unwrap();
                assert_eq!(req.url().path(), path);
                if i == 1 {
                    wait.cancel.cancel();
                    tokio::task::yield_now().await;
                }
                tx.send(Ok(response(200, rows[i].to_string().as_bytes())))
                    .unwrap();
            }
            let (req, tx) = wire.recv().await.unwrap();
            assert_eq!(req.url().path(), "/mesh/sparql");
            let now = Instant::now();
            tx.send(Ok(response(429, b""))).unwrap();
            let (retry, tx) = timeout(Duration::from_secs(35), wire.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(req.url(), retry.url());
            assert!(now.elapsed() >= Duration::from_secs(30));
            let mut limited = response(429, b"");
            limited
                .headers
                .insert("retry-after", "120".parse().unwrap());
            tx.send(Ok(limited)).unwrap();
        }
    );
    let cancelled = cancelled.unwrap();
    assert_eq!(cancelled.state, State::Cancelled);
    assert_eq!(
        cancelled.concept.unwrap().problems,
        vec![super::pages::Problem::Transport(Failure::Cancelled)]
    );
    assert_eq!(partial.unwrap().state, State::Partial);
    assert_eq!(
        lib.search_terms(first, Page::default()).unwrap()[0].label,
        "Asthma"
    );
    assert_eq!(
        lib.search_terms(second, Page::default()).unwrap()[0].aliases,
        vec!["Bronchial Asthma"]
    );
    drop(client);
    let (client, mut wire) = controlled(dir.path());
    let retry = lib
        .execute_search(
            session,
            Uuid::new_v4(),
            query(json!({"prefix":"Asthma"}), None),
            &client,
            Wait::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        retry.first_problem,
        Some(super::pages::Problem::Transport(Failure::ServiceLimit))
    );
    let (pm, ()) = tokio::join!(
        client.execute(
            Request::Pubmed(Utility::Fetch("123".into())),
            Wait::default()
        ),
        async {
            let (req, tx) = wire.recv().await.unwrap();
            assert_eq!(req.url().host_str(), Some("eutils.ncbi.nlm.nih.gov"));
            tx.send(Ok(response(200, b"123"))).unwrap();
        }
    );
    assert!(pm.is_ok());
}

#[tokio::test(start_paused = true)]
async fn mesh_conflicting_preferred_term_cannot_replace_the_descriptor_or_become_an_alias() {
    let mut rows = asthma();
    rows[1]["terms"][0]["preferred"] = json!(false);
    rows[1]["terms"][1]["preferred"] = json!(true);
    let (summary, terms) = detail("D001249", rows).await;
    assert_eq!(summary["state"], "partial");
    let t = &terms[0];
    assert_eq!(t["preferred_term"], "http://id.nlm.nih.gov/mesh/T003741");
    assert_eq!(t["terms"], json!([]));
    assert_eq!(t["aliases"], json!([]));
    assert_eq!(t["incomplete_fields"], json!(["terms"]));
    assert_eq!(t["qualifiers"][0]["label"], "blood");
}

#[tokio::test(start_paused = true)]
async fn mesh_wrong_sparql_variables_do_not_confirm_absence_of_children() {
    let mut rows = asthma();
    rows[3] = json!({"head":{"vars":["other"]},"results":{"bindings":[]}});
    let (summary, terms) = detail("D001249", rows).await;
    assert_eq!(summary["state"], "partial");
    assert_eq!(summary["first_problem"], "invalid_response");
    assert_eq!(terms[0]["incomplete_fields"], json!(["narrower"]));
}
