use super::{Range, Report, records::Export};
use crate::{
    access::{
        self,
        observation::{Evidence, Watch},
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
type Commit<'a> = dyn FnMut(&mut Report, Option<Export>) -> QueryResult<()> + 'a;

pub(crate) async fn search(
    native: &str,
    wait: &Wait,
    report: &mut Report,
    mut commit: impl FnMut(&mut Report, Option<Export>) -> QueryResult<()>,
) -> QueryResult<()> {
    let settings = access::settings().map_err(|_| WosServiceError)?;
    let service = settings
        .carsi_service("Web of Science")
        .map_err(|_| WosServiceAmbiguous)?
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
        portal: false,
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
        .run_on(
            &client,
            |status| {
                let pending = status
                    .latest
                    .as_ref()
                    .and_then(|a| a.interventions.first())
                    .cloned();
                if pending != report.intervention {
                    report.intervention = pending;
                    if commit(report, None).is_err() {
                        wait.cancel.cancel();
                    }
                }
            },
            wait.cancel.cancelled(),
        )
        .await
        .map_err(|_| WosServiceError)?;
        if wait.cancel.is_cancelled() {
            return Err(Transport(Failure::Cancelled));
        }
        report.intervention = None;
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
            || current
                .carsi_service("Web of Science")
                .map_err(|_| WosServiceAmbiguous)?
                != Some(service)
        {
            return Err(WosServiceError);
        }
        let state = request.send(&client).await.map_err(|_| WosServiceError)?;
        if !state.page.is_some_and(|p| {
            p.occupied && p.generation == generation && p.id == page.id && !p.closing
        }) {
            return Err(WosResultUnconfirmed);
        }
        let (result, total) = timeout(
            Duration::from_secs(600),
            submit(&client, page, native, report, &mut commit),
        )
        .await
        .map_err(|_| TimedOut)??;
        report.total = Some(total);
        commit(report, None)?;
        let target = report.limit.unwrap_or(total).min(total);
        let mut first = 1;
        while first <= target {
            let file = timeout(
                Duration::from_secs(600),
                export(&client, &result, total, first, report, &mut commit),
            )
            .await
            .map_err(|_| TimedOut)??;
            first = file.last + 1;
            commit(report, Some(file))?;
        }
        Ok(())
    };
    let result = tokio::select! {
        _ = wait.cancel.cancelled() => Err(Transport(Failure::Cancelled)),
        result = run => result,
    };
    if result.is_err() || client.finish_task(task).await.is_err() {
        client
            .cancel_task(task)
            .await
            .map_err(|_| WosHostUnavailable)?;
    }
    timeout(Duration::from_secs(30), client.wait_task_end(task))
        .await
        .map_err(|_| WosDownloadUnconfirmed)?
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
        if !state.error.is_empty() || main.error.is_some() {
            return Err(WosServiceError);
        }
        if main.loaded && main.committed && main.status.is_some() && state.document.is_some() {
            return Ok(state);
        }
        sleep(Duration::from_millis(75)).await;
    }
}

// Before any query, observe the editor or a subsequent result without
// dispatching a query. Export keeps its stricter original-document binding.
async fn accessible(
    client: &BrowserClient,
    page: TaskPage,
    report: &mut Report,
    commit: &mut Commit<'_>,
) -> QueryResult<TaskPageState> {
    let mut watch = Watch::default();
    let mut document = None;
    loop {
        let state = current(client, page).await?;
        let url = Url::parse(&state.address).map_err(|_| WosResultUnconfirmed)?;
        origin(&url)?;
        if document != state.document {
            watch = Watch::default();
            document = state.document.clone();
        }
        let read = async {
            let op = client
                .start_page_action(
                    page,
                    TaskAction::Evaluate {
                        document: state.document.clone().unwrap(),
                        expression: include_str!("../../access/landing.js").into(),
                    },
                )
                .await?;
            client.wait_managed_page_action(op).await
        }
        .await;
        let Ok(result) = read else {
            if current(client, page).await?.document != document {
                continue;
            }
            return Err(WosResultUnconfirmed);
        };
        if result.address != state.address || !result.main_document.committed {
            continue;
        }
        let evidence = Evidence::classify(
            &result.main_document,
            result.value.as_str().unwrap_or_default(),
        );
        if watch.waiting(evidence, false) {
            sleep(Duration::from_millis(150)).await;
            continue;
        }
        match evidence {
            Evidence::ChallengeHeader
            | Evidence::ChallengePage
            | Evidence::Authentication
            | Evidence::Processing => {
                intervene(client, &state, report, commit).await?;
            }
            Evidence::Target | Evidence::Empty => return Ok(state),
            _ if result.main_document.status == Some(401) => return Err(WosAuthenticationRequired),
            _ => return Err(WosServiceError),
        }
    }
}

fn query_script() -> String {
    include_str!("query.js").replace("LANDING", include_str!("../../access/landing.js"))
}

