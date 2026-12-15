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
    InvalidResponse,
    Http(u16),
}

#[derive(Clone, Debug)]
pub enum Request {
    Gokb(crate::access::gokb::Page),
    RegistryManifest,
    RegistryArtifact(String),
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
    Lcsh(lcsh::Request),
    Mesh(mesh::Request),
    OpenAlexTerms(concept::Lookup),
    OpenAlexSources(Vec<(String, String)>),
    OpenAlexSource(String),
    OpenAlexWork(String),
    OpenAlexReferences(String),
    OpenAlexWorks(Vec<(String, String)>),
    DoiHandle(String),
    Publisher(publisher::Lookup),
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

static LOCAL: OnceLock<Coordinator> = OnceLock::new();

impl Coordinator {
    /// All users in one runtime share the same client and request state.
    pub fn local() -> Result<Self, Failure> {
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
            Request::Publisher(_)
            | Request::DoiHandle(_)
            | Request::Gokb(_)
            | Request::RegistryManifest
            | Request::RegistryArtifact(_)
            | Request::RxivInterval(..)
            | Request::RxivExact(..)
            | Request::EuropePmcKeyword { .. }
            | Request::EuropePmcRelations { .. }
            | Request::EuropePmcExact { .. }
            | Request::Lcsh(_)
            | Request::Mesh(_)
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
                if wire.url().host_str() == Some("gokb.org")
                    && reply.response.status == 200
                    && !reply
                        .headers
                        .get("content-type")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.split(';').next())
                        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"))
                {
                    return Err(Failure::InvalidResponse);
                }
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
        if matches!(
            request,
            Request::RegistryManifest | Request::RegistryArtifact(_)
        ) {
            const CHANNEL: &str = "https://raw.githubusercontent.com/dylaaan-booob/AI4ld/refs/heads/registry/openalex-sources";
            let (url, accept) = match request {
                Request::RegistryManifest => {
                    (format!("{CHANNEL}/manifest.json"), "application/json")
                }
                Request::RegistryArtifact(date) if valid_date(date) => (
                    format!("{CHANNEL}/{date}/registry.sqlite"),
                    "application/octet-stream",
                ),
                _ => return Err(Failure::InvalidRequest),
            };
            return self
                .client
                .get(url)
                .header("accept", accept)
                .build()
                .map_err(|_| Failure::InvalidRequest);
        }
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
        if let Request::Publisher(lookup) = request {
            return self
                .client
                .get(lookup.url())
                .header("accept", "application/json")
                .build()
                .map_err(|_| Failure::InvalidRequest);
        }
        if let Request::DoiHandle(doi) = request {
            let mut url = Url::parse("https://doi.org/api/handles").unwrap();
            if crate::library::normalize_doi(doi).is_none()
                || doi.split('/').any(|s| matches!(s, "." | ".."))
            {
                return Err(Failure::InvalidRequest);
            }
            url.path_segments_mut().unwrap().extend(doi.split('/'));
            return self
                .client
                .get(url)
                .header("accept", "application/json")
                .build()
                .map_err(|_| Failure::InvalidRequest);
        }
        if let Request::Gokb(page) = request {
            return self
                .client
                .get(page.url()?)
                .header("accept", "application/json")
                .build()
                .map_err(|_| Failure::InvalidRequest);
        }
        if let Request::Lcsh(lcsh::Request(url)) = request {
            return self
                .client
                .get(url.clone())
                .build()
                .map_err(|_| Failure::InvalidRequest);
        }
        if let Request::Mesh(mesh::Request(url)) = request {
            return self
                .client
                .get(url.clone())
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
            Request::OpenAlexTerms(_)
                | Request::OpenAlexSources(_)
                | Request::OpenAlexSource(_)
                | Request::OpenAlexWork(_)
                | Request::OpenAlexReferences(_)
                | Request::OpenAlexWorks(_)
        );
        let mut url = Url::parse(
            if matches!(
                request,
                Request::OpenAlexSources(_) | Request::OpenAlexSource(_)
            ) {
                "https://api.openalex.org/sources"
            } else if openalex {
                "https://api.openalex.org/works"
            } else {
                "https://api.crossref.org/works"
            },
        )
        .unwrap();
        match request {
            Request::Publisher(_)
            | Request::DoiHandle(_)
            | Request::Gokb(_)
            | Request::RegistryManifest
            | Request::RegistryArtifact(_)
            | Request::RxivInterval(..)
            | Request::RxivExact(..)
            | Request::EuropePmcKeyword { .. }
            | Request::EuropePmcRelations { .. }
            | Request::EuropePmcExact { .. }
            | Request::Lcsh(_)
            | Request::Mesh(_)
            | Request::PmlrArticle(_)
            | Request::PmlrVolume(_)
            | Request::ArxivExact(_)
            | Request::ArxivKeyword(_) => {
                unreachable!()
            }
            Request::Pubmed(_) | Request::OpenCitations(..) => unreachable!(),
            Request::OpenAlexTerms(lookup) => {
                if lookup.vocabulary.provider() != "openalex" {
                    return Err(Failure::InvalidRequest);
                }
                url = openalex::vocabulary::url(lookup)
            }
            Request::OpenAlexReferences(id) => {
                url.path_segments_mut().unwrap().push(id).push("references");
            }
            Request::OpenAlexSource(id) | Request::OpenAlexWork(id) | Request::CrossrefDoi(id) => {
                url.path_segments_mut().unwrap().push(id);
            }
            Request::OpenAlexSources(params)
            | Request::OpenAlexWorks(params)
            | Request::CrossrefWorks(params) => {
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
        // The isolated CLI fixture permits only its own loopback server.
        #[cfg(feature = "test-support")]
        let wire = if let Ok(port) = std::fs::read_to_string("AI4LD_TEST_PROVIDER_PORT") {
            let port = port.parse::<u16>().map_err(|_| Failure::InvalidRequest)?;
            let url = wire.url();
            let mut mapped = Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
            mapped.set_path(&format!(
                "/{}/{}{}",
                url.scheme(),
                url.host_str().ok_or(Failure::InvalidRequest)?,
                url.path()
            ));
            mapped.set_query(url.query());
            let mut wire = wire;
            *wire.url_mut() = mapped;
            wire
        } else {
            wire
        };
        let gokb = wire.url().host_str() == Some("gokb.org");
        let mut response = self
            .client
            .execute(wire)
            .await
            .map_err(|_| Failure::Network)?;
        let headers = response.headers().clone();
        let status = response.status().as_u16();
        let body = if gokb {
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Network)? {
                if body.len() + chunk.len() > 8 * 1024 * 1024 {
                    return Err(Failure::InvalidResponse);
                }
                body.extend_from_slice(&chunk);
            }
            Bytes::from(body)
        } else {
            response.bytes().await.map_err(|_| Failure::Network)?
        };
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

    // A live Coordinator keeps the sender open even when a query finishes early.
    // Tests simulating long service queues use recv_within with their virtual clock.
    pub(crate) struct Requests {
        incoming: mpsc::UnboundedReceiver<Exchange>,
        received: usize,
    }

    impl Requests {
        pub(crate) async fn recv(&mut self) -> Option<Exchange> {
            self.recv_within(std::time::Duration::from_secs(10)).await
        }

        pub(crate) async fn recv_within(&mut self, limit: std::time::Duration) -> Option<Exchange> {
            let next = tokio::time::timeout(limit, self.incoming.recv())
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "timed out waiting for controlled request {}",
                        self.received + 1
                    )
                });
            self.received += 1;
            next
        }

