use super::{Credentials, Failure, Reply, Request, cooldown::Cooldowns};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Mutex, time::Duration};
use tokio::{
    sync::Notify,
    time::{Instant, sleep_until},
};

pub(super) struct Scope {
    service: &'static str,
    pool: String,
    rates: Vec<(String, Duration)>,
    concurrent: usize,
}

fn interval(rate: u32) -> Duration {
    Duration::from_secs(1).div_f64(rate.into())
}

impl Scope {
    pub fn new(request: &Request, access: &Credentials) -> Self {
        // Keep registration and publisher lookups independent of Crossref.
        if let Some(service) = match request {
            Request::DoiHandle(_) => Some("doi-handle"),
            Request::Publisher(lookup) => Some(lookup.service()),
            _ => None,
        } {
            return Self {
                service,
                pool: service.into(),
                rates: vec![(service.into(), interval(1))],
                concurrent: 1,
            };
        }
        // Public GOKB discovery, one request at a time across callers.
        if matches!(request, Request::Gokb(_)) {
            return Self {
                service: "gokb-service",
                pool: "gokb".into(),
                rates: vec![("gokb".into(), interval(1))],
                concurrent: 1,
            };
        }
        // Local courtesy limit for the project's raw GitHub files.
        if matches!(
            request,
            Request::RegistryManifest | Request::RegistryArtifact(_)
        ) {
            return Self {
                service: "registry-service",
                pool: "registry".into(),
                rates: vec![("registry".into(), interval(1))],
                concurrent: 1,
            };
        }
        // Both servers share api.biorxiv.org. Local courtesy rate.
        if matches!(request, Request::RxivInterval(..) | Request::RxivExact(..)) {
            return Self {
                service: "rxiv-service",
                pool: "rxiv".into(),
                rates: vec![("rxiv".into(), interval(1))],
                concurrent: 1,
            };
        }
        // Local courtesy limit for id.loc.gov (Linked Data Service).
        if matches!(request, Request::Lcsh(_)) {
            return Self {
                service: "lcsh-service",
                pool: "lcsh".into(),
                rates: vec![("lcsh".into(), interval(1))],
                concurrent: 1,
            };
        }
        // Local courtesy limit for id.nlm.nih.gov, separate from NCBI E-utilities.
        if matches!(request, Request::Mesh(_)) {
            return Self {
                service: "mesh-service",
                pool: "mesh".into(),
                rates: vec![("mesh".into(), interval(1))],
                concurrent: 1,
            };
        }
        if matches!(request, Request::Pubmed(_)) {
            let (pool, rate) = match &access.ncbi_key {
                Some(key) => (format!("ncbi-{:x}", Sha256::digest(key)), 10),
                None => ("ncbi-ip".into(), 3),
            };
            return Self {
                service: "ncbi-service",
                rates: vec![(pool.clone(), interval(rate))],
                pool,
                concurrent: rate as usize,
            };
        }
        // https://info.arxiv.org/help/api/tou.html — all legacy API traffic.
        if matches!(request, Request::ArxivExact(_) | Request::ArxivKeyword(_)) {
            return Self {
                service: "arxiv-service",
                pool: "arxiv".into(),
                rates: vec![("arxiv".into(), Duration::from_secs(3))],
                concurrent: 1,
            };
        }
        // Local courtesy limit for public EBI REST queries.
        if matches!(
            request,
            Request::EuropePmcExact { .. }
                | Request::EuropePmcKeyword { .. }
                | Request::EuropePmcRelations { .. }
        ) {
            return Self {
                service: "europe-pmc-service",
                pool: "europe-pmc".into(),
                rates: vec![("europe-pmc".into(), interval(1))],
                concurrent: 1,
            };
        }
        // Public proceedings pages. Local courtesy limit, shared across all callers.
        if matches!(request, Request::PmlrArticle(_) | Request::PmlrVolume(_)) {
            return Self {
                service: "pmlr-service",
                pool: "pmlr".into(),
                rates: vec![("pmlr".into(), interval(1))],
                concurrent: 1,
            };
        }
        // https://api.opencitations.net/index/v2 — 180 requests/minute per IP, with or without a token.
        if matches!(request, Request::OpenCitations(..)) {
            return Self {
                service: "opencitations-service",
                pool: "opencitations-ip".into(),
                rates: vec![("opencitations-ip".into(), interval(3))],
                concurrent: 1,
            };
        }
        // https://help.openalex.org/api/authentication/#rate-limits
        if matches!(
            request,
            Request::OpenAlexTerms(_)
                | Request::OpenAlexSources(_)
                | Request::OpenAlexSource(_)
                | Request::OpenAlexWork(_)
                | Request::OpenAlexReferences(_)
                | Request::OpenAlexWorks(_)
        ) {
            let keyed = access.openalex_key.is_some();
            let pool = access
                .openalex_key
                .as_ref()
                .map(|key| format!("openalex-{:x}", Sha256::digest(key)))
                .unwrap_or_else(|| "openalex".into());
            let mut rates = vec![(pool.clone(), interval(if keyed { 30 } else { 10 }))];
            if let Request::OpenAlexSources(params) | Request::OpenAlexWorks(params) = request {
                for (name, value) in params {
                    if matches!(name.as_str(), "search" | "search.exact")
                        && value
                            .split(|ch: char| !ch.is_alphanumeric())
                            .filter(|s| matches!(*s, "AND" | "OR" | "NOT"))
                            .count()
                            > 5
                    {
                        rates.push((
                            format!("{pool}-boolean"),
                            interval(if keyed { 2 } else { 1 }),
                        ));
                    }
                    if name == "filter"
                        && value.split(',').any(|f| {
                            f.split_once(':').is_some_and(|(field, items)| {
                                matches!(
                                    field,
                                    "topics.id" | "primary_topic.id" | "concepts.id" | "concept.id"
                                ) && items.split('|').count() > 10
                            })
                        })
                    {
                        rates.push((format!("{pool}-wide"), interval(1)));
                    }
                }
            }
            return Self {
                service: "openalex-service",
                pool,
                rates,
                concurrent: 16,
            };
        }
        // https://www.crossref.org/documentation/retrieve-metadata/rest-api/access-and-authentication/
        let single = matches!(request, Request::CrossrefDoi(_));
        let (pool, rate, per_second, concurrent) = if access.crossref_key.is_some() {
            ("plus", "plus", 150, 16)
        } else if access.crossref_mailto.is_some() {
            if single {
                ("polite", "polite-single", 10, 3)
            } else {
                ("polite", "polite-list", 3, 3)
            }
        } else if single {
            ("public", "public-single", 5, 1)
        } else {
            ("public", "public-list", 1, 1)
        };
        Self {
            service: "crossref-service",
            pool: pool.into(),
            rates: vec![(rate.into(), interval(per_second))],
            concurrent,
        }
    }
}

