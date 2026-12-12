use super::*;
use crate::library::{EventDate, LookupStatus, PublicationType};
const XML: &str = include_str!("../../../provider/samples/pubmed.xml");

#[tokio::test]
async fn pubmed_efetch_keeps_article_identity_separate_from_references() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let search = Uuid::new_v4();
    let query = Query::PubmedExact {
        pmid: vec!["123".into(), "https://pubmed.ncbi.nlm.nih.gov/123/".into()],
        doi: vec![],
    };
    let (result, ()) = tokio::join!(
        lib.execute_search(session, search, query, &client, Wait::default()),
        async {
            let (req, tx) = wire.recv().await.unwrap();
            assert_eq!(req.url().path(), "/entrez/eutils/efetch.fcgi");
            assert!(
                req.url()
                    .query_pairs()
                    .any(|(k, v)| k == "id" && v == "123")
            );
            tx.send(Ok(response(200, XML.as_bytes()))).unwrap();
        }
    );
    let done = result.unwrap();
    assert_eq!(done.state, State::Completed);
    assert_eq!((done.valid, done.confirmed), (1, 1));
    let history = lib.search(search).unwrap();
    assert_eq!(
        history.groups[0].targets[0].key,
        pages::TargetKey::Pmid("123".into())
    );
    assert_eq!(history.groups[0].targets[0].status, LookupStatus::Matched);
    let candidate = lib.candidates(session, Page::default()).unwrap()[0].candidate_id;
    lib.screen(session, Decision::Selected, &[candidate])
        .await
        .unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let paper = lib.get("pmid:123").unwrap();
    assert_eq!(paper.title, "Testing markers");
    assert_eq!(lib.get("PMC567").unwrap().paper_id, paper.paper_id);
    assert_eq!(lib.get("10.1234/example").unwrap().paper_id, paper.paper_id);
    assert!(lib.lookup("10.1234/ref").unwrap().is_none());
    assert!(lib.lookup("pmid:345").unwrap().is_none());
    assert_eq!(
        paper.timeline().publication_date,
        Some(EventDate::Month(2023, 3))
    );
    assert_eq!(
        paper.timeline().first_public,
        Some(EventDate::Day(2023, 1, 10))
    );
    let b = &paper.bibliography;
    assert_eq!(
        b.publication_type.as_ref().unwrap().value,
        PublicationType::Journal
    );
    assert_eq!(b.authors.as_ref().unwrap().value, ["Lucy Stone", "Team"]);
    assert_eq!(b.abstract_text.as_ref().unwrap().value, "Results: A & B");
    assert_eq!(b.subjects[0].value, "Software");
    assert_eq!(b.keywords[0].value, "Method");
    assert_eq!(b.discovery[0].value.mesh[0].qualifiers[0].name, "chemistry");
    assert_eq!(
        b.discovery[0].value.references[0].pmid.as_deref(),
        Some("345")
    );
    assert_eq!(
        b.discovery[0].value.references[0].doi.as_deref(),
        Some("10.1234/ref")
    );
    assert_eq!(
        b.coverage
            .iter()
            .map(|c| c.lookup.purpose.as_str())
            .collect::<Vec<_>>(),
        ["efetch", "summary"]
    );
}

async fn run(query: Query, bodies: &[&str]) -> (Search, Vec<crate::library::Evidence>) {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let search = Uuid::new_v4();
    let (result, ()) = tokio::join!(
        lib.execute_search(session, search, query, &client, Wait::default()),
        async {
            for body in bodies {
                let (_, tx) = tokio::time::timeout(std::time::Duration::from_secs(5), wire.recv())
                    .await
                    .expect("expected Entrez request")
                    .unwrap();
                tx.send(Ok(response(200, body.as_bytes()))).unwrap();
            }
        }
    );
    result.unwrap();
    let rows = lib
        .search_results(search, false, Page::default())
        .unwrap()
        .into_iter()
        .filter_map(|r| lib.search_result(r.result_id).unwrap().evidence)
        .collect();
    (lib.search(search).unwrap(), rows)
}

#[tokio::test(start_paused = true)]
async fn pubmed_batch_restores_requested_order_rejects_unexpected_duplicate_missing_and_contradictory_articles()
 {
    use LookupStatus::*;
    let article = |id: &str| {
        format!(
            "<PubmedArticle><MedlineCitation><PMID>{id}</PMID><Article><ArticleTitle>Record {id}</ArticleTitle></Article></MedlineCitation></PubmedArticle>"
        )
    };
    let records = ["3", "9", "1", "2", "2"].map(article).join("");
    let body = format!(
        "<PubmedArticleSet>{records}<PubmedArticle><MedlineCitation><PMID>4</PMID><Article/></MedlineCitation><PubmedData><ArticleIdList><ArticleId IdType=\"pubmed\">5</ArticleId></ArticleIdList></PubmedData></PubmedArticle></PubmedArticleSet>"
    );
    let query = || Query::PubmedExact {
        pmid: ["1", "2", "3", "4", "5"].map(String::from).to_vec(),
        doi: vec![],
    };
    let (history, rows) = run(query(), &[&body]).await;
    assert_eq!(history.summary.state, State::Partial);
    assert_eq!((history.summary.valid, history.summary.retrieved), (2, 6));
    assert_eq!(
        rows.iter()
            .map(|e| e.source.record_id.as_str())
            .collect::<Vec<_>>(),
        ["1", "3"]
    );
    assert_eq!(
        history.groups[0]
            .targets
            .iter()
            .map(|t| t.status)
            .collect::<Vec<_>>(),
        [Matched, Failed, Matched, Failed, Failed]
    );
    for data in ["<ERROR>error</ERROR>", "<Warning>warning</Warning>", ""] {
        let body = format!("<PubmedArticleSet>{data}</PubmedArticleSet>");
        let (history, _) = run(query(), &[&body]).await;
        assert_eq!(history.summary.state, State::Failed);
        assert_eq!(history.groups[0].empty_coverage().count(), 0);
    }
}

