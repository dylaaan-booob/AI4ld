use super::*;
use crate::library::{EventDate, LookupStatus, LookupTarget};
use serde_json::{Value, json};

pub(super) async fn search(
    lib: &Library,
    session: Uuid,
    keys: &[&str],
    replies: &[Value],
) -> Search {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let id = Uuid::new_v4();
    let query = Query::EuropePmcExact {
        key: keys.iter().map(|k| k.to_string()).collect(),
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            for body in replies {
                let (request, reply) = wire.recv().await.unwrap();
                assert_eq!(request.url().host_str(), Some("www.ebi.ac.uk"));
                assert_eq!(request.url().path(), "/europepmc/webservices/rest/search");
                let params = request.url().query_pairs().collect::<HashMap<_, _>>();
                assert_eq!(params["resultType"], "core");
                assert_eq!(params["format"], "json");
                if keys[0] == "med:12" {
                    assert_eq!(params["query"], "(SRC:MED AND EXT_ID:12)");
                }
                reply
                    .send(Ok(response(200, body.to_string().as_bytes())))
                    .unwrap();
            }
        }
    );
    done.unwrap();
    lib.search(id).unwrap()
}
fn core(row: Value) -> Value {
    json!({"hitCount":1,"resultList":{"result":[row]}})
}

async fn select(lib: &Library, session: Uuid) -> Uuid {
    let id = lib.candidates(session, Page::default()).unwrap()[0].candidate_id;
    lib.screen(session, Decision::Selected, &[id])
        .await
        .unwrap()
        .value[0]
        .paper_id
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn native_exact_keeps_original_keys_and_admits_the_med_record() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let row = json!({"source":"MED","id":"12","pmid":"12","pmcid":"PMC22","title":"Paper"});
    let history = search(&lib, session, &["med:12", "MED:12"], &[core(row)]).await;
    assert_eq!(history.summary.state, State::Completed);
    assert!(matches!(history.query,Query::EuropePmcExact {key} if key==["med:12","MED:12"]));
    assert_eq!(history.groups.len(), 1);
    assert_eq!(
        history.groups[0].targets[0].key,
        pages::TargetKey::EuropePmc("MED:12".into())
    );
    assert_eq!(history.groups[0].targets[0].status, LookupStatus::Matched);
    let id = select(&lib, session).await;
    let paper = lib.get("MED:12").unwrap();
    assert_eq!(lib.get("pmid:12").unwrap().paper_id, id);
    assert_eq!(lib.get("PMC22").unwrap().paper_id, id);
    assert_eq!(paper.title, "Paper");
    assert_eq!(
        paper.bibliography.coverage[0].lookup.target,
        LookupTarget::Direct(Identifier::EuropePmc("MED:12".into()))
    );
}

#[tokio::test(start_paused = true)]
async fn wrong_source_or_native_alias_and_malformed_pages_are_never_empty() {
    use LookupStatus::*;
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let h = search(
        &lib,
        session,
        &[
            "MED:1", "MED:2", "PMC:PMC3", "MED:4", "MED:5", "MED:6", "MED:7", "PMC:PMC8",
        ],
        &[
            core(json!({"source":"AGR","id":"1"})),
            core(json!({"source":"MED","id":"2","pmid":"3"})),
            core(json!({"source":"PMC","id":"PMC3","pmcid":"PMC4"})),
            core(json!({"source":"MED","id":"7"})),
            json!({"hitCount":1,"resultList":{"result":[]}}),
            json!({"error":"bad input","hitCount":0,"resultList":{"result":[]}}),
            json!({"hitCount":0,"resultList":{"result":[]}}),
            core(json!({"source":"PMC","id":"PMC8","title":"Article"})),
        ],
    )
    .await;
    assert_eq!(h.summary.state, State::Partial);
    assert_eq!(
        h.groups
            .iter()
            .map(|g| g.targets[0].status)
            .collect::<Vec<_>>(),
        [
            Failed, Failed, Failed, Failed, Failed, Failed, Empty, Matched
        ]
    );
    assert_eq!(h.summary.valid, 1);
    assert_eq!(h.summary.retrieved, 5);
    assert_eq!(
        select(&lib, session).await,
        lib.get("PMC8").unwrap().paper_id
    );
}

#[tokio::test(start_paused = true)]
async fn journal_core_keeps_medical_topics_and_native_links() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let row = json!({"source":"MED","id":"21","title":"Article","doi":"10.1234/X","abstractText":"Results",
    "journalInfo":{"journal":{"title":"Science","issn":"0036-8075","essn":"1095-9203"},"volume":"1","issue":"2"},
    "citedByCount":5,"pageInfo":"33-42","firstPublicationDate":"2022-02","electronicPublicationDate":"2021-12-12",
    "keywordList":{"keyword":["genomics"]},"authorList":{"author":[{"fullName":"Green A"},{"collectiveName":"Group"}]},
    "meshHeadingList":{"meshHeading":[{"descriptorName":"Science","descriptorUI":"D012586","majorTopic_YN":"Y"}]},
    "fullTextUrlList":{"fullTextUrl":[{"documentStyle":"pdf","url":"https://example.org/paper.pdf"},{"documentStyle":"pdf","url":"https://example.org/paper.pdf?token=temporary"}]},
    "commentCorrectionList":{"commentCorrection":[{"type":"Preprint in","source":"PPR","id":"PPR20","note":"Preprint"},{"type":"Erratum in","source":"MED","id":"18"}]}
    });
    search(&lib, session, &["MED:21"], &[core(row)]).await;
    let id = select(&lib, session).await;
    let p = lib.get("10.1234/x").unwrap();
    assert_eq!(id, p.paper_id);
    let b = &p.bibliography;
    assert_eq!(b.authors.as_ref().unwrap().value, ["Green A", "Group"]);
    assert_eq!(b.abstract_text.as_ref().unwrap().value, "Results");
    assert_eq!(b.keywords[0].value, "genomics");
    assert_eq!(b.subjects[0].value, "Science");
    assert_eq!(b.issns.len(), 2);
    let venue = serde_json::to_value(&b.publication_sources[0]).unwrap();
    assert_eq!(venue["source"]["record_id"], "MED:21");
    assert_eq!(
        venue["value"]["issns"],
        json!([
            {"value":"0036-8075","role":"print"},
            {"value":"1095-9203","role":"electronic"}
        ])
    );
    assert_eq!(b.volume.as_ref().unwrap().value, "1");
    assert_eq!(b.pages.as_ref().unwrap().value, "33-42");
    assert_eq!(
        p.timeline().publication_date,
        Some(EventDate::Month(2022, 2))
    );
    assert_eq!(
        p.timeline().first_public,
        Some(EventDate::Day(2021, 12, 12))
    );
    let locations = &b.discovery[0].value.locations;
    assert_eq!(locations.len(), 2);
    assert_eq!(locations[0].url, "https://europepmc.org/article/MED/21");
    assert_eq!(b.has_preprints.len(), 1);
    assert_eq!(
        b.has_preprints[0].value,
        Identifier::EuropePmc("PPR:PPR20".into())
    );
    assert!(lib.lookup("PPR:PPR20").unwrap().is_none());
}

#[tokio::test(start_paused = true)]
async fn only_ppr_version_members_can_supply_sibling_keys_and_first_dates() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let row = json!({"source":"PPR","id":"PPR2","title":"New title","pmcid":"PMC444","pmid":"55","doi":"10.1234/published","versionNumber":"2","firstPublicationDate":"2023-04-02",
 "commentCorrectionList":{"commentCorrection":[{"type":"Preprint of","source":"MED","id":"33","note":"Published"}]},
 "versionList":{"version":[{"source":"MED","id":"33","doi":"10.1234/published","firstPublishDate":"2018-02-02"},
 {"source":"PPR","id":"PPR1","versionNumber":1,"firstPublishDate":"2022-11-10"},
 {"source":"PPR","id":"oops","versionNumber":1,"firstPublishDate":"2018-02-01"},
 {"source":"PPR","id":"PPR3","versionNumber":3}]}});
    search(&lib, session, &["PPR:PPR2"], &[core(row)]).await;
    let id = select(&lib, session).await;
    for key in [
        "PMC444",
        "pmid:55",
        "MED:33",
        "10.1234/published",
        "PPR:oops",
    ] {
        assert!(lib.lookup(key).unwrap().is_none(), "{key}")
    }
    let p = lib.get("PPR:PPR1").unwrap();
    assert_eq!(id, p.paper_id);
    assert_eq!(p.direct_identifiers.len(), 3);
    assert_eq!(
        p.preprints[0]
            .bibliography_revision
            .as_ref()
            .unwrap()
            .version,
        "v2"
    );
    assert_eq!(p.preprints[0].revisions.len(), 3);
    assert_eq!(p.title, "New title");
    assert_eq!(
        p.timeline().first_public,
        Some(EventDate::Day(2022, 11, 10))
    );
    let d = &p.bibliography.discovery[0].value;
    let native = d.europe_pmc.as_ref().unwrap();
    assert_eq!(native.comments[0].key.as_deref(), Some("MED:33"));
    assert_eq!(native.comments[0].kind, "Preprint of");
    assert_eq!(
        p.preprints[0].published_dois,
        [Identifier::Doi("10.1234/published".into())]
    );
}

