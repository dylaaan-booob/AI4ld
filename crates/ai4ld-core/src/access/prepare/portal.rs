use super::{
    AccessEvent, AccessService, EntryRoute,
    carsi::{self, Route, VisitError},
    intervention::{self, Goal},
};
use crate::browser::{BrowserClient, task::*};
use reqwest::Url;
use serde_json::{Value, json};
use std::time::SystemTime;
use tokio::time::{Duration, Instant, sleep};
const PORTAL_VISIBLE: &str = include_str!("portal-visible.js");
const CONTROL_MS: u64 = if cfg!(feature = "test-support") {
    3000
} else {
    15000
};

pub(super) async fn arrival(
    client: &BrowserClient,
    op: PageOperation,
    failure: &str,
) -> Result<PageResult, VisitError> {
    match client.wait_managed_page_action(op).await {
        Ok(result) => Ok(result),
        Err(e)
            if e.get_ref()
                .is_some_and(|cause| cause.is::<NavigationReplaced>()) =>
        {
            intervention::replacement(client, op.page, None).await
        }
        Err(_) => Err(failure.into()),
    }
}

pub(super) async fn visit(
    client: &BrowserClient,
    mut page: TaskPage,
    mut result: PageResult,
    service: &AccessService,
    mut route: Route,
    deadline: SystemTime,
    flow: &mut super::auth::Flow<'_>,
) -> Result<(TaskPage, String), VisitError> {
    let reason = if let Some(reason) = route.portal {
        reason
    } else {
        let reason = match intervention::verify(
            client,
            page,
            result,
            service,
            Goal::Service(Some(&route)),
            flow,
        )
        .await
        {
            Err(VisitError::Portal(reason)) => reason,
            other => return other,
        };
        // Retain only the task and its service reservation across entry changes.
        while !client
            .task_pages(page.task)
            .await
            .map_err(|_| "无法确认入口页面")?
            .is_empty()
        {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        route = carsi::route(service, Some(reason)).map_err(VisitError::message)?;
        client
            .wait_for_page_capacity(page.task)
            .await
            .map_err(|e| e.to_string())?;
        page = client
            .new_task_page(page.task)
            .await
            .map_err(|e| e.to_string())?;
        let action = TaskAction::Navigate(route.address.to_string());
        let op = match client
            .task(TaskCommand::StartCarsi(
                page,
                action,
                deadline,
                Box::new(CarsiEntry::Fallback),
            ))
            .await
        {
            Ok(TaskReply::Accepted(op)) => op,
            Ok(TaskReply::CoolingUntil(_)) => return Err("站点冷却中，未切换到 Portal".into()),
            _ => return Err("无法确认 Portal 入口派发".into()),
        };
        crate::review::task(page.task, page.id, "entry.portal");
        flow.session.record(
            service.id,
            AccessEvent::Entry {
                route: EntryRoute::Portal,
                reason: Some(reason),
            },
        );
        result = arrival(client, op, "Portal 导航失败").await?;
        reason
    };
    let (page, result) = login(client, page, result, service, &route, deadline, flow)
        .await
        .map_err(|failure| match failure {
            VisitError::Failed(message) if message.starts_with("主文档 HTTP") => {
                VisitError::Failed(format!(
                    "{}，{message}",
                    VisitError::Portal(reason).message()
                ))
            }
            other => other,
        })?;
    enter(client, page, result, service, route, deadline, flow).await
}

async fn evaluate(
    client: &BrowserClient,
    page: TaskPage,
    document: &str,
    expression: String,
) -> Result<Value, String> {
    let op = client
        .start_page_action(
            page,
            TaskAction::Evaluate {
                document: document.into(),
                expression,
            },
        )
        .await
        .map_err(|_| "门户页面已变化")?;
    let result = client
        .wait_managed_page_action(op)
        .await
        .map_err(|_| "门户页面已变化")?;
    Ok(result.value)
}

pub(super) fn official(route: &Route, address: &str, path: &str) -> bool {
    Url::parse(address).is_ok_and(|url| {
        url.origin() == route.address.origin()
            && url.path() == path
            && url.username().is_empty()
            && url.password().is_none()
    })
}

const EXPIRED: VisitError = VisitError::Stopped(super::SchoolStop::CarsiSessionExpired);
const LOGIN: &str = "/login/index.html";

pub(super) fn loaded(page: &TaskPageState) -> Option<PageResult> {
    let main = &page.main_document;
    if page.closing
        || !main.loaded
        || !main.committed
        || page.address.is_empty()
        || page.address == "about:blank"
    {
        return None;
    }
    Some(PageResult {
        main_document: main.clone(),
        document: page.document.clone()?,
        popup: None,
        address: page.address.clone(),
        value: Value::Null,
    })
}

async fn login(
    client: &BrowserClient,
    mut page: TaskPage,
    mut result: PageResult,
    service: &AccessService,
    route: &Route,
    deadline: SystemTime,
    flow: &mut super::auth::Flow<'_>,
) -> Result<(TaskPage, PageResult), VisitError> {
    let mut selected = false;
    let mut returned = false;
    loop {
        if !selected
            && official(route, &result.address, LOGIN)
            && result.main_document.status == Some(200)
        {
            // Preselection can still lead to the selector after /wxds.
            // Allow one directory return after the single selection.
            let (_, document) =
                intervention::verify(client, page, result, service, Goal::PortalControl, flow)
                    .await?;
            result = client
                .task_pages(page.task)
                .await
                .map_err(|_| "无法核实选校页")?
                .iter()
                .find(|p| p.page == page && p.document.as_ref() == Some(&document))
                .and_then(loaded)
                .ok_or("选校页已变化")?;
            if !official(route, &result.address, LOGIN) || result.main_document.status != Some(200)
            {
                continue;
            }
            selected = true;
            returned = false;
            result = select_school(client, page, result, route).await?;
        }
        let document;
        (page, document) = intervention::verify(
            client,
            page,
            result,
            service,
            Goal::Service(Some(route)),
            flow,
        )
        .await?;
        let pages = client
            .task_pages(page.task)
            .await
            .map_err(|_| "无法核实门户页面")?;
        let current = pages
            .iter()
            .find(|p| p.page == page && p.document.as_ref() == Some(&document))
            .and_then(loaded)
            .ok_or("门户页面已变化")?;
        if !official(route, &current.address, "/wxds") {
            return Ok((page, current));
        }
        if returned {
            return Err("门户登录后未进入资源目录".into());
        }
        returned = true;
        let op = client
            .start_page_action(
                page,
                TaskAction::RepeatableNavigation {
                    address: route
                        .address
                        .join("/resource/resource.php")
                        .map_err(|_| "无法构造资源页地址")?
                        .into(),
                    from_document: Some(document),
                    deadline,
                },
            )
            .await
            .map_err(|_| "无法返回门户")?;
        result = arrival(client, op, "门户导航失败").await?;
    }
}

async fn select_school(
    client: &BrowserClient,
    page: TaskPage,
    result: PageResult,
    route: &Route,
) -> Result<PageResult, VisitError> {
    let school = crate::access::INSTITUTIONS
        .iter()
        .find(|i| i.idp_entity_id == route.idp)
        .ok_or("无法确认机构")?;
    let args = json!({"origin":route.address.origin().ascii_serialization(),
            "name":school.name, "idp":route.idp, "timeout":CONTROL_MS});
    let action = evaluate(
        client,
        page,
        &result.document,
        format!("({})({args})", include_str!("institution.js")),
    )
    .await;
    // The selector or submission may already have navigated. Re-observe
    // this page only. Never submit again, even if the receipt is lost.
    let until = Instant::now() + Duration::from_millis(CONTROL_MS);
    loop {
        let pages = client
            .task_pages(page.task)
            .await
            .map_err(|_| "无法确认机构登录页面")?;
        let current = pages
            .iter()
            .find(|p| p.page == page && !p.closing)
            .ok_or("机构登录页已关闭")?;
        if let Some(latest) = loaded(current)
            && (latest.document != result.document
                || matches!(&action,Ok(v) if v=="manual")
                || Instant::now() >= until)
        {
            return Ok(latest);
        }
        if current.main_document.error.is_some() {
            return Err("机构登录页加载失败".into());
        }
        sleep(Duration::from_millis(75)).await;
    }
}

async fn checked_pages(
    client: &BrowserClient,
    portal: TaskPage,
    detail: Option<TaskPage>,
    route: &Route,
) -> Result<Vec<TaskPageState>, VisitError> {
    let pages = client
        .task_pages(portal.task)
        .await
        .map_err(|_| "无法核实任务页面")?;
    if pages.iter().any(|p| {
        (p.page == portal || Some(p.page) == detail)
            && p.main_document.committed
            && official(route, &p.address, LOGIN)
    }) {
        return Err(EXPIRED);
    }
    Ok(pages)
}

async fn search(
    client: &BrowserClient,
    page: TaskPage,
    document: &str,
    route: &Route,
    production: &str,
) -> Result<Url, VisitError> {
    let origin = route.address.origin().ascii_serialization();
    let args = json!({"origin":origin,"production":production,"timeout":CONTROL_MS});
    let expression = format!("({})({args},{PORTAL_VISIBLE})", include_str!("resource.js"));
    let mut result = evaluate(client, page, document, expression.clone()).await;
    let mut retried = false;
    'read: loop {
        let code = result
            .as_ref()
            .map_or(Some("changed"), |search| search["error"].as_str());
        if code == Some("uninitialized")
            && let Ok(value) = &result
        {
            crate::review::event(
                page.id,
                if value["hidden"] == true {
                    "page.hidden"
                } else {
                    "page.visible"
                },
            );
            if value["scripts"] == false {
                crate::review::event(page.id, "portal.jquery_missing");
            }
        }
        crate::review::event(
            page.id,
            match code {
                Some("expired") => "portal.expired",
                Some("uninitialized") => "portal.uninitialized",
                Some("changed") => "portal.changed",
                Some("incomplete") => "portal.incomplete",
                Some("missing") => "portal.missing",
                Some(_) => "portal.error",
                None => "portal.response",
            },
        );
        if code == Some("expired") {
            return Err(EXPIRED);
        }
        // Only a failed read gets the short grace period. Keep the task's outer
        // deadline and cancellation active, never repeat an authentication step.
        if matches!(code, Some("damaged" | "failed" | "changed" | "incomplete")) {
            let until = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < until {
                let pages = checked_pages(client, page, None, route).await?;
                // A native reload can interrupt a read. The host must still own
                // this exact page. A same-URL navigation alone is insufficient.
                if !retried
                    && result.is_err()
                    && let Some(current) = pages.iter().find(|p| p.page == page).and_then(loaded)
                    && current.document != document
                    && current.main_document.status == Some(200)
                    && official(route, &current.address, "/resource/resource.php")
                    && matches!(evaluate(client,page,&current.document,
                    "performance.getEntriesByType('navigation')[0]?.type".into()).await, Ok(value) if value == "reload")
                {
                    retried = true;
                    result = evaluate(client, page, &current.document, expression.clone()).await;
                    continue 'read;
                }
                sleep(Duration::from_millis(50)).await;
            }
        }
        checked_pages(client, page, None, route).await?;
        if let Some(code) = code {
            return Err(match code {
                "ambiguous" => "多个资源 ID 与该产品匹配 (ambiguous_resource)",
                "invalid_detail" => "无法确认官方资源详情地址 (invalid_detail)",
                "missing" => "未找到匹配产品 (resource_not_found)",
                "uninitialized" => "门户资源控件未就绪 (resource_uninitialized)",
                "damaged" => "门户资源响应损坏 (resource_response_damaged)",
                "incomplete" => "未确认门户资源请求完成 (resource_request_incomplete)",
                _ => "门户资源请求失败 (resource_request_failed)",
            }
            .into());
        }
        let selected = result?;
        return selected["detail"]
            .as_str()
            .and_then(|s| route.address.join(s).ok())
            .filter(|url| {
                official(route, url.as_str(), "/resource/resourceDetail.php")
                    && url.fragment().is_none()
                    && url
                        .query_pairs()
                        .filter(|(key, _)| key == "id")
                        .map(|(_, value)| value)
                        .eq(selected["id"].as_str())
            })
            .inspect(|_| crate::review::event(page.id, "portal.match"))
            .ok_or_else(|| "无法确认官方资源详情地址 (invalid_detail)".into());
    }
}

