use crate::{
    access::{
        self,
        prepare::{Action, Outcome, Request},
    },
    browser::{
        BrowserClient,
        task::{ServicePage, TaskAction, TaskPage, TaskPageState},
    },
    provider::{
        Failure, Wait,
        pages::Problem::{self, *},
    },
};
use reqwest::Url;
use std::time::{Duration, SystemTime};
use tokio::time::{sleep, timeout};

const ADVANCED: &str = "/wos/woscc/advanced-search";
type QueryResult<T> = Result<T, Problem>;

pub(crate) async fn search(native: &str, wait: &Wait) -> QueryResult<u64> {
    let settings = access::settings().map_err(|_| WosServiceError)?;
    let service = settings
        .carsi_service("Web of Science")
        .ok_or(WosServiceMissing)?;
    if settings.idp_entity_id.is_none() {
        return Err(WosAuthenticationRequired);
    }
    if wait.cancel.is_cancelled() {
        return Err(Transport(Failure::Cancelled));
    }
    let client = BrowserClient::connect()
        .await
        .map_err(|_| WosHostUnavailable)?;
    let request = Request {
        id: service.id,
        revision: service.revision,
        action: Action::Status,
        deadline: Some(SystemTime::now() + Duration::from_secs(600)),
    };
    let status = request.send(&client).await.map_err(|_| WosServiceError)?;
    if wait.cancel.is_cancelled() {
        return Err(Transport(Failure::Cancelled));
    }
    let mut page = status.page;
    if page.as_ref().is_some_and(|p| p.occupied || p.closing) {
        return Err(WosPageBusy);
    }
    if page.as_ref().is_none_or(|p| p.error.is_some()) {
        let prepared = Request {
            action: Action::Prepare,
            ..request
        }
        .run_on(&client, |_| {}, wait.cancel.cancelled())
        .await
        .map_err(|_| WosServiceError)?;
        if wait.cancel.is_cancelled() {
            return Err(Transport(Failure::Cancelled));
        }
        let target = match prepared.latest.map(|a| a.result) {
            Some(Outcome::Opened { target_page_id, .. }) => target_page_id,
            Some(Outcome::Failed {
                reason: Some(_), ..
            }) => return Err(WosAuthenticationRequired),
            _ => return Err(WosServiceError),
        };
        page = request
            .send(&client)
            .await
            .map_err(|_| WosServiceError)?
            .page
            .filter(|p| p.original_document && p.id == target);
    }
    let generation = page.ok_or(WosResultUnconfirmed)?.generation;
    if wait.cancel.is_cancelled() {
        return Err(Transport(Failure::Cancelled));
    }
    let task = client.begin_task().await.map_err(|_| WosHostUnavailable)?;
    let run = async {
        let page = client
            .acquire_service_page(
                task,
                ServicePage {
                    service: service.id,
                    generation,
                },
            )
            .await
            .map_err(|_| WosPageBusy)?;
        let current = access::settings().map_err(|_| WosServiceError)?;
        if current.institution_revision != settings.institution_revision
            || current.carsi_service("Web of Science") != Some(service)
        {
            return Err(WosServiceError);
        }
        let state = request.send(&client).await.map_err(|_| WosServiceError)?;
        if !state.page.is_some_and(|p| {
            p.occupied && p.generation == generation && p.id == page.id && !p.closing
        }) {
            return Err(WosResultUnconfirmed);
        }
        submit(&client, page, native).await
    };
    let result = tokio::select! {
        _ = wait.cancel.cancelled() => Err(Transport(Failure::Cancelled)),
        result = timeout(Duration::from_secs(60), run) => result.unwrap_or(Err(WosResultUnconfirmed)),
    };
    if result.is_err() || client.finish_task(task).await.is_err() {
        client
            .cancel_task(task)
            .await
            .map_err(|_| WosHostUnavailable)?;
    }
    client
        .wait_task_end(task)
        .await
        .map_err(|_| WosHostUnavailable)?;
    result
}

