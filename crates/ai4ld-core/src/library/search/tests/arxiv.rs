use super::*;
use crate::library::{EventDate, LookupStatus};

fn feed(entries: &str, total: u32) -> String {
    format!(
        r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:os="http://a9.com/-/spec/opensearch/1.1/" xmlns:ax="http://arxiv.org/schemas/atom">
      <id>https://arxiv.org/api/example</id><os:startIndex>0</os:startIndex>
      <os:totalResults>{total}</os:totalResults><os:itemsPerPage>10</os:itemsPerPage>{entries}</feed>"#
    )
}

fn entry(id: &str, title: &str, extra: &str) -> String {
    format!(
        r#"<entry><id>http://arxiv.org/abs/{id}</id><title>{title}</title>
    <published>2017-06-12T17:57:34Z</published>
    <updated>2023-08-02T00:41:18Z</updated>
    <author><name>Alice</name></author><author><name>Bob</name></author>
    <link href="https://arxiv.org/abs/{id}" rel="alternate" type="text/html"/>
    <link href="https://arxiv.org/pdf/{id}" rel="related" type="application/pdf" title="pdf"/>
    {extra}</entry>"#
    )
}

async fn exact(lib: &Library, session: Uuid, ids: &[&str], replies: &[(&str, String)]) -> Search {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let id = Uuid::new_v4();
    let query = Query::ArxivExact {
        id: ids.iter().map(|s| s.to_string()).collect(),
    };
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            for (expected, body) in replies {
                let (request, reply) = wire.recv().await.unwrap();
                assert_eq!(request.url().query_pairs().next().unwrap().1, *expected);
                reply.send(Ok(response(200, body.as_bytes()))).unwrap();
            }
        }
    );
    done.unwrap();
    lib.search(id).unwrap()
}

#[tokio::test(start_paused = true)]
async fn arxiv_exact_preserves_ordered_targets_and_separates_revisions_of_one_record() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let ids = [
        "arXiv:1706.03762v1",
        "https://arxiv.org/abs/1706.03762v1",
        "cond-mat/0207270v2",
        "1706.03762",
    ];
    let first = entry("cond-mat/0207270v2", "Legacy", "") + &entry("1706.03762v1", "First", "");
    let search = exact(
        &lib,
        session,
        &ids,
        &[
            ("1706.03762v1,cond-mat/0207270v2", feed(&first, 2)),
            ("1706.03762", feed(&entry("1706.03762v7", "Latest", ""), 1)),
        ],
    )
    .await;
    assert!(matches!(search.query,Query::ArxivExact{id} if id==ids));
    assert_eq!(search.summary.state, State::Completed);
    assert_eq!(
        (
            search.summary.valid,
            search.summary.confirmed,
            search.summary.distinct_candidates
        ),
        (3, 3, 2)
    );
    let targets = search
        .groups
        .iter()
        .flat_map(|g| &g.targets)
        .collect::<Vec<_>>();
    assert_eq!(targets.len(), 3);
    for (target, key) in targets
        .iter()
        .zip(["1706.03762v1", "cond-mat/0207270v2", "1706.03762"])
    {
        assert_eq!(target.key, pages::TargetKey::Arxiv(key.into()));
        assert_eq!(target.status, LookupStatus::Matched);
    }
    let rows = lib
        .search_results(search.summary.search_id, false, Page::default())
        .unwrap();
    assert_eq!(rows[0].title.as_deref(), Some("Legacy"));
    assert_eq!(rows[1].candidate_id, rows[2].candidate_id);
    let evidence = lib
        .search_result(rows[1].result_id)
        .unwrap()
        .evidence
        .unwrap();
    assert_eq!(evidence.source.record_id, "1706.03762v1");
    assert_eq!(evidence.lookups[0].purpose, "exact:v1");
    let latest = lib
        .search_result(rows[2].result_id)
        .unwrap()
        .evidence
        .unwrap();
    assert_eq!(latest.source.record_id, "1706.03762v7");
    assert_eq!(latest.lookups[0].purpose, "exact");
}