#[tokio::test(start_paused = true)]
async fn newer_ppr_book_replaces_fields_and_corrects_first_posting_across_sessions() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let new_session = || lib.create_session(None).unwrap().session_id;
    let session = new_session();
    let old = core(
        json!({"source":"PPR","id":"PPR1","title":"Old","abstractText":"Old results","versionNumber":1,"firstPublicationDate":"2022-01-01","versionList":{"version":[{"source":"PPR","id":"PPR2","versionNumber":2}]}}),
    );
    search(&lib, session, &["PPR:PPR1"], std::slice::from_ref(&old)).await;
    let id = select(&lib, session).await;
    assert_eq!(lib.get("PPR:PPR2").unwrap().title, "Old");
    let new = core(
        json!({"source":"PPR","id":"PPR2","title":"Revised","versionNumber":2,"firstPublicationDate":"2022-02-01","versionList":{"version":[{"source":"PPR","id":"PPR1","versionNumber":1,"firstPublishDate":"2022-01-15"}]}}),
    );
    search(&lib, new_session(), &["PPR:PPR2"], &[new]).await;
    search(&lib, new_session(), &["PPR:PPR1"], &[old]).await;
    let p = lib.get("PPR:PPR1").unwrap();
    assert_eq!(p.paper_id, id);
    assert_eq!(p.title, "Revised");
    assert!(p.bibliography.abstract_text.is_none());
    assert_eq!(p.timeline().first_public, Some(EventDate::Day(2022, 1, 15)));
    assert_eq!(p.bibliography.dates.len(), 3);
}

#[tokio::test(start_paused = true)]
async fn aliases_need_common_evidence_and_cannot_overwrite_two_owners_or_same_source() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let new_session = || lib.create_session(None).unwrap().session_id;
    let session = new_session();
    let med = core(json!({"source":"MED","id":"12","title":"Old","pmcid":"PMC5"}));
    search(&lib, session, &["MED:12"], &[med]).await;
    let a = select(&lib, session).await;
    let pmc =
        core(json!({"source":"PMC","id":"PMC5","title":"New","pmid":"12","abstractText":"More"}));
    search(&lib, new_session(), &["PMC:PMC5"], &[pmc]).await;
    let p = lib.get("PMC:PMC5").unwrap();
    assert_eq!(a, p.paper_id);
    assert_eq!(p.bibliography.abstract_text.as_ref().unwrap().value, "More");
    let session = new_session();
    search(
        &lib,
        session,
        &["PMC:PMC6"],
        &[core(json!({"source":"PMC","id":"PMC6","title":"Other"}))],
    )
    .await;
    let b = select(&lib, session).await;
    for (key, row) in [
        (
            "MED:12",
            json!({"source":"MED","id":"12","pmcid":"PMC6","doi":"10.1234/z"}),
        ),
        (
            "MED:14",
            json!({"source":"MED","id":"14","pmcid":"PMC5","doi":"10.1234/z"}),
        ),
    ] {
        let session = new_session();
        let h = search(&lib, session, &[key], &[core(row)]).await;
        let results = lib
            .search_results(h.summary.search_id, false, Page::default())
            .unwrap();
        assert!(results[0].conflict.is_some());
        assert!(lib.lookup("10.1234/z").unwrap().is_none());
    }
    assert_eq!(p, lib.get("MED:12").unwrap());
    assert_eq!(b, lib.get("PMC6").unwrap().paper_id);
}

#[tokio::test(start_paused = true)]
async fn a_shared_doi_alone_cannot_establish_two_ppr_accessions_as_revisions() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let new_session = || lib.create_session(None).unwrap().session_id;
    let session = new_session();
    search(
        &lib,
        session,
        &["PPR:PPR1"],
        &[core(
            json!({"source":"PPR","id":"PPR1","title":"One","doi":"10.1234/one","versionNumber":1}),
        )],
    )
    .await;
    select(&lib, session).await;
    let h = search(
        &lib,
        new_session(),
        &["PPR:PPR2"],
        &[core(
            json!({"source":"PPR","id":"PPR2","title":"Two","doi":"10.1234/one","versionNumber":2}),
        )],
    )
    .await;
    assert!(
        lib.search_results(h.summary.search_id, false, Page::default())
            .unwrap()[0]
            .conflict
            .is_some()
    );
    assert!(lib.lookup("PPR:PPR2").unwrap().is_none());
    assert_eq!(lib.get("PPR:PPR1").unwrap().title, "One");
}

#[tokio::test(start_paused = true)]
async fn contradictory_ppr_version_members_cannot_publish_unverified_aliases() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let row = json!({"source":"PPR","id":"PPR3","title":"Revision","versionNumber":3,"versionList":{"version":[
    {"source":"PPR","id":"PPR1","versionNumber":"1"},
    {"source":"PPR","id":"PPR1","versionNumber":"2"}
    ]}});
    let h = search(&lib, session, &["PPR:PPR3"], &[core(row)]).await;
    assert_eq!(h.summary.state, State::Failed);
    assert!(lib.candidates(session, Page::default()).unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn ppr_member_number_already_verified_for_the_returned_key_orders_its_book() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let original = core(
        json!({"source":"PPR","id":"PPR1","title":"Old","versionNumber":1,"versionList":{"version":[{"source":"PPR","id":"PPR2","versionNumber":2}]}}),
    );
    search(&lib, session, &["PPR:PPR1"], &[original]).await;
    select(&lib, session).await;
    let latest = core(json!({"source":"PPR","id":"PPR2","title":"Latest"}));
    search(&lib, session, &["PPR:PPR2"], &[latest]).await;
    assert_eq!(lib.get("PPR:PPR2").unwrap().title, "Latest");
}

#[tokio::test(start_paused = true)]
async fn conflicting_number_on_a_previously_known_key_does_not_install_new_siblings() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let first = core(json!({"source":"PPR","id":"PPR1","title":"Original","versionNumber":1}));
    search(&lib, session, &["PPR:PPR1"], &[first]).await;
    select(&lib, session).await;
    let mixed = core(
        json!({"source":"PPR","id":"PPR1","title":"Wrong","versionNumber":2,"versionList":{"version":[{"source":"PPR","id":"PPR3","versionNumber":3}]}}),
    );
    let h = search(&lib, session, &["PPR:PPR1"], &[mixed]).await;
    assert!(
        lib.search_results(h.summary.search_id, false, Page::default())
            .unwrap()[0]
            .conflict
            .is_some()
    );
    assert!(lib.lookup("PPR:PPR3").unwrap().is_none());
}

fn by_doi(values: &[&str]) -> Query {
    Query::EuropePmcDoiExact {
        doi: values.iter().map(|v| v.to_string()).collect(),
    }
}

#[tokio::test(start_paused = true)]
async fn europe_pmc_doi_checks_each_canonical_target_and_its_coverage() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let raw = ["https://doi.org/10.1234/X", "doi:10.1234/x", "10.1234/y"];
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, by_doi(&raw), &client, Wait::default()),
        async {
            for (doi, body) in [
                (
                    "10.1234/x",
                    core(
                        json!({"source":"MED","id":"12","pmid":"12","title":"Example","doi":"10.1234/X"}),
                    ),
                ),
                (
                    "10.1234/y",
                    json!({"hitCount":0,"resultList":{"result":[]}}),
                ),
            ] {
                let (request, reply) = wire.recv().await.unwrap();
                let params = request.url().query_pairs().collect::<HashMap<_, _>>();
                assert_eq!(params["query"], format!("DOI:\"{doi}\""));
                assert_eq!(params["resultType"], "core");
                assert_eq!(params["cursorMark"], "*");
                reply
                    .send(Ok(response(200, body.to_string().as_bytes())))
                    .unwrap();
            }
        }
    );
    assert_eq!(done.unwrap().state, State::Completed);
    let history = lib.search(id).unwrap();
    assert!(matches!(history.query,Query::EuropePmcDoiExact{doi} if doi==raw));
    assert_eq!(history.groups.len(), 2);
    assert_eq!(
        history.groups[0].targets[0].key,
        pages::TargetKey::Doi("10.1234/x".into())
    );
    assert_eq!(history.groups[0].targets[0].status, LookupStatus::Matched);
    assert_eq!(history.groups[1].targets[0].status, LookupStatus::Empty);
    let uuid = select(&lib, session).await;
    let paper = lib.get("10.1234/x").unwrap();
    assert_eq!(lib.get("MED:12").unwrap().paper_id, uuid);
    assert!(paper.bibliography.coverage.iter().any(|c| c.lookup.target
        == LookupTarget::Direct(Identifier::Doi("10.1234/x".into()))
        && c.lookup.purpose == "exact"
        && c.lookup.status == LookupStatus::Matched));
}

fn first(row: Value) -> Value {
    json!({"hitCount":2,"nextCursorMark":"next+==","resultList":{"result":[row]}})
}