async fn current(client: &BrowserClient, page: TaskPage) -> QueryResult<TaskPageState> {
    loop {
        let state = client
            .task_pages(page.task)
            .await
            .map_err(|_| WosHostUnavailable)?
            .into_iter()
            .find(|s| s.page == page && !s.closing)
            .ok_or(WosResultUnconfirmed)?;
        let main = &state.main_document;
        if main.committed && main.status == Some(401) {
            return Err(WosAuthenticationRequired);
        }
        if !state.error.is_empty()
            || main.error.is_some()
            || main.status.is_some_and(|s| !(200..300).contains(&s))
        {
            return Err(WosServiceError);
        }
        if main.loaded && main.committed && main.status.is_some() && state.document.is_some() {
            return Ok(state);
        }
        sleep(Duration::from_millis(75)).await;
    }
}

fn origin(url: &Url) -> QueryResult<String> {
    #[cfg(feature = "test-support")]
    let verified =
        url.scheme() == "http" && url.host_str() == Some("localhost") && url.port().is_some();
    #[cfg(not(feature = "test-support"))]
    let verified = url.origin().ascii_serialization() == "https://www.webofscience.com";
    if !verified {
        return Err(WosResultUnconfirmed);
    }
    Ok(url.origin().ascii_serialization())
}

async fn submit(client: &BrowserClient, page: TaskPage, native: &str) -> QueryResult<u64> {
    let entry = current(client, page).await?;
    let url = Url::parse(&entry.address).map_err(|_| WosResultUnconfirmed)?;
    let base = origin(&url)?;
    let open = client
        .start_page_action(page, TaskAction::Navigate(format!("{base}{ADVANCED}")))
        .await
        .map_err(|_| WosServiceError)?;
    client
        .wait_managed_page_action(open)
        .await
        .map_err(|_| WosServiceError)?;
    let mut query = Some(native);
    let mut submitted_document = None;
    loop {
        let state = current(client, page).await?;
        let url = Url::parse(&state.address).map_err(|_| WosResultUnconfirmed)?;
        if origin(&url)? != base {
            return Err(WosResultUnconfirmed);
        }
        let expression = format!(
            "({})({}, {})",
            include_str!("query.js"),
            serde_json::json!(base),
            serde_json::json!(query)
        );
        let op = client
            .start_page_action(
                page,
                TaskAction::Evaluate {
                    document: state.document.clone().unwrap(),
                    expression,
                },
            )
            .await
            .map_err(|_| WosResultUnconfirmed)?;
        match client.wait_managed_page_action(op).await {
            Ok(reply) => match reply.value.as_str() {
                Some("waiting") => (),
                Some("submitted") => {
                    submitted_document = state.document;
                    query = None;
                }
                Some("authentication") => return Err(WosAuthenticationRequired),
                Some("server") => return Err(WosServiceError),
                Some("stale") => return Err(WosStaleResults),
                _ if query.is_none() && reply.value.is_u64() => {
                    let total = reply.value.as_u64().unwrap();
                    let route = if total == 0 {
                        url.path() == ADVANCED && state.document == submitted_document
                    } else {
                        url.path()
                            .strip_prefix("/wos/woscc/summary/")
                            .is_some_and(|s| !s.is_empty() && !s.contains('('))
                    };
                    let live = current(client, page).await?;
                    if live.document != state.document || live.address != state.address || !route {
                        return Err(WosResultUnconfirmed);
                    }
                    return Ok(total);
                }
                _ => return Err(WosResultUnconfirmed),
            },
            // A normal navigation can destroy the submitting Document before
            // its receipt arrives. Never click a second time.
            Err(_) if current(client, page).await?.document != state.document => query = None,
            Err(_) => return Err(WosResultUnconfirmed),
        }
        sleep(Duration::from_millis(75)).await;
    }
}
