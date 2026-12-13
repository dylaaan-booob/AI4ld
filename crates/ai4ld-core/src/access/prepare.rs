//! A service attempt runs in the desktop host. Clients only submit or read
//! short requests, always against the original desktop instance.
mod carsi;
mod intervention;
use super::{AccessService, Entry, settings};
use crate::{
    Error, ErrorKind, Result,
    browser::{BrowserClient, BrowserCommand, BrowserReply, task::*},
};
pub use intervention::{Receipt, respond};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, SystemTime},
};
use uuid::Uuid;

fn error(kind: ErrorKind, message: &str) -> Error {
    Error {
        kind,
        message: message.into(),
        path: None,
        cause: None,
        run_id: None,
        search_id: None,
        completion_id: None,
    }
}

fn conflict() -> Error {
    error(
        ErrorKind::AccessConflict,
        "服务已变更或不存在，请重新读取配置",
    )
}

fn service(id: Uuid) -> Result<AccessService> {
    settings()?
        .services
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(conflict)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Open,
    Prepare,
    Status,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Request {
    pub id: Uuid,
    pub revision: Uuid,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub id: InterventionId,
    pub revision: InterventionRevision,
    pub reason: String,
    pub feedback: String,
    pub presented: bool,
    pub review_requested: bool,
    pub page: TaskPage,
}

impl From<Intervention> for Pending {
    fn from(request: Intervention) -> Self {
        Self {
            id: request.id,
            revision: request.revision,
            reason: request.reason,
            feedback: request.feedback,
            presented: request.presented,
            review_requested: request.review_requested,
            page: request.page,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Attempt {
    pub id: Uuid,
    #[serde(flatten)]
    pub result: Outcome,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interventions: Vec<Pending>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "outcome")]
pub enum Outcome {
    Preparing,
    Opened {
        target_opened: bool,
        target_page_id: i32,
    },
    Failed {
        error: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Status {
    pub service_id: Uuid,
    pub presented: bool,
    pub latest: Option<Attempt>,
    pub prepared: bool,
    pub last_success: Option<Attempt>,
    pub page: Option<Page>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Page {
    pub generation: ServiceGeneration,
    pub id: i32,
    pub original_document: bool,
    pub occupied: bool,
    pub closing: bool,
    pub error: Option<String>,
}

#[tokio::main(flavor = "current_thread")]
pub async fn execute(id: Uuid, action: Action, progress: impl FnMut(&Status)) -> Result<Status> {
    Request::new(id, action)?.run(progress).await
}

impl Request {
    fn new(id: Uuid, action: Action) -> Result<Self> {
        Ok(Self {
            id,
            revision: service(id)?.revision,
            action,
        })
    }

    async fn send(self, client: &BrowserClient) -> Result<Status> {
        match client.execute(BrowserCommand::Prepare(self)).await {
            Ok(BrowserReply::Prepared(report)) => *report,
            _ => Err(error(
                ErrorKind::Runtime,
                "宿主失联或回执无效，无法确认原操作结果",
            )),
        }
    }

    pub async fn run(self, mut progress: impl FnMut(&Status)) -> Result<Status> {
        let client = BrowserClient::connect()
            .await
            .map_err(|e| error(ErrorKind::Runtime, "无法连接桌面宿主").because(e))?;
        let status = Self {
            action: Action::Status,
            ..self
        };
        if matches!(self.action, Action::Status) {
            return status.send(&client).await;
        }
        if matches!(self.action, Action::Open) {
            let mut state = status.send(&client).await?;
            if state.page.is_some() {
                state.present(&client).await?;
                return Ok(state);
            }
        }
        let mut state = Self {
            action: Action::Prepare,
            ..self
        }
        .send(&client)
        .await?;
        if let Some(Attempt {
            id,
            result: Outcome::Preparing,
            ..
        }) = state.latest
        {
            progress(&state);
            loop {
                tokio::time::sleep(Duration::from_millis(75)).await;
                let previous = state.latest.take().unwrap().interventions;
                state = status.send(&client).await?;
                match &state.latest {
                    Some(item) if item.id == id => {
                        if !matches!(item.result, Outcome::Preparing) {
                            break;
                        }
                        if item.interventions != previous {
                            progress(&state);
                        }
                    }
                    _ => return Err(error(ErrorKind::Runtime, "无法确认原准备结果")),
                }
            }
        }
        if matches!(self.action, Action::Open)
            && matches!(
                state.latest,
                Some(Attempt {
                    result: Outcome::Opened { .. },
                    ..
                })
            )
        {
            state.present(&client).await?;
        }
        Ok(state)
    }
}

impl Status {
    async fn present(&mut self, client: &BrowserClient) -> Result<()> {
        let page = self
            .page
            .as_ref()
            .ok_or_else(|| error(ErrorKind::Runtime, "服务页已关闭"))?;
        client
            .present_service_page(ServicePage {
                service: self.service_id,
                generation: page.generation,
            })
            .await
            .map_err(|_| error(ErrorKind::Runtime, "无法确认服务页呈现，请重新检查状态"))?;
        self.presented = true;
        Ok(())
    }
}

#[derive(Clone)]
struct Success {
    attempt: Attempt,
    page: ServicePage,
    document: String,
    id: i32,
}

#[derive(Clone)]
struct History {
    revision: Uuid,
    latest: Attempt,
    task: Arc<OnceLock<TaskId>>,
    success: Option<Success>,
}

#[derive(Default, Clone)]
pub struct Session(Arc<Mutex<HashMap<Uuid, History>>>);

impl Session {
    pub fn clear(&self) {
        self.0.lock().unwrap().clear();
    }

    pub async fn handle(&self, client: BrowserClient, request: Request) -> Result<Status> {
        let Request {
            id,
            revision,
            action,
        } = request;
        let current = service(id)?;
        if current.revision != revision {
            return Err(conflict());
        }
        let page = client
            .service_page(id)
            .await
            .map_err(|_| error(ErrorKind::Runtime, "无法确认服务页状态"))?;
        let task = self
            .0
            .lock()
            .unwrap()
            .get(&id)
            .filter(|h| h.revision == revision && matches!(h.latest.result, Outcome::Preparing))
            .and_then(|h| h.task.get().copied());
        let pending_requests = match task {
            Some(task) => client.interventions(task).await.unwrap_or_default(),
            None => vec![],
        };
        let mut histories = self.0.lock().unwrap();
        let mut history = histories
            .get(&id)
            .filter(|h| h.revision == revision)
            .cloned();
        if matches!(action, Action::Prepare)
            && !history
                .as_ref()
                .is_some_and(|h| matches!(h.latest.result, Outcome::Preparing))
        {
            let attempt = Uuid::new_v4();
            let previous = page.as_ref().map(|p| (p.page, p.occupied || p.closing));
            let tracking = Arc::new(OnceLock::new());
            let pending = History {
                revision,
                task: tracking.clone(),
                latest: Attempt {
                    id: attempt,
                    result: Outcome::Preparing,
                    interventions: Vec::new(),
                },
                success: history.and_then(|h| h.success),
            };
            histories.insert(id, pending.clone());
            history = Some(pending);
            let session = self.clone();
            tokio::spawn(async move {
                let result = prepare(&client, &current, previous, &tracking).await;
                let mut histories = session.0.lock().unwrap();
                let Some(item) = histories
                    .get_mut(&id)
                    .filter(|item| item.latest.id == attempt)
                else {
                    return;
                };
                match result {
                    Ok((page, document, target)) => {
                        item.latest.result = Outcome::Opened {
                            target_opened: true,
                            target_page_id: target,
                        };
                        item.success = Some(Success {
                            page,
                            document,
                            id: target,
                            attempt: item.latest.clone(),
                        });
                    }
                    Err(reason) => item.latest.result = Outcome::Failed { error: reason },
                }
            });
        }
        if let Some(h) = &mut history
            && matches!(h.latest.result, Outcome::Preparing)
            && task == h.task.get().copied()
        {
            h.latest.interventions = pending_requests.into_iter().map(Pending::from).collect();
        }
        let success = history.as_ref().and_then(|h| h.success.as_ref());
        Ok(Status {
            service_id: id,
            presented: false,
            prepared: success.is_some(),
            last_success: success.map(|s| s.attempt.clone()),
            page: success
                .zip(page)
                .filter(|(s, p)| s.page == p.page)
                .map(|(s, p)| Page {
                    id: s.id,
                    generation: p.page.generation,
                    original_document: p.document.as_ref() == Some(&s.document),
                    occupied: p.occupied,
                    closing: p.closing,
                    error: http_error(&p.main_document).or_else(|| {
                        (!p.error.is_empty() || p.main_document.error.is_some())
                            .then(|| "页面加载失败".into())
                    }),
                }),
            latest: history.map(|h| h.latest),
        })
    }
}

fn http_error(document: &MainDocument) -> Option<String> {
    document
        .status
        .filter(|status| document.committed && !(200..=299).contains(status))
        .map(|status| format!("主文档 HTTP {status}"))
}

type Target = (ServicePage, String, i32);

async fn prepare(
    client: &BrowserClient,
    service: &AccessService,
    previous: Option<(ServicePage, bool)>,
    tracking: &OnceLock<TaskId>,
) -> std::result::Result<Target, String> {
    if matches!(previous, Some((_, true))) {
        return Err("服务页占用中或正在关闭，请稍后再试".into());
    }
    let previous = previous.map(|(page, _)| page);
    let task = client.begin_task().await.map_err(|_| "无法启动准备任务")?;
    let _ = tracking.set(task);
    let limit = Duration::from_secs(600);
    let result = tokio::time::timeout(limit, async {
        let (page, document) = match &service.entry {
            Entry::Carsi { .. } => carsi::visit(client, task, service).await?,
            Entry::Direct { url } => {
                let page = client
                    .new_task_page(task)
                    .await
                    .map_err(|_| "无法创建任务页")?;
                let op = client
                    .start_page_action(
                        page,
                        TaskAction::RepeatableNavigation {
                            address: url.clone(),
                            from_document: None,
                            deadline: SystemTime::now() + limit,
                        },
                    )
                    .await
                    .map_err(|_| "无法访问入口")?;
                let result = client
                    .wait_managed_page_action(op)
                    .await
                    .map_err(|_| "主文档导航失败")?;
                intervention::verify(client, page, result, service, None)
                    .await
                    .map_err(carsi::VisitError::message)?
            }
        };
        if !matches!(self::service(service.id),Ok(s) if s==*service) {
            return Err("服务配置已变更".into());
        }
        let retained = client
            .retain_service_page(service.id, previous, page, &document)
            .await
            .map_err(|_| "服务页占用中、已变更或无法保留")?;
        Ok((retained, document, page.id))
    })
    .await
    .unwrap_or(Err("服务准备超时".into()));
    let ending = if result.is_ok() {
        client.finish_task(task).await
    } else {
        client.cancel_task(task).await
    };
    ending.map_err(|_| "无法确认任务结束")?;
    client
        .wait_task_end(task)
        .await
        .map_err(|_| "无法确认任务结束")?;
    result
}

fn authentication_page(address: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(address) else {
        return true;
    };
    !matches!(url.scheme(), "http" | "https")
        || url
            .host_str()
            .is_some_and(|host| host == "ds.carsi.edu.cn" || host.starts_with("shibboleth."))
        || url.path().to_ascii_lowercase().split('/').any(|part| {
            matches!(
                part,
                "login"
                    | "login.html"
                    | "login.aspx"
                    | "signin"
                    | "signon"
                    | "shibboleth.sso"
                    | "saml"
                    | "saml2"
                    | "wayfless"
                    | "ssostart"
                    | "authorize"
            )
        })
}