#[tokio::test(start_paused = true)]
async fn europe_pmc_doi_competition_preserves_both_keys_without_claiming_existing_owner() {
    use crate::library::{Admission, Publication};
    let med = json!({"source":"MED","id":"12","title":"Article","doi":"10.1234/X","journalTitle":"Journal",
        "commentCorrectionList":{"commentCorrection":[{"type":"Preprint in","source":"PPR","id":"PPR9","doi":"10.1234/X"}]}});
    let ppr = json!({"source":"PPR","id":"PPR9","title":"Draft","doi":"10.1234/x",
        "commentCorrectionList":{"commentCorrection":[{"type":"Preprint of","source":"MED","id":"12","doi":"10.1234/X"}]}});
    for (a, b) in [(&med, &ppr), (&ppr, &med)] {
        let tmp = tempfile::tempdir().unwrap();
        let (client, mut wire) = controlled(tmp.path());
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let id = Uuid::new_v4();
        let Admission::Created(original) = lib
            .admit(Publication {
                doi: Some("10.1234/x"),
                title: Some("Original"),
                ..Default::default()
            })
            .unwrap()
        else {
            panic!()
        };
        let (done, ()) = tokio::join!(
            lib.execute_search(
                session,
                id,
                by_doi(&["10.1234/x", "10.1234/y"]),
                &client,
                Wait::default()
            ),
            async {
                for (index, (cursor, body)) in [
                    ("*", first(a.clone())),
                    ("next+==", json!({"hitCount":2,"resultList":{"result":[b]}})),
                    (
                        "*",
                        core(json!({"source":"MED","id":"16","title":"Other","doi":"10.1234/y"})),
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    let (req, reply) = wire.recv().await.unwrap();
                    let params = req.url().query_pairs().collect::<HashMap<_, _>>();
                    assert_eq!(params["cursorMark"], cursor);
                    if index == 1 {
                        assert_eq!(lib.search_status(id).unwrap().valid, 1);
                        assert_eq!(original, lib.get("10.1234/x").unwrap());
                    }
                    reply
                        .send(Ok(response(200, body.to_string().as_bytes())))
                        .unwrap();
                }
            }
        );
        assert_eq!(done.unwrap().state, State::Partial);
        let history = lib.search(id).unwrap();
        assert_eq!(history.groups[0].targets[0].status, LookupStatus::Partial);
        assert_eq!(
            serde_json::to_value(&history.groups[0].problems).unwrap()[0],
            "ambiguous_doi"
        );
        assert_eq!(history.groups[1].targets[0].status, LookupStatus::Matched);
        let results = lib.search_results(id, false, Page::default()).unwrap();
        assert_eq!(results.len(), 3);
        for (page, r) in results[..2].iter().enumerate() {
            assert_eq!(r.page, page);
            assert!(r.problem.is_some());
            let e = lib.search_result(r.result_id).unwrap().evidence.unwrap();
            assert!(e.doi.is_none());
            assert!(e.discovery.europe_pmc.unwrap().raw_doi.is_some());
            assert!(
                e.lookups
                    .iter()
                    .all(|l| !matches!(l.target, LookupTarget::Direct(Identifier::Doi(_))))
            );
        }
        assert_eq!(original, lib.get("10.1234/x").unwrap());
        assert_eq!(history.summary.distinct_candidates, 3);
        let ids: Vec<_> = results.iter().map(|r| r.candidate_id.unwrap()).collect();
        lib.screen(session, Decision::Selected, &ids).await.unwrap();
        assert_ne!(
            lib.get("MED:12").unwrap().paper_id,
            lib.get("PPR:PPR9").unwrap().paper_id
        );
        assert_eq!(original, lib.get("10.1234/x").unwrap());
    }
}

#[tokio::test(start_paused = true)]
async fn europe_pmc_doi_incomplete_pages_never_prove_empty_or_ownership() {
    use crate::provider::Failure;
    use pages::Problem::*;
    let med = json!({"source":"MED","id":"12","title":"Article","doi":"10.1234/X"});
    for (first_page, next_page, problem) in [
        (
            first(med.clone()),
            Some(json!({"hitCount":0,"resultList":{"result":[]}})),
            TotalChanged,
        ),
        (
            first(med.clone()),
            Some(json!({"hitCount":2,"resultList":{"result":[med]}})),
            Duplicate,
        ),
        (
            first(med.clone()),
            Some(json!({"hitCount":2,"resultList":{"result":[]}})),
            NoProgress,
        ),
        (
            first(med.clone()),
            Some(json!({"hitCount":2,"resultList":{"result":[med,med]}})),
            TotalExceeded,
        ),
        (
            first(med.clone()),
            Some(json!(null)),
            Transport(Failure::Http(404)),
        ),
        (
            json!({"hitCount":2,"nextCursorMark":"*","resultList":{"result":[med]}}),
            None,
            NoProgress,
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (client, mut wire) = controlled(tmp.path());
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let id = Uuid::new_v4();
        let (done, ()) = tokio::join!(
            lib.execute_search(
                session,
                id,
                by_doi(&["10.1234/x"]),
                &client,
                Wait::default()
            ),
            async {
                for body in std::iter::once(first_page).chain(next_page) {
                    let (_, reply) = wire.recv().await.unwrap();
                    reply
                        .send(Ok(response(
                            if body.is_null() { 404 } else { 200 },
                            body.to_string().as_bytes(),
                        )))
                        .unwrap();
                }
                drop(wire);
            }
        );
        assert_eq!(done.unwrap().state, State::Partial, "{problem:?}");
        let h = lib.search(id).unwrap();
        let g = &h.groups[0];
        assert_eq!(g.targets[0].status, LookupStatus::Partial);
        assert_eq!(
            g.total,
            if problem == TotalChanged {
                None
            } else {
                Some(2)
            }
        );
        assert!(g.problems.contains(&problem), "{g:?}");
        let candidates = lib.candidates(session, Page::default()).unwrap();
        assert_eq!(candidates.len(), 1);
        let candidate = serde_json::to_value(&candidates[0]).unwrap();
        assert!(
            candidate["problems"]
                .as_array()
                .unwrap()
                .contains(&serde_json::to_value(problem).unwrap()),
            "{candidate}"
        );
        let uuid = select(&lib, session).await;
        assert_eq!(lib.get("MED:12").unwrap().paper_id, uuid);
        assert!(lib.lookup("10.1234/x").unwrap().is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn europe_pmc_doi_cancel_after_first_page_keeps_native_result_without_partial_aliases() {
    use crate::library::{Admission, Publication};
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let Admission::Created(original) = lib
        .admit(Publication {
            doi: Some("10.1234/x"),
            pmid: Some("12"),
            title: Some("Original"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let wait = Wait::default();
    let cancel = wait.cancel.clone();
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, by_doi(&["10.1234/x"]), &client, wait),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            let body = first(
                json!({"source":"MED","id":"12","title":"Article","doi":"10.1234/X","pmcid":"PMC333"}),
            );
            reply
                .send(Ok(response(200, body.to_string().as_bytes())))
                .unwrap();
            let (_, mut late) = wire.recv().await.unwrap();
            cancel.cancel();
            late.closed().await;
        }
    );
    assert_eq!(done.unwrap().state, State::Cancelled);
    assert_eq!(
        lib.search(id).unwrap().groups[0].targets[0].status,
        LookupStatus::Cancelled
    );
    assert!(lib.lookup("PMC333").unwrap().is_none());
    assert_eq!(original, lib.get("10.1234/x").unwrap());
    let candidates = lib.candidates(session, Page::default()).unwrap();
    assert_eq!(candidates[0].paper_id, Some(original.paper_id));
    assert_eq!(
        candidates[0].problems,
        [pages::Problem::Transport(
            crate::provider::Failure::Cancelled
        )]
    );
    let result = lib.search_result(candidates[0].latest_result).unwrap();
    assert_eq!(
        result.evidence.unwrap().discovery.pmcid.as_deref(),
        Some("PMC333")
    );
}

#[tokio::test(start_paused = true)]
async fn europe_pmc_doi_rejects_foreign_hits_and_retains_declared_versions_separately() {
    use pages::Problem::*;
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let query = by_doi(&["10.1234/x", "10.1234/y", "10.1234/z", "10.1234/w"]);
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            for raw in [
                json!({"source":"MED","id":"12","doi":"10.1234/foreign"}),
                json!({"source":"MED","id":"13","title":"Missing"}),
                json!({"source":"MED","id":"14","pmid":"15","doi":"10.1234/z"}),
                json!({"source":"PPR","id":"PPR9","title":"Draft","doi":"10.1234/w",
            "commentCorrectionList":{"commentCorrection":[{"type":"Preprint of","doi":"10.1234/W","source":"MED","id":"42"}]}}),
            ] {
                let (_, reply) = wire.recv().await.unwrap();
                reply
                    .send(Ok(response(200, core(raw).to_string().as_bytes())))
                    .unwrap();
            }
        }
    );
    assert_eq!(done.unwrap().state, State::Partial);
    let history = lib.search(id).unwrap();
    assert_eq!(
        history
            .groups
            .iter()
            .map(|g| g.problems[0])
            .collect::<Vec<_>>(),
        [UnexpectedDoi, MissingDoi, InvalidResponse, AmbiguousDoi]
    );
    assert_eq!(history.summary.valid, 1);
    assert_eq!(history.summary.retrieved, 4);
    assert!(
        history
            .groups
            .iter()
            .all(|g| g.empty_coverage().next().is_none())
    );
    let candidate = lib.candidates(session, Page::default()).unwrap().remove(0);
    let evidence = lib.candidate_evidence(candidate.candidate_id).unwrap();
    assert!(evidence.doi.is_none());
    let native = evidence.discovery.europe_pmc.unwrap();
    assert_eq!(native.comments[0].doi.as_deref(), Some("10.1234/w"));
    assert_eq!(native.comments[0].key.as_deref(), Some("MED:42"));
}

#[tokio::test(start_paused = true)]
async fn chemrxiv_revision_dois_require_native_membership_and_each_records_own_doi() {
    for reverse in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let session = || lib.create_session(None).unwrap().session_id;
        let observation = |id: &str, n: u32, doi: &str| {
            core(json!({
                "source":"PPR","id":id,"versionNumber":n,"doi":doi,"title":id,
                "versionList":{"version":[{"id":"PPR36064","source":"PPR","versionNumber":1},{"id":"PPR97290","source":"PPR","versionNumber":2},{"id":"PPR97325","source":"PPR","versionNumber":3}]}
            }))
        };
        let mut rows = [
            (
                "PPR:PPR36064",
                observation("PPR36064", 1, "10.26434/chemrxiv.5901226.v1"),
            ),
            (
                "PPR:PPR97325",
                observation("PPR97325", 3, "10.26434/chemrxiv.5901226.v3"),
            ),
        ];
        if reverse {
            rows.reverse();
        }
        let [(first, a), (second, b)] = rows;
        let s = session();
        search(&lib, s, &[first], &[a]).await;
        let id = select(&lib, s).await;
        search(&lib, session(), &[second], &[b]).await;
        let paper = lib.get("10.26434/chemrxiv.5901226.v3").unwrap();
        assert_eq!(paper, lib.get("10.26434/chemrxiv.5901226.v1").unwrap());
        assert_eq!(paper.paper_id, id);
        assert_eq!(paper.title, "PPR97325");
        assert_eq!(paper.preprints.len(), 1);
        assert!(
            lib.lookup("10.26434/chemrxiv.5901226.v2")
                .unwrap()
                .is_none()
        );
        let revisions = serde_json::to_value(&paper.preprints[0].revisions).unwrap();
        assert!(
            revisions
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["version"] == "v1" && v["doi"] == "10.26434/chemrxiv.5901226.v1")
        );
        assert!(
            revisions
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["version"] == "v3" && v["doi"] == "10.26434/chemrxiv.5901226.v3")
        );
        search(
            &lib,
            session(),
            &["PPR:PPR97325"],
            &[observation("PPR97325", 3, "10.26434/rival")],
        )
        .await;
        assert_eq!(paper, lib.get(first).unwrap());
        let old = "10.26434/chemrxiv.5901226.v1";
        let rows = records(&lib, session(), Query::CrossrefExact {doi: vec![old.into()]},
            br#"{"status":"ok","message-type":"work","message":{"DOI":"10.26434/chemrxiv.5901226.v1","title":["Original"],"abstract":"Old abstract","type":"posted-content","subtype":"preprint"}}"#).await;
        assert!(rows[0].conflict.is_none(), "{:?}", rows[0].conflict);
        let updated = lib.get(old).unwrap();
        assert_eq!(updated.paper_id, id);
        assert_eq!(updated.title, "PPR97325");
        assert!(updated.bibliography.abstract_text.is_none());
        assert!(
            updated
                .bibliography
                .coverage
                .iter()
                .any(|c| c.source.provider == "crossref"
                    && c.lookup.target == LookupTarget::Direct(Identifier::Doi(old.into())))
        );
    }
}

fn draft(id: &str, links: Value) -> Value {
    core(
        json!({"source":"PPR","id":id,"title":id,"commentCorrectionList":{"commentCorrection":links}}),
    )
}

#[tokio::test(start_paused = true)]
async fn shared_formal_id_joins_distinct_drafts_without_claiming_the_publication() {
    for (src, num, key) in [("MED", "123", "pmid:123"), ("PMC", "PMC567", "PMC567")] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let link =
            json!({"source":src,"id":num,"type":"Preprint of","note":"CrossRef Pre-print loader"});
        let pair = [draft("PPR1", json!([link])), draft("PPR2", json!([link]))];
        let h = search(&lib, s, &["PPR:PPR1", "PPR:PPR2"], &pair).await;
        assert_eq!(h.summary.new_candidates, 1);
        let id = select(&lib, s).await;
        let paper = lib.get("PPR:PPR2").unwrap();
        assert_eq!(paper.paper_id, id);
        assert_eq!(paper.title, "PPR1");
        assert_eq!(paper.preprints.len(), 2);
        assert!(lib.lookup(key).unwrap().is_none());
        let weak = draft(
            "PPR3",
            json!([{"source":src,"id":num,"type":"Preprint of","note":"Link created based on a title-first author match","doi":"10.1234/paper"}]),
        );
        let row = core(
            json!({"source":src,"id":num,"title":"Article","journalTitle":"Journal","doi":"10.1234/paper"}),
        );
        search(
            &lib,
            s,
            &["PPR:PPR3", &format!("{src}:{num}")],
            &[weak, row],
        )
        .await;
        let p = lib.get(key).unwrap();
        assert_eq!(p.paper_id, id);
        assert_eq!(p.title, "Article");
        assert_eq!(p.preprints.len(), 2);
        assert!(lib.lookup("PPR:PPR3").unwrap().is_none());
        assert_eq!(lib.candidates(s, Page::default()).unwrap().len(), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn two_identifiers_on_one_statement_allow_partial_formal_records_in_either_order() {
    for reverse in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let mut pair = [
            (
                "PPR:PPR9",
                draft(
                    "PPR9",
                    json!([{"source":"MED","id":"123","doi":"10.1234/X","type":"Preprint of"}]),
                ),
            ),
            (
                "PMC:PMC1",
                core(
                    json!({"source":"PMC","id":"PMC1","doi":"10.1234/x","journalTitle":"Journal","title":"Article"}),
                ),
            ),
        ];
        if reverse {
            pair.reverse();
        }
        let [(a, one), (b, two)] = pair;
        search(&lib, s, &[a], &[one]).await;
        let id = select(&lib, s).await;
        search(&lib, s, &[b], &[two]).await;
        assert_eq!(id, lib.get(b).unwrap().paper_id);
        assert!(lib.lookup("pmid:123").unwrap().is_none());
        let p = lib.get(a).unwrap();
        assert_eq!(p.title, "Article");
        let h=search(&lib,s,&["MED:124"],&[core(json!({"source":"MED","id":"124","doi":"10.1234/x","journalTitle":"Journal","title":"Other"}))]).await;
        assert!(
            lib.search_results(h.summary.search_id, false, Page::default())
                .unwrap()[0]
                .conflict
                .is_some()
        );
        assert_eq!(p, lib.get(a).unwrap());
    }
}

async fn separate_declarations(lib: &Library, s: Uuid) -> [Uuid; 2] {
    let mut a = draft(
        "PPR1",
        json!([{"type":"Preprint of","doi":"10.1234/EXAMPLE"}]),
    );
    let mut b = draft(
        "PPR2",
        json!([{"type":"Preprint of","source":"MED","id":"123"}]),
    );
    a["resultList"]["result"][0]["title"] = json!("Testing markers.");
    b["resultList"]["result"][0]["title"] = json!("Testing markers");
    let h = search(lib, s, &["PPR:PPR1", "PPR:PPR2"], &[a, b]).await;
    let rows = lib
        .search_results(h.summary.search_id, false, Page::default())
        .unwrap();
    [rows[0].candidate_id.unwrap(), rows[1].candidate_id.unwrap()]
}

const E_FETCH: &[u8] = include_bytes!("../../../provider/samples/pubmed.xml");

async fn check_pair(lib: &Library, s: Uuid, id: Uuid, body: &[u8]) {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let (out, ()) = tokio::join!(
        lib.verify_candidate(s, id, &client, Wait::default()),
        async {
            let (req, reply) =
                tokio::time::timeout(std::time::Duration::from_secs(60), wire.recv())
                    .await
                    .expect("expected targeted EFetch")
                    .unwrap();
            assert_eq!(req.url().path(), "/entrez/eutils/efetch.fcgi");
            assert!(
                req.url()
                    .query_pairs()
                    .any(|(k, v)| k == "id" && v == "123")
            );
            reply.send(Ok(response(200, body))).unwrap();
        }
    );
    out.unwrap();
}

#[tokio::test(start_paused = true)]
async fn select_uses_targeted_efetch_for_separate_claims_without_creating_a_search() {
    for reverse in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let mut pair = separate_declarations(&lib, s).await;
        if reverse {
            pair.reverse();
        }
        lib.screen(s, Decision::Excluded, &[pair[1]]).await.unwrap();
        check_pair(&lib, s, pair[0], E_FETCH).await;
        assert!(lib.list().unwrap().is_empty());
        let done = lib
            .screen(s, Decision::Selected, &pair)
            .await
            .unwrap()
            .value;
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].requested_ids, pair);
        let p = lib.get("10.1234/example").unwrap();
        assert_eq!(Some(p.paper_id), done[0].paper_id);
        assert_eq!(
            p.primary_identity,
            Identifier::Doi("10.1234/example".into())
        );
        assert_eq!(p, lib.get("pmid:123").unwrap());
        assert_eq!(p.preprints.len(), 2);
        assert_eq!(lib.search_history(s, Page::default()).unwrap().len(), 1);
        lib.screen(s, Decision::Pending, &[pair[1]]).await.unwrap();
        assert_eq!(lib.candidate(pair[0]).unwrap().decision, Decision::Pending);
    }
}

