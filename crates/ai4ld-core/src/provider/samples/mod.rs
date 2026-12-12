//! Controlled Search for CLI tests. No transport injection in production.
use super::{Wait, fixture};

mod arxiv;
pub use arxiv::{arxiv_keyword_sample, arxiv_sample};
mod crossref;
pub use crossref::crossref_sample;
mod europe_pmc;
pub use europe_pmc::{
    europe_pmc_citation_sample, europe_pmc_disputed_sample, europe_pmc_keyword_sample,
    europe_pmc_sample,
};
mod opencitations;
pub use opencitations::opencitations_sample;
mod pmlr;
pub use pmlr::pmlr_sample;
mod pubmed;
pub use pubmed::{pubmed_elink_sample, pubmed_keyword_sample, pubmed_sample};
mod rxiv;
pub use rxiv::rxiv_sample;

fn search_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    query: crate::library::search::Query,
    body: &[u8],
) {
    let done = delayed_sample(app, session, query, body, || {}).unwrap();
    assert_eq!(done.valid, 1);
}

fn delayed_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    query: crate::library::search::Query,
    body: &[u8],
    before_response: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    delayed_sequence(app, session, query, &[], body, before_response)
}

fn delayed_sequence(
    app: &std::path::Path,
    session: uuid::Uuid,
    query: crate::library::search::Query,
    prior: &[&[u8]],
    body: &[u8],
    before_response: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    use crate::library::Library;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let (client, mut requests) = fixture::controlled(app);
            let lib = Library::in_app_dir(app);
            let (done, ()) = tokio::join!(
                lib.execute_search(
                    session,
                    uuid::Uuid::new_v4(),
                    query,
                    &client,
                    Wait::default()
                ),
                async move {
                    for page in prior {
                        let (_, reply) = requests.recv().await.unwrap();
                        reply.send(Ok(fixture::response(200, page))).unwrap();
                    }
                    let (_, reply) = requests.recv().await.unwrap();
                    before_response();
                    let _ = reply.send(Ok(fixture::response(200, body)));
                }
            );
            done
        })
}

pub fn conference_sample(app: &std::path::Path, session: uuid::Uuid, verify: bool) {
    use crate::library::{
        Library,
        search::{Page, Query},
    };
    search_sample(
        app,
        session,
        Query::ArxivExact {
            id: vec!["2604.07191".into()],
        },
        include_bytes!("hirose.xml"),
    );
    search_sample(
        app,
        session,
        Query::PmlrExact {
            article: vec!["pmlr-v300-hirose26a".into()],
        },
        include_bytes!("article.html"),
    );
    if verify {
        let lib = Library::in_app_dir(app);
        let id = lib.candidates(session, Page::default()).unwrap()[0].candidate_id;
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let (client, mut wire) = fixture::controlled(app);
                let (done, ()) = tokio::join!(
                    lib.verify_candidate(session, id, &client, Wait::default()),
                    async {
                        let (request, reply) = wire.recv().await.unwrap();
                        assert_eq!(request.url().path(), "/v300/");
                        reply
                            .send(Ok(fixture::response(200, include_bytes!("volume.html"))))
                            .unwrap();
                    }
                );
                assert_eq!(done.unwrap(), None);
            });
    }
}

pub fn publication_sample(app: &std::path::Path, session: uuid::Uuid) {
    use crate::library::{
        Library,
        search::{Page, Query},
    };
    for (id, link) in [
        (
            "PPR1",
            serde_json::json!({"type":"Preprint of","doi":"10.1234/Example"}),
        ),
        (
            "PPR2",
            serde_json::json!({"type":"Preprint of","source":"MED","id":"123"}),
        ),
    ] {
        let row = serde_json::json!({"source":"PPR","id":id,"title":"Testing markers","commentCorrectionList":{"commentCorrection":[link]}});
        search_sample(
            app,
            session,
            Query::EuropePmcExact {
                key: vec![format!("PPR:{id}")],
            },
            serde_json::json!({"hitCount":1,"resultList":{"result":[row]}})
                .to_string()
                .as_bytes(),
        );
    }
    let lib = Library::in_app_dir(app);
    let id = lib.candidates(session, Page::default()).unwrap()[0].candidate_id;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let (client, mut wire) = fixture::controlled(app);
            let (done, ()) = tokio::join!(
                lib.verify_candidate(session, id, &client, Wait::default()),
                async {
                    let (request, reply) = wire.recv().await.unwrap();
                    assert_eq!(request.url().path(), "/entrez/eutils/efetch.fcgi");
                    reply
                        .send(Ok(fixture::response(200, include_bytes!("pubmed.xml"))))
                        .unwrap();
                }
            );
            assert_eq!(done.unwrap(), None);
        });
}
