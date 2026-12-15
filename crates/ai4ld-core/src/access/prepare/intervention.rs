use super::carsi::{PortalReason, Route, VisitError};
use super::{
    AccessEvent, AccessService, Action, Evidence, Request, authentication_page, error, http_error,
    service,
};
use crate::{
    ErrorKind,
    browser::{BrowserClient, task::*},
};
use reqwest::Url;
use serde::Serialize;
use std::time::Duration;
use uuid::Uuid;

#[derive(Serialize)]
pub struct Receipt {
    service_id: Uuid,
    request_id: InterventionId,
    action: InterventionAction,
}

#[tokio::main(flavor = "current_thread")]
pub async fn respond(
    id: Uuid,
    request: InterventionId,
    revision: InterventionRevision,
    action: InterventionAction,
) -> crate::Result<Receipt> {
    let status = Request::new(id, Action::Status)?;
    let client = BrowserClient::existing()
        .await
        .map_err(|_| error(ErrorKind::Runtime, "无法连接原桌面宿主"))?;
    let latest = status.send(&client).await?.latest;
    if !latest.is_some_and(|attempt| {
        attempt
            .interventions
            .iter()
            .any(|p| p.id == request && p.revision == revision)
    }) {
        return Err(error(
            ErrorKind::AccessConflict,
            "介入请求已更新或结束，请重新查看",
        ));
    }
    client
        .respond_at(request, revision, action)
        .await
        .map_err(|_| error(ErrorKind::Runtime, "无法确认介入操作，请查看当前请求和反馈"))?;
    Ok(Receipt {
        service_id: id,
        request_id: request,
        action,
    })
}