        #[cfg(test)]
        pub(crate) fn try_recv(&mut self) -> Result<Exchange, mpsc::error::TryRecvError> {
            self.incoming.try_recv()
        }
    }

    pub(crate) fn controlled(app: &std::path::Path) -> (Coordinator, Requests) {
        let (tx, rx) = mpsc::unbounded_channel();
        let mut shared = Shared::new(app.to_owned()).unwrap();
        shared.transport = Some(tx);
        (
            Coordinator(Arc::new(shared)),
            Requests {
                incoming: rx,
                received: 0,
            },
        )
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

#[cfg(feature = "test-support")]
mod samples;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use samples::*;

pub mod arxiv;
pub mod concept;
pub mod crossref;
pub mod europe_pmc;
pub mod lcsh;
pub mod mesh;
pub mod openalex;
pub mod opencitations;
pub mod pages;
pub(crate) mod pmlr;
pub mod publisher;
pub mod pubmed;
pub mod rxiv;
#[cfg(test)]
mod tests;
pub mod wos;

pub(crate) fn stable_url(raw: &str) -> Option<reqwest::Url> {
    // The browser and API paths must exclude the same one-time parameters,
    // including encoded values nested in a redirect.
    if crate::access::url::sensitive(raw) {
        return None;
    }
    let url = reqwest::Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let path = percent_encoding::percent_decode_str(url.path())
        .decode_utf8()
        .ok()?
        .to_ascii_lowercase();
    if path.contains(";jsessionid=") || path.contains(";sessionid=") {
        return None;
    }
    for (key, _) in url.query_pairs() {
        let key: String = key
            .to_ascii_lowercase()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        if matches!(
            key.as_str(),
            "sig" | "expiry" | "jwt" | "hmac" | "policy" | "md5" | "sid" | "ticket"
        ) || key.starts_with("xamz")
            || key.starts_with("xgoog")
        {
            return None;
        }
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

#[cfg(test)]
mod concept_tests;

#[cfg(test)]
mod mesh_tests;

#[cfg(test)]
mod lcsh_tests;
