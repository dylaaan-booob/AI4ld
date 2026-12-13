use super::{
    Wait,
    fixture::{controlled, response},
};
use crate::library::{
    Library,
    search::{Page, Query},
};
use serde_json::{Value, json};
use uuid::Uuid;

fn query(target: Value, limit: Option<u32>) -> Query {
    serde_json::from_value(
        json!({"kind":"concept","vocabulary":"subject","target":target,"limit":limit}),
    )
    .unwrap()
}

const COLLECTION: &str = "http://id.loc.gov/authorities/subjects/collection_LCSHAuthorizedHeadings";
const URI: &str = "http://id.loc.gov/authorities/subjects/sh85008180";

// Reduced Library of Congress Suggest 2.0 response, with one unrelated vocabulary injected.
#[tokio::test]
async fn lcsh_prefix_keeps_authorized_headings_and_all_available_variants_in_native_order() {
    let dir = tempfile::tempdir().unwrap();
    super::access::update_in(dir.path(), super::Field::NcbiKey, Some("test-key".into())).unwrap();
    let lib = Library::in_app_dir(dir.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let (client, mut wire) = controlled(dir.path());
    let input = query(json!({"prefix":"Artificial intelligence"}), Some(3));
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, input, &client, Wait::default()),
        async {
            let (req, reply) = wire.recv().await.unwrap();
            assert_eq!(
                req.url().as_str(),
                "https://id.loc.gov/authorities/subjects/suggest2/?q=Artificial+intelligence&searchtype=leftanchored&count=3&memberOf=http%3A%2F%2Fid.loc.gov%2Fauthorities%2Fsubjects%2Fcollection_LCSHAuthorizedHeadings"
            );
            assert_eq!(req.method(), "GET");
            assert!(!req.headers().contains_key("authorization"));
            assert!(req.body().is_none());
            let body = json!({"q":"Artificial intelligence", "count":40, "pagesize":3, "start":1,
            "searchtype":"left-anchored", "memberOf":COLLECTION, "directory":"/authorities/subjects/",
            "hits":[
                {"suggestLabel":"AI (Artificial intelligence)","uri":URI,"aLabel":"Artificial intelligence","vLabel":"AI (Artificial intelligence)","token":"sh85008180",
                 "more":{"collections":[COLLECTION],"variantLabels":["AI (Artificial intelligence)","Artificial thinking"]}},
                {"uri":"http://id.loc.gov/authorities/names/sh85008180","aLabel":"Artificial intelligence"},
                {"uri":"http://id.loc.gov/authorities/subjects/sh95006971","aLabel":"Artificial intelligence--Agricultural applications","vLabel":""}
            ]});
            reply
                .send(Ok(response(200, body.to_string().as_bytes())))
                .unwrap();
        }
    );
    let done = serde_json::to_value(done.unwrap()).unwrap();
    assert_eq!(done["state"], "partial");
    assert_eq!(done["provider"], "lcsh");
    assert_eq!(done["retrieved"], 3);
    assert_eq!(done["limited"], true);
    assert_eq!(done["concept"]["total"], 40);
    assert_eq!(done["concept"]["problems"], json!(["unexpected_term"]));
    let terms = serde_json::to_value(lib.search_terms(id, Page::default()).unwrap()).unwrap();
    assert_eq!(terms.as_array().unwrap().len(), 2);
    assert_eq!(terms[0]["id"], "sh85008180");
    assert_eq!(terms[0]["label"], "Artificial intelligence");
    assert_eq!(terms[0]["uri"], URI);
    assert_eq!(
        terms[0]["aliases"],
        json!(["AI (Artificial intelligence)", "Artificial thinking"])
    );
    assert!(
        terms[0]["attribution"]
            .as_str()
            .unwrap()
            .contains("Library of Congress")
    );
    assert_eq!(
        terms[1]["label"],
        "Artificial intelligence--Agricultural applications"
    );
    assert_eq!(terms[1]["aliases"], json!([]));
    assert!(lib.candidates(session, Page::default()).unwrap().is_empty());
}

