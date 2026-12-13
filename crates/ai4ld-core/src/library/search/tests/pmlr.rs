use super::*;
use crate::library::{EventDate, LinkKind, LookupStatus, LookupTarget};

const KEY: &str = "pmlr-v300-hirose26a";
const URL: &str = "https://proceedings.mlr.press/v300/hirose26a.html";
const TITLE: &str =
    "Mixture Proportion Estimation and Weakly-supervised Kernel Test for Conditional Independence";
// Structure of https://proceedings.mlr.press/v300/hirose26a.html, with a synthetic abstract.
const ARTICLE: &str = include_str!("../../../provider/samples/article.html");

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
    let pdf = bib.discovery[0].pdf_discovery().unwrap();
    assert_eq!(pdf.target, paper.primary_identity);
    assert_eq!(pdf.source.provider, "pmlr");
    assert_eq!(pdf.source.record_id, KEY);
    assert!(pdf.source.observed_at > 0);
    assert_eq!(pdf.locations, *links);
    assert_eq!(
        pdf.locations[1].version.as_deref(),
        Some("publishedVersion")
    );
    assert_eq!(pdf.coverage, crate::library::PdfCoverage::Found);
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
    let bib_only = ARTICLE.replace("year =", "doi = {10.1234/b}, year =");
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
        let body = bib_only.replace(from, to);
        assert_ne!(body, bib_only, "{from}");
        let history = exact(&lib, session, &body).await;
        assert_eq!(history.summary.state, State::Failed, "{from}");
        assert_eq!(history.groups[0].targets[0].status, LookupStatus::Failed);
    }
    assert!(lib.candidates(session, Page::default()).unwrap().is_empty());
    let control = exact(&lib, session, &bib_only).await;
    assert_eq!(control.summary.state, State::Completed);
    let rows = lib
        .search_results(control.summary.search_id, false, Page::default())
        .unwrap();
    assert_eq!(rows[0].doi.as_deref(), Some("10.1234/b"));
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
            let (native, reply) = wire.recv().await.unwrap();
            assert_eq!(native.url().host_str(), Some("export.arxiv.org"));
            reply
                .send(Ok(response(200, crate::provider::arxiv::EMPTY)))
                .unwrap();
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
    lib.delete_session(session).unwrap();
    let reopened = Library::in_app_dir(tmp.path());
    let saved = reopened.get(KEY).unwrap();
    let counts = reopened.source_counts().unwrap();
    assert_eq!(counts.len(), 1);
    assert_eq!(counts[0].source, "S4306419146");
    assert_eq!(counts[0].count, 1);
    assert_eq!(
        reopened.list_by_source("S4306419146").unwrap()[0].paper_id,
        paper
    );
    assert!(reopened.list_by_source("arxiv").unwrap().is_empty());
    let scopes = reopened.source_scopes(&saved).unwrap();
    assert_eq!(scopes.len(), 1);
    assert_eq!(scopes[0].source, "S4306419146");
    assert_eq!(saved.direct_identifiers, [Identifier::Pmlr(KEY.into())]);
    let b = saved.bibliography;
    assert_eq!(b.publication_sources.len(), 2);
    let article = &b.publication_sources[0];
    assert_eq!(article.source.as_ref().unwrap().provider, "pmlr");
    assert_eq!(article.source.as_ref().unwrap().record_id, KEY);
    assert!(article.value.source_id.is_none());
    let position = &b.publication_sources[1];
    let source = position.source.as_ref().unwrap();
    assert_eq!(source.provider, "openalex");
    assert_eq!(source.record_id, "W1");
    assert_eq!(position.value.source_id.as_deref(), Some("S4306419146"));
    let location = position.value.location.as_ref().unwrap();
    assert_eq!(location.index, Some(0));
    assert_eq!(location.landing_page_url.as_deref(), Some(URL));
    assert_eq!(position.value.version.as_deref(), Some("publishedVersion"));
    assert_eq!(
        b.source_id.as_ref().unwrap().source.as_ref().unwrap(),
        source
    );
    assert!(b.doi_spellings.is_empty());
    assert_eq!(b.volume.unwrap().value, "300");
    assert_eq!(b.pages.unwrap().value, "694-702");
    assert!(matches!(
        &selected.value[0].conference,
        Some(ConferenceOutcome::Unresolved {
            reason: "arxiv_unavailable",
            ..
        })
    ));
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