#[tokio::test(start_paused = true)]
async fn efetch_reports_unresolved_pairs_and_blocks_role_conflicts_without_changing_decisions() {
    for wrong_role in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let [a, b] = separate_declarations(&lib, s).await;
        lib.screen(s, Decision::Excluded, &[a]).await.unwrap();
        let body = if wrong_role {
            String::from_utf8_lossy(E_FETCH).replace("Journal Article", "Preprint")
        } else {
            "<PubmedArticleSet><PubmedArticle><MedlineCitation><PMID>123</PMID><Article><ArticleTitle>Testing markers</ArticleTitle></Article></MedlineCitation></PubmedArticle></PubmedArticleSet>".to_owned()
        };
        check_pair(&lib, s, a, body.as_bytes()).await;
        let done = lib.screen(s, Decision::Selected, &[a]).await.unwrap().value;
        if wrong_role {
            assert!(matches!(done[0].outcome, Outcome::Conflict(_)));
            assert_eq!(lib.candidate(a).unwrap().decision, Decision::Excluded);
            assert!(lib.list().unwrap().is_empty());
        } else {
            assert_eq!(
                serde_json::to_value(&done[0]).unwrap()["publication"]["reason"],
                "missing_article_doi"
            );
            assert!(done[0].paper_id.is_some());
        }
        assert!(lib.lookup("pmid:123").unwrap().is_none());
        assert!(lib.lookup("PPR:PPR2").unwrap().is_none());
        assert_eq!(lib.candidate(b).unwrap().decision, Decision::Pending);
    }
}

