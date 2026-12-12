use super::*;
use crate::library::{EventDate, LinkKind, LookupStatus, LookupTarget};

const KEY: &str = "pmlr-v300-hirose26a";
const URL: &str = "https://proceedings.mlr.press/v300/hirose26a.html";
const TITLE: &str =
    "Mixture Proportion Estimation and Weakly-supervised Kernel Test for Conditional Independence";
// Structure of https://proceedings.mlr.press/v300/hirose26a.html, with a synthetic abstract.
const ARTICLE: &str = r#"<html><head>
<meta name="citation_publisher" content="PMLR"/><meta name="citation_title" content=" Mixture Proportion Estimation and Weakly-supervised Kernel Test for Conditional Independence "/>
<meta name="citation_abstract_html_url" content="https://proceedings.mlr.press/v300/hirose26a.html"/>
<meta name="citation_pdf_url" content="https://raw.githubusercontent.com/mlresearch/v300/main/assets/hirose26a/hirose26a.pdf">
<meta name="citation_firstpage" content="694"><meta name="citation_lastpage" content="702">
<meta name="citation_author" content="Yushi Hirose"><meta name="citation_author" content="Akito Narahara"><meta name="citation_author" content="Takafumi Kanamori">
<meta name="citation_publication_date" content="2026/08/30">
<meta name="citation_conference_title" content="International Conference on Artificial Intelligence and Statistics"/>
<meta property="og:url" content="https://proceedings.mlr.press/v300/hirose26a.html"/>
</head><body>
<div id="abstract" class="abstract">Testing &amp; estimation</div>
<code class="citecode" id="bibtex">@InProceedings{pmlr-v300-hirose26a,
  title = { Mixture Proportion Estimation and Weakly-supervised Kernel Test for Conditional Independence },
  author = {Hirose, Yushi and Narahara, Akito and Kanamori, Takafumi},
  booktitle = {Proceedings of The 29th International Conference on Artificial Intelligence and Statistics},
  pages = {694--702},
  year = {2026},
  volume = {300},
  month = {02--05 May},
  publisher = {PMLR},
  pdf = {https://raw.githubusercontent.com/mlresearch/v300/main/assets/hirose26a/hirose26a.pdf},
  url = {https://proceedings.mlr.press/v300/hirose26a.html}
}</code></body></html>"#;

#[tokio::test]
async fn exact_key_and_url_reach_one_doi_free_publisher_record() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let search = Uuid::new_v4();
    let input = vec![URL.to_owned(), KEY.to_owned()];
    let query = Query::PmlrExact {
        article: input.clone(),
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, search, query, &client, Wait::default()),
        async {
            let (request, reply) = wire.recv().await.unwrap();
            assert_eq!(request.url().as_str(), URL);
            reply.send(Ok(response(200, ARTICLE.as_bytes()))).unwrap();
        }
    );
    let summary = done.unwrap();
    assert_eq!(summary.state, State::Completed);
    assert_eq!((summary.valid, summary.confirmed), (1, 1));
    let history = lib.search(search).unwrap();
    assert!(matches!(history.query, Query::PmlrExact {article} if article == input));
    assert_eq!(history.groups.len(), 1);
    assert_eq!(
        history.groups[0].targets[0].key,
        pages::TargetKey::Pmlr(KEY.into())
    );
    assert_eq!(history.groups[0].targets[0].status, LookupStatus::Matched);
    let id = lib.candidates(session, Page::default()).unwrap()[0].candidate_id;
    let receipt = lib
        .screen(session, Decision::Selected, &[id])
        .await
        .unwrap();
    let paper = Library::in_app_dir(tmp.path()).get(KEY).unwrap();
    assert_eq!(receipt.value[0].paper_id, Some(paper.paper_id));
    assert_eq!(paper.direct_identifiers, [Identifier::Pmlr(KEY.into())]);
    assert_eq!(paper.title, TITLE);
    assert_eq!(
        paper.timeline().publication_date,
        Some(EventDate::Day(2026, 8, 30))
    );
    let bib = &paper.bibliography;
    assert_eq!(bib.pages.as_ref().unwrap().value, "694-702");
    assert_eq!(bib.volume.as_ref().unwrap().value, "300");
    assert_eq!(
        bib.authors.as_ref().unwrap().value,
        ["Yushi Hirose", "Akito Narahara", "Takafumi Kanamori"]
    );
    assert_eq!(
        bib.abstract_text.as_ref().unwrap().value,
        "Testing & estimation"
    );
    let links = &bib.discovery[0].value.locations;
    assert_eq!(links[0].url, URL);
    assert_eq!(links[1].kind, LinkKind::Pdf);
    assert!(
        links
            .iter()
            .all(|l| l.target.as_ref() == Some(&paper.primary_identity))
    );
    assert_eq!(
        bib.coverage[0].lookup.target,
        LookupTarget::Direct(Identifier::Pmlr(KEY.into()))
    );
    assert!(receipt.value[0].completion_id.is_none());
}