#[tokio::test(start_paused = true)]
async fn arxiv_rejects_wrong_versions_and_unverified_absence() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;

    let key = "1706.03762v1";
    let hit = entry(key, "Early", "");
    for invalid in [
        feed(&entry("1706.03762v7", "Late", ""), 1),
        feed(&entry("1706.03762", "Missing revision", ""), 1),
        feed(&entry("1706.03763v1", "Wrong record", ""), 1),
        feed(&hit, 1).replace(
            "http://arxiv.org/abs/1706.03762v1",
            "http://arxiv.org/api/errors#badid",
        ),
        feed("", 0).replace("0</os:start", "10</os:start"),
        feed("", 0).replace("opensearch/1.1", "opensearch/0.2"),
        feed("", 0).replace("/2005/Atom", "/bad"),
        feed("", 1),
        feed(&hit, 0),
        feed(&hit.repeat(2), 2),
        "<html></html>".into(),
    ] {
        let result = exact(&lib, session, &[key], &[(key, invalid.clone())]).await;
        assert_eq!(result.summary.state, State::Failed, "{invalid}");
        assert_eq!(result.groups[0].targets[0].status, LookupStatus::Failed);
        assert_eq!(result.summary.valid, 0);
        if invalid.contains("1706.03762v7") {
            assert_eq!(
                result.summary.first_problem,
                Some(pages::Problem::RevisionMismatch {
                    target: 0,
                    returned: Some(7)
                })
            );
        }
    }
    let missing = exact(&lib, session, &[key], &[(key, feed("", 0))]).await;
    assert_eq!(missing.groups[0].targets[0].status, LookupStatus::Empty);
    let batch = "1706.03762v1,1706.03764";
    let partial = exact(
        &lib,
        session,
        &[key, "1706.03764"],
        &[(batch, feed(&(hit + &entry("1706.03765v2", "Wrong", "")), 2))],
    )
    .await;
    assert_eq!(partial.summary.state, State::Partial);
    assert_eq!(partial.summary.valid, 1);
    assert_eq!(partial.groups[0].targets[1].status, LookupStatus::Failed);
}

#[tokio::test(start_paused = true)]
async fn arxiv_atom_fields_stay_bound_to_the_observed_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;

    let extra = r#"<summary>First &amp; second</summary><category term="cs.LG"/><category term="cs.CL"/>
    <ax:primary_category term="cs.CL"/><ax:comment>AISTATS 2026</ax:comment>
    <ax:journal_ref>Proceedings</ax:journal_ref>
    <link href="https://arxiv.org/pdf/1706.03762v1" rel="related" type="application/pdf"/>
    <link href="https://example.com/pdf/1706.03762v7" rel="related" type="application/pdf"/>"#;
    let id = "1706.03762";
    let search = exact(
        &lib,
        session,
        &[id],
        &[(id, feed(&entry("1706.03762v7", "Latest", extra), 1))],
    )
    .await;
    let row = lib
        .search_results(search.summary.search_id, false, Page::default())
        .unwrap()
        .remove(0);
    let receipt = lib
        .screen(session, Decision::Selected, &[row.candidate_id.unwrap()])
        .await
        .unwrap();
    assert!(receipt.value[0].completion_id.is_none());
    let p = Library::in_app_dir(tmp.path()).get(id).unwrap();
    let draft = &p.preprints[0];
    assert_eq!(draft.revisions.len(), 1);
    assert_eq!(draft.revisions[0].version, "v7");
    assert_eq!(p.direct_identifiers, [Identifier::Arxiv(id.into())]);
    let b = &p.bibliography;
    assert_eq!(b.authors.as_ref().unwrap().value, ["Alice", "Bob"]);
    assert_eq!(b.abstract_text.as_ref().unwrap().value, "First & second");
    assert_eq!(draft.arxiv_claims.len(), 2);
    let d = &b.discovery[0].value;
    let atom = d.arxiv.as_ref().unwrap();
    assert_eq!(atom.primary_category.as_deref(), Some("cs.CL"));
    assert_eq!(atom.categories, ["cs.LG", "cs.CL"]);
    assert_eq!(atom.claims, draft.arxiv_claims);
    assert_eq!(d.locations.len(), 2);
    assert_eq!(d.locations[1].url, "https://arxiv.org/pdf/1706.03762v7");
    assert!(
        d.locations
            .iter()
            .all(|l| l.version.as_deref() == Some("v7")
                && l.target.as_ref() == Some(&p.primary_identity))
    );
    assert_eq!(p.timeline().first_public, Some(EventDate::Day(2017, 6, 12)));
    assert_eq!(b.dates[0].event.revision, None);
    assert_eq!(b.dates[1].event.revision, Some(7));
    assert_eq!(b.dates[1].event.raw, "2023-08-02T00:41:18Z");
}

#[tokio::test(start_paused = true)]
async fn arxiv_doi_roles_never_transfer_a_foreign_identifier() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;

    let id = "1706.03762";
    for (raw, own, published) in [
        (
            "10.48550/arXiv.1706.03762",
            Some("10.48550/arxiv.1706.03762"),
            None,
        ),
        ("10.1234/Paper", None, Some("10.1234/paper")),
        ("10.48550/arXiv.1706.03763", None, None),
        ("10.48550/arXiv.1706.03762v3", None, None),
        ("invalid", None, None),
    ] {
        let atom = entry("1706.03762v7", "Latest", &format!("<ax:doi>{raw}</ax:doi>"));
        let result = exact(&lib, session, &[id], &[(id, feed(&atom, 1))]).await;
        if own.is_none() && published.is_none() {
            assert_eq!(result.summary.state, State::Failed);
            continue;
        }
        let row = lib
            .search_results(result.summary.search_id, false, Page::default())
            .unwrap()
            .remove(0);
        let e = lib.search_result(row.result_id).unwrap().evidence.unwrap();
        assert_eq!(e.doi.as_deref(), own);
        assert_eq!(e.published_dois, published.into_iter().collect::<Vec<_>>());
    }
}