async fn enter(
    client: &BrowserClient,
    page: TaskPage,
    result: PageResult,
    service: &AccessService,
    mut route: Route,
    deadline: SystemTime,
    flow: &mut super::auth::Flow<'_>,
) -> Result<(TaskPage, String), VisitError> {
    let super::Entry::Carsi { production, .. } = &service.entry else {
        unreachable!()
    };
    if !official(&route, &result.address, "/resource/resource.php")
        || super::http_error(&result.main_document).is_some()
    {
        return Err("无法确认资源页".into());
    }
    let url = search(client, page, &result.document, &route, production).await?;
    client
        .wait_for_page_capacity(page.task)
        .await
        .map_err(|e| e.to_string())?;
    let detail = client
        .new_task_page(page.task)
        .await
        .map_err(|e| e.to_string())?;
    let op = client
        .start_page_action(
            detail,
            TaskAction::RepeatableNavigation {
                address: url.to_string(),
                from_document: None,
                deadline,
            },
        )
        .await
        .map_err(|_| "无法访问资源详情")?;
    let source = arrival(client, op, "资源详情导航失败").await;
    checked_pages(client, page, Some(detail), &route).await?;
    let doc = {
        let access =
            intervention::verify(client, detail, source?, service, Goal::PortalControl, flow);
        tokio::pin!(access);
        loop {
            tokio::select! {
                result = &mut access => break result,
                _ = sleep(Duration::from_millis(150)) => {
                    checked_pages(client,page,Some(detail),&route).await?;
                }
            }
        }
    };
    let pages = checked_pages(client, page, Some(detail), &route).await?;
    let (_, document) = doc?;
    let source = pages
        .iter()
        .find(|p| p.page == detail && p.document.as_ref() == Some(&document))
        .and_then(loaded)
        .ok_or("无法确认资源详情页")?;
    if source.address != url.as_str() || super::http_error(&source.main_document).is_some() {
        return Err("无法确认官方资源详情页 (invalid_detail)".into());
    }
    let control = |click| {
        format!(
            "({})({},{click},{PORTAL_VISIBLE})",
            include_str!("detail.js"),
            json!(url.as_str())
        )
    };
    let visit_window = Duration::from_secs(if cfg!(feature = "test-support") {
        3
    } else {
        10
    });
    let until = Instant::now() + visit_window;
    let mut cooling_until = SystemTime::UNIX_EPOCH;
    let mut portal_document = None;
    let op = loop {
        let pages = checked_pages(client, page, Some(detail), &route).await?;
        let directory = pages
            .iter()
            .find(|p| p.page == page)
            .and_then(loaded)
            .filter(|p| official(&route, &p.address, "/resource/resource.php"))
            .ok_or("门户资源页已变化")?;
        let original = portal_document.get_or_insert(directory.document.clone());
        if *original != directory.document
            || !pages.iter().any(|p| {
                p.page == detail
                    && !p.closing
                    && p.document.as_ref() == Some(&source.document)
                    && p.address == source.address
            })
        {
            return Err("访问资源前页面已变化".into());
        }
        if let Ok(remaining) = cooling_until.duration_since(SystemTime::now()) {
            sleep(remaining.min(Duration::from_millis(200))).await;
            continue;
        }
        let ready = evaluate(client, detail, &source.document, control(false)).await;
        if ready.is_err() {
            checked_pages(client, page, Some(detail), &route).await?;
        }
        if ready? != true {
            if Instant::now() >= until {
                return Err("无法确认唯一可操作的访问资源控件".into());
            }
            sleep(Duration::from_millis(75)).await;
            continue;
        }
        // CoolingUntil guarantees that no gesture was dispatched. A lost
        // receipt, in contrast, must never result in a second click.
        let reply = client
            .task(TaskCommand::VisitCarsi(
                detail,
                TaskAction::OpenPopup {
                    document: source.document.clone(),
                    expression: format!(
                        "{}; await new Promise(resolve => setTimeout(resolve, 100));",
                        control(true)
                    ),
                },
                Box::new(CarsiVisit {
                    portal: page,
                    portal_document: original.clone(),
                    portal_url: directory.address,
                    deadline,
                    detail_url: source.address.clone(),
                    directory_origin: route.directory_origin.clone(),
                }),
            ))
            .await;
        let Ok(reply) = reply else {
            checked_pages(client, page, Some(detail), &route).await?;
            return Err("无法发起资源访问".into());
        };
        match reply {
            TaskReply::Accepted(op) => break op,
            TaskReply::CoolingUntil(end) => {
                if end >= deadline {
                    return Err("站点等待期超过准备期限，未点击访问资源".into());
                }
                cooling_until = end;
            }
            _ => return Err("无法确认资源访问操作".into()),
        }
    };
    flow.dispatched = true;
    // OpenPopup reserves one child and binds it to this operation before the
    // gesture. A same-page navigation can destroy the JS receipt immediately.
    // Only page identities, never the receipt or a URL match, can select it.
    let _ = client.wait_managed_page_action(op).await;
    let until = Instant::now() + visit_window;
    let mut selected = None;
    let mut observe = |pages: &[TaskPageState]| -> Result<Option<TaskPage>, String> {
        for p in pages {
            let new_document = p.page == detail
                && p.document
                    .as_ref()
                    .is_some_and(|doc| doc != &source.document);
            let child = p.popup.as_ref().is_some_and(|popup| {
                popup.main_frame
                    && popup.opener == detail
                    && popup.document == source.document
                    && popup.source == PopupSource::Action(op.sequence)
            });
            if (new_document || child)
                && selected
                    .replace(p.page)
                    .is_some_and(|other| other != p.page)
            {
                return Err("多个访问目标，无法确认服务页".into());
            }
        }
        Ok(selected)
    };
    loop {
        let pages = checked_pages(client, page, Some(detail), &route).await?;
        let selected = observe(&pages)?;
        if let Some(target) = pages.iter().find(|p| Some(p.page) == selected)
            && let Some(result) = loaded(target)
        {
            route.portal = None;
            // The original Portal or detail can expire while the Visit
            // target itself is waiting for interactive authentication.
            let verify = intervention::verify(
                client,
                target.page,
                result,
                service,
                Goal::Service(Some(&route)),
                flow,
            );
            tokio::pin!(verify);
            let outcome = loop {
                tokio::select! {
                    result = &mut verify => break result,
                    _ = sleep(Duration::from_millis(150)) => {
                        observe(&checked_pages(client,page,Some(detail),&route).await?)?;
                    }
                }
            };
            observe(&checked_pages(client, page, Some(detail), &route).await?)?;
            return outcome.map_err(|err| match err {
                VisitError::Portal(_) => "无法确认访问目标".into(),
                other => other,
            });
        }
        if Instant::now() >= until {
            return Err("无法确认访问目标".into());
        }
        sleep(Duration::from_millis(50)).await;
    }
}
