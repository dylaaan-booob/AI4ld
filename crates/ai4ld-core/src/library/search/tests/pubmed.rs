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
    let venue = serde_json::to_value(&b.publication_sources[0]).unwrap();
    assert_eq!(venue["value"]["name"], "Example");
    assert_eq!(
        venue["value"]["issns"],
        serde_json::json!([
            {"value":"1940-6029","role":"electronic"},
            {"value":"1064-3745","role":"linking"}
        ])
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

#[tokio::test]
async fn only_compatible_journals_editions_and_volumes_can_supply_missing_pages() {
    for (name, role, number, volume, compatible) in [
        ("Example", "print", "1064-3745", "8", false),
        ("Other", "electronic", "1940-6029", "8", false),
        ("Example", "electronic", "1940-6029", "27", false),
        ("Example", "electronic", "1940-6029", "8", true),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let crossref = serde_json::json!({"status":"ok","message-type":"work","message":{
            "DOI":"10.1234/example","title":["Testing markers"],"type":"journal-article",
            "container-title":[name],"issn-type":[{"type":role,"value":number}],"volume":volume
        }});
        let query = Query::CrossrefExact {
            doi: vec!["10.1234/example".into()],
        };
        let row = records(&lib, session, query, crossref.to_string().as_bytes()).await;
        lib.screen(session, Decision::Selected, &[row[0].candidate_id.unwrap()])
            .await
            .unwrap();
        let query = Query::PubmedExact {
            pmid: vec!["123".into()],
            doi: vec![],
        };
        records(&lib, session, query, XML.as_bytes()).await;
        let book = lib.get("pmid:123").unwrap().bibliography;
        assert_eq!(book.publication_sources.len(), 2);
        assert_eq!(
            book.publication_sources[1].value.pages.as_deref(),
            Some("12-14")
        );
        assert_eq!(book.pages.is_some(), compatible);
        assert_eq!(book.issue.is_some(), compatible);
        assert_eq!(book.abstract_text.unwrap().value, "Results: A & B");
    }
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

fn keyword(limit: Option<u64>) -> Query {
    Query::PubmedKeyword(Box::new(crate::provider::pubmed::Keyword {
        search: r#""lung cancer"[ti] OR "Neoplasms"[MeSH Terms]"#.into(),
        issn: Some(vec!["19406029".into(), "1064-3745".into()]),
        from: Some("2024-02-28".into()),
        to: Some("2024-02-29".into()),
        limit,
    }))
}

fn history(count: usize, ids: Vec<String>) -> String {
    serde_json::json!({"esearchresult":{"count":count.to_string(),"retstart":"0","retmax":ids.len().to_string(),"idlist":ids,"webenv":"test-history","querykey":"3","errorlist":{"phrasesnotfound":[],"fieldsnotfound":[]}}}).to_string()
}

fn article(id: usize, issn: &str) -> String {
    format!(
        "<PubmedArticle><MedlineCitation><PMID>{id}</PMID><Article><Journal><ISSN>{issn}</ISSN></Journal><ArticleTitle>Article {id}</ArticleTitle></Article></MedlineCitation></PubmedArticle>"
    )
}

#[tokio::test(start_paused = true)]
async fn pubmed_keyword_verifies_history_order_scope_and_raw_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let search = Uuid::new_v4();
    let args = |req: &reqwest::Request| {
        req.url()
            .query_pairs()
            .into_owned()
            .collect::<HashMap<_, _>>()
    };
    let (result, ()) = tokio::join!(
        lib.execute_search(session, search, keyword(Some(4)), &client, Wait::default()),
        async {
            let (req, reply) = tokio::time::timeout(std::time::Duration::from_secs(5), wire.recv())
                .await
                .unwrap()
                .unwrap();
            let params = args(&req);
            assert!(req.url().path().ends_with("/esearch.fcgi"));
            assert_eq!(
                params["term"],
                r#"("lung cancer"[ti] OR "Neoplasms"[MeSH Terms]) AND (1940-6029[ISSN] OR 1064-3745[ISSN]) AND (2024/02/28:2024/02/29[dp])"#
            );
            assert_eq!(params["usehistory"], "y");
            assert_eq!(params["retmax"], "4");
            reply
                .send(Ok(response(
                    200,
                    history(9, (1..=4).map(|n| n.to_string()).collect()).as_bytes(),
                )))
                .unwrap();
            let (req, reply) = wire.recv().await.unwrap();
            let params = args(&req);
            assert!(req.url().path().ends_with("/efetch.fcgi"));
            assert_eq!(params["WebEnv"], "test-history");
            assert_eq!(params["query_key"], "3");
            assert_eq!(params["retstart"], "0");
            assert_eq!(params["retmax"], "4");
            let body = format!(
                "<PubmedArticleSet>{}{}{}{}</PubmedArticleSet>",
                article(4, "1064-3745"),
                article(3, "0028-0836"),
                article(1, "1940-6029"),
                article(8, "1940-6029")
            );
            reply.send(Ok(response(200, body.as_bytes()))).unwrap();
        }
    );
    let done = result.unwrap();
    assert_eq!(done.state, State::Partial);
    assert!(done.limited);
    assert_eq!(
        (done.retrieved, done.valid, done.distinct_candidates),
        (4, 2, 2)
    );
    let detail = lib.search(search).unwrap();
    let g = &detail.groups[0];
    assert_eq!(g.total, Some(9));
    for problem in [
        pages::Problem::MissingPmid,
        pages::Problem::UnexpectedPmid,
        pages::Problem::OutOfScope,
    ] {
        assert!(g.problems.contains(&problem));
    }
    let rows = lib.search_results(search, false, Page::default()).unwrap();
    assert_eq!(rows[0].title.as_deref(), Some("Article 1"));
    assert_eq!(rows[1].problem, Some(pages::Problem::MissingPmid));
    assert_eq!(rows[2].problem, Some(pages::Problem::OutOfScope));
    assert_eq!(rows[3].title.as_deref(), Some("Article 4"));
    assert_eq!(rows[3].index, 3);
}

#[tokio::test(start_paused = true)]
async fn pubmed_keyword_requires_complete_uid_window_and_history_and_distinguishes_warnings() {
    use pages::Problem::*;
    let base = history(1, vec!["123".into()]);
    for (field, value, problem) in [
        ("webenv", serde_json::json!(" "), MissingHistory),
        ("querykey", serde_json::json!("0"), MissingHistory),
        ("retstart", serde_json::json!("1"), InvalidResponse),
        ("count", serde_json::json!("2"), InvalidResponse),
        ("idlist", serde_json::json!(["0"]), UnexpectedPmid),
        (
            "errorlist",
            serde_json::json!({"fieldsnotfound":["NoField"]}),
            EntrezError,
        ),
    ] {
        let mut body: serde_json::Value = serde_json::from_str(&base).unwrap();
        body["esearchresult"][field] = value;
        let (s, rows) = run(keyword(None), &[&body.to_string()]).await;
        assert_eq!(s.summary.first_problem, Some(problem));
        assert!(rows.is_empty() && s.summary.state == State::Failed);
    }
    let mut body: serde_json::Value = serde_json::from_str(&base).unwrap();
    body["esearchresult"]["warninglist"] =
        serde_json::json!({"quotedphrasesnotfound":["lung cancer"]});
    let (s, rows) = run(keyword(None), &[&body.to_string(), XML]).await;
    assert_eq!(s.summary.state, State::Partial);
    assert_eq!(s.summary.first_problem, Some(EntrezWarning));
    assert!(s.groups[0].total.is_none());
    assert_eq!(rows[0].source.record_id, "123");
    let empty = r#"{"esearchresult":{"count":"0","retstart":"0","retmax":"0","idlist":[],"warninglist":{"outputmessages":["No items found."],"phrasesignored":[],"quotedphrasesnotfound":[]}}}"#;
    let (s, _) = run(keyword(None), &[empty]).await;
    assert_eq!(s.summary.state, State::Completed);
    assert_eq!(s.groups[0].total, Some(0));
}

fn identifiers(ids: std::ops::RangeInclusive<usize>) -> Vec<String> {
    ids.map(|i| i.to_string()).collect()
}
fn articles(ids: std::ops::RangeInclusive<usize>) -> String {
    let rows: String = ids.map(|i| article(i, "1940-6029")).collect();
    format!("<PubmedArticleSet>{rows}</PubmedArticleSet>")
}
#[tokio::test(start_paused = true)]
async fn pubmed_keyword_date_partitions_keep_overlap_without_inflating_the_parent() {
    let mut bodies = vec![
        history(10000, identifiers(1..=9999)),
        history(2, identifiers(1..=2)),
        articles(1..=2),
        history(9999, identifiers(2..=10000)),
    ];
    for start in (2..=10000).step_by(100) {
        bodies.push(articles(start..=(start + 99).min(10000)));
    }
    let (s, _) = run(
        keyword(None),
        &bodies.iter().map(String::as_str).collect::<Vec<_>>(),
    )
    .await;
    assert_eq!(s.summary.state, State::Completed);
    assert!(!s.summary.limited);
    assert_eq!(
        (
            s.summary.retrieved,
            s.summary.valid,
            s.summary.distinct_candidates
        ),
        (10001, 10001, 10000)
    );
    assert_eq!(s.groups.len(), 3);
    assert_eq!(s.groups[0].total, Some(10000));
    assert_eq!(s.groups[0].retrieved, 0);
    assert!(
        s.groups[1]
            .filter
            .as_ref()
            .unwrap()
            .contains("2024/02/28:2024/02/28[dp]")
    );
    assert!(
        s.groups[2]
            .filter
            .as_ref()
            .unwrap()
            .contains("2024/02/29:2024/02/29[dp]")
    );
}

#[tokio::test(start_paused = true)]
async fn pubmed_keyword_count_and_sample_drift_keep_verified_earlier_positions() {
    // The first pair has the right cardinality but loses PMID 1.
    for (start, end) in [(2, 10001), (1, 9999)] {
        let mut bodies = vec![
            history(10000, identifiers(1..=9999)),
            history(2, identifiers(start..=start + 1)),
            articles(start..=start + 1),
            history(end - start - 1, identifiers(start + 2..=end)),
        ];
        for _ in (start + 2..=end).step_by(100) {
            bodies.push("<PubmedArticleSet/>".into());
        }
        let (s, rows) = run(
            keyword(None),
            &bodies.iter().map(String::as_str).collect::<Vec<_>>(),
        )
        .await;
        assert_eq!(s.summary.state, State::Partial);
        assert_eq!(s.groups[0].total, None);
        assert!(s.groups[0].problems.contains(&pages::Problem::TotalChanged));
        assert_eq!(rows[0].source.record_id, start.to_string());
        assert_eq!(s.summary.valid, 2);
    }
}

#[tokio::test(start_paused = true)]
async fn pubmed_keyword_single_day_overflow_preserves_preceding_records_and_marks_the_day() {
    let broad = history(10001, identifiers(1..=9999));
    let first = history(1, vec!["1".into()]);
    let second = history(10000, identifiers(2..=10000));
    let (s, rows) = run(
        keyword(None),
        &[
            &broad,
            &first,
            &articles(1..=1),
            &second,
            &articles(2..=101),
            "<PubmedArticleSet><ERROR>expired</ERROR></PubmedArticleSet>",
        ],
    )
    .await;
    assert_eq!(s.summary.state, State::Partial);
    assert!(!s.summary.limited);
    assert_eq!(
        s.groups[2].problems,
        vec![pages::Problem::NativeWindow, pages::Problem::EntrezError]
    );
    assert_eq!(s.groups[2].retrieved, 100);
    assert_eq!(s.summary.retrieved, 101);
    assert_eq!(rows[0].source.record_id, "1");
}

fn many_journals(limit: Option<u64>) -> Query {
    let mut query = keyword(limit);
    let Query::PubmedKeyword(q) = &mut query else {
        unreachable!()
    };
    let mut journals = vec!["1940-6029".to_owned()];
    journals.extend(
        (1..)
            .filter_map(|i| crate::library::normalize_issn(&format!("{i:08}")))
            .take(99),
    );
    journals.push("1064-3745".to_owned());
    q.issn = Some(journals);
    query
}

#[tokio::test(start_paused = true)]
async fn pubmed_keyword_limit_spans_journal_groups_and_pages_including_a_repeat() {
    let (s, _) = run(
        many_journals(Some(102)),
        &[
            &history(101, identifiers(1..=101)),
            &articles(1..=100),
            &articles(101..=101),
            &history(40, vec!["1".into()]),
            &articles(1..=1).replace("1940-6029", "1064-3745"),
        ],
    )
    .await;
    assert_eq!(s.summary.state, State::Completed);
    assert!(s.summary.limited);
    assert_eq!(
        (
            s.summary.retrieved,
            s.summary.valid,
            s.summary.distinct_candidates
        ),
        (102, 102, 101)
    );
    assert_eq!(s.groups[0].total, Some(101));
    assert_eq!(s.groups[1].total, Some(40));
    assert_eq!(s.groups[1].retrieved, 1);
}

#[tokio::test(start_paused = true)]
async fn pubmed_keyword_cancellation_preserves_committed_pages_and_marks_unvisited_groups() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let search = Uuid::new_v4();
    let wait = Wait::default();
    let (result, ()) = tokio::join!(
        lib.execute_search(session, search, many_journals(None), &client, wait.clone()),
        async {
            for body in [history(101, identifiers(1..=101)), articles(1..=100)] {
                let (_, reply) = wire.recv().await.unwrap();
                reply.send(Ok(response(200, body.as_bytes()))).unwrap();
            }
            let (req, _reply) = wire.recv().await.unwrap();
            assert!(
                req.url()
                    .query_pairs()
                    .any(|(k, v)| k == "retstart" && v == "100")
            );
            assert_eq!(lib.search(search).unwrap().summary.valid, 100);
            wait.cancel.cancel();
        }
    );
    assert_eq!(result.unwrap().state, State::Cancelled);
    let s = Library::in_app_dir(tmp.path()).search(search).unwrap();
    assert_eq!((s.summary.retrieved, s.summary.valid), (100, 100));
    assert_eq!(s.groups[1].observed_at, 0);
    assert!(s.groups[1].problems.is_empty());
    assert!(!s.summary.limited);
}

