use super::*;
use crate::library::{
    search::{Query, State},
    *,
};
use crate::provider::fixture::*;
use uuid::Uuid;

async fn search(
    lib: &Library,
    session: Uuid,
    query: Query,
    replies: &[(u16, &[u8])],
) -> (crate::library::search::Search, Vec<reqwest::Url>) {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let id = Uuid::new_v4();
    let mut requests = vec![];
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            for (status, body) in replies {
                let (req, reply) =
                    tokio::time::timeout(std::time::Duration::from_secs(5), wire.recv())
                        .await
                        .unwrap()
                        .unwrap();
                requests.push(req.url().clone());
                reply.send(Ok(response(*status, body))).unwrap();
            }
        }
    );
    done.unwrap();
    (lib.search(id).unwrap(), requests)
}

const ARTICLE:&[u8]=br#"{"meta":{"count":1},"results":[{
    "id":"https://openalex.org/W1","title":"Article","doi":"https://doi.org/10.1234/A",
    "type":"article","ids":{"pmid":"https://pubmed.ncbi.nlm.nih.gov/1234","pmcid":"https://www.ncbi.nlm.nih.gov/pmc/articles/PMC555"},
    "authorships":[{"author":{"display_name":"Ada"}},{"author":{"display_name":"Bob"}}],"is_authors_truncated":false,
    "publication_date":"2011-03-01","publication_date_precision":"month",
    "locations_count":1,"primary_location":{"id":"doi:10.1234/a","doi":"10.1234/a","source":{"type":"journal"}},
    "locations":[{"id":"doi:10.1234/a","doi":"10.1234/a","version":"publishedVersion",
                "source":{"display_name":"Nature","type":"journal","id":"https://openalex.org/S1","issn_l":"0028-0836","issn":["0028-0836","1476-4687"]}}],
    "abstract_inverted_index":{"three":[3],"one":[0,2],"two":[1]},
    "keywords":[{"display_name":"Term"}],"cited_by_count":18,
    "biblio":{"volume":"13","issue":"2","first_page":"22","last_page":"30"}
}]}"#;

fn query(works: &[&str], dois: &[&str]) -> Query {
    Query::OpenAlexExact {
        work_id: works.iter().map(|s| s.to_string()).collect(),
        doi: dois.iter().map(|s| s.to_string()).collect(),
    }
}

#[tokio::test]
async fn direct_doi_hit_adds_the_observed_work_and_bibliography_to_its_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    lib.admit(Publication {
        doi: Some("10.1234/a"),
        title: Some("Prior title"),
        ..Default::default()
    })
    .unwrap();
    let (history, requests) = search(
        &lib,
        session,
        query(&[], &["10.1234/b", "10.1234/A"]),
        &[(200, ARTICLE)],
    )
    .await;
    assert_eq!(history.summary.matched_papers, 1);
    assert_eq!(history.summary.state, State::Completed);
    assert!(
        requests[0]
            .query_pairs()
            .any(|(n, v)| n == "filter" && v == "doi:10.1234/b|10.1234/a")
    );
    assert_eq!(history.groups[0].targets[0].status, LookupStatus::Empty);
    assert_eq!(history.groups[0].targets[1].status, LookupStatus::Matched);
    let paper = lib.get("10.1234/a").unwrap();
    // Work-level ids can survive merging a draft and a journal article.
    assert!(lib.lookup("pmid:1234").unwrap().is_none());
    assert!(lib.lookup("PMC555").unwrap().is_none());
    let clues = serde_json::to_value(&paper.bibliography.discovery[0].value).unwrap();
    assert_eq!(clues["openalex"]["pmid"], "1234");
    assert_eq!(clues["openalex"]["pmcid"], "PMC555");
    assert_eq!(paper.title, "Prior title");
    assert_eq!(paper.timeline().first_public, None);
    assert_eq!(
        paper.timeline().publication_date,
        Some(EventDate::Month(2011, 3))
    );
    let book = paper.bibliography;
    assert_eq!(book.coverage.len(), 2);
    assert!(
        book.coverage
            .iter()
            .any(|c| c.lookup.target == LookupTarget::OpenAlex("W1".into()))
    );
    assert_eq!(book.discovery[0].source.as_ref().unwrap().record_id, "W1");
    assert_eq!(book.authors.unwrap().value, ["Ada", "Bob"]);
    assert_eq!(book.abstract_text.unwrap().value, "one two one three");
    assert_eq!(book.keywords[0].value, "Term");
    assert_eq!(book.citation_counts["openalex"].count, 18);
    let venue = serde_json::to_value(&book.publication_sources[0]).unwrap();
    assert_eq!(venue["source"]["record_id"], "W1");
    assert_eq!(venue["value"]["source_id"], "S1");
    assert_eq!(venue["value"]["location"]["index"], 0);
    assert_eq!(venue["value"]["location"]["primary"], true);
    assert_eq!(venue["value"]["location"]["id"], "doi:10.1234/a");
    assert_eq!(venue["value"]["version"], "publishedVersion");
    assert_eq!(
        venue["value"]["issns"],
        serde_json::json!([
            {"value":"0028-0836","role":"unspecified"},
            {"value":"1476-4687","role":"unspecified"},
            {"value":"0028-0836","role":"linking"}
        ])
    );
    assert_eq!(book.source_name.unwrap().value, "Nature");
    assert_eq!(book.issns.len(), 2);
    assert_eq!(book.source_id.unwrap().value, "S1");
    assert_eq!(book.volume.unwrap().value, "13");
    assert_eq!(book.issue.unwrap().value, "2");
    assert_eq!(book.pages.unwrap().value, "22-30");
}

