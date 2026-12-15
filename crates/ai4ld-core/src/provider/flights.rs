use super::{Coordinator, Failure, Request, Response, Wait, limits::Scope};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Mutex};
use tokio::{
    sync::watch,
    time::{Instant, sleep_until},
};

type Outcome = Result<Response, Failure>;
#[derive(Clone)]
enum Progress {
    Queued,
    Running,
    Done(Outcome),
}
type Key = [u8; 32];

#[derive(Default)]
pub(super) struct Flights(Mutex<HashMap<Key, watch::Sender<Progress>>>);

fn exact_key(request: &Request, wire: &reqwest::Request) -> Option<Key> {
    let exact = match request {
        Request::RxivInterval(..)
        | Request::OpenAlexReferences(_)
        | Request::OpenCitations(..)
        | Request::EuropePmcKeyword { .. }
        | Request::EuropePmcRelations { .. }
        | Request::Pubmed(
            super::pubmed::Utility::Link { .. }
            | super::pubmed::Utility::Search { .. }
            | super::pubmed::Utility::History { .. },
        )
        | Request::ArxivKeyword(_) => false,
        Request::Publisher(_)
        | Request::DoiHandle(_)
        | Request::Gokb(_)
        | Request::RegistryManifest
        | Request::RegistryArtifact(_)
        | Request::Pubmed(_)
        | Request::EuropePmcExact { .. }
        | Request::Lcsh(_)
        | Request::Mesh(_)
        | Request::OpenAlexTerms(_)
        | Request::OpenAlexSource(_)
        | Request::OpenAlexWork(_)
        | Request::CrossrefDoi(_)
        | Request::PmlrArticle(_)
        | Request::PmlrVolume(_)
        | Request::RxivExact(..)
        | Request::ArxivExact(_) => true,
        Request::OpenAlexSources(params) => params
            .iter()
            .any(|(name, value)| name == "filter" && value.starts_with("issn:")),
        Request::OpenAlexWorks(params) | Request::CrossrefWorks(params) => {
            params.iter().any(|(name, value)| {
                name == "filter"
                    && ["doi:", "openalex_id:", "ids.openalex:", "id:"]
                        .iter()
                        .any(|prefix| value.starts_with(prefix))
            })
        }
    };
    exact.then(|| {
        let mut hash = Sha256::new();
        hash.update(wire.method().as_str());
        hash.update([0]);
        hash.update(wire.url().as_str());
        if let Some(body) = wire.body().and_then(reqwest::Body::as_bytes) {
            hash.update([0]);
            hash.update(body);
        }
        for name in ["authorization", "crossref-api-key"] {
            if let Some(value) = wire.headers().get(name) {
                hash.update([0]);
                hash.update(value.as_bytes());
            }
        }
        hash.finalize().into()
    })
}

impl Coordinator {
    pub(super) async fn subscribe(
        &self,
        request: &Request,
        wire: reqwest::Request,
        scope: Scope,
        wait: Wait,
    ) -> Outcome {
        let key = exact_key(request, &wire);
        let mut receiver = {
            let mut flights = self.0.flights.0.lock().unwrap();
            if let Some(active) = key.and_then(|key| flights.get(&key)) {
                active.subscribe()
            } else {
                let (tx, rx) = watch::channel(Progress::Queued);
                if let Some(key) = key {
                    flights.insert(key, tx.clone());
                }
                let coordinator = self.clone();
                tokio::spawn(async move {
                    let operation = async {
                        let permit = coordinator.0.limits.acquire(&scope).await?;
                        tx.send_replace(Progress::Running);
                        coordinator.perform(wire, &scope, permit).await
                    };
                    tokio::pin!(operation);
                    loop {
                        let result = tokio::select! {
                            biased;
                            _=tx.closed()=>None,
                            outcome=&mut operation=>Some(outcome),
                        };
                        let mut flights = coordinator.0.flights.0.lock().unwrap();
                        // A new consumer can arrive between closed() and taking the lock.
                        if result.is_none() && tx.receiver_count() != 0 {
                            continue;
                        }
                        if let Some(key) = key {
                            flights.remove(&key);
                        }
                        if let Some(outcome) = result {
                            tx.send_replace(Progress::Done(outcome));
                        }
                        break;
                    }
                });
                rx
            }
        };
        let mut deadline = wait.deadline;
        loop {
            match receiver.borrow_and_update().clone() {
                Progress::Queued => (),
                Progress::Running => {
                    // Allow a complete SQLite download on a slow connection.
                    let budget = Instant::now()
                        + match request {
                            Request::RegistryArtifact(_) => std::time::Duration::from_secs(600),
                            _ => super::BUDGET,
                        };
                    deadline = Some(deadline.map_or(budget, |t| t.min(budget)));
                }
                Progress::Done(outcome) => return outcome,
            }
            tokio::select! {
                biased;
                _=wait.cancel.cancelled()=>return Err(Failure::Cancelled),
                _=async {match deadline { Some(t)=>sleep_until(t).await, None=>std::future::pending().await }}=>return Err(Failure::BudgetExhausted),
                changed=receiver.changed()=>changed.map_err(|_|Failure::LocalResource)?,
            }
        }
    }
}