async fn observe(
    client: &BrowserClient,
    page: TaskPage,
    document: &str,
    route: Option<&Route>,
    report: Option<&(dyn Fn(AccessEvent) + Sync)>,
) -> std::io::Result<PageResult> {
    let wos = route.is_some_and(|r| r.wos && r.portal.is_none());
    let landing = include_str!("../landing.js");
    let expression = if wos {
        include_str!("wos-landing.js").replace("LANDING", landing)
    } else {
        landing.to_owned()
    };
    let mut watch = crate::access::observation::Watch::default();
    let mut previous = None;
    loop {
        let op = client
            .start_page_action(
                page,
                TaskAction::Evaluate {
                    document: document.into(),
                    expression: expression.clone(),
                },
            )
            .await?;
        let observed = client.wait_managed_page_action(op).await?;
        let status = observed.main_document.status;
        let mut evidence = Evidence::classify(
            &observed.main_document,
            observed.value.as_str().unwrap_or_default(),
        );
        if evidence == Evidence::Target
            && let Some(route) = route
            && route.portal.is_none()
            && let Ok(url) = Url::parse(&observed.address)
            && (route.initiator(&url)
                || (!authentication_page(&observed.address)
                    && matches!(route.landing(&url), Err(VisitError::Portal(_)))))
        {
            evidence = Evidence::Location;
        }
        // When already in intervention, inspect the latest state once per
        // review. Never restart the automatic grace for the original obstacle.
        if report.is_none() && evidence.requires_intervention() {
            return Ok(observed);
        }
        if !watch.waiting(evidence, false) {
            if let Some(report) = report {
                report(AccessEvent::Observed { evidence, status });
            }
            crate::review::landing(page.id, observed.value.as_str().unwrap_or_default());
            return Ok(observed);
        }
        if previous != Some(evidence) {
            previous = Some(evidence);
            if let Some(report) = report {
                report(AccessEvent::Waiting { evidence, status });
                crate::review::record(page.id, "access.waiting", status);
            }
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

fn blocked(
    observed: &PageResult,
    route: Option<&Route>,
    initial: bool,
) -> Result<bool, VisitError> {
    let main = &observed.main_document;
    if !main.committed || !main.loaded || main.error.is_some() || main.status.is_none() {
        return Err("未确认目标主文档".into());
    }
    if observed.value == "institutional_sign_in_error" {
        return Err("机构登录请求出错，未确认服务访问权限".into());
    }
    let evidence = Evidence::classify(main, observed.value.as_str().unwrap_or_default());
    if evidence.requires_intervention() {
        return Ok(true);
    }
    if let Some(reason) = http_error(main) {
        if initial
            && let Some(route) = route
            && route.portal.is_none()
            && evidence == Evidence::Http
            && let Some(status @ (403 | 404 | 410)) = main.status
            && (status != 403 || matches!(observed.value.as_str(), Some("denied" | "target")))
            && Url::parse(&observed.address).is_ok_and(|u| u.origin() == route.address.origin())
        {
            return Err(VisitError::Portal(PortalReason::Refused(status)));
        }
        return Err(reason.into());
    }
    if let Some(route) = route
        && route.portal.is_some()
    {
        return Ok(!["/resource/resource.php", "/wxds"]
            .iter()
            .any(|path| super::portal::official(route, &observed.address, path)));
    }
    if observed.value != "target" && observed.value != "wos_shell" {
        return Err("无法确认目标页面内容".into());
    }
    let authentication = authentication_page(&observed.address);
    if let Some(route) = route {
        let url = Url::parse(&observed.address).map_err(|_| "未确认目标地址")?;
        if route.wos
            && url.query_pairs().any(|(key, _)| {
                matches!(
                    key.to_ascii_lowercase().as_str(),
                    "code" | "ticket" | "samlrequest" | "samlresponse" | "relaystate" | "execution"
                )
            })
        {
            return Err("未离开 Web of Science 认证回调页".into());
        }
        if route.initiator(&url) {
            return Err(if initial {
                VisitError::Portal(PortalReason::Initiator)
            } else {
                "认证后仍停留在发起页".into()
            });
        }
        if super::authentication_redirect(&route.idp, &url) {
            return Ok(true);
        }
        if let Err(reason) = route.landing(&url) {
            return Err(if initial {
                reason
            } else {
                "认证后目标主机与服务不符".into()
            });
        }
    }
    Ok(authentication)
}

fn applicable(expected: &AccessService) -> Result<(), String> {
    if matches!(service(expected.id), Ok(s) if &s == expected) {
        Ok(())
    } else {
        Err("服务配置已变更".into())
    }
}

// Entry pages can redirect themselves between the load event and inspection.
// Only read the same reserved page. Never replay navigation or a form action.
// The surrounding Prepare deadline and cancellation still apply.
pub(super) async fn replacement(
    client: &BrowserClient,
    page: TaskPage,
    old: Option<&str>,
) -> Result<PageResult, VisitError> {
    loop {
        let current = client
            .task_pages(page.task)
            .await
            .map_err(|_| "无法核实入口页面")?
            .into_iter()
            .find(|p| p.page == page && !p.closing)
            .ok_or("入口页面已关闭")?;
        if current.main_document.error.is_some() {
            return Err("入口页面加载失败".into());
        }
        if let Some(next) = super::portal::loaded(&current) {
            if Some(next.document.as_str()) == old {
                return Err("无法核实当前文档".into());
            }
            return Ok(next);
        }
        tokio::time::sleep(Duration::from_millis(75)).await;
    }
}

async fn landing(
    client: &BrowserClient,
    page: TaskPage,
    result: PageResult,
    service: &AccessService,
    route: Option<&Route>,
    flow: &mut super::auth::Flow<'_>,
) -> Result<PageResult, VisitError> {
    let mut result = result;
    loop {
        if let Some(route) = route {
            result = flow
                .advance(client, page, result, service, &route.idp)
                .await?;
        }
        match observe(
            client,
            page,
            &result.document,
            route,
            Some(&|event| flow.session.record(service.id, event)),
        )
        .await
        {
            Ok(observed) => return Ok(observed),
            Err(_) => {
                result = replacement(client, page, Some(&result.document)).await?;
                flow.session
                    .record(service.id, AccessEvent::DocumentReplaced);
            }
        }
    }
}

// Portal controls have their own exact origin, URL and action checks.
// Do not run institution actions or accept a popup on their behalf.
pub(super) enum Goal<'a> {
    Service(Option<&'a Route>),
    PortalControl,
}

pub(super) async fn verify(
    client: &BrowserClient,
    page: TaskPage,
    result: PageResult,
    service: &AccessService,
    goal: Goal<'_>,
    flow: &mut super::auth::Flow<'_>,
) -> Result<(TaskPage, String), VisitError> {
    let route = match goal {
        Goal::Service(route) => route,
        Goal::PortalControl => None,
    };
    let waiting_for_access = |result: &PageResult, initial| {
        if matches!(goal, Goal::PortalControl) {
            // The caller separately validates load, status, location and
            // readiness (including the hidden CARSI body fade).
            match Evidence::classify(
                &result.main_document,
                result.value.as_str().unwrap_or_default(),
            ) {
                Evidence::Target | Evidence::Empty => Ok(false),
                e if e.requires_intervention() => Ok(true),
                _ => Err("无法核实门户访问状态".into()),
            }
        } else {
            blocked(result, route, initial)
        }
    };
    let mut observed = landing(client, page, result, service, route, flow).await?;
    match waiting_for_access(&observed, !flow.dispatched) {
        Err(issue @ VisitError::Portal(_)) => {
            // The page can submit a form even after the final DOM observation.
            // Bind the decision to the document at native close, before Portal.
            let close = TaskCommand::RetireWayfless(page, observed.document, observed.address);
            if !matches!(client.task(close).await, Ok(TaskReply::Closing)) {
                return Err("无法确认仍处在认证前的 WAYFless 入口，未切换到门户".into());
            }
            return Err(issue);
        }
        Err(issue) => return Err(issue),
        Ok(false) => return Ok((page, observed.document)),
        Ok(true) => {}
    }
    let step = format!("准备服务 · {}", &service.id.to_string()[..8]);
    let reason = "请研究者在原页完成登录或验证";
    loop {
        applicable(service)?;
        let request = client
            .request_intervention(page, &observed.document, &step, reason)
            .await
            .map_err(|_| "无法在当前页面请求介入")?;
        crate::review::event(page.id, "access.intervention");
        flow.session.record(
            service.id,
            AccessEvent::Intervention {
                evidence: Evidence::classify(
                    &observed.main_document,
                    observed.value.as_str().unwrap_or_default(),
                ),
                status: observed.main_document.status,
            },
        );
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let snapshot = client
                .interventions(page.task)
                .await
                .map_err(|_| "介入任务已取消或结束")?
                .into_iter()
                .find(|r| r.id == request.id && r.page == page)
                .ok_or("介入请求已撤回")?;
            let pages = client
                .task_pages(page.task)
                .await
                .map_err(|_| "无法确认介入页面")?;
            let current = pages
                .iter()
                .find(|p| p.page == page && !p.closing)
                .ok_or("介入页面已关闭")?;
            if current.main_document.error.is_some() {
                return Err("介入页面加载失败".into());
            }
            let Some(document) = current
                .document
                .clone()
                .filter(|_| current.main_document.loaded)
            else {
                continue;
            };
            // A navigation can invalidate the observation while it is in flight.
            let Ok(latest) = observe(client, page, &document, route, None).await else {
                continue;
            };
            // The page may have begun loading a new main frame between the
            // snapshot and Evaluate. Only re-observe, never repeat the action.
            if !latest.main_document.committed || !latest.main_document.loaded {
                continue;
            }
            applicable(service)?;
            if observed.document != document {
                flow.session
                    .record(service.id, AccessEvent::DocumentReplaced);
            }
            if let Some(route) = route {
                let step = match super::auth::inspect(client, page, &latest, &route.idp).await {
                    Ok(step) => step,
                    Err(error @ VisitError::Failed(_)) => {
                        replacement(client, page, Some(&document))
                            .await
                            .map_err(|_| error)?;
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                if matches!(step.as_str(), "terms" | "release") && observed.document != document {
                    // A manual login reached consent. End input on this exact
                    // request before automating the newly committed page.
                    if snapshot.presented {
                        if client.resolve_intervention(&snapshot, true).await.is_err() {
                            continue;
                        }
                    } else {
                        client
                            .withdraw_intervention(snapshot.id)
                            .await
                            .map_err(|_| "介入请求已撤回")?;
                    }
                    observed = landing(client, page, latest, service, Some(route), flow).await?;
                    if !blocked(&observed, Some(route), false)? {
                        return Ok((page, observed.document));
                    }
                    break;
                }
            }
            if snapshot.document != document {
                if snapshot.presented {
                    continue;
                }
                // A hidden page navigated on its own. Its request still belongs to the old Document.
                client
                    .withdraw_intervention(snapshot.id)
                    .await
                    .map_err(|_| "介入请求已撤回")?;
                if !waiting_for_access(&latest, false)? {
                    return Ok((page, document));
                }
                observed = latest;
                break;
            }
            let waiting = waiting_for_access(&latest, false)?;
            // A manual authentication popup can itself become the resource.
            // Only consider live children of this exact intervention, never a URL match alone.
            if route.is_some() && snapshot.presented {
                let mut target = (!waiting).then_some((page, document.clone()));
                for child in pages.iter().filter(|p| {
                    !p.closing
                        && p.popup.as_ref().is_some_and(|origin| {
                            origin.source == PopupSource::Intervention(snapshot.id)
                        })
                }) {
                    let Some(doc) = child
                        .document
                        .as_deref()
                        .filter(|_| child.main_document.loaded)
                    else {
                        continue;
                    };
                    let Ok(candidate) = observe(client, child.page, doc, route, None).await else {
                        continue;
                    };
                    if matches!(blocked(&candidate, route, false), Ok(false))
                        && target.replace((child.page, candidate.document)).is_some()
                    {
                        return Err("多个页面到达目标，无法确认服务页".into());
                    }
                }
                if let Some(target) = target {
                    applicable(service)?;
                    if client.resolve_intervention(&snapshot, true).await.is_ok() {
                        return Ok(target);
                    }
                    continue;
                }
            }
            if waiting && !snapshot.review_requested {
                continue;
            }
            if client
                .resolve_intervention(&snapshot, !waiting)
                .await
                .is_ok()
                && !waiting
            {
                return Ok((page, document));
            }
        }
    }
}