async fn exact(lib: &Library, session: Uuid, body: &str) -> Search {
    let app = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(app.path());
    let search = Uuid::new_v4();
    let query = Query::PmlrExact {
        article: vec![KEY.into()],
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, search, query, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            let r = response(200, body.as_bytes());
            reply.send(Ok(r)).unwrap();
        }
    );
    done.unwrap();
    lib.search(search).unwrap()
}

#[tokio::test]
async fn publisher_must_confirm_the_same_article_across_html_and_bibtex() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    for (from, to) in [
        ("pmlr-v300-hirose26a", "pmlr-v300-another"),
        ("{300}", "{301}"),
        ("{PMLR}", "{Other}"),
        ("content=\"PMLR\"", "content=\"Another\""),
        (
            "{https://proceedings.mlr.press/v300/hirose26a.html}",
            "{https://proceedings.mlr.press/v300/wrong.html}",
        ),
        (
            "property=\"og:url\" content=\"https://proceedings.mlr.press/v300",
            "property=\"og:url\" content=\"https://proceedings.mlr.press/v301",
        ),
        ("{ Mixture", "{ Different"),
        ("Hirose, Yushi", "Hirose, Another"),
        ("The 29th International Conference", "The 29th Symposium"),
        (
            "</head>",
            "<meta name=\"citation_doi\" content=\"10.1234/a\"></head>",
        ),
        ("<code", "<!--code"),
    ] {
        let body = ARTICLE
            .replace(from, to)
            .replace("year =", "doi = {10.1234/b}, year =");
        let history = exact(&lib, session, &body).await;
        assert_eq!(history.summary.state, State::Failed, "{from}");
        assert_eq!(history.groups[0].targets[0].status, LookupStatus::Failed);
    }
    assert!(lib.candidates(session, Page::default()).unwrap().is_empty());
}

#[tokio::test]
async fn exact_keeps_authoritative_doi_and_omits_an_unrelated_pdf() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let body = ARTICLE
        .replace(
            "</head>",
            r#"<meta name="citation_doi" content="10.1234/ABC"></head>"#,
        )
        .replace("year =", "doi = {10.1234/abc}, year =")
        .replace("hirose26a.pdf", "wrong.pdf");
    let history = exact(&lib, session, &body).await;
    assert_eq!(history.summary.state, State::Completed);
    let id = lib.candidates(session, Page::default()).unwrap()[0].candidate_id;
    let report = lib
        .screen(session, Decision::Selected, &[id])
        .await
        .unwrap();
    let paper = lib.get(KEY).unwrap();
    assert_eq!(paper, lib.get("10.1234/abc").unwrap());
    assert_eq!(paper.bibliography.discovery[0].value.locations.len(), 1);
    assert!(
        paper
            .bibliography
            .doi_spellings
            .contains(&"10.1234/ABC".into())
    );
    assert_eq!(
        report.value[0].delivery,
        Some(crate::library::completion::Delivery::Blocked)
    );
    assert_eq!(lib.candidate(id).unwrap().decision, Decision::Selected);
    assert_eq!(
        lib.completion_history(paper.paper_id, Page::default())
            .unwrap()
            .len(),
        1
    );
}