fn elink(name: &str, links: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" ?>
<!DOCTYPE eLinkResult PUBLIC "-//NLM//DTD elink 20101123//EN" "https://eutils.ncbi.nlm.nih.gov/eutils/dtd/20101123/elink.dtd">
<eLinkResult><LinkSet><DbFrom>pubmed</DbFrom><IdList><Id>35361970</Id></IdList><LinkSetDb>
<DbTo>pubmed</DbTo><LinkName>{name}</LinkName>{links}</LinkSetDb></LinkSet></eLinkResult>"#
    )
}

#[tokio::test(start_paused = true)]
async fn pubmed_elink_accepts_empty_only_for_the_requested_seed_and_relation() {
    let references = || Query::PubmedCitation {
        pmid: "pmid:35361970".into(),
        direction: opencitations::Direction::References,
        limit: None,
    };
    let empty = elink("pubmed_pubmed_refs", "");
    for xml in [
        &empty,
        &format!(
            "{}{}",
            empty.split_once("<LinkSetDb>").unwrap().0,
            "</LinkSet></eLinkResult>"
        ),
    ] {
        let (history, _) = run(references(), &[xml]).await;
        assert_eq!(history.summary.state, State::Completed);
        assert_eq!(history.groups[0].total, Some(0));
        assert_eq!(history.summary.relations, 0);
    }
    for invalid in [
        empty.replace("35361970", "9"),
        empty.replace("35361970", "35361970</Id><Id>9"),
        empty.replace("DbFrom>pubmed", "DbFrom>pmc"),
        empty.replace("DbTo>pubmed", "DbTo>pmc"),
        empty.replace("pubmed_pubmed_refs", "pubmed_pubmed_citedin"),
        empty.replace("</LinkSet>", "<ERROR>failed</ERROR></LinkSet>"),
        empty.replace("</LinkSet>", "<Warning>failed</Warning></LinkSet>"),
        empty.replace("</LinkSet>", "</LinkSet><LinkSet/>"),
        empty.replace("LinkSetDb", "LinkSetDbHistory"),
        empty.replace("<Id>35361970</Id>", "<Id>35361970<Id>9</Id></Id>"),
        empty.replace("</LinkSetDb>", "<Id>9</Id></LinkSetDb>"),
    ] {
        let (history, _) = run(references(), &[&invalid]).await;
        assert_eq!(history.summary.state, State::Failed, "{invalid}");
        assert_eq!(history.groups[0].total, None);
        assert_eq!(history.summary.relations, 0);
    }
}