#[tokio::test(start_paused = true)]
async fn arxiv_latest_book_is_not_a_mix_of_revisions() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;

    use crate::library::{NativePreprint, Publication};
    let id = "1706.03762";
    let v1 = "1706.03762v1";
    let first = exact(
        &lib,
        session,
        &[v1],
        &[(
            v1,
            feed(&entry(v1, "Original", "<summary>Old</summary>"), 1),
        )],
    )
    .await;
    let old = lib
        .search_results(first.summary.search_id, false, Page::default())
        .unwrap()
        .remove(0);
    let updated = entry("1706.03762v7", "Changed", "").replace("<name>Alice</name>", "");
    exact(&lib, session, &[id], &[(id, feed(&updated, 1))]).await;
    let receipt = lib
        .screen(session, Decision::Selected, &[old.candidate_id.unwrap()])
        .await
        .unwrap();
    let obligation = lib
        .completion_status(receipt.value[0].completion_id.unwrap())
        .unwrap();
    assert!(obligation.current.is_none());
    assert_eq!(
        obligation.delivery,
        crate::library::completion::Delivery::Blocked
    );
    let paper = lib.get(id).unwrap();
    assert_eq!(obligation.paper_id, paper.paper_id);
    assert_eq!(paper.title, "Changed");
    assert!(paper.bibliography.abstract_text.is_none());
    assert!(paper.bibliography.authors.is_none());
    assert_eq!(paper.preprints[0].title.as_deref(), Some("Changed"));
    assert_eq!(paper.bibliography.coverage.len(), 2);
    lib.admit(Publication {
        preprint: Some(NativePreprint::Arxiv("1706.03762v9")),
        ..Default::default()
    })
    .unwrap();
    exact(
        &lib,
        session,
        &[v1],
        &[(
            v1,
            feed(&entry(v1, "Original", "<summary>Old</summary>"), 1),
        )],
    )
    .await;
    let current = Library::in_app_dir(tmp.path()).get(id).unwrap();
    assert_eq!(current.title, "Changed");
    assert_eq!(current.preprints[0].revisions.len(), 3);
    assert!(current.bibliography.abstract_text.is_none());
    assert!(current.bibliography.authors.is_none());
    let original = lib.search_result(old.result_id).unwrap().evidence.unwrap();
    assert_eq!(original.title.as_deref(), Some("Original"));
    assert_eq!(original.abstract_text.as_deref(), Some("Old"));
}

#[tokio::test(start_paused = true)]
async fn arxiv_corrects_first_public_without_using_revision_time_as_first_posting() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;

    let id = "1706.03762";
    let original = entry("1706.03762v2", "Draft", "");
    exact(&lib, session, &[id], &[(id, feed(&original, 1))]).await;
    let candidate = lib.candidates(session, Page::default()).unwrap()[0].candidate_id;
    lib.screen(session, Decision::Selected, &[candidate])
        .await
        .unwrap();
    let corrected = entry("1706.03762v3", "Draft", "").replace("2017-06-12", "2017-06-18");
    exact(&lib, session, &[id], &[(id, feed(&corrected, 1))]).await;
    let v2 = "1706.03762v2";
    exact(&lib, session, &[v2], &[(v2, feed(&original, 1))]).await;
    let timeline = lib.get(id).unwrap().timeline();
    assert_eq!(timeline.first_public, Some(EventDate::Day(2017, 6, 18)));
    assert_eq!(timeline.publication_date, timeline.first_public);
    let inverted = corrected
        .replace("v3", "v4")
        .replace("2023-08-02", "2017-06-17");
    exact(&lib, session, &[id], &[(id, feed(&inverted, 1))]).await;
    let timeline = lib.get(id).unwrap().timeline();
    assert_eq!(timeline.first_public, None);
    assert!(
        timeline
            .assessments
            .iter()
            .any(|a| a.first_public == crate::library::DateUse::ContradictedByRevision)
    );
}