fn seed(lib: &Library) -> Uuid {
    use crate::library::{Observation, Publication};
    lib.admit(Publication {
        source: Some(&Observation {
            provider: "pmlr".into(),
            record_id: KEY.into(),
            observed_at: 1,
        }),
        title: Some(TITLE),
        ..Default::default()
    })
    .unwrap();
    lib.get(KEY).unwrap().paper_id
}

#[tokio::test]
async fn late_publisher_search_does_not_supplement_a_replacement_uuid() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let old = seed(&lib);
    let (client, mut wire) = controlled(tmp.path());
    let query = Query::PmlrExact {
        article: vec![URL.into()],
    };
    let (done, new) = tokio::join!(
        lib.execute_search(session, Uuid::new_v4(), query, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            lib.delete(old, lib.delete_preview(old).unwrap().revision)
                .unwrap();
            let new = seed(&lib);
            reply.send(Ok(response(200, ARTICLE.as_bytes()))).unwrap();
            new
        }
    );
    let summary = done.unwrap();
    assert_ne!(new, old);
    assert_eq!(summary.matched_papers, 0);
    let row = lib
        .search_results(summary.search_id, false, Page::default())
        .unwrap()
        .remove(0);
    assert!(row.conflict.is_some());
    let paper = lib.get(KEY).unwrap();
    assert_eq!(paper.paper_id, new);
    assert!(paper.bibliography.coverage.is_empty());
    assert!(paper.bibliography.abstract_text.is_none());
}

#[tokio::test(start_paused = true)]
async fn complete_retries_failed_native_targets_and_refresh_only_probes_its_article() {
    use crate::library::completion::{Mode, Refresh};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let id = seed(&lib);
    let (client, mut wire) = controlled(tmp.path());
    for (status, body) in [
        (404, "missing"),
        (200, "<html>error</html>"),
        (200, ARTICLE),
    ] {
        let (done, ()) = tokio::join!(
            lib.execute_completion(id, Mode::Complete, &client, Wait::default()),
            async {
                let (request, reply) = wire.recv().await.unwrap();
                assert_eq!(request.url().as_str(), URL);
                reply.send(Ok(response(status, body.as_bytes()))).unwrap();
            }
        );
        let completion = done.unwrap();
        assert_eq!(completion.attempts.len(), 1);
        assert_eq!(
            completion.attempts[0].target.key,
            LookupTarget::Direct(Identifier::Pmlr(KEY.into()))
        );
        assert_eq!(
            completion.state,
            if body == ARTICLE {
                State::Completed
            } else {
                State::Failed
            }
        );
        assert_eq!(
            lib.get(KEY).unwrap().bibliography.coverage.len(),
            usize::from(body == ARTICLE)
        );
    }
    let no_gaps = lib
        .execute_completion(id, Mode::Complete, &client, Wait::default())
        .await
        .unwrap();
    assert!(no_gaps.attempts.is_empty());
    let refresh = Mode::Refresh(Refresh {
        pmlr: vec![URL.into()],
        ..Default::default()
    });
    let (done, ()) = tokio::join!(
        lib.execute_completion(id, refresh, &client, Wait::default()),
        async {
            let (request, reply) = wire.recv().await.unwrap();
            assert_eq!(request.url().as_str(), URL);
            lib.delete(id, lib.delete_preview(id).unwrap().revision)
                .unwrap();
            assert_ne!(seed(&lib), id);
            reply.send(Ok(response(200, ARTICLE.as_bytes()))).unwrap();
        }
    );
    assert!(matches!(
        done.unwrap().attempts[0].problem,
        Some(crate::library::completion::Problem::TargetLost)
    ));
    assert!(lib.get(URL).unwrap().bibliography.coverage.is_empty());
}