#[tokio::test(start_paused = true)]
async fn pubmed_preprint_in_names_a_preprint_pmid_across_sources_in_both_orders() {
    for reverse in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let formal=String::from_utf8_lossy(E_FETCH).replace("</MedlineCitation>",r#"<CommentsCorrectionsList><CommentsCorrections RefType="PreprintIn"><PMID>55</PMID></CommentsCorrections></CommentsCorrectionsList></MedlineCitation>"#);
        let draft = core(
            json!({"source":"MED","id":"55","pubTypeList":{"pubType":["Preprint"]},"title":"Draft"}),
        );
        for i in 0..2 {
            if (i == 0) == reverse {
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
            } else {
                search(&lib, s, &["MED:55"], std::slice::from_ref(&draft)).await;
            }
            if i == 0 {
                select(&lib, s).await;
            }
        }
        let paper = lib.get("pmid:123").unwrap();
        assert_eq!(paper, lib.get("MED:55").unwrap());
        assert_eq!(paper.preprints.len(), 1);
        assert_eq!(paper.title, "Testing markers");
    }
}

#[tokio::test(start_paused = true)]
async fn a_verified_pair_rechecks_library_ownership_when_a_preprint_was_readmitted() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let mut first = draft(
        "PPR1",
        json!([{"type":"Preprint of","doi":"10.1234/EXAMPLE"}]),
    );
    first["resultList"]["result"][0]["title"] = json!("Testing markers");
    search(&lib, s, &["PPR:PPR1"], &[first]).await;
    let old = select(&lib, s).await;
    let other = lib.create_session(None).unwrap().session_id;
    let mut second = draft(
        "PPR2",
        json!([{"type":"Preprint of","source":"MED","id":"123"}]),
    );
    second["resultList"]["result"][0]["title"] = json!("Testing markers");
    search(&lib, other, &["PPR:PPR2"], &[second]).await;
    let id = lib.candidates(other, Page::default()).unwrap()[0].candidate_id;
    check_pair(&lib, other, id, E_FETCH).await;
    lib.delete(old, lib.delete_preview(old).unwrap().revision)
        .unwrap();
    let new = select(&lib, s).await;
    assert_ne!(old, new);
    let rejected = lib
        .screen(other, Decision::Selected, &[id])
        .await
        .unwrap()
        .value;
    assert!(matches!(rejected[0].outcome, Outcome::Conflict(_)));
    assert_eq!(lib.list().unwrap().len(), 1);
    assert!(lib.lookup("PPR:PPR2").unwrap().is_none());
    check_pair(&lib, other, id, E_FETCH).await;
    assert_eq!(new, select(&lib, other).await);
    assert_eq!(lib.get("PPR:PPR2").unwrap().preprints.len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_key_and_doi_in_one_declaration_do_not_trigger_selection_verification() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    search(
        &lib,
        s,
        &["PPR:PPR1"],
        &[draft(
            "PPR1",
            json!([{"type":"Preprint of","source":"MED","id":"123","doi":"10.1234/paper"}]),
        )],
    )
    .await;
    let id = lib.candidates(s, Page::default()).unwrap()[0].candidate_id;
    let (client, mut wire) = controlled(tmp.path());
    tokio::select! {
        r=lib.verify_candidate(s,id,&client,Wait::default())=>assert!(r.unwrap().is_none()),
        _=wire.recv()=>panic!("A single declaration has no separate peer to check")
    }
    let selected = lib
        .screen(s, Decision::Selected, &[id])
        .await
        .unwrap()
        .value;
    assert!(selected[0].publication.is_none());
}

#[tokio::test(start_paused = true)]
async fn contradictory_ppr_group_preserves_independent_candidates_and_unbound_siblings() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let rows = search(
        &lib,
        s,
        &["PPR:PPR1", "PPR:PPR2"],
        &[draft("PPR1", json!([])), draft("PPR2", json!([]))],
    )
    .await;
    let original = lib
        .search_results(rows.summary.search_id, false, Page::default())
        .unwrap();
    let ids = [
        original[0].candidate_id.unwrap(),
        original[1].candidate_id.unwrap(),
    ];
    lib.screen(s, Decision::Selected, &ids).await.unwrap();
    lib.screen(s, Decision::Excluded, &ids[1..]).await.unwrap();
    let mixed = core(
        json!({"source":"PPR","id":"PPR1","title":"Changed","versionNumber":1,"versionList":{"version":[
      {"source":"PPR","id":"PPR2","versionNumber":2},
      {"source":"PPR","id":"PPR3","versionNumber":3}]}}),
    );
    let h = search(&lib, s, &["PPR:PPR1"], &[mixed]).await;
    assert!(
        lib.search_results(h.summary.search_id, false, Page::default())
            .unwrap()[0]
            .conflict
            .is_some()
    );
    assert_eq!(lib.candidate(ids[1]).unwrap().decision, Decision::Excluded);
    assert_eq!(lib.candidate(ids[0]).unwrap().decision, Decision::Selected);
    assert_ne!(
        lib.candidate(ids[0]).unwrap().candidate_id,
        lib.candidate(ids[1]).unwrap().candidate_id
    );
    let later = search(&lib, s, &["PPR:PPR3"], &[draft("PPR3", json!([]))]).await;
    assert_eq!(later.summary.new_candidates, 1);
    assert!(lib.lookup("PPR:PPR3").unwrap().is_none());
}

#[tokio::test(start_paused = true)]
async fn shared_pmid_from_late_evidence_survives_readmission_and_concurrent_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let rows = search(
        &lib,
        s,
        &["PPR:PPR1", "PPR:PPR2"],
        &[draft("PPR1", json!([])), draft("PPR2", json!([]))],
    )
    .await;
    let original = lib
        .search_results(rows.summary.search_id, false, Page::default())
        .unwrap();
    let ids = [
        original[0].candidate_id.unwrap(),
        original[1].candidate_id.unwrap(),
    ];
    lib.screen(s, Decision::Excluded, &ids[1..]).await.unwrap();
    let mut peers = vec![];
    for ppr in ["PPR1", "PPR2"] {
        let session = lib.create_session(None).unwrap().session_id;
        search(
            &lib,
            session,
            &[&format!("PPR:{ppr}")],
            &[draft(
                ppr,
                json!([{"type":"Preprint of","source":"MED","id":"123"}]),
            )],
        )
        .await;
        peers.push(session);
    }
    let select_one = |sid| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(select(&lib, sid))
    };
    let [a, b] = std::thread::scope(|scope| {
        let left = scope.spawn(|| select_one(peers[0]));
        let right = scope.spawn(|| select_one(peers[1]));
        [left.join().unwrap(), right.join().unwrap()]
    });
    assert_eq!(a, b);
    assert_eq!(lib.candidate(ids[0]).unwrap().decision, Decision::Excluded);
    lib.delete(a, lib.delete_preview(a).unwrap().revision)
        .unwrap();
    let new = lib.screen(s, Decision::Selected, &ids).await.unwrap().value;
    assert!(new[0].paper_id.is_some(), "{new:?}");
    let p = lib.get("PPR:PPR1").unwrap();
    assert_ne!(p.paper_id, a);
    assert_eq!(p.preprints.len(), 2);
    assert_eq!(p.title, "PPR1");
    assert!(lib.lookup("pmid:123").unwrap().is_none());
}

#[tokio::test(start_paused = true)]
async fn a_matching_efetch_doi_without_a_publication_role_cannot_join_two_preprints() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let [a, b] = separate_declarations(&lib, s).await;
    let body=br#"<PubmedArticleSet><PubmedArticle><MedlineCitation><PMID>123</PMID><Article><ArticleTitle>Testing markers</ArticleTitle><ELocationID EIdType="doi">10.1234/Example</ELocationID></Article></MedlineCitation></PubmedArticle></PubmedArticleSet>"#;
    check_pair(&lib, s, a, body).await;
    let done = lib.screen(s, Decision::Selected, &[a]).await.unwrap().value;
    assert_eq!(
        serde_json::to_value(&done[0]).unwrap()["publication"]["reason"],
        "missing_article_role"
    );
    assert!(lib.lookup("pmid:123").unwrap().is_none());
    assert_eq!(lib.candidate(b).unwrap().decision, Decision::Pending);
}

fn citation(
    seed: pages::TargetKey,
    direction: opencitations::Direction,
    limit: Option<u64>,
) -> Query {
    Query::EuropePmcCitation {
        seed,
        direction,
        limit,
    }
}