const IDS: &str = r#"{"esearchresult":{"count":"1","retstart":"0","idlist":["123"]}}"#;
const SUMMARY: &str = r#"{"result":{"uids":["123"],"123":{"uid":"123","pubtype":["Journal Article"],"title":"Testing markers","articleids":[{"idtype":"pubmed","value":"123"},{"idtype":"doi","value":"10.1234/Example"}]}}}"#;
const EMPTY: &str = r#"{"esearchresult":{"count":"0","retstart":"0","idlist":[]}}"#;
fn doi() -> Query {
    Query::PubmedExact {
        pmid: vec![],
        doi: vec!["doi:10.1234/EXAMPLE".into()],
    }
}
#[tokio::test(start_paused = true)]
async fn pubmed_doi_matches_only_a_unique_formal_summary_and_efetch_resolves_missing_article_doi() {
    let query = Query::PubmedExact {
        pmid: vec![],
        doi: [
            "10.1234/Example",
            "10.1234/example",
            "10.1234/empty",
            "10.1234/lost",
        ]
        .map(str::to_owned)
        .to_vec(),
    };
    let (history,rows)=run(query,&[IDS,SUMMARY,EMPTY,r#"{"esearchresult":{"count":"0","idlist":[],"retstart":"0","warninglist":{"phrasesignored":["Bad"]}}}"#]).await;
    assert_eq!(history.summary.state, State::Partial);
    assert_eq!(
        history
            .groups
            .iter()
            .map(|g| g.targets[0].status)
            .collect::<Vec<_>>(),
        [
            LookupStatus::Matched,
            LookupStatus::Empty,
            LookupStatus::Failed
        ]
    );
    assert_eq!(
        history.groups[1]
            .empty_coverage()
            .next()
            .unwrap()
            .lookup
            .purpose,
        "confirm_doi"
    );
    assert_eq!(
        rows[0]
            .lookups
            .iter()
            .map(|l| l.purpose.as_str())
            .collect::<Vec<_>>(),
        ["summary", "confirm_doi"]
    );
    let missing = SUMMARY.replace(r#",{"idtype":"doi","value":"10.1234/Example"}"#, "");
    let (history, rows) = run(doi(), &[IDS, &missing, XML]).await;
    assert_eq!(history.summary.state, State::Completed);
    assert_eq!(rows[0].abstract_text.as_deref(), Some("Results: A & B"));
    assert_eq!(rows[0].lookups.len(), 3);
    for (ids,summary) in [
        (IDS,SUMMARY.replace("Journal Article","Preprint")),
        (IDS,SUMMARY.replace("10.1234/Example","10.1234/ref")),
        (IDS,SUMMARY.replace("123","456")),
        (IDS,r#"{"result":{"uids":["123"],"123":{"uid":"123","error":"not found"}}}"#.into()),
        (r#"{"esearchresult":{"count":"2","idlist":["123","456"],"retstart":"0"}}"#,r#"{"result":{"uids":["456","123"],"123":{"uid":"123","pubtype":["Journal Article"],"articleids":[{"idtype":"doi","value":"10.1234/Example"}]},"456":{"uid":"456","pubtype":["Journal Article"],"articleids":[{"idtype":"doi","value":"10.1234/Example"}]}}}"#.into()),
    ] {
        let (history,rows)=run(doi(),&[ids,&summary]).await;
        assert!(rows.is_empty());
        assert_eq!(history.groups[0].targets[0].status,LookupStatus::Failed);
    }
}

#[tokio::test(start_paused = true)]
async fn pubmed_contested_direct_alias_cannot_be_assigned_to_the_first_pmid() {
    let article = |id: &str| {
        format!(
            r#"<PubmedArticle><MedlineCitation><PMID>{id}</PMID><Article><ArticleTitle>Title</ArticleTitle><ELocationID EIdType="doi">10.1234/both</ELocationID></Article></MedlineCitation></PubmedArticle>"#
        )
    };
    let body = format!(
        "<PubmedArticleSet>{}{}</PubmedArticleSet>",
        article("1"),
        article("2")
    );
    let query = Query::PubmedExact {
        pmid: vec!["1".into(), "2".into()],
        doi: vec![],
    };
    let (history, rows) = run(query, &[&body]).await;
    assert_eq!(history.summary.state, State::Failed);
    assert_eq!(history.summary.confirmed, 0);
    assert!(rows.is_empty());
}
