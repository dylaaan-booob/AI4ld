use super::*;
use crate::library::*;
use crate::provider::{Field, access, fixture::*};

#[tokio::test(start_paused = true)]
async fn single_doi_uses_current_access_and_matches_the_records_own_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    access::update_in(
        tmp.path(),
        Field::CrossrefMailto,
        Some("test@example.org".into()),
    )
    .unwrap();
    let query = Exact::new(&[
        " https://doi.org/10.1234/Ab ".into(),
        "doi:10.1234/AB".into(),
    ])
    .unwrap();
    let mut pages = vec![];
    let (groups, ()) = tokio::join!(
        query.fetch(&client, Wait::default(), |p| {
            pages.push(p.clone());
            Ok(())
        }),
        async {
            let (req, reply) = wire.recv().await.unwrap();
            assert_eq!(
                req.url().as_str(),
                "https://api.crossref.org/works/10.1234%2Fab?mailto=test%40example.org"
            );
            reply.send(Ok(response(200,br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/AB","title":["Field evidence"]}}"#))).unwrap();
        }
    );
    let groups = groups.unwrap();
    assert_eq!(groups[0].targets.len(), 1);
    assert_eq!(groups[0].targets[0].status, LookupStatus::Matched);
    let record = pages[0].rows[0].evidence.as_ref().unwrap();
    assert_eq!(record.title.as_deref(), Some("Field evidence"));
    assert_eq!(record.source.record_id, "10.1234/ab");
    assert_eq!(record.source.provider, "crossref");
    let lib = Library::in_app_dir(tmp.path());
    record.with_publication(|r| lib.admit(r)).unwrap();
    assert_eq!(
        lib.get("10.1234/Ab").unwrap().bibliography.doi_spellings,
        ["10.1234/AB", "10.1234/Ab"]
    );
    assert!(record.source.observed_at > 0);
    assert!(Exact::new(&[]).is_err());
    assert!(Exact::new(&["no doi".into()]).is_err());
}
const TARGETS: &[&str] = &["10.1234/a", "10.1234/b", "10.1234/c"];
async fn probe(
    input: &[&str],
    replies: &[(u16, &'static [u8])],
) -> (Vec<Group>, Vec<Page>, Vec<reqwest::Url>) {
    let tmp = tempfile::tempdir().unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let query = Exact::new(&input.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
    let mut pages = vec![];
    let mut requests = vec![];
    let (groups, ()) = tokio::join!(
        query.fetch(&client, Wait::default(), |p| {
            pages.push(p.clone());
            Ok(())
        }),
        async {
            for (status, body) in replies {
                let (req, reply) =
                    tokio::time::timeout(std::time::Duration::from_secs(10), wire.recv())
                        .await
                        .unwrap()
                        .unwrap();
                requests.push(req.url().clone());
                reply.send(Ok(response(*status, body))).unwrap();
            }
        }
    );
    (groups.unwrap(), pages, requests)
}

const FIRST:&[u8]=br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/B"}],"total-results":2,"next-cursor":"next+/="}}"#;
#[tokio::test(start_paused = true)]
async fn filter_preserves_native_order_retries_only_the_next_page_and_proves_absence() {
    let (groups,pages,requests)=probe(TARGETS,&[(200,FIRST),(503,b"busy"),(200,br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/a"}],"total-results":2}}"#)]).await;
    assert_eq!(requests[0].path(), "/works");
    assert!(
        requests[0]
            .query_pairs()
            .any(|(k, v)| k == "filter" && v == "doi:10.1234/a,doi:10.1234/b,doi:10.1234/c")
    );
    assert!(
        requests[1]
            .query_pairs()
            .any(|(k, v)| k == "cursor" && v == "next+/=")
    );
    assert_eq!(requests[1], requests[2]);
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].rows[0].doi.as_deref(), Some("10.1234/b"));
    assert_eq!(pages[1].rows[0].doi.as_deref(), Some("10.1234/a"));
    assert_eq!(groups[0].total, Some(2));
    assert_eq!(groups[0].retrieved, 2);
    assert_eq!(
        groups[0]
            .targets
            .iter()
            .map(|t| t.status)
            .collect::<Vec<_>>(),
        [
            LookupStatus::Matched,
            LookupStatus::Matched,
            LookupStatus::Empty
        ]
    );
}
#[tokio::test(start_paused = true)]
async fn interruptions_and_bad_pages_keep_confirmed_rows_and_leave_missing_targets_retryable() {
    use Problem::*;
    for (reply,error) in [
        ((403,b"" as &[u8]),Transport(Failure::NoAccess)),
        ((404,b"Resource not found."),Transport(Failure::Http(404))),
        ((200,br#"{"status":"error","message-type":"work-list","message":{"items":[],"total-results":0}}"#),InvalidResponse),
        ((200,br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/a"}],"total-results":3}}"#),TotalChanged),
        ((200,br#"{"status":"ok","message-type":"work-list","message":{"items":[{},{}],"total-results":2}}"#),TotalExceeded),
        ((200,br#"{"status":"ok","message-type":"work-list","message":{"items":[],"total-results":2,"next-cursor":"new"}}"#),NoProgress),
        ((200,br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/B"}],"total-results":2}}"#),Duplicate),
        ((200,br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/X"}],"total-results":2}}"#),UnexpectedDoi),
        ((200,br#"{"status":"ok","message-type":"work-list","message":{"items":[{}],"total-results":2}}"#),MissingDoi),
    ] {
        let (groups,pages,_)=probe(TARGETS,&[(200,FIRST),reply]).await;
        assert!(pages[0].rows[0].evidence.is_some());
        let group=&groups[0];
        assert!(group.problems.contains(&error),"{group:?}");
        assert_eq!(group.targets[2].status,LookupStatus::Partial);
        assert!(group.targets.iter().all(|t|t.status!=LookupStatus::Empty));
        if matches!(error,Duplicate|UnexpectedDoi|MissingDoi){
            assert_eq!(pages[1].rows[0].problem,Some(error));
            assert!(pages[1].rows[0].evidence.is_none());
        }
    }
}
#[tokio::test(start_paused = true)]
async fn a_repeated_cursor_or_cancelled_consumer_stops_after_the_committed_page() {
    let tmp = tempfile::tempdir().unwrap();
    for cancel in [true, false] {
        let (client, mut wire) = controlled(tmp.path());
        let query = Exact::new(&TARGETS.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
        let wait = Wait::default();
        let token = wait.cancel.clone();
        let (groups, ()) = tokio::join!(
            query.fetch(&client, wait, |_| {
                if cancel {
                    token.cancel()
                }
                Ok(())
            }),
            async {
                let (_, reply) = wire.recv().await.unwrap();
                reply.send(Ok(response(200,br#"{"status":"ok","message-type":"work-list","message":{"items":[{"DOI":"10.1234/a"}],"total-results":2,"next-cursor":"*"}}"#))).unwrap();
            }
        );
        let groups = groups.unwrap();
        assert_eq!(groups[0].retrieved, 1);
        if cancel {
            assert_eq!(groups[0].targets[1].status, LookupStatus::Cancelled);
        } else {
            assert_eq!(groups[0].problems, [Problem::NoProgress]);
            assert_eq!(groups[0].targets[1].status, LookupStatus::Partial);
        }
    }
}
#[tokio::test(start_paused = true)]
async fn groups_bound_encoded_filter_bytes_and_use_singletons_for_reserved_delimiters() {
    let a = format!("10.1234/{}", "+".repeat(1100));
    let b = format!("10.1234/{}", "&".repeat(1100));
    let single=br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/a,doi:10.1234/injected"}}"#;
    let empty =
        br#"{"status":"ok","message-type":"work-list","message":{"items":[],"total-results":0}}"#;
    let (_, _, requests) = probe(
        &[
            "10.1234/a,doi:10.1234/injected",
            "10.1234/b",
            &a,
            &b,
            "10.1234/c",
        ],
        &[(200, single), (200, empty), (200, empty)],
    )
    .await;
    assert!(requests[0].path().contains("%2Fa,doi:"));
    for url in &requests[1..] {
        assert_eq!(url.path(), "/works");
        assert!(url.as_str().len() < 8192);
    }
}
#[tokio::test(start_paused = true)]
async fn only_the_single_work_not_found_response_can_confirm_a_404() {
    for (body, status) in [
        (b"Resource not found." as &[u8], LookupStatus::Empty),
        (b"edge: not found", LookupStatus::Failed),
    ] {
        let (groups, pages, _) = probe(&TARGETS[..1], &[(404, body)]).await;
        assert_eq!(groups[0].targets[0].status, status);
        assert!(pages.iter().all(|p| p.rows.is_empty()));
        assert_eq!(
            groups[0].total,
            (status == LookupStatus::Empty).then_some(0)
        );
    }
}
async fn single(body: &'static [u8]) -> Evidence {
    let (_, mut pages, _) = probe(&TARGETS[..1], &[(200, body)]).await;
    pages.remove(0).rows.remove(0).evidence.unwrap()
}

#[tokio::test]
async fn targeted_update_retains_jats_authors_source_and_exact_observation_across_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(tmp.path());
    let Admission::Created(original) = library
        .admit(Publication {
            doi: Some(TARGETS[0]),
            title: Some("Known work"),
            ..Publication::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let record=single(br#"{"status":"ok","message-type":"work","message":{
        "DOI":"10.1234/A","title":["Known work"],"type":"journal-article",
        "author":[{"given":"Ada","family":"Lovelace"},{"name":"Research Group"}],
        "abstract":"<jats:abstract><jats:title>Results</jats:title><jats:p>A <jats:italic>finding</jats:italic> &amp; discussion.</jats:p></jats:abstract>",
        "container-title":["Nature"],"ISSN":["0028-0836"],"issn-type":[{"value":"1476-4687","type":"electronic"}],
        "volume":"12","issue":"3","page":"33-37","article-number":"42","is-referenced-by-count":7
    }}"#).await;
    assert!(matches!(
        record
            .with_publication(|r| library.complete(original.paper_id, r))
            .unwrap(),
        Admission::Supplemented { .. }
    ));
    let reopened = Library::in_app_dir(tmp.path()).get(TARGETS[0]).unwrap();
    let b = reopened.bibliography;
    assert_eq!(b.publication_type.unwrap().value, PublicationType::Journal);
    assert_eq!(b.authors.unwrap().value, ["Ada Lovelace", "Research Group"]);
    assert_eq!(
        b.abstract_text.unwrap().value,
        "Results\nA finding & discussion."
    );
    assert_eq!(b.source_name.unwrap().value, "Nature");
    assert_eq!(
        b.issns.iter().map(|s| s.value.as_str()).collect::<Vec<_>>(),
        ["0028-0836", "1476-4687"]
    );
    assert_eq!(b.volume.unwrap().value, "12");
    assert_eq!(b.issue.unwrap().value, "3");
    assert_eq!(b.pages.unwrap().value, "33-37");
    assert_eq!(b.article_number.unwrap().value, "42");
    assert_eq!(b.citation_counts["crossref"].count, 7);
    assert_eq!(b.coverage.len(), 1);
    assert_eq!(b.coverage[0].source, record.source);
    assert_eq!(b.coverage[0].lookup.purpose, "exact");
    assert_eq!(b.coverage[0].lookup.status, LookupStatus::Matched);
}
#[tokio::test]
async fn a_draft_and_its_formal_record_keep_independent_dates_and_version_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(tmp.path());
    let draft=single(br#"{"status":"ok","message-type":"work","message":{
        "DOI":"10.1234/a","title":["Draft"],"type":"posted-content","subtype":"preprint",
        "posted":{"date-parts":[[2018,5,4]]},"version":"2",
        "relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/b"}],"is-version-of":[{"id-type":"doi","id":"10.1234/c"}]},
        "reference":[{"DOI":"10.1234/d"}]
    }}"#).await;
    let Admission::Created(paper) = draft.with_publication(|r| library.admit(r)).unwrap() else {
        panic!()
    };
    assert_eq!(paper.preprints.len(), 1);
    assert_eq!(
        paper.preprints[0].published_dois,
        [Identifier::Doi("10.1234/b".into())]
    );
    assert!(paper.timeline().first_public.is_none());
    assert!(library.lookup("10.1234/b").unwrap().is_none());
    let (_,pages,_)=probe(&["10.1234/b"],&[(200,br#"{"status":"ok","message-type":"work","message":{
        "DOI":"10.1234/b","title":["Article"],"type":"journal-article",
        "accepted":{"date-parts":[[2019]]},"published-print":{"date-parts":[[2020,8]]},
        "published-online":{"date-parts":[[2020,7,21]]},"issued":{"date-parts":[[2020]]},
        "relation":{"has-preprint":[{"id-type":"doi","id":"10.1234/a"},{"id-type":"doi","id":"10.1234/z"}]}
    }}"#)]).await;
    let article = pages[0].rows[0].evidence.as_ref().unwrap();
    assert!(matches!(
        article
            .with_publication(|r| library.complete(paper.paper_id, r))
            .unwrap(),
        Admission::Promoted { .. }
    ));
    let saved = library.get("10.1234/a").unwrap();
    assert_eq!(saved.bibliography.has_preprints.len(), 2);
    assert_eq!(saved.bibliography.dates.len(), 4);
    assert_eq!(
        saved.timeline().first_public,
        Some(EventDate::Day(2020, 7, 21))
    );
    assert_eq!(
        saved.timeline().publication_date,
        Some(EventDate::Month(2020, 8))
    );
    assert!(
        saved.preprints[0]
            .bibliography
            .relations
            .iter()
            .any(|r| r.value.kind == "is-version-of")
    );
    assert!(
        saved.preprints[0]
            .bibliography
            .relations
            .iter()
            .any(|r| r.value.kind == "reference" && r.value.target == "10.1234/d")
    );
    let date = &saved.preprints[0].bibliography.dates[0].event;
    assert_eq!(date.label, "posted");
    assert_eq!(date.revision, Some(2));
    assert!(!date.first_version);
}
#[tokio::test]
async fn partial_source_fields_keep_their_positions_and_never_replace_complete_values() {
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(tmp.path());
    let record=single(br#"{"status":"ok","message-type":"work","message":{
        "DOI":"10.1234/a","title":["Sample"],"type":"posted-content",
        "author":[{"name":"A"},{},{"name":"Z"}],"abstract":"<jats:p>Incomplete",
        "reference":[{"unstructured":"Original reference"},{"DOI":"10.1234/ref"}],
        "link":[{"URL":"https://example.org/article.pdf","content-type":"application/pdf; charset=utf-8","content-version":"vor"},
                {"URL":"https://example.org/x.pdf?token=temporary","content-type":"application/pdf"},
                {"URL":"https://example.org/pre.pdf","content-type":"application/pdf","content-version":"am"}],
        "resource":{"primary":{"URL":"https://example.org/article"}},
        "URL":"https://doi.org/10.1234/a"
    }}"#).await;
    assert_eq!(record.publication_type, None);
    let Admission::Created(paper) = record.with_publication(|r| library.admit(r)).unwrap() else {
        panic!()
    };
    let b = library.get("10.1234/a").unwrap().bibliography;
    assert!(b.authors.is_none() && b.abstract_text.is_none());
    let facts = &b.discovery[0];
    assert_eq!(facts.source.as_ref(), Some(&record.source));
    assert_eq!(facts.value.raw_type.as_deref(), Some("posted-content"));
    assert_eq!(
        facts.value.partial_authors,
        [Some("A".into()), None, Some("Z".into())]
    );
    assert_eq!(
        facts.value.references[0].text.as_deref(),
        Some("Original reference")
    );
    let links = &facts.value.locations;
    assert_eq!(links.len(), 4);
    assert_eq!(links[0].kind, LinkKind::Pdf);
    assert_eq!(links[0].version.as_deref(), Some("vor"));
    assert_eq!(links[1].index, 2);
    assert_eq!(links[1].version.as_deref(), Some("am"));
    assert_eq!(links[2].kind, LinkKind::Landing);
    assert_eq!(links[2].target.as_ref(), Some(&paper.primary_identity));
    assert!(
        !serde_json::to_string(&record)
            .unwrap()
            .contains("temporary")
    );
    for field in ["author", "abstract", "link"] {
        assert!(facts.value.gaps.iter().any(|s| s == field));
    }
}
#[tokio::test]
async fn confirmed_absence_after_promotion_only_covers_the_original_doi_and_uuid() {
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(tmp.path());
    let (groups, pages, _) = probe(&TARGETS[..1], &[(404, b"Resource not found.")]).await;
    assert!(pages[0].rows.is_empty());
    let empty = groups[0].empty_coverage().next().unwrap();
    let draft = Publication {
        title: Some("Draft"),
        doi: Some(TARGETS[0]),
        published_dois: &["10.1234/b"],
        metadata: Metadata {
            publication_type: Some(PublicationType::Preprint),
            ..Default::default()
        },
        ..Default::default()
    };
    let Admission::Created(p) = library.admit(draft).unwrap() else {
        panic!()
    };
    library
        .admit(Publication {
            title: Some("Published"),
            doi: Some(TARGETS[1]),
            metadata: Metadata {
                publication_type: Some(PublicationType::Journal),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    let preview = library.delete_preview(p.paper_id).unwrap();
    assert!(matches!(
        library.record_empty(p.paper_id, &empty).unwrap(),
        Admission::Supplemented { .. }
    ));
    let saved = library.get(TARGETS[1]).unwrap();
    assert!(saved.bibliography.coverage.is_empty());
    assert_eq!(
        saved.preprints[0].bibliography.coverage,
        std::slice::from_ref(&empty)
    );
    assert_eq!(empty.lookup.status, LookupStatus::Empty);
    assert_eq!(empty.lookup.purpose, "exact");
    assert!(library.delete(p.paper_id, preview.revision).is_err());
    let fresh = library.delete_preview(p.paper_id).unwrap();
    library.delete(p.paper_id, fresh.revision).unwrap();
    let Admission::Created(replacement) = library.admit(draft).unwrap() else {
        panic!()
    };
    assert!(library.record_empty(p.paper_id, &empty).is_err());
    assert_eq!(library.get(TARGETS[0]).unwrap(), replacement);
}
#[tokio::test]
async fn conflicting_claims_keep_all_targets_and_owners_without_coverage_or_partial_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(tmp.path());
    let draft = Publication {
        title: Some("Draft"),
        doi: Some(TARGETS[0]),
        metadata: Metadata {
            publication_type: Some(PublicationType::Preprint),
            ..Default::default()
        },
        ..Default::default()
    };
    let Admission::Created(original) = library.admit(draft).unwrap() else {
        panic!()
    };
    let record=single(br#"{"status":"ok","message-type":"work","message":{
        "DOI":"10.1234/a","type":"posted-content","subtype":"preprint","abstract":"Not committed",
        "relation":{"is-preprint-of":[{"id-type":"doi","id":"10.1234/b"},{"id-type":"doi","id":"10.1234/c"}]}
    }}"#).await;
    let Admission::Conflict(conflict) = record
        .with_publication(|r| library.complete(original.paper_id, r))
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(conflict.reason, ConflictReason::CompetingPublication);
    assert_eq!(conflict.owners.len(), 3);
    assert!(
        conflict
            .owners
            .contains(&(original.primary_identity.clone(), Some(original.paper_id)))
    );
    assert_eq!(library.get(TARGETS[0]).unwrap(), original);
    let changed=single(br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/a","type":"journal-article","title":["Other"]}}"#).await;
    assert!(matches!(
        changed
            .with_publication(|r| library.complete(original.paper_id, r))
            .unwrap(),
        Admission::Conflict(IdentityConflict {
            reason: ConflictReason::IncompatibleVersion,
            ..
        })
    ));
    assert_eq!(library.get(TARGETS[0]).unwrap(), original);
}
#[tokio::test]
async fn shared_eissn_confirms_the_same_source_when_print_issn_is_listed_first() {
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(tmp.path());
    let Admission::Created(p) = library
        .admit(Publication {
            doi: Some(TARGETS[0]),
            title: Some("Sample"),
            issn: Some("1476-4687"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let record = single(
        br#"{"status":"ok","message-type":"work","message":{
        "DOI":"10.1234/a","type":"journal-article","ISSN":["0028-0836","1476-4687"],"volume":"18"
    }}"#,
    )
    .await;
    record
        .with_publication(|r| library.complete(p.paper_id, r))
        .unwrap();
    let b = library.get(TARGETS[0]).unwrap().bibliography;
    assert_eq!(b.volume.unwrap().value, "18");
    assert_eq!(b.issn.unwrap().value, "1476-4687");
    assert_eq!(b.issns.len(), 2);
}
#[tokio::test]
async fn doi_resolver_links_to_a_declared_draft_are_not_article_pdfs() {
    let record=single(br#"{"status":"ok","message-type":"work","message":{
        "DOI":"10.1234/a","type":"journal-article",
        "relation":{"has-preprint":[{"id-type":"doi","id":"10.1234/b"}]},
        "link":[{"URL":"https://doi.org/10.1234/b","content-type":"application/pdf","content-version":"am"}]
    }}"#).await;
    assert_eq!(
        record.discovery.locations[0].target,
        Some(Identifier::Doi("10.1234/b".into()))
    );
    assert_eq!(record.doi.as_deref(), Some("10.1234/a"));
}
#[tokio::test]
async fn unclassified_posted_content_cannot_turn_a_revision_into_a_first_publication() {
    let record = single(
        br#"{"status":"ok","message-type":"work","message":{
        "DOI":"10.1234/a","title":["Note"],"type":"posted-content","subtype":"other","version":"v2",
        "issued":{"date-parts":[[2019,1,8]]},"published":{"date-parts":[[2019,1,8]]},
        "posted":{"date-parts":[[2019,1,8]]},"accepted":{"date-parts":[[2018,11]]}
    }}"#,
    )
    .await;
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(tmp.path());
    let Admission::Created(paper) = record.with_publication(|r| library.admit(r)).unwrap() else {
        panic!()
    };
    assert!(paper.preprints.is_empty());
    assert_eq!(paper.timeline().first_public, None);
}

#[tokio::test]
async fn pdf_facts_filter_signed_links_versions_supplements_and_foreign_dois() {
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(tmp.path());
    let record=single(br#"{"status":"ok","message-type":"work","message":{
        "DOI":"10.1234/a","title":["Sample"],"type":"journal-article",
        "link":[{"URL":"https://example.org/10.1234/a.pdf","content-type":"application/pdf","content-version":"vor"},
                {"URL":"https://example.org/x.pdf?sig=temporary","content-type":"application/pdf"},
                {"URL":"https://example.org/x.pdf;jsessionid=temporary","content-type":"application/pdf"},
                {"URL":"https://example.org/doi/pdf/10.1234/another","content-type":"application/pdf"},
                {"URL":"https://example.org/supplement.pdf","content-type":"application/pdf"},
                {"URL":"https://example.org/pre.pdf","content-type":"application/pdf","content-version":"am","intended-application":"unspecified"},
                {"URL":"https://example.org/tdm.pdf","content-type":"application/pdf","intended-application":"text-mining"},
                {"URL":"https://example.org/draft.pdf","content-type":"application/pdf","content-version":"sm"},
                {"URL":"https://example.org/x.pdf?nonce=temporary","content-type":"application/pdf"}],
        "resource":{"primary":{"URL":"https://example.org/article"}}
    }}"#).await;
    record.with_publication(|r| library.admit(r)).unwrap();
    let book = library.get("10.1234/a").unwrap().bibliography;
    assert!(!serde_json::to_string(&book).unwrap().contains("temporary"));
    let facts = book.discovery[0].pdf_discovery().unwrap();
    assert_eq!(facts.target, Identifier::Doi("10.1234/a".into()));
    assert_eq!(facts.locations.len(), 3);
    assert_eq!(facts.locations[0].version.as_deref(), Some("vor"));
    assert_eq!(facts.locations[1].version.as_deref(), Some("am"));
    assert_eq!(facts.locations[1].index, 5);
    assert_eq!(facts.locations[2].kind, LinkKind::Landing);
    assert_eq!(facts.source, record.source);
    assert_eq!(serde_json::to_value(&facts).unwrap()["coverage"], "partial");
    assert!(facts.limitations.contains(&"link".to_string()));
}

#[tokio::test]
async fn pdf_facts_keep_only_qualified_platform_ids_from_the_target_work() {
    use crate::library::PdfPlatform;
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(tmp.path());
    let record = single(br#"{"status":"ok","message-type":"work","message":{
        "DOI":"10.1234/a","title":["Sample"],"type":"journal-article",
        "alternative-id":["unrelated","SX14067362400123X","B014067362400123X"],
        "resource":{"primary":{"URL":"https://www.sciencedirect.com/science/article"}},
        "link":[{"content-type":"application/pdf","URL":"https://www.sciencedirect.com/science/article/pii/S014067362400123X/pdfft"}]
    }}"#).await;
    record.with_publication(|r| library.admit(r)).unwrap();
    let book = library.get("10.1234/a").unwrap().bibliography;
    let facts = book.discovery[0].pdf_discovery().unwrap();
    assert_eq!(
        facts.platform,
        Some(PdfPlatform::Pii("B014067362400123X".into()))
    );
    assert_eq!(facts.locations.len(), 1);
    assert_eq!(facts.locations[0].field, "resource.primary.URL");
}

#[tokio::test]
async fn publisher_doi_uses_the_article_route_and_preserves_request_spelling() {
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(tmp.path());
    let record=single(br#"{"status":"ok","message-type":"work","message":{
        "DOI":"10.1234/a","title":["Sample"],"type":"journal-article",
        "link":[{"URL":"https://journals.sagepub.com/doi/pdf/10.1234/A?ref=10.1234/other","content-type":"application/pdf"},
                {"URL":"https://journals.sagepub.com/doi/pdf/10.1234/b?ref=10.1234/a","content-type":"application/pdf"},
                {"URL":"https://journals.plos.org/plosone/article/file?id=10.1234%2Fa&type=manuscript","content-type":"application/pdf"},
                {"URL":"https://journals.plos.org/plosone/article/file?id=10.1234%2Fa&type=printable","content-type":"application/pdf"},
                {"URL":"https://www.science.org/issue/complete.pdf","content-type":"application/pdf"},
                {"URL":"https://example.org/not.pdf?doi=10.1234/another","content-type":"application/pdf"},
                {"URL":"https://link.springer.com/content/pdf/10.1234%2Fa.pdf","content-type":"application/pdf"}]
    }}"#).await;
    record.with_publication(|r| library.admit(r)).unwrap();
    let book = library.get("10.1234/a").unwrap().bibliography;
    let facts = book.discovery[0].pdf_discovery().unwrap();
    assert_eq!(
        facts.locations.iter().map(|l| l.index).collect::<Vec<_>>(),
        [0, 3, 6]
    );
    assert_eq!(
        facts.locations[0].url,
        "https://journals.sagepub.com/doi/pdf/10.1234/A?ref=10.1234/other"
    );
}