#[tokio::test]
async fn a_truncated_location_list_preserves_the_native_primary_without_inventing_an_index() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let mut data: serde_json::Value = serde_json::from_slice(ARTICLE).unwrap();
    let work = &mut data["results"][0];
    work["primary_location"] = work["locations"][0].clone();
    work["locations"] = serde_json::json!([]);
    let body = serde_json::to_vec(&data).unwrap();
    search(&lib, session, query(&["W1"], &[]), &[(200, &body)]).await;
    let id = lib.candidates(session, Default::default()).unwrap()[0].candidate_id;
    lib.screen(session, crate::library::search::Decision::Selected, &[id])
        .await
        .unwrap();
    let book = lib.get("10.1234/a").unwrap().bibliography;
    let venue = serde_json::to_value(&book.publication_sources[0]).unwrap();
    assert_eq!(venue["value"]["location"]["primary"], true);
    assert_eq!(venue["value"]["location"]["id"], "doi:10.1234/a");
    assert_eq!(venue["value"]["location"]["source_type"], "journal");
    assert!(venue["value"]["location"]["index"].is_null());
    assert!(book.coverage.is_empty());
}

#[tokio::test]
async fn a_hosted_copy_is_a_discovery_clue_even_when_it_is_the_primary_location() {
    for kind in ["article", "preprint"] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let mut data: serde_json::Value = serde_json::from_slice(ARTICLE).unwrap();
        let work = &mut data["results"][0];
        work["type"] = serde_json::json!(kind);
        work["locations"][0]["source"] = serde_json::json!({
            "type":"repository","id":"https://openalex.org/S900","display_name":"Campus archive"
        });
        work["primary_location"] = work["locations"][0].clone();
        lib.admit(Publication {
            doi: Some("10.1234/a"),
            title: Some("Original"),
            ..Default::default()
        })
        .unwrap();
        let body = &serde_json::to_vec(&data).unwrap();
        search(&lib, session, query(&["W1"], &[]), &[(200, body)]).await;
        let book = lib.get("10.1234/a").unwrap().bibliography;
        assert_eq!(
            book.discovery[0].value.openalex.as_ref().unwrap().positions[0]
                .source_id
                .as_deref(),
            Some("S900")
        );
        assert!(book.publication_sources.is_empty());
        assert!(book.source_name.is_none() && book.source_id.is_none() && book.volume.is_none());
    }
}

#[tokio::test]
async fn competing_journals_keep_their_own_imprints_even_with_a_shared_number() {
    for shared_after in ["S7407053284", "S7407061930"] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        lib.admit(Publication {
            doi: Some("10.1234/a"),
            title: Some("Original"),
            ..Default::default()
        })
        .unwrap();
        for (id, biblio) in [
            ("S7407053284", serde_json::json!({"volume":"10"})),
            ("S7407061930", serde_json::json!({"issue":"7"})),
        ] {
            let mut data: serde_json::Value = serde_json::from_slice(ARTICLE).unwrap();
            let work = &mut data["results"][0];
            work["locations"][0]["source"] = serde_json::json!({
                "type":"journal","id":id,"display_name":"Same name","issn":["2698-6752"]
            });
            work["primary_location"] = work["locations"][0].clone();
            work["biblio"] = biblio;
            let body = serde_json::to_vec(&data).unwrap();
            search(&lib, session, query(&["W1"], &[]), &[(200, &body)]).await;
            if id == shared_after {
                let lookup = Query::CrossrefExact {
                    doi: vec!["10.1234/a".into()],
                };
                let shared = br#"{"status":"ok","message-type":"work","message":{
                        "DOI":"10.1234/a","type":"journal-article","container-title":["Same name"],"ISSN":["2698-6752"],"page":"99"
                    }}"#;
                search(&lib, session, lookup, &[(200, shared)]).await;
            }
        }
        lib.delete_session(session).unwrap();
        let paper = lib.get("10.1234/a").unwrap();
        assert_eq!(
            paper.direct_identifiers,
            [Identifier::Doi("10.1234/a".into())]
        );
        let b = paper.bibliography;
        assert_eq!(b.volume.unwrap().value, "10");
        assert!(b.issue.is_none() && b.pages.is_none());
        let facts = serde_json::to_value(&b.publication_sources).unwrap();
        assert_eq!(facts.as_array().unwrap().len(), 3);
        assert_eq!(facts[0]["value"]["source_id"], "S7407053284");
        assert_eq!(facts[0]["value"]["volume"], "10");
        let other = facts
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["value"]["source_id"] == "S7407061930")
            .unwrap();
        assert_eq!(other["value"]["issue"], "7");
        assert!(
            facts
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["value"]["pages"] == "99")
        );
    }
}

// Reduced from W2146292423. The DOI filter finds the repository copy too.
const NUMPY:&[u8]=br#"{"meta":{"count":1},"results":[{
 "id":"https://openalex.org/W2146292423","type":"article","title":"The NumPy Array",
 "doi":"https://doi.org/10.1109/mcse.2011.37","publication_date":"2011-03-01","publication_date_precision":"month",
 "authorships":[{"author":{"display_name":"Stefan"}}],"is_authors_truncated":false,
 "primary_location":{"id":"doi:10.1109/mcse.2011.37","doi":"10.1109/mcse.2011.37"},
 "locations_count":3,"locations":[
 {"id":"doi:10.1109/mcse.2011.37","doi":"10.1109/mcse.2011.37","version":"publishedVersion","source":{"id":"https://openalex.org/S107923245","type":"journal"},"landing_page_url":"https://doi.org/10.1109/mcse.2011.37"},
 {"id":"pmh:oai:arXiv.org:1102.1523","doi":"https://doi.org/10.48550/arxiv.1102.1523","version":"submittedVersion","source":{"id":"https://openalex.org/S4306400194","type":"repository","display_name":"arXiv"},"landing_page_url":"http://arxiv.org/abs/1102.1523","pdf_url":"https://arxiv.org/pdf/1102.1523"},
 {"id":"pmh:oai:HAL:foo","doi":null,"version":"submittedVersion","pdf_url":"https://example.org/copy.pdf"}]}]}"#;

