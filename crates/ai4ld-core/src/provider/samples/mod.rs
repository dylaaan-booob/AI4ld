//! Controlled Search for CLI tests. No transport injection in production.
use super::{Wait, fixture};

mod gokb;
pub use gokb::serve_gokb_sample;
mod arxiv;
pub use arxiv::{arxiv_keyword_sample, arxiv_sample};
mod crossref;
pub use crossref::crossref_sample;
mod europe_pmc;
pub use europe_pmc::{
    europe_pmc_citation_sample, europe_pmc_disputed_sample, europe_pmc_keyword_sample,
    europe_pmc_sample, medical_declarations_sample,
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

pub fn delayed_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    query: crate::library::search::Query,
    body: &[u8],
    before_response: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    delayed_sequence(app, session, query, &[], body, before_response)
}

pub fn delayed_sequence(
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
            let task = lib.execute_search(
                session, uuid::Uuid::new_v4(), query, &client, Wait::default(),
            );
            tokio::pin!(task);
            let mut pages = prior.iter();
            let expected = prior.len() + 1;
            loop {
                let (_, reply) = tokio::select! {
                    done = &mut task => panic!(
                        "search ended before controlled request {} of {expected}: {done:?}",
                        expected - pages.len()
                    ),
                    event = requests.recv() => event.unwrap(),
                };
                let Some(page) = pages.next() else {
                    before_response();
                    let _ = reply.send(Ok(fixture::response(200, body)));
                    break;
                };
                reply.send(Ok(fixture::response(200, page))).unwrap();
            }
            tokio::select! {
                done = task => done,
                event = requests.recv() => panic!("unexpected controlled request: {}", event.unwrap().0.url().path()),
            }
        })
}

pub fn conference_sample(app: &std::path::Path, session: uuid::Uuid, verify: bool) {
    use crate::library::search::Query;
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
        verify_first(app, session, "/v300/", include_bytes!("volume.html"));
    }
}

pub fn publication_sample(app: &std::path::Path, session: uuid::Uuid) {
    use crate::library::search::Query;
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
    verify_first(
        app,
        session,
        "/entrez/eutils/efetch.fcgi",
        include_bytes!("pubmed.xml"),
    );
}

fn verify_first(app: &std::path::Path, session: uuid::Uuid, path: &str, body: &[u8]) {
    use crate::library::{Library, search::Page};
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
                    assert_eq!(request.url().path(), path);
                    reply.send(Ok(fixture::response(200, body))).unwrap();
                }
            );
            assert_eq!(done.unwrap(), None);
        });
}

pub fn source_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    lookup: crate::library::sources::SourceLookup,
    body: &[u8],
    before_response: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    delayed_sample(
        app,
        session,
        crate::library::search::Query::SourceLookup(lookup),
        body,
        before_response,
    )
}

pub fn openalex_count_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    conditions: super::openalex::Keyword,
    before_last: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    delayed_sequence(
        app,
        session,
        crate::library::search::Query::OpenAlexCount(Box::new(conditions)),
        &[br#"{"meta":{"count":42,"per_page":1},"results":[{"id":"https://openalex.org/W1"}]}"#],
        br#"{"meta":{"count":0,"per_page":1},"results":[]}"#,
        before_last,
    )
}

/// Install the standard small fixture or the separately rebuilt CC0 snapshot.
pub fn registry_sample(app: &std::path::Path, rebuilt: Option<&std::path::Path>) {
    use crate::registry::fixture::{fixture, fixture_manifest};
    let (manifest, database) = match rebuilt {
        Some(path) => (
            include_bytes!("../../../../../tools/registry/2026-10-14/manifest.json").to_vec(),
            std::fs::read(path).unwrap(),
        ),
        None => {
            let file = fixture();
            (
                serde_json::to_vec(&fixture_manifest(file.path())).unwrap(),
                std::fs::read(file.path()).unwrap(),
            )
        }
    };
    install_registry(app, manifest, database);
}

pub fn previous_registry_sample(app: &std::path::Path) {
    let file = crate::registry::fixture::fixture_for("2026-10-13");
    let mut manifest = crate::registry::fixture::fixture_manifest(file.path());
    manifest.release = "2026-10-13".into();
    install_registry(
        app,
        serde_json::to_vec(&manifest).unwrap(),
        std::fs::read(file.path()).unwrap(),
    );
}

#[tokio::main(flavor = "current_thread")]
async fn install_registry(app: &std::path::Path, manifest: Vec<u8>, database: Vec<u8>) {
    let (client, mut wire) = fixture::controlled(app);
    let registry = crate::library::Library::in_app_dir(app).source_registry();
    let (done, ()) = tokio::join!(registry.update(&client, Wait::default()), async {
        for body in [manifest, database] {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(fixture::response(200, &body))).unwrap();
        }
    });
    done.unwrap();
}

/// The execution service and all of its automatic API follow-ups use the same wire.
#[tokio::main(flavor = "current_thread")]
pub async fn serve_completion_sample(
    mut response: impl FnMut(&str) -> (u16, Vec<u8>),
) -> std::io::Result<()> {
    let (client, mut wire) = fixture::controlled(&crate::app_dir()?);
    assert!(super::LOCAL.set(client).is_ok());
    let service = crate::run::serve_inner();
    tokio::pin!(service);
    loop {
        let (request, reply) = tokio::select! {
            done = &mut service => return done,
            event = wire.recv() => event.unwrap(),
        };
        let (status, body) = response(request.url().as_str());
        let _ = reply.send(Ok(fixture::response(status, &body)));
    }
}

pub fn serve_article_sample(
    handle: impl Fn(crate::browser::BrowserCommand) -> Result<crate::browser::BrowserReply, String>
    + Clone
    + Send
    + 'static,
) -> std::io::Result<()> {
    let host = crate::browser::DesktopHost::claim()?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(host.service()?.run(
            || async { true },
            move |cmd| std::future::ready(handle(cmd)),
        ))
}