#[tokio::test(start_paused = true)]
async fn arxiv_selection_from_v1_follows_the_latest_declaration_and_promotes_in_place() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;

    use crate::library::completion::Mode;
    let v1 = "1706.03762v1";
    let first = exact(
        &lib,
        session,
        &[v1],
        &[(v1, feed(&entry(v1, "Earlier", ""), 1))],
    )
    .await;
    let row = lib
        .search_results(first.summary.search_id, false, Page::default())
        .unwrap()
        .remove(0);
    let receipt = lib
        .screen(session, Decision::Selected, &[row.candidate_id.unwrap()])
        .await
        .unwrap();
    let id = receipt.value[0].paper_id.unwrap();
    let recorded = lib
        .completion_status(
            receipt.value[0]
                .completion_id
                .expect("latest lookup needed"),
        )
        .unwrap();
    assert_eq!(recorded.current.unwrap().provider, "arxiv");
    lib.save_note(id, &lib.read_note(id).unwrap(), "mine")
        .unwrap();
    let latest = feed(
        &entry("1706.03762v7", "Later", "<ax:doi>10.1234/Journal</ax:doi>"),
        1,
    );
    let (client, mut wire) = controlled(tmp.path());
    let task = lib.execute_completion(id, Mode::Complete, &client, Wait::default());
    let (done, ()) = tokio::join!(task, async {
        let (req, reply) = wire.recv().await.unwrap();
        assert_eq!(req.url().query(), Some("id_list=1706.03762"));
        reply.send(Ok(response(200, latest.as_bytes()))).unwrap();
        let (req, reply) = wire.recv().await.unwrap();
        assert_eq!(req.url().host_str(), Some("api.crossref.org"));
        assert!(lib.lookup("10.1234/journal").unwrap().is_none());
        reply.send(Ok(response(200,br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/Journal","type":"journal-article","title":["Publication"],"abstract":"Published abstract"}}"#))).unwrap();
        let (req, reply) = wire.recv().await.unwrap();
        assert_eq!(req.url().host_str(), Some("api.openalex.org"));
        reply
            .send(Ok(response(200, br#"{"meta":{"count":0},"results":[]}"#)))
            .unwrap();
    });
    let summary = done.unwrap();
    assert_eq!(summary.state, State::Completed);
    assert_eq!(summary.attempts.len(), 3);
    let p = lib.get("10.1234/journal").unwrap();
    assert_eq!(p.paper_id, id);
    assert_eq!(p.title, "Publication");
    assert_eq!(p.preprints[0].title.as_deref(), Some("Later"));
    assert_eq!(p.preprints[0].bibliography.coverage.len(), 2);
    assert_eq!(lib.read_note(id).unwrap().markdown, "mine");
    assert_eq!(
        lib.search_result(row.result_id)
            .unwrap()
            .evidence
            .unwrap()
            .title
            .as_deref(),
        Some("Earlier")
    );
    assert!(
        lib.execute_completion(id, Mode::Complete, &client, Wait::default())
            .await
            .unwrap()
            .attempts
            .is_empty()
    );
}

#[tokio::test(start_paused = true)]
async fn arxiv_refresh_rechecks_only_the_requested_purpose_and_chases_new_publication() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;

    use crate::library::completion::{Mode, Refresh};
    let v1 = "1706.03762v1";
    let native = entry(v1, "Original", "<ax:doi>10.48550/arXiv.1706.03762</ax:doi>");
    exact(&lib, session, &[v1], &[(v1, feed(&native, 1))]).await;
    let c = lib.candidates(session, Page::default()).unwrap()[0].candidate_id;
    let id = lib
        .screen(session, Decision::Selected, &[c])
        .await
        .unwrap()
        .value[0]
        .paper_id
        .unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let mode = |id: &str| {
        Mode::Refresh(Refresh {
            arxiv: vec![id.into()],
            ..Default::default()
        })
    };
    let (done, ()) = tokio::join!(
        lib.execute_completion(id, mode(v1), &client, Wait::default()),
        async {
            let (req, reply) = wire.recv().await.unwrap();
            assert_eq!(req.url().query(), Some("id_list=1706.03762v1"));
            reply
                .send(Ok(response(
                    200,
                    feed(&entry("1706.03762v7", "Bad", ""), 1).as_bytes(),
                )))
                .unwrap();
        }
    );
    assert_eq!(done.unwrap().state, State::Failed);
    let old = lib.get(v1).unwrap();
    assert_eq!(old.bibliography.coverage[0].lookup.purpose, "exact:v1");
    assert_eq!(old.title, "Original");
    let (done, ()) = tokio::join!(
        lib.execute_completion(id, mode("1706.03762"), &client, Wait::default()),
        async {
            let (req, reply) = wire.recv().await.unwrap();
            assert_eq!(req.url().query(), Some("id_list=1706.03762"));
            reply
                .send(Ok(response(
                    200,
                    feed(
                        &entry("1706.03762v7", "Later", "<ax:doi>10.1234/pub</ax:doi>"),
                        1,
                    )
                    .as_bytes(),
                )))
                .unwrap();
            let (req, reply) = wire.recv().await.unwrap();
            assert_eq!(req.url().host_str(), Some("api.crossref.org"));
            reply
                .send(Ok(response(404, b"Resource not found.")))
                .unwrap();
        }
    );
    let done = done.unwrap();
    assert_eq!(done.state, State::Completed);
    assert_eq!(done.attempts.len(), 2);
    assert_eq!(done.attempts[1].status, LookupStatus::Empty);
    assert_eq!(lib.get(v1).unwrap().title, "Later");
}

#[tokio::test(start_paused = true)]
async fn arxiv_late_results_cannot_follow_a_reassigned_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;

    use crate::library::{Admission, NativePreprint, Publication};
    let id = "1706.03762";
    let seed = Publication {
        preprint: Some(NativePreprint::Arxiv(id)),
        title: Some("Original"),
        ..Default::default()
    };
    let Admission::Created(p) = lib.admit(seed).unwrap() else {
        panic!()
    };
    for atom in [feed(&entry("1706.03762v7", "Late", ""), 1), feed("", 0)] {
        let (client, mut wire) = controlled(tmp.path());
        let search = Uuid::new_v4();
        let query = Query::ArxivExact {
            id: vec![id.into()],
        };
        let owner = lib.get(id).unwrap().paper_id;
        let (done, created) = tokio::join!(
            lib.execute_search(session, search, query, &client, Wait::default()),
            async {
                let (_, reply) = wire.recv().await.unwrap();
                lib.delete(owner, lib.delete_preview(owner).unwrap().revision)
                    .unwrap();
                let Admission::Created(replacement) = lib.admit(seed).unwrap() else {
                    panic!()
                };
                reply.send(Ok(response(200, atom.as_bytes()))).unwrap();
                replacement
            }
        );
        done.unwrap();
        assert_ne!(p.paper_id, created.paper_id);
        assert_eq!(lib.get(id).unwrap(), created);
    }
}

#[tokio::test(start_paused = true)]
async fn arxiv_official_record_first_checks_competing_claims_and_preserves_representative() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;

    use crate::library::{Admission, Metadata, Publication, PublicationType};
    let formal = Publication {
        doi: Some("10.1234/pub"),
        title: Some("Publication"),
        metadata: Metadata {
            publication_type: Some(PublicationType::Journal),
            ..Default::default()
        },
        ..Default::default()
    };
    let Admission::Created(paper) = lib.admit(formal).unwrap() else {
        panic!()
    };
    lib.save_note(
        paper.paper_id,
        &lib.read_note(paper.paper_id).unwrap(),
        "original",
    )
    .unwrap();
    for id in ["1706.03762", "1706.03763"] {
        let draft = entry(&format!("{id}v2"), "Draft", "<ax:doi>10.1234/Pub</ax:doi>");
        let result = exact(&lib, session, &[id], &[(id, feed(&draft, 1))]).await;
        assert_eq!(result.summary.matched_papers, 1);
        assert_eq!(lib.get(id).unwrap().paper_id, paper.paper_id);
    }
    let current = lib.get("10.1234/pub").unwrap();
    assert_eq!(current.title, "Publication");
    assert_eq!(current.preprints.len(), 2);
    let id = "1706.03762";
    let rival = entry("1706.03762v3", "Rival", "<ax:doi>10.1234/rival</ax:doi>");
    let result = exact(&lib, session, &[id], &[(id, feed(&rival, 1))]).await;
    let row = lib
        .search_results(result.summary.search_id, false, Page::default())
        .unwrap()
        .remove(0);
    assert!(row.conflict.is_some());
    assert_eq!(lib.get(id).unwrap(), current);
    assert_eq!(lib.read_note(paper.paper_id).unwrap().markdown, "original");
}

#[tokio::test(start_paused = true)]
async fn arxiv_corrected_first_posting_replaces_earlier_v1_dates() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;

    let id = "1706.03762";
    let original =
        entry("1706.03762v1", "Draft", "").replace("2023-08-02T00:41:18Z", "2017-06-12T17:57:34Z");
    exact(&lib, session, &[id], &[(id, feed(&original, 1))]).await;
    let candidate = lib.candidates(session, Page::default()).unwrap()[0].candidate_id;
    lib.screen(session, Decision::Selected, &[candidate])
        .await
        .unwrap();
    let corrected = entry("1706.03762v2", "Draft", "").replace("2017-06-12", "2017-06-18");
    exact(&lib, session, &[id], &[(id, feed(&corrected, 1))]).await;
    assert_eq!(
        lib.get(id).unwrap().timeline().first_public,
        Some(EventDate::Day(2017, 6, 18))
    );
}

use crate::provider::arxiv::Keyword;

fn keyword_feed(entries: &str, start: u32, size: u32, total: u32) -> String {
    feed(entries, total)
        .replace(">0</os:startIndex>", &format!(">{start}</os:startIndex>"))
        .replace(
            ">10</os:itemsPerPage>",
            &format!(">{size}</os:itemsPerPage>"),
        )
}

#[tokio::test(start_paused = true)]
async fn arxiv_keyword_wraps_the_entire_expression_and_records_the_actual_request() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let (client, mut wire) = controlled(tmp.path());
    let id = Uuid::new_v4();
    let expression = r#"ti:"neural nets" OR (au:Vaswani ANDNOT abs:survey)"#;
    let filter =
        format!("({expression}) AND cat:cs.LG AND submittedDate:[201706010000 TO 201706302359]");
    let query = Query::ArxivKeyword(Box::new(Keyword {
        search: Some(expression.into()),
        category: Some("cs.LG".into()),
        from: Some("2017-06-01".into()),
        to: Some("2017-06-30".into()),
        sort_by: Some("submittedDate".into()),
        sort_order: Some("descending".into()),
        limit: Some(1),
    }));
    let (done, ()) = tokio::join!(
        lib.execute_search(session, id, query, &client, Wait::default()),
        async {
            let (request, reply) = wire.recv().await.unwrap();
            assert_eq!(request.url().host_str(), Some("export.arxiv.org"));
            assert_eq!(request.url().path(), "/api/query");
            assert_eq!(request.headers()["accept"], "application/atom+xml");
            let params = request.url().query_pairs().collect::<HashMap<_, _>>();
            assert_eq!(params["search_query"], filter);
            assert_eq!(params["sortBy"], "submittedDate");
            assert_eq!(params["sortOrder"], "descending");
            assert_eq!(params["start"], "0");
            assert_eq!(params["max_results"], "1");
            let atom = entry(
                "1706.03762v7",
                "Latest",
                r#"<category term="cs.CL"/><category term="cs.LG"/><ax:primary_category term="cs.CL"/>"#,
            );
            reply
                .send(Ok(response(200, keyword_feed(&atom, 0, 1, 4).as_bytes())))
                .unwrap();
        }
    );
    let done = done.unwrap();
    assert_eq!(done.state, State::Completed);
    assert_eq!(
        (done.valid, done.new_candidates, done.limited),
        (1, 1, true)
    );
    let search = lib.search(id).unwrap();
    assert!(matches!(search.query,Query::ArxivKeyword(q) if q.search.as_deref()==Some(expression)));
    assert_eq!(search.groups[0].filter.as_ref(), Some(&filter));
    assert_eq!(search.groups[0].total, Some(4));
    let row = lib
        .search_results(id, false, Page::default())
        .unwrap()
        .remove(0);
    let evidence = lib.search_result(row.result_id).unwrap().evidence.unwrap();
    assert_eq!(evidence.source.record_id, "1706.03762v7");
    assert_eq!(
        evidence.discovery.arxiv.unwrap().categories,
        ["cs.CL", "cs.LG"]
    );
}