// Reduced Library of Congress JSON-LD with synthetic definition and scope note.
fn graph() -> Value {
    json!([
        {"@id":"http://id.loc.gov/authorities/subjects/sh2024000791",
         "http://www.loc.gov/mads/rdf/v1#authoritativeLabel":[{"@value":"Neighbor"}],
         "http://www.w3.org/2004/02/skos/core#scopeNote":[{"@value":"Neighbor scope"}]},
        {"@id":"_:unused","http://www.loc.gov/mads/rdf/v1#variantLabel":[{"@value":"Foreign variant"}]},
        {"@id":URI,"@type":["http://www.loc.gov/mads/rdf/v1#Authority","http://www.loc.gov/mads/rdf/v1#Topic"],
         "http://www.loc.gov/mads/rdf/v1#authoritativeLabel":[{"@language":"en","@value":"Artificial intelligence"}],
         "http://www.w3.org/2004/02/skos/core#prefLabel":[{"@language":"en","@value":"Artificial intelligence"}],
         "http://id.loc.gov/vocabulary/identifiers/lccn":[{"@value":"sh 85008180"}],
         "http://www.loc.gov/mads/rdf/v1#isMemberOfMADSCollection":[{"@id":COLLECTION}],
         "http://www.loc.gov/mads/rdf/v1#isMemberOfMADSScheme":[{"@id":"http://id.loc.gov/authorities/subjects"}],
         "http://www.loc.gov/mads/rdf/v1#hasVariant":[{"@id":"_:b1"}],
         "http://www.w3.org/2004/02/skos/core#altLabel":[{"@value":"Artificial thinking"},{"@value":"Machine intelligence"}],
         "http://www.loc.gov/mads/rdf/v1#hasBroaderAuthority":[{"@id":"http://id.loc.gov/authorities/subjects/sh85014250"}],
         "http://www.loc.gov/mads/rdf/v1#hasNarrowerAuthority":[{"@id":"http://id.loc.gov/authorities/subjects/sh2024000791"}],
         "http://www.loc.gov/mads/rdf/v1#hasRelatedAuthority":[{"@id":"http://id.loc.gov/authorities/subjects/sh86005918"}],
         "http://www.loc.gov/mads/rdf/v1#hasReciprocalAuthority":[{"@id":"http://id.loc.gov/authorities/subjects/sh87008041"}],
         "http://www.w3.org/2004/02/skos/core#related":[{"@id":"http://id.loc.gov/authorities/subjects/sh87008041"}],
         "http://www.w3.org/2004/02/skos/core#definition":[{"@value":"Example definition"}],
         "http://www.w3.org/2004/02/skos/core#scopeNote":[{"@value":"Example scope"}]},
        {"@id":"_:b1","@type":["http://www.loc.gov/mads/rdf/v1#Variant"],
         "http://www.loc.gov/mads/rdf/v1#variantLabel":[{"@value":"Artificial thinking"}]}
    ])
}

async fn lookup(input: Query, status: u16, body: &[u8]) -> (Value, Value) {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let (client, mut wire) = controlled(dir.path());
    let run = lib.execute_search(session, id, input, &client, Wait::default());
    tokio::pin!(run);
    tokio::select! {
        done=&mut run=>panic!("no request: {:?}",done.unwrap().state),
        request=wire.recv()=> {
            let (req,reply)=request.unwrap();
            if !req.url().path().ends_with("/suggest2/") {
                assert_eq!(req.url().as_str(),"https://id.loc.gov/authorities/subjects/sh85008180.jsonld");
            }
            reply.send(Ok(response(status,body))).unwrap();
        }
    }
    run.await.unwrap();
    let reopened = Library::in_app_dir(dir.path());
    (
        serde_json::to_value(reopened.search(id).unwrap()).unwrap(),
        serde_json::to_value(reopened.search_terms(id, Page::default()).unwrap()).unwrap(),
    )
}

async fn detail(graph: Value) -> (Value, Value) {
    lookup(
        query(
            json!({"id":"https://id.loc.gov/authorities/subjects/sh85008180"}),
            None,
        ),
        200,
        graph.to_string().as_bytes(),
    )
    .await
}

