//! Shared provider transport for the execution runtime.
mod access;
mod cooldown;
mod flights;
mod limits;

const BUDGET: std::time::Duration = std::time::Duration::from_secs(60);

pub use access::{Access, Field, access, update};

use access::Credentials;
use bytes::Bytes;
use reqwest::{
    Client, Url,
    header::{HeaderMap, HeaderValue},
};
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
};
use tokio::time::Instant;
pub use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    LocalResource,
    ServiceLimit,
    NoAccess,
    BudgetExhausted,
    Cancelled,
    Network,
    InvalidRequest,
    Http(u16),
}

#[derive(Clone, Debug)]
pub enum Request {
    RxivInterval(rxiv::Interval, u64),
    RxivExact(rxiv::Server, String),
    Pubmed(pubmed::Utility),
    EuropePmcKeyword {
        query: String,
        cursor: String,
        size: u64,
    },
    EuropePmcRelations {
        key: String,
        direction: opencitations::Direction,
        page: usize,
        size: u64,
    },
    EuropePmcExact {
        query: String,
        cursor: String,
    },
    ArxivExact(String),
    ArxivKeyword(Vec<(String, String)>),
    PmlrArticle(String),
    PmlrVolume(String),
    OpenCitations(opencitations::Direction, String),
    OpenAlexWork(String),
    OpenAlexReferences(String),
    OpenAlexWorks(Vec<(String, String)>),
    CrossrefDoi(String),
    CrossrefWorks(Vec<(String, String)>),
}

#[derive(Clone, Default)]
pub struct Wait {
    pub deadline: Option<Instant>,
    pub cancel: CancellationToken,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: Bytes,
}

#[derive(Clone)]
pub struct Coordinator(Arc<Shared>);

struct Shared {
    flights: flights::Flights,
    limits: limits::Limits,
    slots: tokio::sync::Semaphore,
    app: PathBuf,
    client: Client,
    #[cfg(any(test, feature = "test-support"))]
    transport: Option<fixture::Sender>,
}

#[derive(Debug)]
pub(crate) struct Reply {
    response: Response,
    headers: HeaderMap,
}

impl Coordinator {
    /// All users in one runtime share the same client and request state.
    pub fn local() -> Result<Self, Failure> {
        static LOCAL: OnceLock<Coordinator> = OnceLock::new();
        if let Some(local) = LOCAL.get() {
            return Ok(local.clone());
        }
        let shared = Shared::new(crate::storage::app_dir().map_err(|_| Failure::LocalResource)?)?;
        Ok(LOCAL.get_or_init(|| Self(Arc::new(shared))).clone())
    }

    pub async fn execute(&self, request: Request, wait: Wait) -> Result<Response, Failure> {
        if wait.cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        if wait.deadline.is_some_and(|t| t <= Instant::now()) {
            return Err(Failure::BudgetExhausted);
        }
        let _slot = self
            .0
            .slots
            .try_acquire()
            .map_err(|_| Failure::LocalResource)?;
        let access = match request {
            Request::RxivInterval(..)
            | Request::RxivExact(..)
            | Request::EuropePmcKeyword { .. }
            | Request::EuropePmcRelations { .. }
            | Request::EuropePmcExact { .. }
            | Request::PmlrArticle(_)
            | Request::PmlrVolume(_)
            | Request::ArxivExact(_)
            | Request::ArxivKeyword(_) => Credentials::default(),
            _ => Credentials::read(&self.0.app).map_err(|_| Failure::NoAccess)?,
        };
        let wire = self.0.request(&request, &access)?;
        let scope = limits::Scope::new(&request, &access);
        self.subscribe(&request, wire, scope, wait).await
    }