async fn keyword_search(
    lib: &Library,
    session: Uuid,
    keyword: Keyword,
    pages: &[(u64, u64, String)],
) -> Search {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let id = Uuid::new_v4();
    let task = lib.execute_search(
        session,
        id,
        Query::ArxivKeyword(Box::new(keyword)),
        &client,
        Wait::default(),
    );
    tokio::pin!(task);
    for (start, size, body) in pages {
        let (request, reply) = tokio::select! {
            result=&mut task => panic!("missing page starting at {start}: {result:?}"),
            call=wire.recv()=>call.unwrap()
        };
        let params = request.url().query_pairs().collect::<HashMap<_, _>>();
        assert_eq!(params["start"], start.to_string());
        assert_eq!(params["max_results"], size.to_string());
        reply.send(Ok(response(200, body.as_bytes()))).unwrap();
    }
    tokio::select! {
        result=&mut task=>result.unwrap(),
        call=wire.recv()=>panic!("unexpected page {:?}",call.unwrap().0.url())
    };
    lib.search(id).unwrap()
}

#[tokio::test(start_paused = true)]
async fn arxiv_keyword_counts_occurrences_even_when_rejected_or_repeated() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let category = r#"<category term="cs.LG"/>"#;
    let first = entry("1706.03762v1", "First", category);
    let a = first.clone() + &entry("1706.03763v1", "Other", r#"<category term="cs.AI"/>"#);
    let b = first
        + &entry("1706.03764", "Missing revision", category)
        + &entry("bad", "Bad ID", category)
        + &entry("1706.03765v2", "Second", category);
    let search = keyword_search(
        &lib,
        session,
        Keyword {
            category: Some("cs.LG".into()),
            limit: Some(6),
            ..Default::default()
        },
        &[
            (0, 6, keyword_feed(&a, 0, 6, 8)),
            (2, 4, keyword_feed(&b, 2, 4, 8)),
        ],
    )
    .await;
    let s = search.summary;
    assert_eq!(s.state, State::Partial);
    assert_eq!(
        (
            s.retrieved,
            s.valid,
            s.confirmed,
            s.new_candidates,
            s.distinct_candidates,
            s.limited
        ),
        (6, 3, 3, 2, 2, true)
    );
    assert_eq!(search.groups[0].total, Some(8));
    let rows = lib
        .search_results(s.search_id, false, Page::default())
        .unwrap();
    assert_eq!(rows[1].problem, Some(pages::Problem::OutOfScope));
    assert_eq!(rows[2].problem, Some(pages::Problem::Duplicate));
    assert_eq!(rows[2].candidate_id, rows[0].candidate_id);
    assert!(
        rows[3..5]
            .iter()
            .all(|r| r.candidate_id.is_none() && r.problem.is_some())
    );
    assert_eq!((rows[5].page, rows[5].index), (1, 3));
    let short = lib
        .search_results(
            s.search_id,
            true,
            Page {
                offset: 1,
                limit: 1,
            },
        )
        .unwrap();
    assert_eq!(short[0].title.as_deref(), Some("Second"));
}