#[derive(Default)]
struct Lane {
    last: Option<Instant>,
    interval: Option<Duration>,
    active: usize,
    concurrent: Option<usize>,
}

struct State {
    cooldowns: Cooldowns,
    ncbi_ip: std::collections::VecDeque<Instant>,
    lanes: HashMap<String, Lane>,
}

pub(super) struct Limits {
    state: Mutex<State>,
    changed: Notify,
}

pub(super) struct Permit<'a>(&'a Limits, &'a Scope);

impl Limits {
    pub fn new(app: &std::path::Path) -> Result<Self, Failure> {
        let state = State {
            cooldowns: Cooldowns::load(app)?,
            ncbi_ip: Default::default(),
            lanes: HashMap::new(),
        };
        Ok(Self {
            state: Mutex::new(state),
            changed: Notify::new(),
        })
    }

    pub async fn acquire<'a>(&'a self, scope: &'a Scope) -> Result<Permit<'a>, Failure> {
        loop {
            let changed = self.changed.notified();
            let until = {
                let mut state = self.state.lock().unwrap();
                let pool = state.lanes.entry(scope.pool.clone()).or_default();
                let full = pool.active >= pool.concurrent.unwrap_or(scope.concurrent);
                let now = Instant::now();
                let mut next = state
                    .cooldowns
                    .remaining(scope.service)
                    .map(|delay| now.checked_add(delay).ok_or(Failure::ServiceLimit))
                    .transpose()?;
                if next.is_some_and(|t| t >= now + super::BUDGET) {
                    return Err(Failure::ServiceLimit);
                }
                for (name, minimum) in &scope.rates {
                    let lane = state.lanes.entry(name.clone()).or_default();
                    let interval = lane.interval.unwrap_or(*minimum);
                    next = next.max(lane.last.map(|t| t + interval).filter(|t| *t > now));
                    if let Some(delay) = state.cooldowns.remaining(name) {
                        if delay >= super::BUDGET {
                            return Err(Failure::ServiceLimit);
                        }
                        next = next.max(Some(now + delay));
                    }
                }
                // NCBI counts traffic with a key against the anonymous IP
                // window, but keyed requests only wait for their own lane.
                // https://ncbiinsights.ncbi.nlm.nih.gov/2017/11/02/new-api-keys-for-the-e-utilities/
                if scope.pool == "ncbi-ip" && state.ncbi_ip.len() == 3 {
                    let until = state.ncbi_ip[0] + Duration::from_secs(1);
                    if until > now {
                        next = next.max(Some(until));
                    }
                }
                if !full && next.is_none() {
                    if scope.service == "ncbi-service" {
                        if state.ncbi_ip.len() == 3 {
                            state.ncbi_ip.pop_front();
                        }
                        state.ncbi_ip.push_back(now);
                    }
                    for (name, _) in &scope.rates {
                        state.lanes.get_mut(name).unwrap().last = Some(now);
                    }
                    state.lanes.get_mut(&scope.pool).unwrap().active += 1;
                    return Ok(Permit(self, scope));
                }
                next
            };
            if let Some(t) = until {
                tokio::select! { _=sleep_until(t)=>(), _=changed=>() }
            } else {
                changed.await
            }
        }
    }