// Same selected conference location and separate top DOI as OpenAlex W7152366616.
const CLUE_WITH_PMLR: &str = r#"{"meta":{"count":1},"results":[{
"id":"W1","title":"Mixture proportion estimation and weakly supervised kernel test for conditional independence","type":"conference-paper","doi":"10.48550/arxiv.2604.07191",
"authorships":[{"author":{"display_name":"Yushi Hirose"}},{"author":{"display_name":"Akito Narahara"}},{"author":{"display_name":"Takafumi Kanamori"}}],
"primary_location":{"id":"pmh:oai:proceedings.mlr.press:v300/hirose26a"},"locations_count":2,
"locations":[{"id":"pmh:oai:proceedings.mlr.press:v300/hirose26a","version":"publishedVersion","source":{"id":"S4306419146","type":"conference","display_name":"International Conference on Artificial Intelligence and Statistics"},"landing_page_url":"https://proceedings.mlr.press/v300/hirose26a.html"},
{"id":"pmh:oai:arXiv.org:2604.07191","doi":"10.48550/arxiv.2604.07191","version":"submittedVersion","source":{"type":"repository"}}]
}]}"#;

#[tokio::test(start_paused = true)]
async fn verification_reuses_the_publisher_uuid_and_preserves_search_and_note() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let rows = records(&lib, session, work_query(), CLUE_WITH_PMLR.as_bytes()).await;
    let id = rows[0].candidate_id.unwrap();
    assert_eq!(
        lib.candidate(id).unwrap().match_status,
        MatchStatus::CluesOnly
    );
    let (client, mut wire) = controlled(tmp.path());
    let (done, paper) = tokio::join!(
        lib.verify_candidate(session, id, &client, Wait::default()),
        async {
            let (request, reply) = wire.recv().await.unwrap();
            assert_eq!(request.url().as_str(), URL);
            // Another Select can finish while verification waits on the network.
            let other = lib.create_session(None).unwrap().session_id;
            exact(&lib, other, ARTICLE).await;
            let other_id = lib.candidates(other, Page::default()).unwrap()[0].candidate_id;
            let selected = lib
                .screen(other, Decision::Selected, &[other_id])
                .await
                .unwrap();
            let paper = selected.value[0].paper_id.unwrap();
            lib.save_note(paper, &lib.read_note(paper).unwrap(), "kept")
                .unwrap();
            reply.send(Ok(response(200, ARTICLE.as_bytes()))).unwrap();
            paper
        }
    );
    assert_eq!(done.unwrap(), None);
    let selected = lib
        .screen(session, Decision::Selected, &[id])
        .await
        .unwrap();
    assert_eq!(selected.value[0].paper_id, Some(paper));
    assert!(lib.lookup("10.48550/arxiv.2604.07191").unwrap().is_none());
    assert_eq!(lib.read_note(paper).unwrap().markdown, "kept");
    assert_eq!(
        lib.search_history(session, Page::default()).unwrap().len(),
        1
    );
    assert_eq!(
        lib.search_result(rows[0].result_id)
            .unwrap()
            .evidence
            .unwrap()
            .source
            .provider,
        "openalex"
    );
    assert_eq!(lib.candidate_evidence(id).unwrap().source.record_id, KEY);
    lib.verify_candidate(session, id, &client, Wait::default())
        .await
        .unwrap();
    assert!(wire.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn a_conflicting_conference_clue_keeps_the_original_decision() {
    for (from, to) in [
        ("v300/hirose26a\"", "v300/other26a\""),
        (" for conditional independence", ""),
        ("Yushi Hirose", "Yushi Other"),
        ("International Conference", "Unrelated Conference"),
        ("publishedVersion", "submittedVersion"),
        ("\"type\":\"conference\"", "\"type\":\"repository\""),
        ("\"id\":\"S4306419146\"", "\"id\":\"S4306419146\""),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let clue = CLUE_WITH_PMLR.replace(from, to);
        let row = records(&lib, session, work_query(), clue.as_bytes())
            .await
            .remove(0);
        let id = row.candidate_id.unwrap();
        lib.screen(session, Decision::Excluded, &[id])
            .await
            .unwrap();
        let (client, mut wire) = controlled(tmp.path());
        let verify = lib.verify_candidate(session, id, &client, Wait::default());
        tokio::select! {
            result=verify=>{result.unwrap();},
            _=async{
                while let Some((request,reply))=wire.recv().await{
                    let body=if request.url().as_str()==URL && from!=to {ARTICLE.as_bytes()}else{b"<html>unexpected</html>"};
                    reply.send(Ok(response(200,body))).unwrap();
                }
            }=>panic!()
        }
        let selected = lib
            .screen(session, Decision::Selected, &[id])
            .await
            .unwrap();
        assert!(selected.value[0].paper_id.is_none(), "{from}");
        assert_eq!(lib.candidate(id).unwrap().decision, Decision::Excluded);
        assert!(lib.list().unwrap().is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn mixed_exact_separates_wrong_article_from_absence_and_preserves_committed_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let (client, mut wire) = controlled(tmp.path());
    let search = Uuid::new_v4();
    let query = Query::PmlrExact {
        article: vec![
            "pmlr-v300-another".into(),
            KEY.into(),
            URL.into(),
            "pmlr-v1-missing".into(),
        ],
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, search, query, &client, Wait::default()),
        async {
            for path in ["/v300/another.html", "/v300/hirose26a.html"] {
                let (req, reply) = wire.recv().await.unwrap();
                assert_eq!(req.url().path(), path);
                reply.send(Ok(response(200, ARTICLE.as_bytes()))).unwrap();
            }
            let (req, reply) = wire.recv().await.unwrap();
            assert_eq!(req.url().path(), "/v1/missing.html");
            let progress = lib.search(search).unwrap();
            assert_eq!(progress.groups.len(), 2);
            assert_eq!(progress.summary.retrieved, 2);
            reply.send(Ok(response(404, b"Page not found"))).unwrap();
        }
    );
    let summary = done.unwrap();
    assert_eq!(summary.state, State::Partial);
    assert_eq!((summary.retrieved, summary.valid), (2, 1));
    let groups = lib.search(search).unwrap().groups;
    assert_eq!(
        groups
            .iter()
            .map(|g| g.targets[0].status)
            .collect::<Vec<_>>(),
        [
            LookupStatus::Failed,
            LookupStatus::Matched,
            LookupStatus::Failed
        ]
    );
    assert!(groups.iter().all(|g| g.total.is_none()));
    let rows = lib.search_results(search, false, Page::default()).unwrap();
    assert!(rows[0].candidate_id.is_none());
    assert_eq!(rows[1].title.as_deref(), Some(TITLE));
}

#[tokio::test(start_paused = true)]
async fn deleting_the_session_while_verifying_prevents_a_late_publisher_write() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let rows = records(&lib, session, work_query(), CLUE_WITH_PMLR.as_bytes()).await;
    let id = rows[0].candidate_id.unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let (result, ()) = tokio::join!(
        lib.verify_candidate(session, id, &client, Wait::default()),
        async {
            let (request, reply) = wire.recv().await.unwrap();
            assert_eq!(request.url().as_str(), URL);
            lib.delete_session(session).unwrap();
            reply.send(Ok(response(200, ARTICLE.as_bytes()))).unwrap();
        }
    );
    assert_eq!(result.unwrap_err().kind, ErrorKind::SearchSessionNotFound);
    assert!(lib.candidate(id).is_err());
    assert!(lib.list().unwrap().is_empty());
}