#[tokio::test(start_paused = true)]
async fn arxiv_keyword_reports_broken_pagination_without_losing_successful_pages() {
    use pages::Problem::*;
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let first = entry("1706.03762v1", "First", r#"<category term="cs.LG"/>"#);
    let other = entry("1706.03763v1", "Other", r#"<category term="cs.LG"/>"#);
    let query = Keyword {
        category: Some("cs.LG".into()),
        ..Default::default()
    };
    for (second, problem) in [
        (keyword_feed(&other, 0, 1000, 3), InvalidResponse),
        (keyword_feed(&other, 1, 1000, 4), TotalChanged),
        (keyword_feed(&other, 1, 0, 3), InvalidResponse),
        (
            keyword_feed(&other, 1, 1000, 3).replace("opensearch/1.1", "opensearch/0.2"),
            InvalidResponse,
        ),
        (keyword_feed(&other.repeat(3), 1, 1000, 3), TotalExceeded),
        (keyword_feed("", 1, 1000, 3), NoProgress),
        (keyword_feed(&first, 1, 1000, 3), NoProgress),
        (
            keyword_feed(
                &first.replace(
                    "arxiv.org/abs/1706.03762v1",
                    "arxiv.org/api/errors#badquery",
                ),
                1,
                1000,
                3,
            ),
            InvalidResponse,
        ),
    ] {
        let search = keyword_search(
            &lib,
            session,
            query.clone(),
            &[
                (0, 1000, keyword_feed(&first, 0, 1000, 3)),
                (1, 1000, second),
            ],
        )
        .await;
        assert_eq!(search.summary.state, State::Partial);
        assert!(search.groups[0].problems.contains(&problem));
        assert_eq!(search.summary.distinct_candidates, 1);
        let rows = lib
            .search_results(search.summary.search_id, false, Page::default())
            .unwrap();
        assert_eq!(rows[0].title.as_deref(), Some("First"));
        if problem == TotalChanged {
            assert_eq!(search.groups[0].total, None);
        }
        if search.groups[0].problems.contains(&Duplicate) {
            assert_eq!(rows.len(), 2);
        }
    }
    let good = keyword_search(
        &lib,
        session,
        query,
        &[
            (0, 1000, keyword_feed(&first, 0, 1000, 2)),
            (1, 1000, keyword_feed(&other, 1, 1000, 2)),
        ],
    )
    .await;
    assert_eq!(
        (good.summary.state, good.summary.valid, good.summary.limited),
        (State::Completed, 2, false)
    );
}

#[tokio::test(start_paused = true)]
async fn arxiv_keyword_stops_at_the_native_window_even_without_a_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let pages = (0..30)
        .map(|n| {
            let rows = entry(&format!("1706.{n:05}v1"), "Verified", "") + &"<entry/>".repeat(999);
            (
                u64::from(n) * 1000,
                1000,
                keyword_feed(&rows, n * 1000, 1000, 30001),
            )
        })
        .collect::<Vec<_>>();
    let search = keyword_search(
        &lib,
        session,
        Keyword {
            from: Some("2017-06-12".into()),
            ..Default::default()
        },
        &pages,
    )
    .await;
    assert_eq!(
        (
            search.summary.state,
            search.summary.retrieved,
            search.summary.valid,
            search.summary.limited
        ),
        (State::Partial, 30000, 30, false)
    );
    assert_eq!(
        search.groups[0].filter.as_deref(),
        Some("submittedDate:[201706120000 TO 999912312359]")
    );
    assert!(
        search.groups[0]
            .problems
            .contains(&pages::Problem::NativeWindow)
    );
}

#[tokio::test(start_paused = true)]
async fn arxiv_keyword_rejects_invalid_conditions_before_recording_or_network() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let (client, mut wire) = controlled(tmp.path());
    let base = Keyword {
        category: Some("cs.LG".into()),
        ..Default::default()
    };
    for query in [
        Keyword::default(),
        Keyword {
            limit: Some(0),
            ..base.clone()
        },
        Keyword {
            category: Some("cs.LG OR cat:cs.AI".into()),
            ..Default::default()
        },
        Keyword {
            category: Some("".into()),
            ..Default::default()
        },
        Keyword {
            sort_order: Some("desc".into()),
            ..base.clone()
        },
        Keyword {
            sort_by: Some("publication_date".into()),
            ..base.clone()
        },
        Keyword {
            from: Some("2017-02-29".into()),
            ..base.clone()
        },
        Keyword {
            from: Some("2018-02-01".into()),
            to: Some("2017-02-01".into()),
            ..base.clone()
        },
    ]
    .into_iter()
    .chain(
        [
            " ",
            "ti:x) OR (au:y",
            "au:\"incomplete",
            "x\\",
            "()",
            "ti:x OR",
            "AND au:y",
        ]
        .map(|text| Keyword {
            search: Some(text.into()),
            ..base.clone()
        }),
    ) {
        let request = lib.execute_search(
            session,
            Uuid::new_v4(),
            Query::ArxivKeyword(Box::new(query)),
            &client,
            Wait::default(),
        );
        tokio::select! {
            result=request=>assert_eq!(result.unwrap_err().kind,ErrorKind::InvalidQuery),
            _=wire.recv()=>panic!("invalid keyword reached the provider"),
        }
    }
    assert!(
        lib.search_history(session, Page::default())
            .unwrap()
            .is_empty()
    );
}

