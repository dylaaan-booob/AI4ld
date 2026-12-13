use super::*;
use crate::library::completion::{Mode, tests::probe};

const ARTICLE: &[u8] = br#"<PubmedArticleSet><PubmedArticle><MedlineCitation>
<PMID>123</PMID><Article><ArticleTitle>Published</ArticleTitle>
<Journal><Title>Journal</Title><JournalIssue><PubDate><Year>2024</Year></PubDate></JournalIssue></Journal>
</Article></MedlineCitation></PubmedArticle></PubmedArticleSet>"#;

#[tokio::test(start_paused = true)]
async fn formal_pmid_promotes_the_draft_and_covers_the_article_efetch_and_summary() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let row = core(
        json!({"source":"PPR","id":"PPR1","title":"Draft","versionNumber":1,
        "firstPublicationDate":"2021-01-02", "pmid":"77","pmcid":"PMC8",
        "commentCorrectionList":{"commentCorrection":[
            {"type":"Preprint of","source":"MED","id":"123"},
            {"type":"Erratum in","source":"MED","id":"234"}]}}),
    );
    search(&lib, s, &["PPR:PPR1"], &[row]).await;
    let id = select(&lib, s).await;
    lib.save_note(id, &lib.read_note(id).unwrap(), "Original note")
        .unwrap();
    assert!(lib.lookup("pmid:123").unwrap().is_none());
    let mut history = lib.completion_history(id, Page::default()).unwrap();
    assert_eq!(history.len(), 1);
    let (done, urls) = probe(&lib, id, history.pop().unwrap().mode, &[(200, ARTICLE)]).await;
    assert_eq!(done.api_state, Some(State::Completed));
    assert_eq!(done.state, State::Partial, "{done:?}");
    let web = done.web.unwrap();
    assert_eq!(
        web.target.address.as_deref(),
        Some("https://pubmed.ncbi.nlm.nih.gov/123/")
    );
    assert!(matches!(
        web.problem,
        Some(crate::library::completion::web::Failure::HostUnavailable)
    ));
    assert_eq!(urls[0].path(), "/entrez/eutils/efetch.fcgi");
    assert!(urls[0].query_pairs().any(|(k, v)| k == "id" && v == "123"));
    let article = lib.get("pmid:123").unwrap();
    assert_eq!(article.paper_id, id);
    assert_eq!(lib.read_note(id).unwrap().markdown, "Original note");
    assert_eq!(article.title, "Published");
    assert_eq!(
        article.timeline().publication_date,
        Some(EventDate::Year(2024))
    );
    assert_eq!(
        article.timeline().first_public,
        Some(EventDate::Day(2021, 1, 2))
    );
    assert_eq!(article.preprints[0].title.as_deref(), Some("Draft"));
    let attempt = &done.attempts[0];
    assert_eq!(
        attempt.target.version,
        Identifier::EuropePmc("PPR:PPR1".into())
    );
    assert_eq!(attempt.target.purpose, "efetch");
    assert_eq!(attempt.satisfied[0].purpose, "summary");
    assert_eq!(attempt.satisfied[0].version, article.primary_identity);
    assert!(
        probe(&lib, id, Mode::Complete, &[])
            .await
            .0
            .attempts
            .is_empty()
    );
    assert_eq!(lib.search_history(s, Page::default()).unwrap().len(), 1);
}

const DRAFT: &[u8] = br#"<PubmedArticleSet><PubmedArticle><MedlineCitation>
<PMID>55</PMID><Article><ArticleTitle>Draft</ArticleTitle>
<PublicationTypeList><PublicationType>Preprint</PublicationType></PublicationTypeList>
</Article></MedlineCitation></PubmedArticle></PubmedArticleSet>"#;