#[tokio::test(start_paused = true)]
async fn citations_retain_unmatched_and_missing_endpoints_without_creating_candidates() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let query = citation(
        pages::TargetKey::Pmid("31452104".into()),
        opencitations::Direction::References,
        Some(2),
    );
    let raw = json!({"source":"MED","id":"11","match":"N","title":"Unmatched","citedOrder":1});
    let data = json!({"request":{"source":"MED","id":"31452104","offSet":1,"pageSize":2},"hitCount":3,
        "referenceList":{"reference":[raw,{"title":"Unknown","citedOrder":2}]}});
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            let (request, reply) = wire.recv().await.unwrap();
            assert_eq!(
                request.url().path(),
                "/europepmc/webservices/rest/MED/31452104/references"
            );
            let params = request.url().query_pairs().collect::<HashMap<_, _>>();
            assert_eq!(
                (
                    params["page"].as_ref(),
                    params["pageSize"].as_ref(),
                    params["format"].as_ref()
                ),
                ("1", "2", "json")
            );
            reply
                .send(Ok(response(200, data.to_string().as_bytes())))
                .unwrap();
            drop(wire);
        }
    );
    let s = done.unwrap();
    assert_eq!(s.state, State::Partial);
    assert_eq!(
        (s.retrieved, s.relations, s.unresolved_relations, s.valid),
        (2, 2, 2, 0)
    );
    assert!(s.limited);
    assert_eq!(lib.search(id).unwrap().groups[0].total, Some(3));
    let rows = serde_json::to_value(lib.search_relations(id, Page::default()).unwrap()).unwrap();
    assert_eq!(rows[0]["raw"], raw);
    assert_eq!(rows[0]["seed"], "MED:31452104");
    assert_eq!(rows[0]["direction"], "outgoing");
    assert_eq!(rows[1]["problem"], "missing_endpoint");
    assert!(lib.candidates(session, Page::default()).unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn citations_keep_the_native_page_size_and_previous_facts_on_bad_continuations() {
    for (patch, problem) in [
        (json!({}), None),
        (json!({"hitCount":104}), Some(pages::Problem::TotalChanged)),
        (
            json!({"request":{"source":"MED","id":"2","offSet":1,"pageSize":100}}),
            Some(pages::Problem::UnexpectedSeed),
        ),
        (
            json!({"request":{"source":"MED","id":"1","offSet":0,"pageSize":100}}),
            Some(pages::Problem::InvalidResponse),
        ),
        (
            json!({"request":{"source":"MED","id":"1","offSet":1,"pageSize":1}}),
            Some(pages::Problem::InvalidResponse),
        ),
        (
            json!({"citationList":null,"referenceList":{"reference":[{}]}}),
            Some(pages::Problem::InvalidResponse),
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (client, mut wire) = controlled(tmp.path());
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let id = Uuid::new_v4();
        let query = citation(
            pages::TargetKey::EuropePmc("med:1".into()),
            opencitations::Direction::Citations,
            Some(101),
        );
        let (done, ()) = tokio::join!(
            lib.execute_search(session, id, query, &client, Wait::default()),
            async {
                for (page, count) in [(1, 100), (2, 3)] {
                    let (request, reply) =
                        tokio::time::timeout(std::time::Duration::from_secs(3), wire.recv())
                            .await
                            .unwrap()
                            .unwrap();
                    assert_eq!(
                        request.url().path(),
                        "/europepmc/webservices/rest/MED/1/citations"
                    );
                    let params = request.url().query_pairs().collect::<HashMap<_, _>>();
                    assert_eq!(params["page"], page.to_string());
                    assert_eq!(params["pageSize"], "100");
                    let mut data = json!({"request":{"source":"MED","id":"1","offSet":page-1,"pageSize":100},"hitCount":103,
                    "citationList":{"citation":vec![json!({"title":"Missing"});count]}});
                    if page == 2 {
                        assert_eq!(lib.search_status(id).unwrap().relations, 100);
                        for (k, v) in patch.as_object().unwrap() {
                            data[k] = v.clone();
                        }
                    }
                    reply
                        .send(Ok(response(200, data.to_string().as_bytes())))
                        .unwrap();
                }
            }
        );
        let s = done.unwrap();
        let history = lib.search(id).unwrap();
        if let Some(p) = problem {
            assert!(history.groups[0].problems.contains(&p));
            assert_eq!(s.relations, 100);
            assert!(!s.limited);
        } else {
            assert_eq!(
                (s.retrieved, s.relations, s.included),
                (103, 101, Some(101))
            );
            assert!(s.limited);
            let item = lib
                .search_relations(
                    id,
                    Page {
                        offset: 100,
                        limit: 1,
                    },
                )
                .unwrap()
                .remove(0);
            assert_eq!(
                (item.page, item.index, item.direction.as_str()),
                (1, 0, "incoming")
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn citations_replay_repeated_endpoints_in_native_order_after_a_shuffled_batch() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let query = citation(
        pages::TargetKey::EuropePmc("MED:1".into()),
        opencitations::Direction::Citations,
        Some(4),
    );
    let a = json!({"source":"MED","id":"12","doi":"10.1234/X"});
    let b = json!({"source":"PPR","id":"PPR3"});
    let data = json!({"request":{"source":"MED","id":"1","offSet":0,"pageSize":4},"hitCount":4,
        "citationList":{"citation":[a,b,a,{"source":"MED","id":"42"}]}});
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply
                .send(Ok(response(200, data.to_string().as_bytes())))
                .unwrap();
            let (request, reply) =
                tokio::time::timeout(std::time::Duration::from_secs(3), wire.recv())
                    .await
                    .unwrap()
                    .unwrap();
            let params = request.url().query_pairs().collect::<HashMap<_, _>>();
            assert_eq!(
                params["query"],
                "(SRC:MED AND EXT_ID:12) OR (SRC:PPR AND EXT_ID:PPR3) OR (SRC:MED AND EXT_ID:42)"
            );
            assert_eq!(lib.search_status(id).unwrap().unresolved_relations, 4);
            let core = json!({"hitCount":2,"resultList":{"result":[
                {"source":"PPR","id":"PPR3","title":"B"},
                {"source":"MED","id":"12","title":"A"}
            ]}});
            reply
                .send(Ok(response(200, core.to_string().as_bytes())))
                .unwrap();
            drop(wire);
        }
    );
    let s = done.unwrap();
    assert_eq!(
        (
            s.relations,
            s.unresolved_relations,
            s.valid,
            s.distinct_candidates
        ),
        (4, 1, 3, 2)
    );
    let facts = lib.search_relations(id, Page::default()).unwrap();
    let results = lib.search_results(id, false, Page::default()).unwrap();
    assert_eq!(
        results
            .iter()
            .map(|r| r.title.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["A", "B", "A"]
    );
    for (r, f) in results.iter().zip(&facts) {
        assert_eq!(f.result_id, Some(r.result_id));
    }
    assert!(facts[3].result_id.is_none());
    assert_eq!(results[0].candidate_id, results[2].candidate_id);
    assert!(lib.lookup("MED:12").unwrap().is_none());
}

#[tokio::test(start_paused = true)]
async fn citations_keep_disputed_or_incomplete_doi_results_without_resolving_the_fact() {
    for interrupted in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let (client, mut wire) = controlled(tmp.path());
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let id = Uuid::new_v4();
        let query = citation(
            pages::TargetKey::Pmid("1".into()),
            opencitations::Direction::References,
            Some(1),
        );
        let raw = json!({"source":"MED","id":"33","match":"N","doi":"10.1234/X"});
        let data = json!({"request":{"source":"MED","id":"1","offSet":1,"pageSize":1},"hitCount":2,
            "referenceList":{"reference":[raw]}});
        let ppr = json!({"source":"PPR","id":"PPR9","title":"Preprint","doi":"10.1234/x",
            "commentCorrectionList":{"commentCorrection":[{"type":"Preprint of","doi":"10.1234/x","source":"MED","id":"12"}]}});
        let med = json!({"source":"MED","id":"12","title":"Published","doi":"10.1234/X","journalTitle":"Journal",
            "versionList":{"version":[{"source":"PPR","id":"PPR9","doi":"10.1234/x"}]}});
        let (done, ()) = tokio::join!(
            lib.execute_search(session, id, query, &client, Wait::default()),
            async {
                for (n, body) in [
                    data,
                    first(ppr),
                    json!({"hitCount":2,"resultList":{"result":[med]}}),
                ]
                .into_iter()
                .enumerate()
                {
                    let (request, reply) =
                        tokio::time::timeout(std::time::Duration::from_secs(3), wire.recv())
                            .await
                            .unwrap()
                            .unwrap();
                    if n > 0 {
                        let params = request.url().query_pairs().collect::<HashMap<_, _>>();
                        assert_eq!(params["query"], "DOI:\"10.1234/x\"");
                        assert_eq!(params["cursorMark"], if n == 1 { "*" } else { "next+==" });
                        let s = lib.search_status(id).unwrap();
                        assert_eq!(
                            (s.relations, s.unresolved_relations, s.valid),
                            (1, 1, n as u64 - 1)
                        );
                    }
                    reply
                        .send(Ok(response(
                            if interrupted && n == 2 { 404 } else { 200 },
                            body.to_string().as_bytes(),
                        )))
                        .unwrap();
                }
            }
        );
        let s = done.unwrap();
        let count = if interrupted { 1 } else { 2 };
        assert_eq!(s.state, State::Partial);
        assert_eq!(
            (
                s.retrieved,
                s.relations,
                s.unresolved_relations,
                s.valid,
                s.distinct_candidates
            ),
            (1, 1, 1, count, count as i64)
        );
        let facts =
            serde_json::to_value(lib.search_relations(id, Page::default()).unwrap()).unwrap();
        assert_eq!(facts[0]["raw"], raw);
        assert_eq!(
            facts[0]["problem"],
            if interrupted {
                json!({"transport":{"http":404}})
            } else {
                json!("ambiguous_doi")
            }
        );
        assert!(facts[0]["result_id"].is_null());
        let results = lib.search_results(id, false, Page::default()).unwrap();
        for (i, r) in results.iter().enumerate() {
            assert_eq!(facts[0]["verification_results"][i], r.result_id.to_string());
            assert!(r.doi.is_none());
        }
        let ids = results
            .iter()
            .map(|r| r.candidate_id.unwrap())
            .collect::<Vec<_>>();
        assert!(lib.lookup("PPR:PPR9").unwrap().is_none());
        lib.screen(session, Decision::Selected, &ids).await.unwrap();
        assert!(lib.lookup("10.1234/x").unwrap().is_none());
        if !interrupted {
            assert_ne!(
                lib.get("MED:12").unwrap().paper_id,
                lib.get("PPR:PPR9").unwrap().paper_id
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn citations_cancel_during_a_disputed_lookup_keeps_both_the_dispute_and_interruption() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let query = citation(
        pages::TargetKey::Pmid("1".into()),
        opencitations::Direction::References,
        None,
    );
    let wait = Wait::default();
    let cancel = wait.cancel.clone();
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, wait),
        async {
            for body in [
                json!({"request":{"source":"MED","id":"1","offSet":1,"pageSize":100},"hitCount":1,
                "referenceList":{"reference":[{"doi":"10.1234/x"}]}}),
                json!({"hitCount":3,"nextCursorMark":"later","resultList":{"result":[
                    {"source":"MED","id":"12","title":"A","doi":"10.1234/x"},
                    {"source":"PPR","id":"PPR9","title":"B","doi":"10.1234/X"}
                ]}}),
            ] {
                let (_, reply) = wire.recv().await.unwrap();
                reply
                    .send(Ok(response(200, body.to_string().as_bytes())))
                    .unwrap();
            }
            let (_, mut late) = wire.recv().await.unwrap();
            cancel.cancel();
            late.closed().await;
        }
    );
    let s = done.unwrap();
    assert_eq!(s.state, State::Cancelled);
    assert_eq!((s.valid, s.unresolved_relations), (2, 1));
    let history = lib.search(id).unwrap();
    assert!(
        history.groups[0]
            .problems
            .contains(&pages::Problem::AmbiguousDoi)
    );
    assert!(
        history.groups[0]
            .problems
            .contains(&pages::Problem::Transport(
                crate::provider::Failure::Cancelled
            ))
    );
}

#[tokio::test(start_paused = true)]
async fn citations_require_the_expected_direction_even_for_an_empty_page() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let (client, mut wire) = controlled(tmp.path());
    for (container, state) in [
        (json!({"citationList":{"citation":[]}}), State::Completed),
        (json!({"referenceList":{"reference":[]}}), State::Failed),
    ] {
        let query = citation(
            pages::TargetKey::EuropePmc("PPR:PPR97325".into()),
            opencitations::Direction::Citations,
            Some(1),
        );
        let mut data = json!({"version":"6.9","hitCount":0,"request":{"id":"PPR97325","source":"PPR","offSet":0,"pageSize":1}});
        data.as_object_mut()
            .unwrap()
            .extend(container.as_object().unwrap().clone());
        let (done, ()) = tokio::join!(
            lib.execute_search(session, Uuid::new_v4(), query, &client, Wait::default()),
            async {
                let (_, reply) = wire.recv().await.unwrap();
                reply
                    .send(Ok(response(200, data.to_string().as_bytes())))
                    .unwrap();
            }
        );
        assert_eq!(done.unwrap().state, state);
    }
}

fn keyword(scope: openalex::Scope, limit: Option<u64>) -> Query {
    Query::EuropePmcKeyword(Box::new(crate::provider::europe_pmc::Keyword {
        scope,
        search: Some(r#"TITLE:"stem cell" OR ABSTRACT:brain"#.into()),
        from: Some("2024-02-29".into()),
        to: Some("2024-03-01".into()),
        limit,
    }))
}

#[tokio::test(start_paused = true)]
async fn keyword_journal_verifies_native_role_aliases_and_eissn_before_selection() {
    use pages::Problem::*;
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let q = keyword(
        openalex::Scope::Journal {
            source_id: None,
            issn: Some(vec!["10959203".into(), "0028-0836".into()]),
        },
        Some(5),
    );
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, q, &client, Wait::default()),
        async {
            let (request, reply) = wire.recv().await.unwrap();
            let p = request.url().query_pairs().collect::<HashMap<_, _>>();
            assert_eq!(
                p["query"],
                r#"NOT SRC:PPR AND (ISSN:"1095-9203" OR ISSN:"0028-0836") AND (TITLE:"stem cell" OR ABSTRACT:brain) AND FIRST_PDATE:[2024-02-29 TO 2024-03-01]"#
            );
            assert_eq!(p["cursorMark"], "*");
            assert_eq!(p["pageSize"], "5");
            assert_eq!(p["resultType"], "core");
            let journal =
                json!({"journal":{"title":"Science","issn":"0036-8075","essn":"1095-9203"}});
            let body = json!({"hitCount":12,"resultList":{"result":[
                {"source":"MED","id":"10","journalInfo":journal,"title":"Article"},
                {"source":"MED","id":"11","journalInfo":journal,"pubTypeList":{"pubType":["Preprint"]}},
                {"source":"PPR","id":"PPR12","journalInfo":journal},
                {"source":"MED","id":"13","pmid":"15","journalInfo":journal},
                {"source":"MED","id":"14","journalIssn":"1064-3745"}
            ]}});
            reply
                .send(Ok(response(200, body.to_string().as_bytes())))
                .unwrap();
        }
    );
    let done = done.unwrap();
    assert_eq!(done.state, State::Partial);
    assert!(done.limited);
    assert_eq!(
        (done.retrieved, done.valid, done.distinct_candidates),
        (5, 1, 1)
    );
    let rows = lib.search_results(id, false, Page::default()).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.problem).collect::<Vec<_>>(),
        [
            None,
            Some(OutOfScope),
            Some(OutOfScope),
            Some(InvalidResponse),
            Some(OutOfScope)
        ]
    );
    let paper = select(&lib, session).await;
    let p = lib.get("MED:10").unwrap();
    assert_eq!(paper, p.paper_id);
    assert_eq!(p.bibliography.coverage[0].lookup.purpose, "core");
}