fn links(name: &str, ids: &[usize]) -> String {
    elink(
        name,
        &ids.iter()
            .map(|id| format!("<Link><Id>{id}</Id></Link>"))
            .collect::<String>(),
    )
}

#[tokio::test(start_paused = true)]
async fn pubmed_elink_commits_raw_citations_then_restores_each_efetch_occurrence() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let search = Uuid::new_v4();
    let query = Query::PubmedCitation {
        pmid: "35361970".into(),
        direction: opencitations::Direction::Citations,
        limit: Some(4),
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, search, query, &client, Wait::default()),
        async {
            let (req, tx) = wire.recv().await.unwrap();
            assert_eq!(req.url().path(), "/entrez/eutils/elink.fcgi");
            for pair in [
                ("db", "pubmed"),
                ("dbfrom", "pubmed"),
                ("id", "35361970"),
                ("linkname", "pubmed_pubmed_citedin"),
            ] {
                assert!(
                    req.url()
                        .query_pairs()
                        .any(|(k, v)| (k.as_ref(), v.as_ref()) == pair)
                );
            }
            tx.send(Ok(response(
                200,
                links("pubmed_pubmed_citedin", &[3, 2, 3, 1, 4]).as_bytes(),
            )))
            .unwrap();
            let (req, tx) = tokio::time::timeout(std::time::Duration::from_secs(3), wire.recv())
                .await
                .expect("expected EFetch")
                .unwrap();
            let saved = Library::in_app_dir(tmp.path()).search(search).unwrap();
            assert_eq!(
                (
                    saved.summary.relations,
                    saved.summary.unresolved_relations,
                    saved.summary.valid
                ),
                (4, 4, 0)
            );
            assert_eq!(saved.groups[0].total, Some(5));
            assert!(saved.summary.limited);
            assert_eq!(req.url().path(), "/entrez/eutils/efetch.fcgi");
            assert!(
                req.url()
                    .query_pairs()
                    .any(|(k, v)| k == "id" && v == "3,2,1")
            );
            let body = format!(
                "<PubmedArticleSet>{}{}</PubmedArticleSet>",
                article(1, "0028-0836"),
                article(3, "0028-0836")
            );
            tx.send(Ok(response(200, body.as_bytes()))).unwrap();
        }
    );
    let done = done.unwrap();
    assert_eq!(done.state, State::Partial);
    assert_eq!(
        (
            done.relations,
            done.unresolved_relations,
            done.valid,
            done.distinct_candidates
        ),
        (4, 1, 3, 2)
    );
    let facts = lib.search_relations(search, Page::default()).unwrap();
    assert!(
        facts
            .iter()
            .all(|r| r.basis == "pubmed_pubmed_citedin" && r.direction == "incoming")
    );
    assert_eq!(facts[1].problem, Some(pages::Problem::MissingPmid));
    let rows = lib.search_results(search, false, Page::default()).unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| r.title.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["Article 3", "Article 3", "Article 1"]
    );
    for (i, row) in [0, 2, 3].into_iter().zip(rows) {
        assert_eq!(facts[i].result_id, Some(row.result_id));
    }
    assert!(lib.lookup("pmid:3").unwrap().is_none());
    let other = Uuid::new_v4();
    let related = Query::OpenAlexRelated {
        seed: pages::TargetKey::WorkId("W1".into()),
        limit: None,
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, other, related, &client, Wait::default()),
        async {
            let (req, tx) = wire.recv().await.unwrap();
            assert_eq!(req.url().host_str(), Some("api.openalex.org"));
            tx.send(Ok(response(
                200,
                br#"{"id":"https://openalex.org/W1","related_works":[]}"#,
            )))
            .unwrap();
        }
    );
    assert_eq!(done.unwrap().state, State::Completed);
    assert!(
        lib.search_relations(other, Page::default())
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        lib.search_relations(search, Page::default()).unwrap().len(),
        4
    );
    assert_eq!(lib.candidates(session, Page::default()).unwrap().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn pubmed_elink_similar_skips_self_but_keeps_positions_and_missing_endpoints() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let search = Uuid::new_v4();
    let query = Query::PubmedRelated {
        pmid: "35361970".into(),
        limit: Some(2),
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, search, query, &client, Wait::default()),
        async {
            let (req, tx) = wire.recv().await.unwrap();
            assert!(
                req.url()
                    .query_pairs()
                    .any(|(k, v)| k == "linkname" && v == "pubmed_pubmed")
            );
            let at = tokio::time::Instant::now();
            let body = elink(
                "pubmed_pubmed",
                "<Link><Id>35361970</Id></Link><Link/><Link><Id>123</Id></Link><Link><Id>9</Id></Link>",
            );
            tx.send(Ok(response(200, body.as_bytes()))).unwrap();
            let (req, tx) = wire.recv().await.unwrap();
            assert!(at.elapsed() >= std::time::Duration::from_millis(333));
            assert!(
                req.url()
                    .query_pairs()
                    .any(|(k, v)| k == "id" && v == "123")
            );
            tx.send(Ok(response(200, XML.as_bytes()))).unwrap();
        }
    );
    let done = done.unwrap();
    assert_eq!(done.kind, "related");
    assert_eq!(
        (
            done.retrieved,
            done.included,
            done.relations,
            done.unresolved_relations,
            done.valid
        ),
        (3, Some(2), 2, 1, 1)
    );
    let facts = lib.search_relations(search, Page::default()).unwrap();
    assert_eq!(facts[0].problem, Some(pages::Problem::MissingEndpoint));
    assert_eq!((facts[0].index, facts[1].index), (1, 2));
    assert_eq!(facts[1].direction, "similar");
    let row = lib
        .search_results(search, false, Page::default())
        .unwrap()
        .remove(0);
    assert_eq!(row.relation.unwrap().index, 2);
    lib.screen(session, Decision::Selected, &[row.candidate_id.unwrap()])
        .await
        .unwrap();
    assert!(lib.lookup("pmid:35361970").unwrap().is_none());
    assert!(
        lib.get("pmid:123")
            .unwrap()
            .bibliography
            .coverage
            .iter()
            .all(|c| c.source.record_id == "123")
    );
}