#[tokio::test]
async fn arxiv_location_and_journal_record_have_distinct_histories_and_pdf_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let pre = "10.48550/arxiv.1102.1523";
    let journal = "10.1109/mcse.2011.37";
    let (found, _) = search(&lib, session, query(&[], &[pre]), &[(200, NUMPY)]).await;
    assert_eq!(found.summary.state, State::Completed);
    assert_eq!(found.groups[0].targets[0].status, LookupStatus::Matched);
    assert_eq!(found.groups[0].targets[0].location_matches[0].index, 1);
    assert!(lib.list().unwrap().is_empty());
    let original = lib
        .candidates(session, Default::default())
        .unwrap()
        .remove(0);
    assert_eq!(original.doi.as_deref(), Some(journal));
    let (article, _) = search(&lib, session, query(&["W2146292423"], &[]), &[(200, NUMPY)]).await;
    assert_eq!(article.summary.state, State::Completed);
    assert_eq!(
        lib.candidates(session, Default::default()).unwrap().len(),
        1
    );
    let selected = lib
        .screen(
            session,
            crate::library::search::Decision::Selected,
            &[original.candidate_id],
        )
        .await
        .unwrap();
    let paper = lib.get(pre).unwrap();
    assert_eq!(selected.value[0].paper_id, Some(paper.paper_id));
    assert_eq!(paper, lib.get(journal).unwrap());
    assert_eq!(paper.primary_identity, Identifier::Doi(journal.into()));
    let draft = &paper.preprints[0];
    assert!(
        draft.title.is_none()
            && draft.bibliography.dates.is_empty()
            && draft.bibliography.authors.is_none()
    );
    assert_eq!(draft.bibliography.coverage.len(), 1);
    assert_eq!(
        draft.bibliography.coverage[0].lookup.target,
        LookupTarget::Direct(Identifier::Doi(pre.into()))
    );
    assert_eq!(
        draft.bibliography.source_name.as_ref().unwrap().value,
        "arXiv"
    );
    assert_eq!(
        draft.bibliography.discovery[0]
            .value
            .openalex
            .as_ref()
            .unwrap()
            .selected,
        Some(1)
    );
    assert!(
        draft.bibliography.discovery[0]
            .value
            .locations
            .iter()
            .all(|l| l.index == 1)
    );
    let published = paper.bibliography.discovery[0].pdf_discovery().unwrap();
    assert_eq!(published.target, paper.primary_identity);
    assert_eq!(published.locations.len(), 1);
    assert_eq!(published.locations[0].kind, LinkKind::Landing);
    let pdf = draft.bibliography.discovery[0].pdf_discovery().unwrap();
    assert_eq!(pdf.source.record_id, "W2146292423");
    assert_eq!(pdf.target, Identifier::Doi(pre.into()));
    assert_eq!(pdf.locations.len(), 2);
    assert_eq!(pdf.locations[1].url, "https://arxiv.org/pdf/1102.1523");
    let mismatch = std::str::from_utf8(NUMPY)
        .unwrap()
        .replace("pdf/1102.1523", "pdf/1102.1524");
    search(
        &lib,
        session,
        query(&[], &[pre]),
        &[(200, mismatch.as_bytes())],
    )
    .await;
    let updated = lib.get(pre).unwrap();
    let other = updated.preprints[0].bibliography.discovery.last().unwrap();
    assert!(
        other
            .value
            .locations
            .iter()
            .any(|l| l.url.ends_with("1102.1524"))
    );
    assert!(
        other
            .pdf_discovery()
            .unwrap()
            .locations
            .iter()
            .all(|l| l.kind != LinkKind::Pdf)
    );
    let row = lib.search_result(original.latest_result).unwrap();
    assert!(row.result.paper_id.is_none());
    let evidence = row.evidence.unwrap();
    assert_eq!(evidence.lookups.len(), 1);
    let links = evidence.discovery.locations;
    assert_eq!(links.len(), 4);
    assert_eq!(links[0].kind, LinkKind::Landing);
    assert_eq!(links[0].target, Some(Identifier::Doi(journal.into())));
    assert_eq!(links[2].kind, LinkKind::Pdf);
    assert_eq!(links[2].target, Some(Identifier::Doi(pre.into())));
    assert_eq!(links[2].index, 1);
    assert_eq!(links[3].target, None);
    let detail = serde_json::to_value(&draft.bibliography.discovery[0].value).unwrap();
    assert_eq!(detail["openalex"]["top_doi"], journal);
    assert_eq!(detail["openalex"]["selected"], 1);
    assert_eq!(
        detail["openalex"]["positions"][1]["id"],
        "pmh:oai:arXiv.org:1102.1523"
    );
    assert_eq!(
        detail["openalex"]["positions"][1]["source_id"],
        "S4306400194"
    );
}