    pub fn observe(&self, scope: &Scope, reply: &Reply) -> Result<(), Failure> {
        let mut state = self.state.lock().unwrap();
        let rate = &scope.rates[0].0;
        if matches!(reply.response.status, 429 | 503) {
            let reason = if scope.service == "openalex-service" {
                serde_json::from_slice::<serde_json::Value>(&reply.response.body).ok()
            } else {
                None
            };
            let value = reason.as_ref().and_then(|r| r["reason"].as_str());
            let lane = match value {
                _ if reply.response.status == 503 => scope.service.to_string(),
                Some("broad_boolean_query") => format!("{}-boolean", scope.pool),
                Some("wide_or_filter") => format!("{}-wide", scope.pool),
                _ => rate.clone(),
            };
            if let Some(per_second) = reason
                .as_ref()
                .and_then(|r| r["perSecondLimit"].as_u64())
                .filter(|&n| n > 0)
            {
                state.lanes.entry(lane.clone()).or_default().interval =
                    Some(Duration::from_secs(1).div_f64(per_second as f64));
            }
            let daily = value == Some("daily_budget");
            state.cooldowns.observe(&lane, reply, daily)?;
            if daily
                || state
                    .cooldowns
                    .remaining(&lane)
                    .is_some_and(|delay| delay >= super::BUDGET)
            {
                return Err(Failure::ServiceLimit);
            }
        }
        if scope.service != "crossref-service" {
            return Ok(());
        }
        let header = |name: &str| reply.headers.get(name).and_then(|v| v.to_str().ok());
        if let Some(n) = header("x-concurrency-limit")
            .and_then(|s| s.parse().ok())
            .filter(|n| *n > 0)
        {
            state.lanes.get_mut(&scope.pool).unwrap().concurrent = Some(n);
        }
        if let Some(n) = header("x-rate-limit-limit")
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|n| *n > 0)
            && let Some(seconds) = header("x-rate-limit-interval")
                .and_then(|s| s.strip_suffix('s'))
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|n| *n > 0)
        {
            state.lanes.get_mut(rate).unwrap().interval =
                Some(Duration::from_secs(seconds.into()).div_f64(n.into()));
        }
        Ok(())
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.0
            .state
            .lock()
            .unwrap()
            .lanes
            .get_mut(&self.1.pool)
            .unwrap()
            .active -= 1;
        self.0.changed.notify_waiters();
    }
}