const VOLUME: &str = include_str!("../../../provider/samples/volume.html");

fn atom(version: u8, title: &str, claim: &str) -> String {
    include_str!("../../../provider/samples/hirose.xml")
        .replace("2604.07191v1", &format!("2604.07191v{version}"))
        .replace(TITLE, title)
        .replace(CLAIM, claim)
}

const CLAIM: &str = "<ax:comment>AISTATS 2026</ax:comment>";

async fn draft(lib: &Library, session: Uuid, body: &str) -> Uuid {
    let query = Query::ArxivExact {
        id: vec!["2604.07191".into()],
    };
    records(lib, session, query, body.as_bytes()).await[0]
        .candidate_id
        .unwrap()
}

async fn formal(lib: &Library, session: Uuid) -> Uuid {
    let search = exact(lib, session, ARTICLE).await;
    lib.search_results(search.summary.search_id, false, Page::default())
        .unwrap()[0]
        .candidate_id
        .unwrap()
}

async fn check_volume(lib: &Library, session: Uuid, id: Uuid, body: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let (result, ()) = tokio::join!(
        lib.verify_candidate(session, id, &client, Wait::default()),
        async {
            let (req, reply) = tokio::time::timeout(std::time::Duration::from_secs(5), wire.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(req.url().as_str(), "https://proceedings.mlr.press/v300/");
            reply.send(Ok(response(200, body.as_bytes()))).unwrap();
        }
    );
    result.unwrap();
}

#[tokio::test(start_paused = true)]
async fn verify_volume_promotes_or_supplements_an_existing_paper_in_another_session() {
    for published_first in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let a = lib.create_session(None).unwrap().session_id;
        let native = atom(1, TITLE, CLAIM);
        let first = if published_first {
            formal(&lib, a).await
        } else {
            draft(&lib, a, &native).await
        };
        let id = lib
            .screen(a, Decision::Selected, &[first])
            .await
            .unwrap()
            .value[0]
            .paper_id
            .unwrap();
        lib.save_note(id, &lib.read_note(id).unwrap(), "retained")
            .unwrap();
        if !published_first {
            draft(&lib, a, &atom(2, "Retitled", "")).await;
        }
        lib.delete_session(a).unwrap();
        let b = lib.create_session(None).unwrap().session_id;
        let second = if published_first {
            draft(&lib, b, &native).await
        } else {
            formal(&lib, b).await
        };
        check_volume(&lib, b, second, VOLUME).await;
        let report = lib.screen(b, Decision::Selected, &[second]).await.unwrap();
        assert_eq!(report.value[0].paper_id, Some(id));
        let paper = Library::in_app_dir(tmp.path()).get(KEY).unwrap();
        assert_eq!(paper, lib.get("2604.07191").unwrap());
        assert_eq!(paper.title, TITLE);
        assert_eq!(paper.primary_identity, Identifier::Pmlr(KEY.into()));
        assert_eq!(
            paper.timeline().publication_date,
            Some(EventDate::Day(2026, 8, 30))
        );
        assert_eq!(
            paper.timeline().first_public,
            Some(EventDate::Day(2026, 4, 8))
        );
        assert_eq!(paper.bibliography.discovery[0].value.locations[0].url, URL);
        assert_eq!(
            paper
                .bibliography
                .conference_match
                .as_ref()
                .unwrap()
                .revision,
            "v1"
        );
        assert_eq!(
            paper.preprints[0].title.as_deref(),
            Some(if published_first { TITLE } else { "Retitled" })
        );
        assert_eq!(lib.read_note(id).unwrap().markdown, "retained");
        assert_eq!(lib.search_history(b, Page::default()).unwrap().len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn same_session_exact_pair_is_admitted_atomically_and_screened_once() {
    for published_first in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let a = draft(&lib, session, &atom(1, TITLE, CLAIM)).await;
        let b = formal(&lib, session).await;
        let order = if published_first { [b, a] } else { [a, b] };
        check_volume(&lib, session, order[0], VOLUME).await;
        assert!(lib.list().unwrap().is_empty());
        let report = lib
            .screen(session, Decision::Selected, &order)
            .await
            .unwrap();
        assert_eq!(lib.list().unwrap().len(), 1);
        assert_eq!(report.value.len(), 1);
        assert_eq!(report.value[0].requested_ids, order);
        assert_eq!(lib.get(KEY).unwrap(), lib.get("2604.07191").unwrap());
        assert_eq!(
            lib.candidate(b).unwrap().candidate_id,
            lib.candidate(a).unwrap().candidate_id
        );
        assert_eq!(lib.decision_history(b).unwrap().len(), 1);
        assert_eq!(
            lib.search_history(session, Page::default()).unwrap().len(),
            2
        );
    }
}

#[tokio::test(start_paused = true)]
async fn unproven_relationship_warns_but_does_not_block_independent_explicit_admission() {
    let second = VOLUME
        .split_once("<div")
        .unwrap()
        .1
        .split_once("</body>")
        .unwrap()
        .0;
    for body in [
        VOLUME.replace("</html>", ""),
        VOLUME.replace("</div>", ""),
        VOLUME.replace("v300/\"></head>", "v301/\"></head>"),
        VOLUME.replace("May 2026", "May 2025"),
        VOLUME.replace("Conference", "Symposium"),
        VOLUME.replace(
            "</body>",
            &format!("<div{}</body>", second.replace("hirose26a", "other")),
        ),
        VOLUME.replace("for Conditional Independence", ""),
        VOLUME.replace(
            "Yushi Hirose,&nbsp;Akito Narahara",
            "Akito Narahara,&nbsp;Yushi Hirose",
        ),
        VOLUME.replace("hirose26a", "other"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let native = draft(&lib, session, &atom(1, TITLE, CLAIM)).await;
        let id = formal(&lib, session).await;
        check_volume(&lib, session, id, &body).await;
        let result = lib
            .screen(session, Decision::Selected, &[id, native])
            .await
            .unwrap();
        assert_eq!(result.value.len(), 2);
        let report = serde_json::to_value(&result.value[0]).unwrap();
        assert_eq!(report["conference"]["status"], "unresolved", "{body}");
        assert_eq!(report["conference"]["uuid_conflict_possible"], true);
        assert!(report["conference"]["reason"].is_string());
        assert_ne!(
            lib.get(KEY).unwrap().paper_id,
            lib.get("2604.07191").unwrap().paper_id
        );
        check_volume(&lib, session, id, VOLUME).await;
        let conflict = lib
            .screen(session, Decision::Selected, &[id])
            .await
            .unwrap();
        assert!(
            matches!(&conflict.value[0].outcome,Outcome::Conflict(c) if c.reason==crate::library::ConflictReason::MultipleOwners)
        );
        assert_eq!(lib.list().unwrap().len(), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn openalex_clue_triggers_native_verification_on_the_shared_arxiv_schedule() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let rows = records(&lib, session, work_query(), CLUE_WITH_PMLR.as_bytes()).await;
    let id = rows[0].candidate_id.unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let query = Query::ArxivExact {
        id: vec!["1706.03762".into()],
    };
    let (prior, started) = tokio::join!(
        lib.execute_search(session, Uuid::new_v4(), query, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply
                .send(Ok(response(200, crate::provider::arxiv::EMPTY)))
                .unwrap();
            tokio::time::Instant::now()
        }
    );
    prior.unwrap();
    let (done, ()) = tokio::join!(
        lib.verify_candidate(session, id, &client, Wait::default()),
        async {
            for (url, body) in [
                (URL, ARTICLE.to_owned()),
                (
                    "https://export.arxiv.org/api/query?id_list=2604.07191",
                    atom(1, TITLE, CLAIM),
                ),
                ("https://proceedings.mlr.press/v300/", VOLUME.to_owned()),
            ] {
                let (req, reply) =
                    tokio::time::timeout(std::time::Duration::from_secs(6), wire.recv())
                        .await
                        .unwrap()
                        .unwrap();
                assert_eq!(req.url().as_str(), url);
                if req.url().host_str() == Some("export.arxiv.org") {
                    assert!(started.elapsed() >= std::time::Duration::from_secs(3));
                }
                reply.send(Ok(response(200, body.as_bytes()))).unwrap();
            }
        }
    );
    assert_eq!(done.unwrap(), None);
    let report = lib
        .screen(session, Decision::Selected, &[id])
        .await
        .unwrap();
    let paper = lib.get(KEY).unwrap();
    assert_eq!(report.value[0].paper_id, Some(paper.paper_id));
    assert_eq!(paper, lib.get("2604.07191").unwrap());
    assert_eq!(paper.primary_identity, Identifier::Pmlr(KEY.into()));
    assert_eq!(
        lib.search_history(session, Page::default()).unwrap().len(),
        2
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
}

#[tokio::test(start_paused = true)]
async fn competing_and_late_arxiv_statements_cannot_redirect_or_partly_alias_a_paper() {
    for contrary in [
        "<ax:journal_ref>ICML 2026</ax:journal_ref>",
        "<ax:doi>10.1234/other</ax:doi>",
    ] {
        for late in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let lib = Library::in_app_dir(tmp.path());
            let session = lib.create_session(None).unwrap().session_id;
            let preprint = draft(&lib, session, &atom(1, TITLE, CLAIM)).await;
            let id = lib
                .screen(session, Decision::Selected, &[preprint])
                .await
                .unwrap()
                .value[0]
                .paper_id
                .unwrap();
            lib.save_note(id, &lib.read_note(id).unwrap(), "unchanged")
                .unwrap();
            let article = formal(&lib, session).await;
            check_volume(&lib, session, article, VOLUME).await;
            if late {
                lib.screen(session, Decision::Selected, &[article])
                    .await
                    .unwrap();
                assert_eq!(lib.get(KEY).unwrap().paper_id, id);
            }
            let original = lib.get("2604.07191").unwrap();
            draft(&lib, session, &atom(2, "Retitled", contrary)).await;
            if late {
                assert_eq!(lib.get(KEY).unwrap(), original, "{contrary}");
            } else {
                let result = lib
                    .screen(session, Decision::Selected, &[article])
                    .await
                    .unwrap();
                assert!(
                    matches!(&result.value[0].outcome, Outcome::Conflict(_)),
                    "{contrary}"
                );
                assert!(lib.lookup(KEY).unwrap().is_none());
                assert_eq!(lib.candidate(article).unwrap().decision, Decision::Pending);
            }
            assert!(lib.lookup("10.1234/other").unwrap().is_none());
            assert_eq!(lib.read_note(id).unwrap().markdown, "unchanged");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn competing_conference_targets_do_not_depend_on_arrival_order() {
    for other_draft in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let a = draft(&lib, session, &atom(1, TITLE, CLAIM)).await;
        let b = formal(&lib, session).await;
        if other_draft {
            records(
                &lib,
                session,
                Query::ArxivExact {
                    id: vec!["2604.07192".into()],
                },
                atom(1, TITLE, CLAIM)
                    .replace("2604.07191", "2604.07192")
                    .as_bytes(),
            )
            .await;
        } else {
            records(
                &lib,
                session,
                Query::PmlrExact {
                    article: vec!["pmlr-v301-other".into()],
                },
                ARTICLE
                    .replace("hirose26a", "other")
                    .replace("300", "301")
                    .as_bytes(),
            )
            .await;
        }
        for id in [a, b] {
            let (client, mut wire) = controlled(tmp.path());
            let check = lib.verify_candidate(session, id, &client, Wait::default());
            tokio::select! {
                r=check=>r.unwrap(),
                _=async{while let Some((_,reply))=wire.recv().await{reply.send(Ok(response(200,VOLUME.as_bytes()))).unwrap();}}=>panic!()
            };
            let selected = lib
                .screen(session, Decision::Selected, &[id])
                .await
                .unwrap();
            assert!(matches!(&selected.value[0].outcome, Outcome::Conflict(_)));
            assert!(lib.list().unwrap().is_empty());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn local_pair_requires_a_declaration_on_the_matching_revision_before_requesting_a_volume() {
    for bad in [
        "",
        "<ax:comment>AISTATS 2025</ax:comment>",
        "<ax:journal_ref>ICML 2026</ax:journal_ref>",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        draft(&lib, session, &atom(1, TITLE, bad)).await;
        draft(&lib, session, &atom(2, "Updated title", CLAIM)).await;
        let id = formal(&lib, session).await;
        let (client, mut wire) = controlled(tmp.path());
        tokio::select! {
            result=lib.verify_candidate(session,id,&client,Wait::default())=>result.unwrap(),
            _=wire.recv()=>panic!("spliced or mismatched declaration {bad}")
        };
        let selected = lib
            .screen(session, Decision::Selected, &[id])
            .await
            .unwrap();
        assert!(matches!(
            selected.value[0].conference,
            Some(ConferenceOutcome::Unresolved {
                reason: "insufficient_evidence",
                ..
            })
        ));
        assert!(lib.get(KEY).unwrap().preprints.is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn volume_wait_is_withdrawn_on_session_deletion_and_never_retargets_a_replacement_uuid() {
    for deleted in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let first = draft(&lib, session, &atom(1, TITLE, CLAIM)).await;
        let id = lib
            .screen(session, Decision::Selected, &[first])
            .await
            .unwrap()
            .value[0]
            .paper_id
            .unwrap();
        let article = formal(&lib, session).await;
        let (client, mut wire) = controlled(tmp.path());
        let (done, ()) = tokio::join!(
            lib.verify_candidate(session, article, &client, Wait::default()),
            async {
                let (req, mut reply) = wire.recv().await.unwrap();
                assert_eq!(req.url().path(), "/v300/");
                if deleted {
                    lib.delete_session(session).unwrap();
                    tokio::time::timeout(std::time::Duration::from_secs(2), reply.closed())
                        .await
                        .unwrap();
                } else {
                    lib.delete(id, lib.delete_preview(id).unwrap().revision)
                        .unwrap();
                    let other = lib.create_session(None).unwrap().session_id;
                    let key = draft(&lib, other, &atom(1, TITLE, CLAIM)).await;
                    lib.screen(other, Decision::Selected, &[key]).await.unwrap();
                    reply.send(Ok(response(200, VOLUME.as_bytes()))).unwrap();
                }
            }
        );
        if deleted {
            assert_eq!(done.unwrap_err().kind, ErrorKind::SearchSessionNotFound);
            assert!(lib.candidate(article).is_err());
        } else {
            done.unwrap();
            let result = lib
                .screen(session, Decision::Selected, &[article])
                .await
                .unwrap();
            assert!(
                matches!(&result.value[0].outcome,Outcome::Conflict(c) if c.reason==crate::library::ConflictReason::TargetMismatch)
            );
            assert_ne!(lib.get("2604.07191").unwrap().paper_id, id);
        }
        assert!(lib.lookup(KEY).unwrap().is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn confirmed_arxiv_relationship_allows_a_matching_doi_free_conference_to_gain_its_pmlr_key() {
    use crate::library::{Metadata, Publication, PublicationType};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    lib.admit(Publication {
        title: Some(TITLE),
        authors: &["Yushi Hirose", "Akito Narahara", "Takafumi Kanamori"],
        metadata: Metadata {
            publication_type: Some(PublicationType::Conference),
            source_name: Some("International Conference on Artificial Intelligence and Statistics"),
            ..Default::default()
        },
        wos: Some("WOS:101"),
        has_preprints: &["arxiv:2604.07191"],
        ..Default::default()
    })
    .unwrap();
    let session = lib.create_session(None).unwrap().session_id;
    draft(&lib, session, &atom(1, TITLE, CLAIM)).await;
    let owner = lib.get("2604.07191").unwrap().paper_id;
    let id = formal(&lib, session).await;
    check_volume(&lib, session, id, VOLUME).await;
    let selected = lib
        .screen(session, Decision::Selected, &[id])
        .await
        .unwrap();
    assert_eq!(
        selected.value[0].paper_id,
        Some(owner),
        "{:?}",
        selected.value
    );
    assert_eq!(lib.get(KEY).unwrap(), lib.get("WOS:101").unwrap());
}

#[tokio::test(start_paused = true)]
async fn article_arxiv_link_requires_its_own_atom_statement() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let html=ARTICLE.replace("</body>",r#"<div id="extras"><ul><li><a href="https://arxiv.org/abs/2604.07191">arXiv</a></li></ul></div></body>"#);
    exact(&lib, session, &html).await;
    let id = lib.candidates(session, Page::default()).unwrap()[0].candidate_id;
    let (client, mut wire) = controlled(tmp.path());
    let (done, ()) = tokio::join!(
        lib.verify_candidate(session, id, &client, Wait::default()),
        async {
            let (req, reply) = tokio::time::timeout(std::time::Duration::from_secs(2), wire.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(req.url().query(), Some("id_list=2604.07191"));
            reply
                .send(Ok(response(200, atom(1, TITLE, "").as_bytes())))
                .unwrap();
        }
    );
    done.unwrap();
    assert!(wire.try_recv().is_err());
    let result = lib
        .screen(session, Decision::Selected, &[id])
        .await
        .unwrap();
    assert!(matches!(
        &result.value[0].conference,
        Some(ConferenceOutcome::Unresolved {
            reason: "insufficient_evidence",
            ..
        })
    ));
    assert!(lib.get(KEY).unwrap().preprints.is_empty());
}