#[tokio::test]
async fn partial_fields_keep_evidence_without_claiming_work_coverage_or_complete_authors() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    lib.admit(Publication {
        title: Some("Prior"),
        doi: Some("10.1234/a"),
        ..Default::default()
    })
    .unwrap();
    let (history,_)=search(&lib,session,query(&["W1"],&[]),&[(200,br#"{"meta":{"count":1},"results":[{
      "id":"W1","title":"Article","doi":"10.1234/a","type":"article","authorships":[{"raw_author_name":"First"}],
      "is_authors_truncated":true,"locations_count":3,"locations":[{"id":"doi:10.1234/a","doi":"10.1234/a","pdf_url":"https://e.org/data?token=private"}],
      "primary_location":{"id":"doi:10.1234/a"},"abstract_inverted_index":{"word":[0,2]},
      "publication_date":"2000-01-01","publication_date_precision":null
    }]}"#)]).await;
    assert_eq!(history.summary.state, State::Partial);
    assert_eq!(history.groups[0].targets[0].status, LookupStatus::Partial);
    let book = lib.get("10.1234/a").unwrap().bibliography;
    assert!(book.authors.is_none() && book.abstract_text.is_none());
    assert!(book.coverage.is_empty() && book.dates.is_empty());
    let discovery = &book.discovery[0].value;
    assert_eq!(discovery.partial_authors, [Some("First".into())]);
    assert!(discovery.locations.is_empty());
    for field in [
        "authorships",
        "abstract_inverted_index",
        "locations",
        "publication_date_precision",
        "pdf_url",
    ] {
        assert!(discovery.gaps.iter().any(|g| g == field), "{field}");
    }
    let (retry, _) = search(&lib, session, query(&["W1"], &[]), &[(200, ARTICLE)]).await;
    assert_eq!(retry.summary.new_candidates, 0);
    let book = lib.get("10.1234/a").unwrap().bibliography;
    assert_eq!(book.authors.unwrap().value, ["Ada", "Bob"]);
    assert_eq!(book.coverage.len(), 1);
}

#[tokio::test]
async fn conference_without_own_doi_cannot_take_arxiv_doi_pubmed_ids_or_pmlr_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let (history,_)=search(&lib,session,query(&["W2"],&[]),&[(200,br#"{"meta":{"count":1},"results":[{
      "id":"W2","title":"Conference record","type":"article","doi":"10.48550/arxiv.1102.1523","ids":{"pmid":"123","pmcid":"PMC456"},
      "authorships":[],"is_authors_truncated":false,
      "primary_location":{"id":"pmh:proceedings:1"},
      "locations_count":2,"locations":[
       {"id":"pmh:proceedings:1","doi":null,"version":"publishedVersion","source":{"id":"https://openalex.org/S2","type":"conference"},"landing_page_url":"https://proceedings.mlr.press/v1/article.html"},
       {"id":"pmh:oai:arXiv.org:1102.1523","doi":"10.48550/arxiv.1102.1523","version":"submittedVersion","source":{"type":"repository"}}]
    }]}"#)]).await;
    assert_eq!(history.summary.confirmed, 0);
    let candidate = lib
        .candidates(session, Default::default())
        .unwrap()
        .remove(0);
    let evidence = lib
        .search_result(candidate.latest_result)
        .unwrap()
        .evidence
        .unwrap();
    assert_eq!(evidence.publication_type, Some(PublicationType::Conference));
    assert!(evidence.lookups.is_empty());
    assert!(matches!(
        evidence.with_publication(|p| lib.admit(p)).unwrap(),
        Admission::InsufficientEvidence
    ));
    assert_eq!(evidence.discovery.locations[0].target, None);
}

#[tokio::test]
async fn malformed_batch_preserves_direct_hits_without_assigning_unexpected_or_duplicate_works() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let (history,_)=search(&lib,session,query(&["W2","W1"],&[]),&[(200,br#"{"meta":{"count":4},"results":[
        {"id":"W1","doi":"10.1234/a","title":"A","locations_count":1,"locations":[{"id":"doi:10.1234/a","doi":"10.1234/a"}],"primary_location":{"id":"doi:10.1234/a"},"authorships":[],"is_authors_truncated":false},
        {"id":"W1","doi":"10.1234/b","title":"Bad"},
        {"id":"W3","doi":"10.1234/c","title":"Unknown"},
        {"doi":"10.1234/d"}
    ]}"#)]).await;
    let targets = &history.groups[0].targets;
    assert_eq!(targets[0].status, LookupStatus::Partial);
    assert_eq!(targets[1].status, LookupStatus::Matched);
    assert_eq!(history.summary.retrieved, 4);
    assert_eq!(history.summary.valid, 1);
    let rows = lib
        .search_results(history.summary.search_id, false, Default::default())
        .unwrap();
    let saved = serde_json::to_value(rows).unwrap();
    assert_eq!(saved[1]["problem"], "duplicate");
    assert_eq!(saved[2]["problem"], "unexpected_work");
    assert_eq!(saved[2]["work_id"], "W3");
    assert_eq!(saved[3]["problem"], "missing_work");
}

#[tokio::test(start_paused = true)]
async fn every_group_obeys_native_or_and_encoded_url_limits_including_reserved_dois() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let query = Query::OpenAlexExact {
        work_id: (1..=101).map(|n| format!("W{n}")).collect(),
        doi: vec![
            format!("10.1234/{}", "&".repeat(1500)),
            format!("10.1234/{}", "=".repeat(1500)),
            "10.1234/a,doi:10.1234/z|foo".into(),
        ],
    };
    let empty = br#"{"meta":{"count":0},"results":[]}"#;
    let (history, requests) = search(
        &lib,
        session,
        query,
        &[
            (200, empty),
            (200, empty),
            (200, empty),
            (200, empty),
            (404, b"missing"),
        ],
    )
    .await;
    assert_eq!(history.groups.len(), 5);
    assert_eq!(history.groups[0].targets.len(), 100);
    assert_eq!(history.groups[1].targets.len(), 1);
    assert!(
        requests[0]
            .query_pairs()
            .any(|(k, v)| k == "filter" && v.starts_with("ids.openalex:W1|W2|"))
    );
    assert!(requests.iter().all(|u| u.as_str().len() <= 8190));
    assert!(requests[4].path().starts_with("/works/doi:10.1234%2F"));
    assert_eq!(history.groups[4].targets[0].status, LookupStatus::Failed);
}