pub(crate) fn is_service_origin(url: &Url) -> bool {
    #[cfg(feature = "test-support")]
    {
        url.scheme() == "http" && url.host_str() == Some("localhost") && url.port().is_some()
    }
    #[cfg(not(feature = "test-support"))]
    {
        url.origin().ascii_serialization() == "https://www.webofscience.com"
    }
}

fn origin(url: &Url) -> QueryResult<String> {
    if !is_service_origin(url) {
        return Err(WosResultUnconfirmed);
    }
    Ok(url.origin().ascii_serialization())
}

async fn submit(
    client: &BrowserClient,
    page: TaskPage,
    native: &str,
    report: &mut Report,
    commit: &mut Commit<'_>,
) -> QueryResult<(TaskPageState, u64)> {
    let entry = accessible(client, page, report, commit).await?;
    let url = Url::parse(&entry.address).map_err(|_| WosResultUnconfirmed)?;
    let base = origin(&url)?;
    let open = client
        .start_page_action(page, TaskAction::Navigate(format!("{base}{ADVANCED}")))
        .await
        .map_err(|_| WosServiceError)?;
    if let Err(e) = client.wait_managed_page_action(open).await
        && !e
            .get_ref()
            .is_some_and(|cause| cause.is::<crate::browser::task::NavigationReplaced>())
    {
        return Err(WosServiceError);
    }
    let mut query = Some(native);
    let mut submitted_document = None;
    let mut state = accessible(client, page, report, commit).await?;
    loop {
        let url = Url::parse(&state.address).map_err(|_| WosResultUnconfirmed)?;
        if origin(&url)? != base {
            return Err(WosResultUnconfirmed);
        }
        let expression = format!(
            "({})({}, {}, {})",
            query_script(),
            serde_json::json!(base),
            serde_json::json!(query),
            serde_json::json!(native)
        );
        let document = state.document.clone().unwrap();
        let action = if query.is_some() {
            TaskAction::SubmitQuery {
                document,
                expression,
            }
        } else {
            TaskAction::Evaluate {
                document,
                expression,
            }
        };
        let observed = async {
            let op = client.start_page_action(page, action).await?;
            client.wait_managed_page_action(op).await
        }
        .await;
        match observed {
            Ok(reply) => match reply.value.as_str() {
                Some("waiting") => (),
                Some("submitted") => {
                    crate::review::event(page.id, "query.submitted");
                    submitted_document = state.document;
                    query = None;
                }
                Some("authentication") => {
                    intervene(client, &state, report, commit).await?;
                }
                Some("server") => return Err(WosServiceError),
                Some("stale") => return Err(WosStaleResults),
                _ if query.is_none() && reply.value["total"].is_u64() => {
                    let total = reply.value["total"].as_u64().unwrap();
                    let route = if total == 0 {
                        url.path() == ADVANCED && state.document == submitted_document
                    } else {
                        report.sort = reply.value["sort"].as_str().map(str::to_owned);
                        !url.path().contains('(')
                    };
                    let live = accessible(client, page, report, commit).await?;
                    if live.document != state.document || live.address != state.address || !route {
                        return Err(WosResultUnconfirmed);
                    }
                    crate::review::event(page.id, "query.confirmed");
                    return Ok((live, total));
                }
                _ => return Err(WosResultUnconfirmed),
            },
            // The first results document can replace the advanced editor between
            // taking the snapshot and reading it. Only the read may be continued.
            Err(_)
                if query.is_none()
                    && state.document == submitted_document
                    && url.path() == ADVANCED =>
            {
                let next = accessible(client, page, report, commit).await?;
                if next.document == state.document
                    || !Url::parse(&next.address).is_ok_and(|to| {
                        to.origin() == url.origin() && to.path().starts_with("/wos/woscc/summary/")
                    })
                {
                    return Err(WosResultUnconfirmed);
                }
                state = next;
                continue;
            }
            // A changed document alone does not establish submission.
            Err(_) => return Err(WosResultUnconfirmed),
        }
        sleep(Duration::from_millis(75)).await;
        state = accessible(client, page, report, commit).await?;
    }
}

