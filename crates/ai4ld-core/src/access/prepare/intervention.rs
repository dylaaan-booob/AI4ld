use super::{AccessService, Action, Request, authentication_page, error, http_error, service};
use crate::{
    ErrorKind,
    browser::{BrowserClient, task::*},
};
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
) -> std::io::Result<PageResult> {
    let op = client
        .start_page_action(
            page,
            TaskAction::Evaluate {
                document: document.into(),
                expression: include_str!("../landing.js").into(),
            },
        )
        .await?;
    client.wait_managed_page_action(op).await
}

fn blocked(observed: &PageResult) -> Result<bool, String> {
    let main = &observed.main_document;
    if !main.committed || !main.loaded || main.error.is_some() || main.status.is_none() {
        return Err("未确认目标主文档".into());
    }
    if observed.value == "authentication" {
        return Ok(true);
    }
    if let Some(reason) = http_error(main) {
        return Err(reason);
    }
    if observed.value != "target" {
        return Err("无法确认目标页面内容".into());
    }
    Ok(authentication_page(&observed.address))
}

fn applicable(expected: &AccessService) -> Result<(), String> {
    if matches!(service(expected.id), Ok(s) if &s == expected) {
        Ok(())
    } else {
        Err("服务配置已变更".into())
    }
}

pub(super) async fn verify(
    client: &BrowserClient,
    page: TaskPage,
    result: PageResult,
    service: &AccessService,
) -> Result<(TaskPage, String), String> {
    let mut observed = observe(client, page, &result.document)
        .await
        .map_err(|_| "无法核实当前文档")?;
    if !blocked(&observed)? {
        return Ok((page, observed.document));
    }
    let step = format!("准备服务 · {}", &service.id.to_string()[..8]);
    let reason = "请研究者在原页完成登录或验证";
    loop {
        applicable(service)?;
        let request = client
            .request_intervention(page, &observed.document, &step, reason)
            .await
            .map_err(|_| "无法在当前页面请求介入")?;
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let snapshot = client
                .interventions(page.task)
                .await
                .map_err(|_| "介入任务已取消或结束")?
                .into_iter()
                .find(|r| r.id == request.id && r.page == page)
                .ok_or("介入请求已撤回")?;
            let current = client
                .task_pages(page.task)
                .await
                .map_err(|_| "无法确认介入页面")?
                .into_iter()
                .find(|p| p.page == page && !p.closing)
                .ok_or("介入页面已关闭")?;
            if current.main_document.error.is_some() {
                return Err("介入页面加载失败".into());
            }
            let Some(document) = current.document.filter(|_| current.main_document.loaded) else {
                continue;
            };
            // A navigation can invalidate the observation while it is in flight.
            let Ok(latest) = observe(client, page, &document).await else {
                continue;
            };
            applicable(service)?;
            if snapshot.document != document {
                if snapshot.presented {
                    continue;
                }
                // A hidden page navigated on its own. Its request still belongs to the old Document.
                client
                    .withdraw_intervention(snapshot.id)
                    .await
                    .map_err(|_| "介入请求已撤回")?;
                if !blocked(&latest)? {
                    return Ok((page, document));
                }
                observed = latest;
                break;
            }
            let waiting = blocked(&latest)?;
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