#[tokio::test]
async fn incomplete_pages_cannot_prove_absence_or_complete_coverage() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    for (body, reason) in [
        (
            br#"{"meta":{"count":0,"timed_out":true},"results":[]}"# as &[u8],
            serde_json::json!("timed_out"),
        ),
        (
            br#"{"meta":{"count":2,"next_cursor":"*"},"results":[{"id":"W1"}]}"#,
            serde_json::json!("no_progress"),
        ),
        (
            br#"{"meta":{"count":2,"next_cursor":"abc"},"results":[{"id":"W1"}]}"#,
            serde_json::json!({"transport":"no_access"}),
        ),
        (
            br#"{"meta":{"count":0},"results":[{"id":"W1"}]}"#,
            serde_json::json!("total_exceeded"),
        ),
        (
            br#"{"meta":{"count":1},"results":[]}"#,
            serde_json::json!("no_progress"),
        ),
    ] {
        let (history, _) = search(&lib, session, query(&["W1", "W2"], &[]), &[(200, body)]).await;
        let group = &history.groups[0];
        assert!(
            serde_json::to_value(&group.problems)
                .unwrap()
                .as_array()
                .unwrap()
                .contains(&reason),
            "{group:?}"
        );
        assert_eq!(group.targets[1].status, LookupStatus::Partial);
    }
}

#[tokio::test]
async fn a_late_direct_hit_records_the_replaced_owner_without_writing_to_the_replacement() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let record = Publication {
        doi: Some("10.1234/a"),
        title: Some("Title"),
        ..Default::default()
    };
    let Admission::Created(first) = lib.admit(record).unwrap() else {
        panic!()
    };
    let (client, mut wire) = controlled(tmp.path());
    let id = Uuid::new_v4();
    let (done, second) = tokio::join!(
        lib.execute_search(
            session,
            id,
            query(&[], &["10.1234/a"]),
            &client,
            Wait::default()
        ),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            lib.delete(
                first.paper_id,
                lib.delete_preview(first.paper_id).unwrap().revision,
            )
            .unwrap();
            let Admission::Created(second) = lib.admit(record).unwrap() else {
                panic!()
            };
            reply.send(Ok(response(200, ARTICLE))).unwrap();
            second
        }
    );
    assert_eq!(done.unwrap().matched_papers, 0);
    assert_eq!(lib.get("10.1234/a").unwrap(), second);
    let row = lib
        .search_results(id, false, Default::default())
        .unwrap()
        .remove(0);
    assert_eq!(row.conflict.unwrap().reason, ConflictReason::TargetMismatch);
    assert_eq!(
        lib.search_result(row.result_id)
            .unwrap()
            .evidence
            .unwrap()
            .source
            .record_id,
        "W1"
    );
}

#[tokio::test]
async fn one_work_can_match_both_a_top_and_location_doi_without_obscuring_true_absence() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let (history, _) = search(
        &lib,
        session,
        query(
            &[],
            &[
                "10.48550/arxiv.1102.1523",
                "10.1109/mcse.2011.37",
                "10.1234/unknown",
            ],
        ),
        &[(200, NUMPY)],
    )
    .await;
    let targets = &history.groups[0].targets;
    assert_eq!(targets[0].status, LookupStatus::Matched);
    assert_eq!(targets[1].status, LookupStatus::Matched);
    assert_eq!(targets[2].status, LookupStatus::Empty);
    assert_eq!(
        serde_json::to_value(&targets[0]).unwrap()["location_matches"][0],
        serde_json::json!({"work_id":"W2146292423","index":1})
    );
    assert_eq!(history.summary.retrieved, 1);
    let rows = lib
        .search_results(history.summary.search_id, false, Default::default())
        .unwrap();
    let ev = lib
        .search_result(rows[0].result_id)
        .unwrap()
        .evidence
        .unwrap();
    assert_eq!(ev.doi.as_deref(), Some("10.1109/mcse.2011.37"));
    assert_eq!(ev.lookups.len(), 2);
}

#[tokio::test]
async fn conflicting_location_identifiers_cannot_assign_a_foreign_publication_or_its_pdf() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let (history,_)=search(&lib,session,query(&["W1"],&[]),&[(200,br#"{"meta":{"count":1},"results":[{
      "id":"W1","title":"Article","type":"article","doi":"10.1234/a","authorships":[],"is_authors_truncated":false,
      "primary_location":{"id":"doi:10.1234/a"},
      "locations_count":2,"locations":[
        {"id":"doi:10.1234/a","version":"publishedVersion","doi":"10.1234/b","source":{"type":"conference"},"landing_page_url":"https://doi.org/10.1234/a"},
        {"id":"pmh:oai:arXiv.org:1102.1523","version":"submittedVersion","doi":"10.1234/a","pdf_url":"https://arxiv.org/pdf/1102.1523"}]
    }]}"#)]).await;
    assert_eq!(history.summary.confirmed, 0);
    let candidate = lib
        .candidates(session, Default::default())
        .unwrap()
        .remove(0);
    let ev = lib
        .search_result(candidate.latest_result)
        .unwrap()
        .evidence
        .unwrap();
    assert!(ev.doi.is_none() && ev.lookups.is_empty());
    assert_eq!(ev.discovery.locations[1].target, None);
    assert!(ev.discovery.gaps.contains(&"location_doi".to_string()));
}