#[tokio::test(start_paused = true)]
async fn formal_preprint_in_adds_a_draft_with_its_own_pmid_coverage() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let formal = String::from_utf8_lossy(ARTICLE).replace(
        "</MedlineCitation>",
        r#"<CommentsCorrectionsList>
        <CommentsCorrections RefType="PreprintIn"><PMID>55</PMID></CommentsCorrections>
        <CommentsCorrections RefType="CommentIn"><PMID>77</PMID></CommentsCorrections>
        </CommentsCorrectionsList></MedlineCitation>"#,
    );
    records(
        &lib,
        s,
        Query::PubmedExact {
            pmid: vec!["123".into()],
            doi: vec![],
        },
        formal.as_bytes(),
    )
    .await;
    let id = select(&lib, s).await;
    let (done, urls) = probe(&lib, id, Mode::Complete, &[(200, DRAFT)]).await;
    assert_eq!(done.state, State::Completed, "{done:?}");
    assert!(urls[0].query_pairs().any(|(k, v)| k == "id" && v == "55"));
    let article = lib.get("pmid:55").unwrap();
    assert_eq!(article.paper_id, id);
    assert_eq!(article.title, "Published");
    assert_eq!(article.preprints[0].title.as_deref(), Some("Draft"));
    assert_eq!(article.preprints[0].bibliography.coverage.len(), 2);
    let attempt = &done.attempts[0];
    assert_eq!(attempt.target.version, Identifier::Pmid("123".into()));
    assert_eq!(attempt.satisfied[0].version, Identifier::Pmid("55".into()));
    assert!(
        probe(&lib, id, Mode::Complete, &[])
            .await
            .0
            .attempts
            .is_empty()
    );
}

fn refresh_pmc() -> Mode {
    use crate::library::completion::{EuropePmcRefresh, Refresh};
    Mode::Refresh(Refresh {
        europe: Box::new(EuropePmcRefresh {
            europe_pmc: vec!["PMC:PMC456".into()],
            ..Default::default()
        }),
        ..Default::default()
    })
}

const EMPTY: &[u8] = br#"{"hitCount":0,"resultList":{"result":[]}}"#;
const PMC: &[u8] = br#"{"hitCount":1,"resultList":{"result":[{"source":"PMC","id":"PMC456","pmcid":"PMC456","title":"Article","journalTitle":"Journal"}]}}"#;