    async fn perform<'a>(
        &'a self,
        wire: reqwest::Request,
        scope: &'a limits::Scope,
        mut permit: limits::Permit<'a>,
    ) -> Result<Response, Failure> {
        for attempt in 0..=2 {
            let outcome = self.0.send(wire.try_clone().unwrap()).await;
            if let Ok(reply) = &outcome {
                self.0.limits.observe(scope, reply)?;
            }
            drop(permit);
            let failure = match outcome {
                Ok(reply) => match reply.response.status {
                    200 | 404 => return Ok(reply.response),
                    401 | 403 => return Err(Failure::NoAccess),
                    429 => Failure::ServiceLimit,
                    status @ (408 | 500 | 502 | 503 | 504) => Failure::Http(status),
                    status => return Err(Failure::Http(status)),
                },
                Err(Failure::Network) => Failure::Network,
                Err(other) => return Err(other),
            };
            if attempt == 2 {
                return Err(failure);
            }
            tokio::time::sleep(std::time::Duration::from_millis(500 << attempt)).await;
            permit = self.0.limits.acquire(scope).await?;
        }
        unreachable!()
    }
}

impl Shared {
    fn new(app: PathBuf) -> Result<Self, Failure> {
        Self::with_client(app, Client::builder())
    }

    fn with_client(app: PathBuf, builder: reqwest::ClientBuilder) -> Result<Self, Failure> {
        let client = builder
            .user_agent(concat!("AI4ld/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            // Leave room for the two network retries and the response body.
            // The overall deadline stays with each subscriber.
            .connect_timeout(std::time::Duration::from_secs(10))
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| Failure::LocalResource)?;
        Ok(Self {
            limits: limits::Limits::new(&app)?,
            app,
            client,
            slots: tokio::sync::Semaphore::new(256),
            flights: flights::Flights::default(),
            #[cfg(any(test, feature = "test-support"))]
            transport: None,
        })
    }

    fn request(
        &self,
        request: &Request,
        access: &Credentials,
    ) -> Result<reqwest::Request, Failure> {
        if let Request::RxivInterval(range, cursor) = request {
            return self
                .client
                .get(range.url(*cursor)?)
                .header("accept", "application/json")
                .build()
                .map_err(|_| Failure::InvalidRequest);
        }
        if let Request::RxivExact(server, doi) = request {
            let doi = rxiv::native_doi(doi).ok_or(Failure::InvalidRequest)?;
            return self
                .client
                .get(format!(
                    "https://api.biorxiv.org/details/{}/{doi}/na/json",
                    server.name()
                ))
                .header("accept", "application/json")
                .build()
                .map_err(|_| Failure::InvalidRequest);
        }
        if let Request::Pubmed(utility) = request {
            return utility.build(&self.client, access.ncbi_key.as_deref());
        }
        if matches!(request, Request::ArxivExact(_) | Request::ArxivKeyword(_)) {
            let mut url = Url::parse("https://export.arxiv.org/api/query").unwrap();
            match request {
                Request::ArxivExact(ids) => {
                    url.query_pairs_mut().append_pair("id_list", ids);
                }
                Request::ArxivKeyword(params) => {
                    for (name, value) in params {
                        if !matches!(
                            name.as_str(),
                            "search_query" | "start" | "max_results" | "sortBy" | "sortOrder"
                        ) {
                            return Err(Failure::InvalidRequest);
                        }
                        url.query_pairs_mut().append_pair(name, value);
                    }
                }
                _ => unreachable!(),
            }
            return self
                .client
                .get(url)
                .header("accept", "application/atom+xml")
                .build()
                .map_err(|_| Failure::InvalidRequest);
        }
        if let Request::PmlrArticle(key) | Request::PmlrVolume(key) = request {
            let url = if matches!(request, Request::PmlrVolume(_)) {
                pmlr::volume_url(key)
            } else {
                pmlr::url(key)
            }
            .ok_or(Failure::InvalidRequest)?;
            return self
                .client
                .get(url)
                .header("accept", "text/html")
                .build()
                .map_err(|_| Failure::InvalidRequest);
        }
        if let Request::EuropePmcRelations {
            key,
            direction,
            page,
            size,
        } = request
        {
            let (source, id) = key.split_once(':').ok_or(Failure::InvalidRequest)?;
            let mut url = Url::parse("https://www.ebi.ac.uk/europepmc/webservices/rest").unwrap();
            url.path_segments_mut()
                .unwrap()
                .extend([source, id, direction.operation()]);
            url.query_pairs_mut()
                .append_pair("format", "json")
                .append_pair("pageSize", &size.to_string())
                .append_pair("page", &page.to_string());
            return self
                .client
                .get(url)
                .header("accept", "application/json")
                .build()
                .map_err(|_| Failure::InvalidRequest);
        }
        if let Request::EuropePmcExact { query, cursor }
        | Request::EuropePmcKeyword { query, cursor, .. } = request
        {
            let mut url =
                Url::parse("https://www.ebi.ac.uk/europepmc/webservices/rest/search").unwrap();
            url.query_pairs_mut()
                .append_pair("query", query)
                .append_pair("cursorMark", cursor)
                .append_pair("resultType", "core")
                .append_pair("format", "json");
            if let Request::EuropePmcKeyword { size, .. } = request {
                url.query_pairs_mut()
                    .append_pair("pageSize", &size.to_string());
            }
            return self
                .client
                .get(url)
                .header("accept", "application/json")
                .build()
                .map_err(|_| Failure::InvalidRequest);
        }
        if let Request::OpenCitations(direction, seed) = request {
            let mut url = Url::parse("https://api.opencitations.net/index/v2").unwrap();
            url.path_segments_mut()
                .unwrap()
                .push(direction.operation())
                .push(seed);
            let mut builder = self.client.get(url).header("accept", "application/json");
            if let Some(token) = &access.opencitations_token {
                let mut value = HeaderValue::from_str(token).map_err(|_| Failure::NoAccess)?;
                value.set_sensitive(true);
                builder = builder.header("authorization", value);
            }
            return builder.build().map_err(|_| Failure::InvalidRequest);
        }
        let openalex = matches!(
            request,
            Request::OpenAlexWork(_) | Request::OpenAlexReferences(_) | Request::OpenAlexWorks(_)
        );
        let mut url = Url::parse(if openalex {
            "https://api.openalex.org/works"
        } else {
            "https://api.crossref.org/works"
        })
        .unwrap();
        match request {
            Request::RxivInterval(..)
            | Request::RxivExact(..)
            | Request::EuropePmcKeyword { .. }
            | Request::EuropePmcRelations { .. }
            | Request::EuropePmcExact { .. }
            | Request::PmlrArticle(_)
            | Request::PmlrVolume(_)
            | Request::ArxivExact(_)
            | Request::ArxivKeyword(_) => {
                unreachable!()
            }
            Request::Pubmed(_) | Request::OpenCitations(..) => unreachable!(),
            Request::OpenAlexReferences(id) => {
                url.path_segments_mut().unwrap().push(id).push("references");
            }
            Request::OpenAlexWork(id) | Request::CrossrefDoi(id) => {
                url.path_segments_mut().unwrap().push(id);
            }
            Request::OpenAlexWorks(params) | Request::CrossrefWorks(params) => {
                for (name, value) in params {
                    if matches!(
                        name.to_ascii_lowercase().as_str(),
                        "api_key"
                            | "api-key"
                            | "mailto"
                            | "email"
                            | "agent"
                            | "key"
                            | "authorization"
                            | "access_token"
                            | "crossref-api-key"
                    ) {
                        return Err(Failure::InvalidRequest);
                    }
                    if openalex && name == "cursor" && value != "*" && access.openalex_key.is_none()
                    {
                        return Err(Failure::NoAccess);
                    }
                }
                url.query_pairs_mut().extend_pairs(params);
            }
        }
        if !openalex
            && access.crossref_key.is_none()
            && let Some(mail) = &access.crossref_mailto
        {
            url.query_pairs_mut().append_pair("mailto", mail);
        }
        if openalex && url.as_str().len() > openalex::MAX_URL {
            return Err(Failure::InvalidRequest);
        }
        let mut builder = self.client.get(url);
        let (header, key) = if openalex {
            ("authorization", &access.openalex_key)
        } else {
            ("crossref-api-key", &access.crossref_key)
        };
        if let Some(key) = key {
            let mut value =
                HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| Failure::NoAccess)?;
            value.set_sensitive(true);
            builder = builder.header(header, value);
        }
        builder.build().map_err(|_| Failure::InvalidRequest)
    }