#[tokio::test]
async fn a_top_doi_query_cannot_write_into_a_different_primary_publication() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let Admission::Created(primary) = lib
        .admit(Publication {
            doi: Some("10.1234/primary"),
            title: Some("Primary"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let (history,_)=search(&lib,session,query(&[],&["10.1234/top"]),&[(200,br#"{"meta":{"count":1},"results":[{
        "id":"W88","title":"Work","doi":"10.1234/top","type":"article","locations_count":2,
        "primary_location":{"id":"doi:10.1234/primary"},
        "locations":[{"id":"doi:10.1234/primary","doi":"10.1234/primary","source":{"type":"journal"}},
                     {"id":"doi:10.1234/top","doi":"10.1234/top","source":{"type":"conference"}}]
    }]}"#)]).await;
    assert_eq!(history.summary.matched_papers, 0);
    assert_eq!(lib.get("10.1234/primary").unwrap(), primary);
    let candidate = lib
        .candidates(session, Default::default())
        .unwrap()
        .remove(0);
    assert_eq!(candidate.doi.as_deref(), Some("10.1234/top"));
}

mod keyword_cases;

#[tokio::test]
async fn rediscovery_accepts_both_version_orders_but_never_joins_existing_uuids() {
    let pre = "10.48550/arxiv.1102.1523";
    let journal = "10.1109/mcse.2011.37";
    for existing in [vec![pre], vec![journal], vec![pre, journal]] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        for &d in &existing {
            lib.admit(Publication {
                doi: Some(d),
                title: Some(if d == pre { "Draft" } else { "Journal" }),
                metadata: Metadata {
                    publication_type: Some(if d == pre {
                        PublicationType::Preprint
                    } else {
                        PublicationType::Journal
                    }),
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap();
        }
        let id = lib.get(existing[0]).unwrap().paper_id;
        lib.save_note(id, &lib.read_note(id).unwrap(), "keep")
            .unwrap();
        let before = lib.get(existing[0]).unwrap();
        let (history, _) = search(&lib, session, query(&[], &[pre]), &[(200, NUMPY)]).await;
        let row = lib
            .search_results(history.summary.search_id, false, Default::default())
            .unwrap()
            .remove(0);
        if existing.len() == 2 {
            assert_eq!(row.conflict.unwrap().reason, ConflictReason::MultipleOwners);
            assert_eq!(lib.get(pre).unwrap(), before);
            assert!(lib.get(journal).unwrap().bibliography.coverage.is_empty());
        } else {
            assert_eq!(row.paper_id, Some(id));
            let paper = lib.get(journal).unwrap();
            assert_eq!(paper.paper_id, id);
            assert_eq!(lib.get(pre).unwrap(), paper);
            assert_eq!(paper.preprints.len(), 1);
            assert_eq!(paper.preprints[0].bibliography.coverage.len(), 1);
            if existing[0] == pre {
                assert_eq!(paper.preprints[0].title.as_deref(), Some("Draft"));
            }
        }
        assert_eq!(lib.read_note(id).unwrap().markdown, "keep");
    }
}

#[tokio::test(start_paused = true)]
async fn completing_a_preprint_promotes_once_and_covers_its_doi_separately_from_the_work() {
    use crate::library::completion::{Mode, Refresh};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let pre = "10.48550/arxiv.1102.1523";
    let journal = "10.1109/mcse.2011.37";
    let Admission::Created(p) = lib
        .admit(Publication {
            title: Some("Draft"),
            doi: Some(pre),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let (client, mut wire) = controlled(tmp.path());
    let task = lib.execute_completion(p.paper_id, Mode::Complete, &client, Wait::default());
    let (done, ()) = tokio::join!(task, async {
        for body in [NUMPY,br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1109/mcse.2011.37","type":"journal-article","abstract":"Published abstract"}}"#,NUMPY,crate::provider::arxiv::EMPTY]{
            let (_,reply)=wire.recv().await.unwrap(); reply.send(Ok(response(200,body))).unwrap();
        }
    });
    let done = done.unwrap();
    assert_eq!(done.state, State::Completed);
    assert_eq!(done.attempts.len(), 4);
    assert_eq!(done.attempts[3].target.provider, "arxiv");
    assert_eq!(
        done.attempts[0].satisfied[0].version,
        Identifier::Doi(journal.into())
    );
    let paper = lib.get(journal).unwrap();
    assert_eq!(paper.paper_id, p.paper_id);
    assert_eq!(paper.preprints[0].bibliography.coverage.len(), 2);
    assert_eq!(paper.bibliography.coverage.len(), 3);
    drop(wire);
    assert!(
        lib.execute_completion(p.paper_id, Mode::Complete, &client, Wait::default())
            .await
            .unwrap()
            .attempts
            .is_empty()
    );
    let (client, mut wire) = controlled(tmp.path());
    let (done, ()) = tokio::join!(
        lib.execute_completion(
            p.paper_id,
            Mode::Refresh(Refresh {
                openalex_doi: vec![pre.into()],
                ..Default::default()
            }),
            &client,
            Wait::default()
        ),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200, NUMPY))).unwrap();
        }
    );
    assert_eq!(done.unwrap().attempts.len(), 1);
}

#[tokio::test]
async fn an_identified_preprint_is_an_eligible_relation_seed() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let data: serde_json::Value = serde_json::from_slice(NUMPY).unwrap();
    let mut item = data["results"][0].clone();
    item["related_works"] = serde_json::json!([]);
    let body = Box::leak(serde_json::to_vec(&item).unwrap().into_boxed_slice());
    let (found, _) = search(
        &lib,
        s,
        Query::OpenAlexRelated {
            seed: TargetKey::Doi("10.48550/arXiv.1102.1523".into()),
            limit: None,
        },
        &[(200, body)],
    )
    .await;
    assert_eq!(found.summary.state, State::Completed);
    assert_eq!(found.groups[0].targets[0].location_matches[0].index, 1);
}

#[tokio::test]
async fn ordinary_deposits_and_dataset_versions_never_prove_a_preprint_link() {
    for kind in [
        "article",
        "dataset",
        "conflicting_primary",
        "conflicting_secondary",
        "platform_only",
    ] {
        let mut data: serde_json::Value = serde_json::from_slice(NUMPY).unwrap();
        let work = &mut data["results"][0];
        work["type"] = serde_json::json!(kind);
        if kind == "platform_only" {
            work["type"] = serde_json::json!("article");
            work["locations"][1] = serde_json::json!({"version":"submittedVersion","doi":"10.1234/other","raw_type":"posted-content","source":{"type":"repository","is_preprint_repository":true}});
        }
        if kind == "conflicting_secondary" {
            work["type"] = serde_json::json!("article");
            work["locations"][2] =
                serde_json::json!({"doi":"10.48550/arxiv.1102.1523","raw_type":"dataset"});
        }
        if kind == "conflicting_primary" {
            work["type"] = serde_json::json!("article");
            work["locations"][0]["raw_type"] = serde_json::json!("dataset");
        }
        if kind == "article" {
            work["locations"][1] = serde_json::json!({"version":"submittedVersion","doi":"10.1234/other","raw_type":"posted-content","source":{"type":"repository","display_name":"General repository"}});
        }
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let body = Box::leak(serde_json::to_vec(&data).unwrap().into_boxed_slice());
        let _ = search(&lib, s, query(&["W2146292423"], &[]), &[(200, body)]).await;
        let candidate = lib.candidates(s, Default::default()).unwrap().remove(0);
        assert!(
            lib.candidate_evidence(candidate.candidate_id)
                .unwrap()
                .has_preprints
                .is_empty()
        );
    }
}

#[tokio::test]
async fn hosted_doi_cannot_borrow_the_work_title_on_select() {
    let mut data: serde_json::Value = serde_json::from_slice(NUMPY).unwrap();
    let work = &mut data["results"][0];
    work["locations"][1] = serde_json::json!({"version":"submittedVersion","doi":"10.1234/other","raw_type":"posted-content","source":{"type":"repository","display_name":"General repository"}});
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let body = Box::leak(serde_json::to_vec(&data).unwrap().into_boxed_slice());
    let (done, _) = search(&lib, s, query(&[], &["10.1234/other"]), &[(200, body)]).await;
    let candidate = lib.candidates(s, Default::default()).unwrap().remove(0);
    let result = lib
        .screen(
            s,
            crate::library::search::Decision::Selected,
            &[candidate.candidate_id],
        )
        .await
        .unwrap();
    assert_eq!(done.groups[0].targets[0].status, LookupStatus::Partial);
    assert!(result.value[0].paper_id.is_none());
    assert!(lib.lookup("10.1234/other").unwrap().is_none());
}

#[tokio::test]
async fn previously_untyped_draft_can_be_identified_and_promoted() {
    let mut data: serde_json::Value = serde_json::from_slice(NUMPY).unwrap();
    let work = &mut data["results"][0];
    work["locations"][1] = serde_json::json!({"version":"submittedVersion","doi":"10.1234/other","raw_type":"preprint","source":{"type":"repository","display_name":"bioRxiv"}});
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let p = lib
        .admit(Publication {
            title: Some("Draft"),
            doi: Some("10.1234/other"),
            ..Default::default()
        })
        .unwrap();
    let body = Box::leak(serde_json::to_vec(&data).unwrap().into_boxed_slice());
    let (done, _) = search(&lib, s, query(&[], &["10.1234/other"]), &[(200, body)]).await;
    let candidate = lib.candidates(s, Default::default()).unwrap().remove(0);
    let result = lib
        .screen(
            s,
            crate::library::search::Decision::Selected,
            &[candidate.candidate_id],
        )
        .await
        .unwrap();
    let Admission::Created(original) = p else {
        panic!()
    };
    assert_eq!(done.summary.matched_papers, 1);
    assert_eq!(result.value[0].paper_id, Some(original.paper_id));
    let promoted = lib.get("10.1109/mcse.2011.37").unwrap();
    assert_eq!(promoted.paper_id, original.paper_id);
    assert_eq!(promoted.preprints[0].title.as_deref(), Some("Draft"));
}
#[tokio::test]
async fn preprint_coverage_is_independent_of_formal_author_truncation() {
    let mut data: serde_json::Value = serde_json::from_slice(NUMPY).unwrap();
    let work = &mut data["results"][0];
    work["is_authors_truncated"] = serde_json::json!(true);
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let pre = "10.48550/arxiv.1102.1523";
    let body = Box::leak(serde_json::to_vec(&data).unwrap().into_boxed_slice());
    let (done, _) = search(&lib, s, query(&[], &[pre]), &[(200, body)]).await;
    let candidate = lib.candidates(s, Default::default()).unwrap().remove(0);
    let result = lib
        .screen(
            s,
            crate::library::search::Decision::Selected,
            &[candidate.candidate_id],
        )
        .await
        .unwrap();
    assert_eq!(done.groups[0].targets[0].status, LookupStatus::Matched);
    let paper = lib.get(pre).unwrap();
    assert_eq!(result.value[0].paper_id, Some(paper.paper_id));
    assert!(paper.bibliography.coverage.is_empty());
    assert_eq!(paper.preprints[0].bibliography.coverage.len(), 1);
}

#[tokio::test]
async fn standalone_preprint_before_formal_discovery_remains_one_candidate() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let draft = "10.48550/arxiv.1102.1523";
    let session = lib.create_session(None).unwrap().session_id;
    let body=br#"{"meta":{"count":1},"results":[{"id":"W2146292423","type":"preprint","doi":"10.48550/arxiv.1102.1523","title":"Initial draft","primary_location":{"id":"arxiv"},"locations":[{"id":"arxiv","doi":"10.48550/arxiv.1102.1523","version":"submittedVersion","source":{"type":"repository"}}],"locations_count":1,"authorships":[]}]}"#;
    let _ = search(&lib, session, query(&[], &[draft]), &[(200, body)]).await;
    let first = lib
        .candidates(session, Default::default())
        .unwrap()
        .remove(0);
    assert_eq!(first.doi.as_deref(), Some(draft));
    let _ = search(&lib, session, query(&[], &[draft]), &[(200, NUMPY)]).await;
    let candidates = lib.candidates(session, Default::default()).unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].doi.as_deref(), Some("10.1109/mcse.2011.37"));
    let selected = lib
        .screen(
            session,
            crate::library::search::Decision::Selected,
            &[first.candidate_id],
        )
        .await
        .unwrap();
    let paper = lib.get(draft).unwrap();
    assert_eq!(selected.value[0].paper_id, Some(paper.paper_id));
    assert_eq!(paper.title, "The NumPy Array");
    assert_eq!(paper.preprints[0].title.as_deref(), Some("Initial draft"));
    assert_eq!(
        lib.search_result(first.latest_result)
            .unwrap()
            .result
            .title
            .as_deref(),
        Some("Initial draft")
    );
}