#[tokio::test]
async fn lcsh_detail_follows_only_the_requested_authoritys_variants_and_relationships() {
    let (done, terms) = detail(graph()).await;
    assert_eq!(done["state"], "completed", "{done}");
    assert_eq!(done["retrieved"], 1);
    assert_eq!(terms.as_array().unwrap().len(), 1);
    let term = &terms[0];
    assert_eq!(term["id"], "sh85008180");
    assert_eq!(term["uri"], URI);
    assert_eq!(term["label"], "Artificial intelligence");
    assert_eq!(
        term["aliases"],
        json!(["Artificial thinking", "Machine intelligence"])
    );
    assert_eq!(
        term["broader"],
        json!(["http://id.loc.gov/authorities/subjects/sh85014250"])
    );
    assert_eq!(
        term["narrower"],
        json!(["http://id.loc.gov/authorities/subjects/sh2024000791"])
    );
    assert_eq!(
        term["related"],
        json!([
            "http://id.loc.gov/authorities/subjects/sh86005918",
            "http://id.loc.gov/authorities/subjects/sh87008041"
        ])
    );
    assert_eq!(term["definitions"], json!(["Example definition"]));
    assert_eq!(term["scope_notes"], json!(["Example scope"]));
}

#[tokio::test]
async fn lcsh_missing_or_conflicting_authority_never_uses_a_same_named_neighbor() {
    for (field, wrong) in [
        (
            "@id",
            json!("http://id.loc.gov/authorities/subjects/sh85008181"),
        ),
        (
            "@id",
            json!("http://id.loc.gov/authorities/names/sh85008180"),
        ),
        ("@type", json!(["http://www.loc.gov/mads/rdf/v1#Variant"])),
        (
            "http://id.loc.gov/vocabulary/identifiers/lccn",
            json!([{"@value":"sh 85008181"}]),
        ),
        (
            "http://www.loc.gov/mads/rdf/v1#isMemberOfMADSScheme",
            json!([{"@id":"http://id.loc.gov/authorities/names"}]),
        ),
        (
            "http://www.loc.gov/mads/rdf/v1#isMemberOfMADSCollection",
            json!([{"@id":"http://id.loc.gov/authorities/subjects/collection_Subdivisions"}]),
        ),
        (
            "http://www.loc.gov/mads/rdf/v1#authoritativeLabel",
            json!([]),
        ),
        (
            "http://www.loc.gov/mads/rdf/v1#authoritativeLabel",
            json!([{"@value":"Artificial intelligence"},{"@value":"Another heading"}]),
        ),
        (
            "http://www.w3.org/2004/02/skos/core#prefLabel",
            json!([{"@value":"Another heading"}]),
        ),
        ("duplicate node", Value::Null),
    ] {
        let mut body = graph();
        if field == "duplicate node" {
            body.as_array_mut().unwrap().push(json!({"@id":"https://id.loc.gov/authorities/subjects/sh85008180",
                "http://www.loc.gov/mads/rdf/v1#authoritativeLabel":[{"@value":"Conflicting label"}]}));
        } else {
            body[2][field] = wrong;
        }
        let (done, terms) = detail(body).await;
        assert_eq!(done["state"], "failed", "{field}");
        assert_eq!(done["first_problem"], "unexpected_term", "{field}");
        assert_eq!(terms, json!([]));
    }
}

#[tokio::test]
async fn lcsh_incomplete_links_and_literals_keep_the_other_details() {
    let mut body = graph();
    body[2]["http://www.loc.gov/mads/rdf/v1#hasVariant"] = json!([
        {"@id":"_:b1"},{"@id":"_:missing"},{"@id":"_:wrong"}]);
    body.as_array_mut().unwrap().push(json!({"@id":"_:wrong",
        "@type":["http://www.loc.gov/mads/rdf/v1#Authority"],
        "http://www.loc.gov/mads/rdf/v1#variantLabel":[{"@value":"Other record"}]}));
    body[2]["http://www.w3.org/2004/02/skos/core#scopeNote"] =
        json!([{"@value":"Checked"},{"@id":"_:missing"}]);
    body[2]["http://www.w3.org/2004/02/skos/core#broader"] = json!([
        {"@id":"http://id.loc.gov/authorities/names/sh85008180"},{"@id":"http://id.loc.gov/authorities/subjects/sh88006179"}]);
    let (done, terms) = detail(body).await;
    assert_eq!(done["state"], "partial");
    assert_eq!(done["first_problem"], "incomplete_term");
    let t = &terms[0];
    assert_eq!(t["label"], "Artificial intelligence");
    assert_eq!(
        t["aliases"],
        json!(["Artificial thinking", "Machine intelligence"])
    );
    assert_eq!(
        t["broader"],
        json!([
            "http://id.loc.gov/authorities/subjects/sh85014250",
            "http://id.loc.gov/authorities/subjects/sh88006179"
        ])
    );
    assert_eq!(t["scope_notes"], json!(["Checked"]));
    assert_eq!(t["definitions"], json!(["Example definition"]));
    for field in ["broader", "aliases", "scope_notes"] {
        assert!(
            t["incomplete_fields"]
                .as_array()
                .unwrap()
                .contains(&json!(field)),
            "{t}"
        );
    }
}