#[tokio::test(start_paused = true)]
async fn pubmed_elink_marks_native_window_even_with_a_smaller_explicit_limit() {
    let similar = Query::PubmedRelated {
        pmid: "35361970".into(),
        limit: Some(1),
    };
    let references = Query::PubmedCitation {
        pmid: "35361970".into(),
        direction: opencitations::Direction::References,
        limit: Some(1),
    };
    let mut ranked = vec![35361970];
    ranked.extend(1..500);
    for (query, body, received) in [
        (similar, links("pubmed_pubmed", &ranked), 499),
        (
            references,
            links("pubmed_pubmed_refs", &(1..=5000).collect::<Vec<_>>()),
            5000,
        ),
    ] {
        let (history, rows) = run(query, &[&body, &articles(1..=1)]).await;
        assert_eq!(history.groups[0].total, None);
        assert_eq!(
            history.groups[0].problems,
            [pages::Problem::PossiblyTruncated]
        );
        assert!(history.summary.limited);
        assert_eq!(
            (history.summary.retrieved, history.summary.included),
            (received, Some(1))
        );
        assert_eq!(rows[0].source.record_id, "1");
    }
}

#[tokio::test(start_paused = true)]
async fn pubmed_elink_cancellation_preserves_facts_and_the_first_verified_batch() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let search = Uuid::new_v4();
    let wait = Wait::default();
    let query = Query::PubmedCitation {
        pmid: "35361970".into(),
        direction: opencitations::Direction::References,
        limit: Some(201),
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, search, query, &client, wait.clone()),
        async {
            for body in [
                links("pubmed_pubmed_refs", &(1..=210).collect::<Vec<_>>()),
                articles(1..=100),
            ] {
                let (_, tx) = wire.recv().await.unwrap();
                tx.send(Ok(response(200, body.as_bytes()))).unwrap();
            }
            let (_, _pending) = wire.recv().await.unwrap();
            let before = lib.search(search).unwrap().summary;
            assert_eq!(
                (before.retrieved, before.relations, before.valid),
                (210, 201, 100)
            );
            wait.cancel.cancel();
        }
    );
    let done = done.unwrap();
    assert_eq!(done.state, State::Cancelled);
    assert_eq!(
        (done.relations, done.unresolved_relations, done.valid),
        (201, 101, 100)
    );
    let facts = lib
        .search_relations(
            search,
            Page {
                offset: 99,
                limit: 102,
            },
        )
        .unwrap();
    assert_eq!(facts[0].direction, "outgoing");
    assert!(facts[0].result_id.is_some());
    assert_eq!(
        facts[1].problem,
        Some(pages::Problem::Transport(
            crate::provider::Failure::Cancelled
        ))
    );
    assert_eq!(
        facts.last().unwrap().problem,
        Some(pages::Problem::UnresolvedWork)
    );
}

