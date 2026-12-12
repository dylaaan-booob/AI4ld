use super::*;
use crate::library::{EventDate, LookupStatus, LookupTarget};
use serde_json::{Value, json};

async fn search(lib: &Library, session: Uuid, keys: &[&str], replies: &[Value]) -> Search {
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