#[tokio::test]
async fn lcsh_prefix_rechecks_collection_token_and_native_window_before_reporting_empty_or_limited()
{
    let good = json!({"uri":URI,"aLabel":"Artificial intelligence","token":"sh85008180","vLabel":"AI (Artificial intelligence)"});
    let page = json!({"q":"AI","memberOf":COLLECTION,"directory":"/authorities/subjects/","start":1,"pagesize":10,"count":1,"searchtype":"left-anchored","hits":[good]});
    let input = || query(json!({"prefix":"AI"}), None);
    for (field, wrong) in [
        (
            "memberOf",
            json!("http://id.loc.gov/authorities/subjects/collection_Subdivisions"),
        ),
        ("directory", json!("/authorities/names/")),
        ("searchtype", json!("keyword")),
        ("start", json!(2)),
        ("q", json!("not this query")),
        (
            "hits",
            json!([{"uri":URI,"aLabel":"Artificial intelligence","token":"sh85008181"}]),
        ),
        (
            "hits",
            json!([{"uri":URI,"aLabel":"Artificial intelligence","more":{"collections":["http://id.loc.gov/authorities/subjects/collection_Subdivisions"]}}]),
        ),
    ] {
        let mut body = page.clone();
        body[field] = wrong;
        let (done, terms) = lookup(input(), 200, body.to_string().as_bytes()).await;
        assert_eq!(done["state"], "failed", "{field}");
        assert_eq!(terms, json!([]));
    }
    let mut body = page.clone();
    body["count"] = json!(8);
    let (done, terms) = lookup(input(), 200, body.to_string().as_bytes()).await;
    assert_eq!(done["state"], "partial");
    assert_eq!(done["first_problem"], "possibly_truncated");
    assert_eq!(done["limited"], true);
    assert_eq!(terms[0]["aliases"], json!(["AI (Artificial intelligence)"]));
    body["count"] = json!(0);
    body["hits"] = json!([]);
    let (done, terms) = lookup(input(), 200, body.to_string().as_bytes()).await;
    assert_eq!(done["state"], "completed");
    assert!(done.get("limited").is_none());
    assert_eq!(done["concept"]["total"], 0);
    assert_eq!(terms, json!([]));
}

#[tokio::test]
async fn lcsh_only_the_services_404_for_the_requested_id_establishes_absence() {
    let body = r#"<html><head><title>404 - LC Linked Data Service: Authorities and Vocabularies | Library of Congress</title>
        <meta name="dc.identifier" content="http://id.loc.gov/authorities/subjects/sh85008180"/></head></html>"#;
    let input = || query(json!({"id":"sh85008180"}), None);
    let (summary, terms) = lookup(input(), 404, body.as_bytes()).await;
    assert_eq!(summary["state"], "completed");
    assert_eq!(summary["concept"]["total"], 0);
    assert_eq!(terms, json!([]));
    for wrong in [
        body.replace("sh85008180", "sh85008181"),
        graph().to_string(),
        "<title>404</title>".to_string(),
    ] {
        let (summary, terms) = lookup(input(), 404, wrong.as_bytes()).await;
        assert_eq!(summary["state"], "failed");
        assert_eq!(summary["first_problem"], "invalid_response");
        assert_eq!(terms, json!([]));
    }
}