async fn export(
    client: &BrowserClient,
    state: &TaskPageState,
    total: u64,
    first: u64,
    report: &mut Report,
    commit: &mut Commit<'_>,
) -> QueryResult<Export> {
    let document = state.document.clone().ok_or(WosResultUnconfirmed)?;
    let target = report.limit.unwrap_or(total).min(total);
    let step = async |phase: &str, last: u64, report: &mut Report, commit: &mut Commit<'_>| {
        loop {
            crate::review::event(
                state.page.id,
                match phase {
                    "configure" => "export.configure",
                    "dispatch" => "export.dispatch",
                    _ => "export.verify",
                },
            );
            let args = serde_json::json!({"phase":phase,"address":state.address,"total":total,
            "first":first,"last":last});
            let expression = format!(
                "({})({args}, {})",
                include_str!("export.js"),
                query_script()
            );
            let action = if phase == "dispatch" {
                TaskAction::Download {
                    document: document.clone(),
                    expression,
                    return_address: state.address.clone(),
                }
            } else {
                TaskAction::Evaluate {
                    document: document.clone(),
                    expression,
                }
            };
            let op = client
                .start_page_action(state.page, action)
                .await
                .map_err(|_| WosResultUnconfirmed)?;
            let value = client
                .wait_managed_page_action(op)
                .await
                .map_err(|_| {
                    if phase == "dispatch" {
                        WosDownloadUnconfirmed
                    } else {
                        WosResultUnconfirmed
                    }
                })?
                .value;
            if let Some(control) = value["control"].as_str() {
                crate::review::event(
                    state.page.id,
                    if value["hidden"] == true {
                        "page.hidden"
                    } else {
                        "page.visible"
                    },
                );
                crate::review::event(
                    state.page.id,
                    match control {
                        "menu" => "controls.menu",
                        "dialog" => "controls.dialog",
                        "custom" => "controls.custom",
                        "fields" => "controls.fields",
                        "readback" => "controls.readback",
                        "inputs" => "controls.inputs",
                        _ => "controls.unknown",
                    },
                );
                return Err(WosExportControls);
            }
            if value == "authentication" {
                // The page reports this only before clicking the export button.
                intervene(client, state, report, commit).await?;
                continue;
            }
            return match value.as_str() {
                Some("controls") => {
                    crate::review::event(state.page.id, "export.controls");
                    Err(WosExportControls)
                }
                Some("range") => Err(WosExportRange),
                Some("results") => Err(WosResultUnconfirmed),
                _ => Ok(value),
            };
        }
    };
    let capacity = step("configure", target, report, commit)
        .await?
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or(WosExportRange)?;
    let last = target.min(first + capacity - 1);
    report.batch = Some(Range {
        first,
        last,
        capacity,
    });
    commit(report, None)?;
    let result = step("dispatch", last, report, commit).await?;
    let path = result["path"].as_str().ok_or(WosDownloadUnconfirmed)?;
    let bytes = std::fs::read(path).map_err(|_| {
        crate::review::event(state.page.id, "file.read_failed");
        WosDownloadUnconfirmed
    })?;
    if result["bytes"].as_u64() != Some(bytes.len() as u64) {
        crate::review::event(state.page.id, "file.length_mismatch");
        return Err(WosDownloadUnconfirmed);
    }
    if step("verify", last, report, commit).await? != true
        || current(client, state.page).await?.document.as_ref() != Some(&document)
    {
        return Err(WosResultUnconfirmed);
    }
    if !std::path::Path::new(path)
        .parent()
        .is_some_and(|dir| matches!(dir.try_exists(), Ok(false)))
    {
        return Err(WosDownloadCleanup);
    }
    crate::review::event(state.page.id, "file.received");
    Ok(Export {
        first,
        last,
        total,
        bytes,
    })
}

async fn intervene(
    client: &BrowserClient,
    state: &TaskPageState,
    report: &mut Report,
    commit: &mut Commit<'_>,
) -> QueryResult<()> {
    let page = state.page;
    let document = state.document.as_ref().ok_or(WosResultUnconfirmed)?;
    let base = origin(&Url::parse(&state.address).map_err(|_| WosResultUnconfirmed)?)?;
    let request = client
        .request_intervention(page, document, "Web of Science", "请在原页面或弹窗完成验证")
        .await
        .map_err(|_| WosAuthenticationRequired)?;
    let cancelled = Transport(Failure::Cancelled);
    loop {
        let active = client
            .interventions(page.task)
            .await
            .map_err(|_| WosHostUnavailable)?
            .into_iter()
            .find(|r| r.id == request.id && r.page == page)
            .ok_or(cancelled)?;
        let pending = crate::access::prepare::Pending::from(active.clone());
        if report.intervention.as_ref() != Some(&pending) {
            report.intervention = Some(pending);
            commit(report, None)?;
        }
        sleep(Duration::from_millis(150)).await;
        let live = current(client, page).await?;
        if report.total.is_some() && live.document != state.document {
            return Err(WosResultUnconfirmed);
        }
        let doc = live.document.ok_or(WosResultUnconfirmed)?;
        if doc != active.document {
            if active.presented {
                continue;
            }
            client
                .withdraw_intervention(active.id)
                .await
                .map_err(|_| WosResultUnconfirmed)?;
        } else {
            let expression = format!("({})({}, null)", query_script(), serde_json::json!(base));
            let op = client
                .start_page_action(
                    page,
                    TaskAction::Evaluate {
                        document: doc,
                        expression,
                    },
                )
                .await
                .map_err(|_| WosResultUnconfirmed)?;
            let Ok(reply) = client.wait_managed_page_action(op).await else {
                continue;
            };
            let waiting = reply.value == "authentication" || reply.main_document.challenge;
            if waiting && !active.review_requested {
                continue;
            }
            if client
                .resolve_intervention(&active, !waiting)
                .await
                .is_err()
                || waiting
            {
                continue;
            }
        }
        report.intervention = None;
        return commit(report, None);
    }
}