#[tokio::test(start_paused = true)]
async fn a_new_pmcid_declaration_reuses_only_confirmed_empty_then_refresh_promotes() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let plain = core(json!({"source":"PPR","id":"PPR1","title":"Draft",
        "pmid":"123","pmcid":"PMC456",
        "commentCorrectionList":{"commentCorrection":[
            {"type":"Preprint of","source":"PMC","id":"PMC456","note":"Link created based on a title-first author match"},
            {"type":"Comment on","source":"MED","id":"123"}]}}));
    search(&lib, s, &["PPR:PPR1"], &[plain]).await;
    let id = select(&lib, s).await;
    let initial = lib.completion_history(id, Page::default()).unwrap();
    assert_eq!(initial.len(), 1);
    assert!(initial[0].current.is_none());
    assert_eq!(
        initial[0].delivery,
        crate::library::completion::Delivery::Blocked
    );
    let row = draft(
        "PPR1",
        json!([{"type":"Preprint of","source":"PMC","id":"PMC456"}]),
    );
    for _ in 0..2 {
        search(&lib, s, &["PPR:PPR1"], std::slice::from_ref(&row)).await;
    }
    let mut history = lib.completion_history(id, Page::default()).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].completion_id, initial[0].completion_id);
    let (failed, urls) = probe(
        &lib,
        id,
        history.pop().unwrap().mode,
        &[(200, br#"{"hitCount":0}"#)],
    )
    .await;
    assert_eq!(failed.state, State::Failed);
    assert!(
        urls[0]
            .query_pairs()
            .any(|(key, val)| key == "query" && val == "(SRC:PMC AND EXT_ID:PMC456)")
    );
    let (retry, _) = probe(&lib, id, Mode::Complete, &[(200, EMPTY)]).await;
    assert_eq!(retry.attempts[0].status, LookupStatus::Empty);
    assert!(lib.lookup("PMC456").unwrap().is_none());
    assert!(
        probe(&lib, id, Mode::Complete, &[])
            .await
            .0
            .attempts
            .is_empty()
    );
    let (done, _) = probe(&lib, id, refresh_pmc(), &[(200, PMC)]).await;
    assert_eq!(done.state, State::Completed, "{done:?}");
    let article = lib.get("PMC456").unwrap();
    assert_eq!(article.paper_id, id);
    assert_eq!(article.title, "Article");
    assert_eq!(
        article.bibliography.coverage[0].lookup.status,
        LookupStatus::Matched
    );
    assert_eq!(
        article.bibliography.coverage[0].lookup.target,
        LookupTarget::Direct(Identifier::EuropePmc("PMC:PMC456".into()))
    );
    assert!(
        probe(&lib, id, Mode::Complete, &[])
            .await
            .0
            .attempts
            .is_empty()
    );
}

#[tokio::test(start_paused = true)]
async fn one_confirmed_empty_core_covers_both_drafts_declaring_the_same_pmcid() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let pair = ["PPR1", "PPR2"].map(|key| {
        draft(
            key,
            json!([{"type":"Preprint of","source":"PMC","id":"PMC456"}]),
        )
    });
    search(&lib, s, &["PPR:PPR1", "PPR:PPR2"], &pair).await;
    let id = select(&lib, s).await;
    let (done, _) = probe(&lib, id, Mode::Complete, &[(200, EMPTY)]).await;
    assert_eq!(done.state, State::Completed);
    let p = lib.get("PPR:PPR2").unwrap();
    assert_eq!(p.preprints.len(), 2);
    assert!(
        p.preprints.iter().all(|d| d
            .bibliography
            .coverage
            .iter()
            .any(|c| c.lookup.status == LookupStatus::Empty
                && c.lookup.target
                    == LookupTarget::Direct(Identifier::EuropePmc("PMC:PMC456".into()))))
    );
    assert!(
        probe(&lib, id, Mode::Complete, &[])
            .await
            .0
            .attempts
            .is_empty()
    );
}

fn refresh_pmid(id: &str) -> Mode {
    Mode::Refresh(crate::library::completion::Refresh {
        pubmed_pmid: vec![id.into()].into(),
        ..Default::default()
    })
}