#[tokio::test(start_paused = true)]
async fn lcsh_shares_one_detail_and_restores_its_own_cooldown_across_restarts() {
    use super::{Failure, pages::Problem};
    use crate::library::search::State;
    use tokio::time::{Duration, Instant, timeout};
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let session = lib.create_session(None).unwrap().session_id;
    let (client, mut wire) = controlled(dir.path());
    let wait = Wait::default();
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let start = Instant::now();
    let (cancelled, finished, ()) = tokio::join!(
        lib.execute_search(
            session,
            first,
            query(json!({"id":"sh85008180"}), None),
            &client,
            wait.clone()
        ),
        lib.execute_search(
            session,
            second,
            query(json!({"id":URI}), None),
            &client,
            Wait::default()
        ),
        async {
            let (req, reply) = wire.recv().await.unwrap();
            assert_eq!(
                req.url().as_str(),
                "https://id.loc.gov/authorities/subjects/sh85008180.jsonld"
            );
            wait.cancel.cancel();
            tokio::task::yield_now().await;
            reply
                .send(Ok(response(200, graph().to_string().as_bytes())))
                .unwrap();
        }
    );
    assert_eq!(cancelled.unwrap().state, State::Cancelled);
    assert_eq!(finished.unwrap().state, State::Completed);
    assert!(lib.search_terms(first, Page::default()).unwrap().is_empty());
    assert_eq!(
        lib.search_terms(second, Page::default()).unwrap()[0].id,
        "sh85008180"
    );
    let (limited, ()) = tokio::join!(
        lib.execute_search(
            session,
            Uuid::new_v4(),
            query(json!({"prefix":"AI"}), None),
            &client,
            Wait::default()
        ),
        async {
            let (req, reply) = timeout(Duration::from_secs(3), wire.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(start.elapsed() >= Duration::from_secs(1));
            assert_eq!(req.url().path(), "/authorities/subjects/suggest2/");
            let mut cooling = response(429, b"");
            cooling
                .headers
                .insert("retry-after", "120".parse().unwrap());
            reply.send(Ok(cooling)).unwrap();
        }
    );
    let fault = Some(Problem::Transport(Failure::ServiceLimit));
    assert_eq!(limited.unwrap().first_problem, fault);
    drop(client);
    let (client, mut wire) = controlled(dir.path());
    let later = lib
        .execute_search(
            session,
            Uuid::new_v4(),
            query(json!({"id":URI}), None),
            &client,
            Wait::default(),
        )
        .await
        .unwrap();
    assert_eq!(later.first_problem, fault);
    let mesh = serde_json::from_value(
        json!({"kind":"concept","vocabulary":"descriptor","target":{"prefix":"Asthma"}}),
    )
    .unwrap();
    let (other, ()) = tokio::join!(
        lib.execute_search(session, Uuid::new_v4(), mesh, &client, Wait::default()),
        async {
            let (req, reply) = timeout(Duration::from_secs(3), wire.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(req.url().host_str(), Some("id.nlm.nih.gov"));
            reply.send(Ok(response(200, b"[]"))).unwrap();
        }
    );
    assert_eq!(other.unwrap().state, State::Completed);
}

#[tokio::test]
async fn lcsh_malformed_suggestion_variant_is_a_partial_result_with_the_heading_intact() {
    let page = json!({"q":"AI","memberOf":COLLECTION,"directory":"/authorities/subjects/","start":1,"pagesize":10,"count":1,"searchtype":"left-anchored",
        "hits":[{"uri":URI,"aLabel":"Artificial intelligence","vLabel":"AI (Artificial intelligence)",
            "more":{"variantLabels":["Machine intelligence",null]}}]});
    let (done, terms) = lookup(
        query(json!({"prefix":"AI"}), None),
        200,
        page.to_string().as_bytes(),
    )
    .await;
    assert_eq!(done["state"], "partial");
    assert_eq!(done["first_problem"], "incomplete_term");
    assert_eq!(terms[0]["label"], "Artificial intelligence");
    assert_eq!(
        terms[0]["aliases"],
        json!(["Machine intelligence", "AI (Artificial intelligence)"])
    );
    assert_eq!(terms[0]["incomplete_fields"], json!(["aliases"]));
}