#[tokio::test(start_paused = true)]
async fn keyword_preprints_require_ppr_and_keep_revision_and_native_core_coverage() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let q = keyword(openalex::Scope::Preprint, None);
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, q, &client, Wait::default()),
        async {
            let (req, reply) = tokio::time::timeout(std::time::Duration::from_secs(3), wire.recv())
                .await
                .unwrap()
                .unwrap();
            let p = req.url().query_pairs().collect::<HashMap<_, _>>();
            assert_eq!(
                p["query"],
                r#"SRC:PPR AND (TITLE:"stem cell" OR ABSTRACT:brain) AND FIRST_PDATE:[2024-02-29 TO 2024-03-01]"#
            );
            let body = json!({"hitCount":2,"resultList":{"result":[
                {"source":"MED","id":"10","pubTypeList":{"pubType":["Preprint"]}},
                {"source":"PPR","id":"PPR12","title":"Second version","pmid":"10","versionNumber":2,
                 "versionList":{"version":[{"source":"PPR","id":"PPR11","versionNumber":1,"firstPublishDate":"2023-12-25"}]}}
            ]}});
            reply
                .send(Ok(response(200, body.to_string().as_bytes())))
                .unwrap();
        }
    );
    let done = done.unwrap();
    assert_eq!((done.retrieved, done.valid), (2, 1));
    assert_eq!(done.first_problem, Some(pages::Problem::OutOfScope));
    let uuid = select(&lib, session).await;
    let paper = lib.get("PPR:PPR11").unwrap();
    assert_eq!(paper.paper_id, uuid);
    assert!(lib.lookup("pmid:10").unwrap().is_none());
    assert_eq!(
        paper.timeline().first_public,
        Some(EventDate::Day(2023, 12, 25))
    );
    let coverage = &paper.bibliography.coverage[0].lookup;
    assert_eq!(
        coverage.target,
        LookupTarget::Direct(Identifier::EuropePmc("PPR:PPR12".into()))
    );
    assert_eq!(coverage.purpose, "core");
    assert_eq!(coverage.status, LookupStatus::Matched);
}