#[tokio::test(start_paused = true)]
async fn verified_positions_compete_with_a_number_only_paper_after_the_session_is_gone() {
    use crate::library::{completion::Mode, sources::SourceTarget};
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(dir.path());
    let session = lib.create_session(None).unwrap().session_id;
    let mut work: serde_json::Value = serde_json::from_slice(ARTICLE).unwrap();
    for (id, key, doi) in [
        ("S7407053284", "W1", "10.1234/a"),
        ("S7407061930", "W2", "10.1234/b"),
    ] {
        let record = &mut work["results"][0];
        record["id"] = serde_json::json!(key);
        record["doi"] = serde_json::json!(doi);
        record["locations"][0] = serde_json::json!({"id":format!("doi:{doi}"),"doi":doi,"version":"publishedVersion","source":{
            "id":id,"type":"journal","display_name":"ZGD","issn":["2698-6752"]
        }});
        record["primary_location"] = record["locations"][0].clone();
        lib.admit(Publication {
            title: Some("Direct"),
            doi: Some(doi),
            ..Default::default()
        })
        .unwrap();
        search(
            &lib,
            session,
            query(&[key], &[]),
            &[(200, &serde_json::to_vec(&work).unwrap())],
        )
        .await;
    }
    lib.delete_session(session).unwrap();
    let known = lib
        .known_sources(&SourceTarget::Issn("26986752".into()))
        .unwrap();
    assert_eq!(known.len(), 2);
    assert_eq!(known[0].observation.record_id, "W1");
    assert_eq!(known[1].observation.record_id, "W2");
    for (doi, id) in [("10.1234/a", "S7407053284"), ("10.1234/b", "S7407061930")] {
        let paper = lib.get(doi).unwrap();
        assert_eq!(
            paper
                .bibliography
                .source_attribution
                .unwrap()
                .source_id
                .as_deref(),
            Some(id)
        );
    }
    let Admission::Created(other) = lib
        .admit(Publication {
            title: Some("Unresolved"),
            wos: Some("WOS:1"),
            metadata: Metadata {
                publication_type: Some(PublicationType::Journal),
                discovery: Some(&Discovery::default()),
                issns: &["2698-6752"],
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let (client, mut wire) = controlled(dir.path());
    let result = tokio::select! {
        result = lib.execute_completion(other.paper_id,Mode::Complete,&client,Wait::default()) => result.unwrap(),
        _ = wire.recv() => panic!("the shared number is already known"),
    };
    assert_eq!(result.state, State::Partial);
    let book = lib.get("WOS:1").unwrap().bibliography;
    assert!(book.coverage.is_empty());
    let attribution = book.source_attribution.unwrap();
    assert!(attribution.source_id.is_none());
    assert_eq!(attribution.candidate_ids, ["S7407053284", "S7407061930"]);
}

#[tokio::test]
async fn exact_settles_the_committed_paper_even_if_journal_preferences_cannot_be_read() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    lib.admit(Publication {
        title: Some("Prior"),
        doi: Some("10.1234/a"),
        ..Default::default()
    })
    .unwrap();
    std::fs::write(tmp.path().join("config.toml"), "[broken").unwrap();
    let id = Uuid::new_v4();
    let (client, mut wire) = controlled(tmp.path());
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query(&["W1"], &[]), &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200, ARTICLE))).unwrap();
        }
    );
    let reopened = Library::in_app_dir(tmp.path());
    let saved = reopened.search_status(id).unwrap();
    assert_eq!(
        saved.state,
        State::Completed,
        "{:?}",
        saved.execution_problem
    );
    assert!(saved.execution_problem.is_none());
    assert_eq!(
        saved.preference_warning.unwrap().kind,
        crate::ErrorKind::Config
    );
    assert!(done.is_ok());
    assert_eq!(
        reopened.get("10.1234/a").unwrap().bibliography.issns.len(),
        2
    );
}

#[tokio::test]
async fn direct_admission_preserves_the_paper_and_pending_completion_on_preference_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let (found, _) = search(&lib, session, query(&["W1"], &[]), &[(200, ARTICLE)]).await;
    let rows = lib
        .search_results(found.summary.search_id, false, Default::default())
        .unwrap();
    let evidence = lib
        .search_result(rows[0].result_id)
        .unwrap()
        .evidence
        .unwrap();
    std::fs::write(tmp.path().join("config.toml"), "[broken").unwrap();
    let (result, pending) = evidence
        .with_publication(|record| lib.admit_with_completion(record))
        .unwrap();
    assert!(pending.is_some());
    let saved = lib.get("10.1234/a").unwrap();
    let Admission::WithWarnings(receipt) = result else {
        panic!("missing warning")
    };
    assert_eq!(receipt.warnings[0].kind, crate::ErrorKind::Config);
    let Admission::Created(paper) = receipt.value else {
        panic!("missing admission")
    };
    assert_eq!(paper.paper_id, saved.paper_id);
    assert_eq!(saved.title, "Article");
}