    async fn send(&self, wire: reqwest::Request) -> Result<Reply, Failure> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(tx) = &self.transport {
            let (reply, rx) = tokio::sync::oneshot::channel();
            tx.send((wire, reply)).unwrap();
            return rx.await.unwrap();
        }
        let response = self
            .client
            .execute(wire)
            .await
            .map_err(|_| Failure::Network)?;
        let headers = response.headers().clone();
        let status = response.status().as_u16();
        let body = response.bytes().await.map_err(|_| Failure::Network)?;
        Ok(Reply {
            response: Response { status, body },
            headers,
        })
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) mod fixture {
    use super::*;
    use tokio::sync::{mpsc, oneshot};
    type Exchange = (reqwest::Request, oneshot::Sender<Result<Reply, Failure>>);
    pub(super) type Sender = mpsc::UnboundedSender<Exchange>;

    pub(crate) fn controlled(
        app: &std::path::Path,
    ) -> (Coordinator, mpsc::UnboundedReceiver<Exchange>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let mut shared = Shared::new(app.to_owned()).unwrap();
        shared.transport = Some(tx);
        (Coordinator(Arc::new(shared)), rx)
    }

    pub(crate) fn response(status: u16, body: &[u8]) -> Reply {
        Reply {
            response: Response {
                status,
                body: Bytes::copy_from_slice(body),
            },
            headers: HeaderMap::new(),
        }
    }
}
/// Dev dependency of the CLI integration tests. Exercise Search without
/// exposing provider injection to the application or any service request.
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn crossref_sample(app: &std::path::Path, session: uuid::Uuid) {
    search_sample(app,session,crate::library::search::Query::CrossrefExact{doi:vec!["10.1234/example".into()]},br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/Example","type":"journal-article","title":["Example"]}}"#);
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn pmlr_sample(app: &std::path::Path, session: uuid::Uuid) {
    let query = crate::library::search::Query::PmlrExact {
        article: vec!["pmlr-v300-example26a".into()],
    };
    search_sample(app,session,query,br#"<html><head>
    <meta name="citation_publisher" content="PMLR">
    <meta name="citation_title" content="Example">
    <meta name="citation_author" content="Alice Green">
    <meta name="citation_conference_title" content="Example Conference">
    <meta name="citation_abstract_html_url" content="https://proceedings.mlr.press/v300/example26a.html">
    <meta name="citation_doi" content="10.1234/example">
    </head><body><code id="bibtex">@InProceedings{pmlr-v300-example26a,
       title={Example}, author={Green, Alice}, booktitle={Example Conference},
       volume={300}, publisher={PMLR}, url={https://proceedings.mlr.press/v300/example26a.html}
    }</code></body></html>"#);
}

#[cfg(feature = "test-support")]
fn search_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    query: crate::library::search::Query,
    body: &[u8],
) {
    let done = delayed_sample(app, session, query, body, || {}).unwrap();
    assert_eq!(done.valid, 1);
}

pub mod arxiv;
pub mod crossref;
pub mod europe_pmc;
pub mod openalex;
pub mod opencitations;
pub mod pages;
pub(crate) mod pmlr;
pub mod pubmed;
pub mod rxiv;
#[cfg(test)]
mod tests;

fn stable_url(raw: &str) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    for (key, _) in url.query_pairs() {
        let key = key.to_ascii_lowercase();
        if [
            "token",
            "key",
            "signature",
            "auth",
            "password",
            "credential",
            "expires",
            "session",
        ]
        .iter()
        .any(|s| key.contains(s))
        {
            return None;
        }
    }
    Some(url)
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn opencitations_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    before_response: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    use crate::library::search::Query;
    let query = Query::OpenCitationsCitation {
        seed: opencitations::Seed::Doi("10.7717/peerj-cs.421".into()),
        direction: opencitations::Direction::References,
        limit: None,
    };
    delayed_sample(
        app,
        session,
        query,
        opencitations::REFERENCES_SAMPLE,
        before_response,
    )
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn arxiv_keyword_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    before_response: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    let query = crate::library::search::Query::ArxivKeyword(Box::new(arxiv::Keyword {
        category: Some("cs.LG".into()),
        limit: Some(1),
        ..Default::default()
    }));
    delayed_sample(app,session,query,br#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:os="http://a9.com/-/spec/opensearch/1.1/">
    <os:startIndex>0</os:startIndex><os:itemsPerPage>1</os:itemsPerPage><os:totalResults>2</os:totalResults>
    <entry><id>http://arxiv.org/abs/1706.03762v7</id><title>Updated sample</title>
    <published>2017-06-12T17:57:34Z</published><updated>2023-08-02T00:41:18Z</updated>
    <category term="cs.LG"/><author><name>Example</name></author></entry></feed>"#, before_response)
}

#[cfg(feature = "test-support")]
fn delayed_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    query: crate::library::search::Query,
    body: &[u8],
    before_response: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    delayed_sequence(app, session, query, &[], body, before_response)
}

#[cfg(feature = "test-support")]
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

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn arxiv_sample(app: &std::path::Path, session: uuid::Uuid) {
    let query = crate::library::search::Query::ArxivExact {
        id: vec!["1706.03762v1".into()],
    };
    search_sample(app,session,query,br#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:os="http://a9.com/-/spec/opensearch/1.1/">
    <os:startIndex>0</os:startIndex><os:itemsPerPage>10</os:itemsPerPage><os:totalResults>1</os:totalResults>
    <entry><id>http://arxiv.org/abs/1706.03762v1</id><title>Sample</title>
    <published>2017-06-12T17:57:34Z</published><updated>2017-06-12T17:57:34Z</updated>
    <author><name>Example</name></author></entry></feed>"#);
}

// Preserve native field syntax. A closing delimiter must never end the
// operand before its last token, even when the net bracket count is zero.
fn valid_operand(text: &str, negation: &str) -> bool {
    check_operand(text, negation, false)
}

fn check_operand(text: &str, negation: &str, allow_unary: bool) -> bool {
    let mut depth = 0;
    let mut quoted = false;
    let mut escaped = false;
    let mut operand = false;
    let mut word = String::new();
    for c in text.chars().chain([' ']) {
        if escaped {
            escaped = false;
            word.push(c);
        } else if c == '\\' {
            escaped = true;
            word.push(c);
        } else if c == '"' {
            quoted = !quoted;
            word.push(c);
        } else if !quoted && (c.is_whitespace() || matches!(c, '(' | ')')) {
            if !word.is_empty() {
                if matches!(word.as_str(), "AND" | "OR") || word == negation {
                    if !operand && !(allow_unary && word == negation) {
                        return false;
                    }
                    operand = false;
                } else {
                    operand = true;
                }
                word.clear();
            }
            if c == '(' {
                depth += 1;
                operand = false;
            } else if c == ')' {
                if depth == 0 || !operand {
                    return false;
                }
                depth -= 1;
            }
        } else {
            word.push(c);
        }
    }
    depth == 0 && !quoted && word.is_empty() && operand
}

pub(super) fn valid_date(text: &str) -> bool {
    let parts: Vec<_> = text.split('-').collect();
    let [y, m, d] = parts.as_slice() else {
        return false;
    };
    y.len() == 4
        && m.len() == 2
        && d.len() == 2
        && parts.iter().all(|s| s.bytes().all(|b| b.is_ascii_digit()))
        && crate::library::EventDate::Day(
            y.parse().unwrap_or(0),
            m.parse().unwrap_or(0),
            d.parse().unwrap_or(0),
        )
        .valid()
}

pub(super) fn invalid(message: &str) -> crate::Error {
    use crate::{Error, ErrorKind};
    Error {
        kind: ErrorKind::InvalidQuery,
        message: message.into(),
        path: None,
        cause: None,
        run_id: None,
        search_id: None,
        completion_id: None,
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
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
        include_bytes!("samples/hirose.xml"),
    );
    search_sample(
        app,
        session,
        Query::PmlrExact {
            article: vec!["pmlr-v300-hirose26a".into()],
        },
        include_bytes!("samples/article.html"),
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
                            .send(Ok(fixture::response(
                                200,
                                include_bytes!("samples/volume.html"),
                            )))
                            .unwrap();
                    }
                );
                assert_eq!(done.unwrap(), None);
            });
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn rxiv_sample(app: &std::path::Path, session: uuid::Uuid, exact: bool) -> uuid::Uuid {
    use crate::library::search::Query;
    let server = rxiv::Server::Biorxiv;
    let doi = "10.1101/339747";
    let early = serde_json::json!({"server":"bioRxiv","doi":doi,"date":"2018-01-21","version":"1","category":"cell biology","authors":"Doe, Jane","title":"Early","published":"NA"});
    let (query, body) = if exact {
        (
            Query::RxivExact {
                server,
                doi: vec![doi.into()],
            },
            serde_json::json!({"messages":[{"status":"ok","category":"all"}],"collection":[early,{"server":"bioRxiv","doi":doi,"date":"2019-02-07","version":"2","category":"cell biology","title":"Revised","authors":"Doe, Jane","published":"10.1234/example"}]}),
        )
    } else {
        (
            Query::RxivInterval(rxiv::Interval {
                server,
                from: "2018-01-01".into(),
                to: "2018-01-21".into(),
                category: Some("cell_biology".into()),
                limit: None,
            }),
            serde_json::json!({"messages":[{"status":"ok","interval":"2018-01-01:2018-01-21","category":"cell biology","count":1,"total":"1","cursor":0}],"collection":[early]}),
        )
    };
    delayed_sample(app, session, query, body.to_string().as_bytes(), || {})
        .unwrap()
        .search_id
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn pubmed_sample(app: &std::path::Path, session: uuid::Uuid) {
    search_sample(
        app,
        session,
        crate::library::search::Query::PubmedExact {
            pmid: vec!["123".into()],
            doi: vec![],
        },
        include_bytes!("samples/pubmed.xml"),
    );
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn europe_pmc_sample(app: &std::path::Path, session: uuid::Uuid) {
    let query = crate::library::search::Query::EuropePmcExact {
        key: vec!["MED:12".into()],
    };
    search_sample(app,session,query,br#"{"hitCount":1,"resultList":{"result":[{"source":"MED","id":"12","pmid":"12","doi":"10.1234/Example","title":"Example","journalTitle":"Journal"}]}}"#)
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn pubmed_keyword_sample(app: &std::path::Path, session: uuid::Uuid) -> uuid::Uuid {
    use crate::library::{Library, search::Query};
    let ids = br#"{"esearchresult":{"count":"2","retstart":"0","retmax":"2","idlist":["999","123"],"webenv":"fixture","querykey":"1"}}"#;
    let query = Query::PubmedKeyword(Box::new(pubmed::Keyword {
        search: "markers[ti]".into(),
        issn: None,
        from: None,
        to: None,
        limit: None,
    }));
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let lib = Library::in_app_dir(app);
            let (client, mut wire) = fixture::controlled(app);
            let search = uuid::Uuid::new_v4();
            let (done, ()) = tokio::join!(
                lib.execute_search(session, search, query, &client, Wait::default()),
                async move {
                    for body in [&ids[..], include_bytes!("samples/pubmed.xml")] {
                        let (_, reply) = wire.recv().await.unwrap();
                        reply.send(Ok(fixture::response(200, body))).unwrap();
                    }
                }
            );
            done.unwrap().search_id
        })
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn europe_pmc_disputed_sample(app: &std::path::Path, session: uuid::Uuid) {
    let query = crate::library::search::Query::EuropePmcDoiExact {
        doi: vec!["10.1234/X".into()],
    };
    let body=br#"{"hitCount":2,"resultList":{"result":[
        {"source":"PPR","id":"PPR9","title":"Draft","doi":"10.1234/X"},
        {"source":"MED","id":"12","pmid":"12","title":"Article","doi":"10.1234/x","journalTitle":"Journal"}
    ]}}"#;
    let done = delayed_sample(app, session, query, body, || {}).unwrap();
    assert_eq!(done.valid, 2);
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn europe_pmc_citation_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    before_core: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    let query = crate::library::search::Query::EuropePmcCitation {
        seed: pages::TargetKey::Pmid("1".into()),
        direction: opencitations::Direction::References,
        limit: Some(2),
    };
    let facts = br#"{"request":{"source":"MED","id":"1","offSet":1,"pageSize":2},"hitCount":2,
        "referenceList":{"reference":[{"title":"Missing"},{"match":"N","doi":"10.1234/X"}]}}"#;
    let core = br#"{"hitCount":2,"resultList":{"result":[
        {"source":"PPR","id":"PPR9","title":"Draft","doi":"10.1234/X"},
        {"source":"MED","id":"12","title":"Paper","doi":"10.1234/x"}
    ]}}"#;
    delayed_sequence(app, session, query, &[facts], core, before_core)
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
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
                        .send(Ok(fixture::response(
                            200,
                            include_bytes!("samples/pubmed.xml"),
                        )))
                        .unwrap();
                }
            );
            assert_eq!(done.unwrap(), None);
        });
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn europe_pmc_keyword_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    refresh: bool,
    before_response: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    use crate::library::search::Query;
    let query = Query::EuropePmcKeyword(Box::new(europe_pmc::Keyword {
        scope: openalex::Scope::Journal {
            issn: refresh.then(|| vec!["00368075".into()]),
        },
        search: Some("TITLE:Brain".into()),
        from: None,
        to: None,
        limit: Some(1),
    }));
    let mut article = serde_json::json!({"source":"MED","id":"12","pmid":"12","title":"Brain","journalInfo":{"journal":{"title":"Science","issn":"0036-8075","essn":"1095-9203"}}});
    if refresh {
        article["abstractText"] = "New abstract".into();
    }
    let body = serde_json::json!({"hitCount":1,"resultList":{"result":[article]}});
    delayed_sample(
        app,
        session,
        query,
        body.to_string().as_bytes(),
        before_response,
    )
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn pubmed_elink_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    before_fetch: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    let query = crate::library::search::Query::PubmedCitation {
        pmid: "35361970".into(),
        direction: opencitations::Direction::References,
        limit: None,
    };
    let links = br#"<eLinkResult><LinkSet><DbFrom>pubmed</DbFrom><IdList><Id>35361970</Id></IdList>
        <LinkSetDb><DbTo>pubmed</DbTo><LinkName>pubmed_pubmed_refs</LinkName>
        <Link><Id>123</Id></Link><Link><Id>999</Id></Link><Link><Id>123</Id></Link>
        </LinkSetDb></LinkSet></eLinkResult>"#;
    delayed_sequence(
        app,
        session,
        query,
        &[links],
        include_bytes!("samples/pubmed.xml"),
        before_fetch,
    )
}