#[tokio::test(start_paused = true)]
async fn disputed_article_roles_owners_and_competing_dois_never_write_partial_aliases() {
    use crate::library::{Admission, ConflictReason, Publication, completion::Problem};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let row = draft(
        "PPR1",
        json!([{"type":"Preprint of","source":"MED","id":"123","doi":"10.1234/example"}]),
    );
    search(&lib, s, &["PPR:PPR1"], &[row]).await;
    let id = select(&lib, s).await;
    let before = lib.get("PPR:PPR1").unwrap();
    let xml = String::from_utf8_lossy(E_FETCH);
    let mixed = String::from_utf8_lossy(ARTICLE).replace("</PubmedArticleSet>","<PubmedArticle><MedlineCitation><PMID>999</PMID><Article/></MedlineCitation></PubmedArticle></PubmedArticleSet>");
    let wrong_role = String::from_utf8_lossy(DRAFT).replace(">55<", ">123<");
    let conflicting_doi = xml.replace("10.1234/", "10.5678/");
    let unknown_role = "<PubmedArticleSet><PubmedArticle><MedlineCitation><PMID>123</PMID><Article><ArticleTitle>Untyped</ArticleTitle></Article></MedlineCitation></PubmedArticle></PubmedArticleSet>";
    for (body, expected) in [
        (
            wrong_role.as_bytes(),
            Some(ConflictReason::IncompatibleVersion),
        ),
        (
            unknown_role.as_bytes(),
            Some(ConflictReason::IncompatibleVersion),
        ),
        (
            conflicting_doi.as_bytes(),
            Some(ConflictReason::CompetingPublication),
        ),
        (DRAFT, None),
        (mixed.as_bytes(), None),
    ] {
        let (done, _) = probe(&lib, id, refresh_pmid("123"), &[(200, body)]).await;
        assert_ne!(done.state, State::Completed, "{done:?}");
        if let Some(reason) = expected {
            assert!(
                matches!(&done.attempts[0].problem,Some(Problem::Conflict(c)) if c.reason == reason),
                "{done:?}"
            );
        }
        assert_eq!(lib.get("PPR:PPR1").unwrap(), before);
        assert!(lib.lookup("pmid:123").unwrap().is_none());
    }
    let Admission::Created(other) = lib
        .admit(Publication {
            pmcid: Some("PMC999"),
            title: Some("Other"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let claimed = String::from_utf8_lossy(ARTICLE).replace("</PubmedArticle>",r#"<PubmedData><ArticleIdList><ArticleId IdType="pmc">PMC999</ArticleId><ArticleId IdType="doi">10.1234/example</ArticleId></ArticleIdList></PubmedData></PubmedArticle>"#);
    let (done, _) = probe(&lib, id, refresh_pmid("123"), &[(200, claimed.as_bytes())]).await;
    assert!(
        matches!(&done.attempts[0].problem,Some(Problem::Conflict(c)) if c.reason == ConflictReason::MultipleOwners),
        "{done:?}"
    );
    assert_eq!(lib.get("PPR:PPR1").unwrap(), before);
    assert_eq!(lib.get("PMC999").unwrap(), other);
    assert!(lib.lookup("pmid:123").unwrap().is_none());
    assert!(lib.lookup("10.1234/example").unwrap().is_none());
}

#[tokio::test(start_paused = true)]
async fn cancelled_preprint_of_can_retry_but_a_late_article_cannot_promote_a_replacement() {
    use crate::library::completion::Problem;
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let xml = String::from_utf8_lossy(DRAFT).replace("</MedlineCitation>",
        r#"<CommentsCorrectionsList><CommentsCorrections RefType="PreprintOf"><PMID>123</PMID></CommentsCorrections></CommentsCorrectionsList></MedlineCitation>"#);
    records(
        &lib,
        s,
        Query::PubmedExact {
            pmid: vec!["55".into()],
            doi: vec![],
        },
        xml.as_bytes(),
    )
    .await;
    let id = select(&lib, s).await;
    let (client, mut wire) = controlled(tmp.path());
    let wait = Wait::default();
    let (cancelled, ()) = tokio::join!(
        lib.execute_completion(id, Mode::Complete, &client, wait.clone()),
        async {
            let (req, _reply) = wire.recv().await.unwrap();
            assert!(
                req.url()
                    .query_pairs()
                    .any(|(k, v)| k == "id" && v == "123")
            );
            wait.cancel.cancel();
        }
    );
    assert_eq!(cancelled.unwrap().state, State::Cancelled);
    let (client, mut wire) = controlled(tmp.path());
    let (late, replacement) = tokio::join!(
        lib.execute_completion(id, Mode::Complete, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            lib.delete(id, lib.delete_preview(id).unwrap().revision)
                .unwrap();
            let new = select(&lib, s).await;
            lib.save_note(new, &lib.read_note(new).unwrap(), "New note")
                .unwrap();
            reply.send(Ok(response(200, ARTICLE))).unwrap();
            new
        }
    );
    assert_ne!(id, replacement);
    assert!(matches!(
        late.unwrap().attempts[0].problem,
        Some(Problem::TargetLost)
    ));
    assert!(lib.lookup("pmid:123").unwrap().is_none());
    let fresh = lib.get("pmid:55").unwrap();
    assert_eq!(fresh.paper_id, replacement);
    assert_eq!(fresh.title, "Draft");
    assert_eq!(lib.read_note(replacement).unwrap().markdown, "New note");
    let (retry, _) = probe(&lib, replacement, Mode::Complete, &[(200, ARTICLE)]).await;
    assert_eq!(retry.state, State::Completed);
    assert_eq!(lib.get("pmid:123").unwrap().paper_id, replacement);
}

#[tokio::test(start_paused = true)]
async fn separate_medical_declarations_require_one_article_to_confirm_the_whole_group() {
    use crate::library::completion::{Problem, tests::OA_EMPTY};
    use crate::library::{Admission, ConflictReason, Publication};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let groups = json!([
        {"type":"Preprint of","source":"MED","id":"123"},
        {"type":"Preprint of","source":"PMC","id":"PMC456"},
    ]);
    search(&lib, s, &["PPR:PPR1"], &[draft("PPR1", groups)]).await;
    let id = select(&lib, s).await;
    let current = lib.get("PPR:PPR1").unwrap();
    assert!(current.preprints[0].published_ids.is_empty());
    assert_eq!(
        lib.completion_history(id, Page::default()).unwrap().len(),
        1
    );
    let (partial, _) = probe(&lib, id, refresh_pmid("123"), &[(200, ARTICLE)]).await;
    assert!(matches!(
        &partial.attempts[0].problem,
        Some(Problem::InsufficientEvidence)
    ));
    let (rival, _) = probe(&lib, id, refresh_pmid("123"), &[(200, E_FETCH)]).await;
    assert!(
        matches!(&rival.attempts[0].problem,Some(Problem::Conflict(c)) if c.reason==ConflictReason::CompetingPublication)
    );
    let Admission::Created(other) = lib
        .admit(Publication {
            title: Some("Rival"),
            doi: Some("10.1234/example"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let verified = String::from_utf8_lossy(E_FETCH).replace("PMC567", "PMC456");
    let (conflict, _) = probe(&lib, id, refresh_pmid("123"), &[(200, verified.as_bytes())]).await;
    assert!(
        matches!(&conflict.attempts[0].problem,Some(Problem::Conflict(c)) if c.reason==ConflictReason::MultipleOwners),
        "{conflict:?}"
    );
    assert_eq!(lib.get("PPR:PPR1").unwrap(), current);
    assert_eq!(lib.get("10.1234/example").unwrap(), other);
    assert!(lib.lookup("pmid:123").unwrap().is_none());
    assert!(lib.lookup("PMC456").unwrap().is_none());
    lib.delete(
        other.paper_id,
        lib.delete_preview(other.paper_id).unwrap().revision,
    )
    .unwrap();
    let (ok, _) = probe(
        &lib,
        id,
        refresh_pmid("123"),
        &[
            (200, verified.as_bytes()),
            (404, b"Resource not found."),
            (200, OA_EMPTY),
            (200, OA_EMPTY),
        ],
    )
    .await;
    assert_eq!(ok.state, State::Completed, "{ok:?}");
    let promoted = lib.get("pmid:123").unwrap();
    assert_eq!(promoted, lib.get("PMC456").unwrap());
    assert_eq!(promoted.paper_id, id);
    assert_eq!(promoted.preprints[0].published_ids.len(), 2);
    assert_eq!(promoted.title, "Testing markers");
    assert_eq!(
        ok.attempts
            .iter()
            .filter(
                |a| a.target.purpose == "source" && a.target.version == promoted.primary_identity
            )
            .map(|a| &a.target.key)
            .collect::<Vec<_>>(),
        [&crate::library::LookupTarget::Issn("1940-6029".into())]
    );
    assert!(
        promoted.preprints[0]
            .bibliography
            .coverage
            .iter()
            .all(|c| c.lookup.purpose != "source")
    );
}