#[tokio::test(start_paused = true)]
async fn pubmed_doi_needs_to_rule_out_other_claimants_after_efetch() {
    let ids = r#"{"esearchresult":{"count":"2","retstart":"0","idlist":["123","456"]}}"#;
    let summary = r#"{"result":{"uids":["123","456"],
        "123":{"uid":"123","pubtype":["Journal Article"],"articleids":[{"idtype":"doi","value":"10.1234/example"}]},
        "456":{"uid":"456","articleids":[{"idtype":"doi","value":"10.1234/example"}]}}}"#;
    let xml = r#"<PubmedArticleSet><PubmedArticle><MedlineCitation><PMID>456</PMID><Article>
        <ArticleTitle>Another record</ArticleTitle><ELocationID EIdType="doi">10.1234/example</ELocationID>
    </Article></MedlineCitation></PubmedArticle></PubmedArticleSet>"#;
    let (history, rows) = run(doi(), &[ids, summary, xml]).await;
    assert_eq!(history.groups[0].targets[0].status, LookupStatus::Failed);
    assert!(rows.is_empty());
    let preprint = xml.replace("</Article>", "<PublicationTypeList><PublicationType>Preprint</PublicationType></PublicationTypeList></Article>");
    let (history, rows) = run(doi(), &[ids, summary, &preprint]).await;
    assert_eq!(history.groups[0].targets[0].status, LookupStatus::Matched);
    assert_eq!(rows[0].source.record_id, "123");
}