#[tokio::test(start_paused = true)]
async fn keyword_pagination_preserves_first_page_and_checks_progress_totals_and_size() {
    use pages::Problem::*;
    let first = json!({"source":"PPR","id":"PPR1","title":"First"});
    let second = json!({"source":"PPR","id":"PPR2","title":"Second"});
    for (last, problem, total, retrieved, valid) in [
        (
            json!({"hitCount":4,"nextCursorMark":"*","resultList":{"result":[second]}}),
            NoProgress,
            Some(4),
            2,
            2,
        ),
        (
            json!({"hitCount":4,"nextCursorMark":"c","resultList":{"result":[]}}),
            NoProgress,
            Some(4),
            1,
            1,
        ),
        (
            json!({"hitCount":3,"resultList":{"result":[second]}}),
            TotalChanged,
            None,
            2,
            1,
        ),
        (
            json!({"hitCount":4,"resultList":{"result":[second,second,second]}}),
            TotalExceeded,
            None,
            4,
            1,
        ),
        (
            json!({"error":"malformed","hitCount":0,"resultList":{"result":[]}}),
            InvalidResponse,
            Some(4),
            1,
            1,
        ),
        (
            json!({"hitCount":4,"resultList":{}}),
            InvalidResponse,
            Some(4),
            1,
            1,
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (client, mut wire) = controlled(tmp.path());
        let lib = Library::in_app_dir(tmp.path());
        let session = lib.create_session(None).unwrap().session_id;
        let id = Uuid::new_v4();
        let q = keyword(openalex::Scope::Preprint, Some(3));
        let (done, ()) = tokio::join!(
            lib.execute_search(session, id, q, &client, Wait::default()),
            async {
                for (cursor, size, body) in [
                    (
                        "*",
                        "3",
                        json!({"hitCount":4,"nextCursorMark":"abc+/=","resultList":{"result":[first]}}),
                    ),
                    ("abc+/=", "2", last),
                ] {
                    let (req, reply) =
                        tokio::time::timeout(std::time::Duration::from_secs(5), wire.recv())
                            .await
                            .unwrap()
                            .unwrap();
                    let p = req.url().query_pairs().collect::<HashMap<_, _>>();
                    assert_eq!(p["cursorMark"], cursor);
                    assert_eq!(p["pageSize"], size);
                    reply
                        .send(Ok(response(200, body.to_string().as_bytes())))
                        .unwrap();
                }
            }
        );
        let done = done.unwrap();
        assert_eq!(done.state, State::Partial);
        assert_eq!(done.first_problem, Some(problem));
        assert_eq!((done.retrieved, done.valid), (retrieved, valid));
        let reopened = Library::in_app_dir(tmp.path());
        let g = &reopened.search(id).unwrap().groups[0];
        assert_eq!(g.total, total);
        assert!(g.filter.as_ref().unwrap().contains("SRC:PPR"));
        let results = reopened.search_results(id, false, Page::default()).unwrap();
        assert_eq!(results[0].title.as_deref(), Some("First"));
        assert_eq!(results.len(), valid as usize);
    }
}

#[tokio::test(start_paused = true)]
async fn keyword_raw_limit_counts_overlap_rejections_and_skipped_groups_in_order() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = Uuid::new_v4();
    let mut journals = vec!["1095-9203".to_owned()];
    journals.extend(
        (0..)
            .filter_map(|n| crate::library::normalize_issn(&format!("{n:08}")))
            .take(99),
    );
    journals.push("0036-8075".to_owned());
    journals.extend(
        (10000..)
            .filter_map(|n| crate::library::normalize_issn(&format!("{n:08}")))
            .take(100),
    );
    let q = keyword(
        openalex::Scope::Journal {
            source_id: None,
            issn: Some(journals),
        },
        Some(3),
    );
    let article = json!({"source":"MED","id":"15","title":"Article","journalInfo":{"journal":{"issn":"0036-8075","essn":"1095-9203"}}});
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, q, &client, Wait::default()),
        async {
            for (cursor, size, issn, body) in [
                (
                    "*",
                    "3",
                    "1095-9203",
                    json!({"hitCount":2,"nextCursorMark":"b","resultList":{"result":[article]}}),
                ),
                (
                    "b",
                    "2",
                    "1095-9203",
                    json!({"hitCount":2,"resultList":{"result":[{"source":"MED","id":"34","journalIssn":"0036-8075"}]}}),
                ),
                (
                    "*",
                    "1",
                    "0036-8075",
                    json!({"hitCount":2,"resultList":{"result":[article]}}),
                ),
            ] {
                let (req, reply) =
                    tokio::time::timeout(std::time::Duration::from_secs(5), wire.recv())
                        .await
                        .unwrap()
                        .unwrap();
                let p = req.url().query_pairs().collect::<HashMap<_, _>>();
                assert_eq!(p["cursorMark"], cursor);
                assert_eq!(p["pageSize"], size);
                assert!(p["query"].contains(issn));
                assert!(p["query"].contains("FIRST_PDATE"));
                reply
                    .send(Ok(response(200, body.to_string().as_bytes())))
                    .unwrap();
            }
        }
    );
    let done = done.unwrap();
    assert_eq!(
        (done.retrieved, done.valid, done.distinct_candidates),
        (3, 2, 1)
    );
    assert!(done.limited);
    let groups = lib.search(id).unwrap().groups;
    assert_eq!(
        groups.iter().map(|g| g.total).collect::<Vec<_>>(),
        [Some(2), Some(2), None]
    );
    assert_eq!(groups[2].observed_at, 0);
    let rows = lib.search_results(id, false, Page::default()).unwrap();
    assert_eq!(rows[1].problem, Some(pages::Problem::OutOfScope));
    assert_eq!(rows[0].candidate_id, rows[2].candidate_id);
    assert_eq!((rows[1].page, rows[2].group, rows[2].page), (1, 1, 0));
}

#[tokio::test(start_paused = true)]
async fn untyped_medical_version_peers_do_not_establish_a_shared_publication() {
    for (src, key) in [("MED", "123"), ("PMC", "PMC567")] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let pair = ["PPR1", "PPR2"].map(|id| core(json!({
            "source":"PPR","id":id,"title":id,
            "versionList":{"version":[{"source":src,"id":key,"doi":"10.1234/related"}]},
            "commentCorrectionList":{"commentCorrection":[{"type":"Preprint of","source":src,"id":key,"note":"Link created based on a title-first author match"}]}
        })));
        let h = search(&lib, s, &["PPR:PPR1", "PPR:PPR2"], &pair).await;
        assert_eq!(h.summary.new_candidates, 2);
        let id = select(&lib, s).await;
        let paper = lib.get(&id.to_string()).unwrap();
        let draft = &paper.preprints[0];
        assert!(draft.published_dois.is_empty() && draft.published_ids.is_empty());
        let link = &draft.bibliography.discovery[0]
            .value
            .europe_pmc
            .as_ref()
            .unwrap()
            .versions[0];
        assert_eq!(link.role, crate::library::VersionRole::Related);
        assert_eq!(link.doi.as_deref(), Some("10.1234/related"));
    }
}

#[tokio::test(start_paused = true)]
async fn selecting_a_peer_during_efetch_reuses_its_new_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    let [_, b] = separate_declarations(&lib, s).await;
    let other = lib.create_session(None).unwrap().session_id;
    let mut first = draft(
        "PPR1",
        json!([{"type":"Preprint of","doi":"10.1234/example"}]),
    );
    first["resultList"]["result"][0]["title"] = json!("Testing markers");
    search(&lib, other, &["PPR:PPR1"], &[first]).await;
    let (client, mut wire) = controlled(tmp.path());
    let (out, owner) = tokio::join!(
        lib.verify_candidate(s, b, &client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            let owner = select(&lib, other).await;
            reply.send(Ok(response(200, E_FETCH))).unwrap();
            owner
        }
    );
    out.unwrap();
    let done = lib.screen(s, Decision::Selected, &[b]).await.unwrap().value;
    assert_eq!(done[0].paper_id, Some(owner));
    assert_eq!(lib.list().unwrap().len(), 1);
    assert_eq!(lib.get("pmid:123").unwrap().preprints.len(), 2);
}

#[tokio::test(start_paused = true)]
async fn disjoint_preprint_of_statements_on_one_record_need_confirmation_before_binding() {
    for answer in ["unresolved", "same", "competing"] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::in_app_dir(tmp.path());
        let s = lib.create_session(None).unwrap().session_id;
        let links = json!([{"type":"Preprint of","doi":"10.1234/example"},
            {"type":"Preprint of","source":"MED","id":"123"}]);
        search(&lib, s, &["PPR:PPR1"], &[draft("PPR1", links)]).await;
        let id = lib.candidates(s, Page::default()).unwrap()[0].candidate_id;
        let body = match answer {
            "same" => String::from_utf8_lossy(E_FETCH).into_owned(),
            "competing" => String::from_utf8_lossy(E_FETCH).replace("10.1234/", "10.2345/"),
            _ => "<PubmedArticleSet><PubmedArticle><MedlineCitation><PMID>123</PMID><Article><ArticleTitle>No DOI</ArticleTitle></Article></MedlineCitation></PubmedArticle></PubmedArticleSet>".to_owned(),
        };
        check_pair(&lib, s, id, body.as_bytes()).await;
        let done = lib
            .screen(s, Decision::Selected, &[id])
            .await
            .unwrap()
            .value;
        match answer {
            "same" => {
                assert!(matches!(
                    done[0].publication,
                    Some(PublicationOutcome::Verified { .. })
                ));
                assert_eq!(lib.get("PPR:PPR1").unwrap(), lib.get("pmid:123").unwrap());
            }
            "competing" => {
                assert!(matches!(done[0].outcome, Outcome::Conflict(_)));
                assert!(lib.list().unwrap().is_empty());
            }
            _ => {
                assert!(matches!(
                    done[0].publication,
                    Some(PublicationOutcome::Unresolved { .. })
                ));
                let p = lib.get("PPR:PPR1").unwrap();
                let draft = &p.preprints[0];
                assert!(draft.published_dois.is_empty() && draft.published_ids.is_empty());
                assert_eq!(
                    draft.bibliography.discovery[0]
                        .value
                        .europe_pmc
                        .as_ref()
                        .unwrap()
                        .comments
                        .len(),
                    2
                );
                search(&lib, s, &["MED:123"], &[core(json!({"source":"MED","id":"123","title":"Journal record","journalTitle":"Journal"}))]).await;
                assert!(lib.lookup("pmid:123").unwrap().is_none());
                assert_eq!(lib.candidates(s, Page::default()).unwrap().len(), 2);
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_ppr_peer_alone_cannot_prove_a_med_record_is_formal() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let s = lib.create_session(None).unwrap().session_id;
    search(&lib, s, &["PPR:PPR1"], &[draft("PPR1", json!([]))]).await;
    let paper = select(&lib, s).await;
    let med = core(json!({"source":"MED","id":"123","title":"Unknown role",
        "versionList":{"version":[{"source":"PPR","id":"PPR1"}]}}));
    search(&lib, s, &["MED:123"], &[med]).await;
    assert!(lib.lookup("pmid:123").unwrap().is_none());
    assert_eq!(lib.get("PPR:PPR1").unwrap().paper_id, paper);
    assert_eq!(lib.candidates(s, Page::default()).unwrap().len(), 2);
}

mod medical_completion;