#[tokio::test(start_paused = true)]
async fn arxiv_keyword_shares_pacing_and_candidate_with_exact_and_completion() {
    use crate::library::completion::Mode;
    use tokio::time::{Duration, Instant};
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let (client, mut wire) = controlled(tmp.path());
    let id = Uuid::new_v4();
    let keyword = || {
        Query::ArxivKeyword(Box::new(Keyword {
            to: Some("2017-06-12".into()),
            limit: Some(1),
            ..Default::default()
        }))
    };
    let flow = async {
        lib.execute_search(session, id, keyword(), &client, Wait::default())
            .await
            .unwrap();
        let c = lib.candidates(session, Page::default()).unwrap()[0].candidate_id;
        let exact = Query::ArxivExact {
            id: vec!["1706.03762v1".into()],
        };
        let found = lib
            .execute_search(session, Uuid::new_v4(), exact, &client, Wait::default())
            .await
            .unwrap();
        assert_eq!(found.new_candidates, 0);
        let receipt = lib.screen(session, Decision::Selected, &[c]).await.unwrap();
        let paper = receipt.value[0].paper_id.unwrap();
        let done = lib
            .execute_completion(paper, Mode::Complete, &client, Wait::default())
            .await
            .unwrap();
        assert_eq!(done.state, State::Completed);
        assert_eq!(lib.get("1706.03762").unwrap().title, "Updated");
        let latest = lib
            .execute_search(session, Uuid::new_v4(), keyword(), &client, Wait::default())
            .await
            .unwrap();
        assert_eq!((latest.new_candidates, latest.matched_papers), (0, 1));
        let reopened = Library::in_app_dir(tmp.path());
        assert_eq!(reopened.get("1706.03762").unwrap().title, "Later");
        assert_eq!(
            reopened
                .search_history(session, Page::default())
                .unwrap()
                .len(),
            3
        );
        let rows = reopened.search_results(id, true, Page::default()).unwrap();
        assert_eq!(rows[0].title.as_deref(), Some("Initial"));
        assert_eq!(rows[0].candidate_id, Some(c));
        assert_eq!(
            reopened.candidates(session, Page::default()).unwrap()[0].decision,
            Decision::Selected
        );
    };
    let replies = async {
        let mut last: Option<Instant> = None;
        for (field, value, version, title) in [
            (
                "search_query",
                "submittedDate:[199101010000 TO 201706122359]",
                1,
                "Initial",
            ),
            ("id_list", "1706.03762v1", 1, "Initial"),
            ("id_list", "1706.03762", 2, "Updated"),
            (
                "search_query",
                "submittedDate:[199101010000 TO 201706122359]",
                3,
                "Later",
            ),
        ] {
            let (req, reply) = wire.recv().await.unwrap();
            if let Some(time) = last {
                assert!(time.elapsed() >= Duration::from_secs(3));
            }
            last = Some(Instant::now());
            assert!(
                req.url()
                    .query_pairs()
                    .any(|(k, v)| k == field && v == value)
            );
            let row = entry(
                &format!("1706.03762v{version}"),
                title,
                r#"<category term="cs.LG"/>"#,
            );
            reply
                .send(Ok(response(200, keyword_feed(&row, 0, 1, 1).as_bytes())))
                .unwrap();
        }
    };
    tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(flow, replies)
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn arxiv_keyword_continues_after_a_rejected_page_with_new_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let a = entry(
        "1706.03762v1",
        "Wrong category",
        r#"<category term="cs.AI"/>"#,
    );
    let b = entry("1706.03763v1", "In scope", r#"<category term="cs.LG"/>"#);
    let search = keyword_search(
        &lib,
        session,
        Keyword {
            category: Some("cs.LG".into()),
            limit: Some(2),
            ..Default::default()
        },
        &[
            (0, 2, keyword_feed(&a, 0, 2, 3)),
            (1, 1, keyword_feed(&b, 1, 1, 3)),
        ],
    )
    .await;
    assert_eq!(
        (
            search.summary.state,
            search.summary.retrieved,
            search.summary.valid,
            search.summary.limited
        ),
        (State::Partial, 2, 1, true)
    );
}
