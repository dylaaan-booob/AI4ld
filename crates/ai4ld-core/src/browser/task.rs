//! Task references are minted by a single running host and never recreated on reconnect.
//! Task, intervention and retention identities are not interchangeable.
//!
//! ```compile_fail,E0308
//! use ai4ld_core::browser::{BrowserClient, task::Intervention};
//! async fn cancel(client: &BrowserClient, request: Intervention) {
//!     client.cancel_task(request.id).await.unwrap();
//! }
//! ```
//!
//! ```compile_fail,E0308
//! use ai4ld_core::browser::task::ServicePage;
//! fn replace(mut page: ServicePage) {
//!     page.generation = page.service;
//! }
//! ```
use super::{BrowserClient, BrowserCommand, BrowserReply};
use serde::{Deserialize, Serialize};
use std::{io, time::Duration};
use uuid::Uuid;

macro_rules! identity {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub struct $name(Uuid);

        impl $name {
            pub fn new_v4() -> Self {
                Self(Uuid::new_v4())
            }
        }
    };
}

identity!(TaskId);
identity!(InterventionId);
identity!(InterventionRevision);
identity!(ServiceGeneration);

impl std::str::FromStr for InterventionId {
    type Err = uuid::Error;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        value.parse().map(Self)
    }
}

impl std::str::FromStr for InterventionRevision {
    type Err = uuid::Error;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        value.parse().map(Self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPage {
    pub task: TaskId,
    pub id: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskStatus {
    Active,
    Finishing,
    Finished,
    Cancelling,
    Cancelled,
}

/// A live control and the navigation the publication workflow has qualified.
/// For GET forms `url` includes the submitted query. No fields are persisted.
#[derive(Serialize, Deserialize)]
pub struct Native {
    pub page: TaskPage,
    pub document: String,
    pub selector: String,
    pub method: String,
    pub url: String,
    /// HTML navigation target, including existing named frames or a new popup.
    pub target: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum TaskAction {
    /// In-process only. Never accepted from a BrowserClient.
    #[serde(skip)]
    Institution {
        document: String,
        address: String,
        function: String,
        step: String,
        credentials: Option<(String, String)>,
    },
    Navigate(String),
    /// Trigger one native popup with a transient user gesture. The script
    /// runs as an async function body. Await any work before opening.
    /// Only the native popup identity is returned, not JS window objects.
    OpenPopup {
        document: String,
        expression: String,
    },
    /// The caller has verified this exact navigation can be repeated.
    /// Never authorize an entry action, submitted form or one-use callback.
    RepeatableNavigation {
        address: String,
        /// For a follow-up, require the same Document that produced the destination.
        from_document: Option<String>,
        deadline: std::time::SystemTime,
    },
    /// One native download from the identified main document. The action
    /// returns the observed anchor URL. The host owns the file until the next action.
    Download {
        document: String,
        expression: String,
        return_address: String,
    },
    /// Only the completed "submitted" receipt survives navigation. The caller
    /// must independently verify the new document and its query.
    SubmitQuery {
        document: String,
        expression: String,
    },
    Evaluate {
        document: String,
        expression: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageOperation {
    pub page: TaskPage,
    pub sequence: i32,
}

/// Main-frame evidence from this page only. A missing status means the
/// original response could not be verified, even after a successful load.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MainDocument {
    /// One explicit verification marker on this main response.
    #[serde(default)]
    pub challenge: bool,
    pub committed: bool,
    pub status: Option<u16>,
    pub loaded: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageResult {
    pub main_document: MainDocument,
    /// Creation does not guarantee the page still exists. Query task_pages
    /// for its live document before acting on it.
    pub popup: Option<TaskPage>,
    pub address: String,
    pub document: String,
    pub value: serde_json::Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PopupSource {
    Action(i32),
    Intervention(InterventionId),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopupOrigin {
    pub opener: TaskPage,
    pub source: PopupSource,
    /// Top-level document of the opener at the time of the request.
    pub document: String,
    /// Actual originating CEF frame, including child frames.
    pub frame_id: String,
    pub main_frame: bool,
    /// Native popup id, scoped to the opening browser.
    pub popup_id: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskPageState {
    /// A main-frame GET received PDF headers, even if no DOM committed.
    /// This says nothing about file completeness or identity.
    #[serde(default)]
    pub pdf_get: bool,
    pub main_document: MainDocument,
    pub popup: Option<PopupOrigin>,
    pub page: TaskPage,
    pub address: String,
    pub document: Option<String>,
    /// Current main frame load error, including navigations triggered by the site.
    pub error: String,
    pub closing: bool,
}

/// Visit has two possible destinations (current page or popup) but only
/// one gesture. The host checks both sites before reserving that gesture.
#[derive(Serialize, Deserialize)]
pub struct CarsiVisit {
    pub portal: TaskPage,
    pub portal_document: String,
    pub portal_url: String,
    pub deadline: std::time::SystemTime,
    pub detail_url: String,
    pub directory_origin: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub enum CarsiEntry {
    Wayfless { idp: String },
    Portal,
    Fallback,
}

#[derive(Serialize, Deserialize)]
pub enum TaskCommand {
    Retain {
        service: Uuid,
        previous: Option<ServicePage>,
        page: TaskPage,
        document: String,
    },
    Acquire(TaskId, ServicePage),
    Service(Uuid),
    Release(ServicePage),
    Present(ServicePage),
    RequestIntervention(TaskPage, String, String, String),
    Interventions(TaskId),
    Respond(InterventionId, InterventionAction),
    RespondAt(InterventionId, InterventionRevision, InterventionAction),
    ResolveIntervention(InterventionId, InterventionRevision, bool),
    WithdrawIntervention(InterventionId),
    Ready(TaskPage),
    SiteCooldown(String),
    Pages(TaskId),
    Close(TaskPage),
    /// Retire this precise document only while the original GET chain
    /// still permits changing entry.
    RetireWayfless(TaskPage, String, String),
    Start(TaskPage, TaskAction),
    StartCarsi(TaskPage, TaskAction, std::time::SystemTime, Box<CarsiEntry>),
    VisitCarsi(TaskPage, TaskAction, Box<CarsiVisit>),
    Poll(PageOperation),
    Begin,
    NewPage(TaskId),
    ReserveService(TaskId),
    NewServicePage(TaskId, Option<ServicePage>),
    PageCapacity(TaskId),
    Finish(TaskId),
    Cancel(TaskId),
    Interrupt(PageOperation),
    Status(TaskId),
}

#[derive(Serialize, Deserialize)]
pub enum TaskReply {
    Retained(ServicePage),
    Service(Option<ServicePageState>),
    Requested(Intervention),
    Responded,
    Interventions(Vec<Intervention>),
    Capacity(bool),
    Ready(bool),
    Pages(Vec<TaskPageState>),
    Closing,
    Accepted(PageOperation),
    CoolingUntil(std::time::SystemTime),
    Result(Option<PageResult>),
    NavigationReplaced,
    Started(TaskId),
    Created(TaskPage),
    Status(TaskStatus),
}

#[derive(Debug)]
pub(crate) struct NavigationReplaced;

impl std::fmt::Display for NavigationReplaced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("原文档已失效")
    }
}
impl std::error::Error for NavigationReplaced {}

fn unexpected() -> io::Error {
    io::Error::other("桌面宿主回执类型不符")
}

impl BrowserClient {
    pub(crate) async fn task(&self, command: TaskCommand) -> io::Result<TaskReply> {
        match self.execute(BrowserCommand::Task(command)).await? {
            BrowserReply::Task(reply) => Ok(reply),
            _ => Err(unexpected()),
        }
    }

    pub async fn begin_task(&self) -> io::Result<TaskId> {
        match self.task(TaskCommand::Begin).await? {
            TaskReply::Started(task) => Ok(task),
            _ => Err(unexpected()),
        }
    }

    /// Wait only for transient competition. This observer can be dropped at
    /// any time, even when ready: it never reserves capacity or creates a page.
    pub async fn wait_for_page_capacity(&self, task: TaskId) -> io::Result<()> {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                match self.task(TaskCommand::PageCapacity(task)).await? {
                    TaskReply::Capacity(true) => return Ok(()),
                    TaskReply::Capacity(false) => {
                        tokio::time::sleep(Duration::from_millis(50)).await
                    }
                    _ => return Err(unexpected()),
                }
            }
        })
        .await
        .unwrap_or_else(|_| Err(io::Error::new(io::ErrorKind::TimedOut, "等待页面容量超时")))
    }

    /// WouldBlock means the caller can wait_for_page_capacity. Task status
    /// and capacity are checked together again when actually creating.
    pub async fn new_task_page(&self, task: TaskId) -> io::Result<TaskPage> {
        self.create_page(TaskCommand::NewPage(task)).await
    }

    /// Queue for a retained slot without consuming a temporary browser
    /// while an earlier service establishes the institution's login.
    pub(crate) async fn reserve_service(&self, task: TaskId) -> io::Result<()> {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                match self.task(TaskCommand::ReserveService(task)).await? {
                    TaskReply::Capacity(true) => return Ok(()),
                    TaskReply::Capacity(false) => {
                        tokio::time::sleep(Duration::from_millis(50)).await
                    }
                    _ => return Err(unexpected()),
                }
            }
        })
        .await
        .unwrap_or_else(|_| {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "等待页面容量超时，请释放页面后重试",
            ))
        })
    }

    /// Service admission reserves the eventual retained slot and creates
    /// a task page under the same host decision. Only retry a refusal that
    /// definitely did not create a page.
    pub(crate) async fn prepare_page(
        &self,
        task: TaskId,
        previous: Option<ServicePage>,
    ) -> io::Result<TaskPage> {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                match self
                    .create_page(TaskCommand::NewServicePage(task, previous))
                    .await
                {
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        tokio::time::sleep(Duration::from_millis(50)).await
                    }
                    result => return result,
                }
            }
        })
        .await
        .unwrap_or_else(|_| {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "等待页面容量超时，请释放页面后重试",
            ))
        })
    }

    async fn create_page(&self, command: TaskCommand) -> io::Result<TaskPage> {
        let page = match self.task(command).await? {
            TaskReply::Created(page) => page,
            TaskReply::Capacity(false) => {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "页面容量暂时不足，已为弹窗预留空间",
                ));
            }
            _ => return Err(unexpected()),
        };
        // A very fast initial navigation can commit before Page.enable has
        // completed. Wait for all observer subscriptions before handing off.
        let ready = tokio::time::timeout(super::STARTUP, async {
            loop {
                match self.task(TaskCommand::Ready(page)).await? {
                    TaskReply::Ready(true) => return Ok(page),
                    TaskReply::Ready(false) => tokio::time::sleep(Duration::from_millis(20)).await,
                    _ => return Err(unexpected()),
                }
            }
        })
        .await
        .unwrap_or_else(|_| Err(io::Error::new(io::ErrorKind::TimedOut, "任务页初始化超时")));
        if ready.is_err() {
            let _ = self.close_task_page(page).await;
        }
        ready
    }

    pub async fn task_pages(&self, task: TaskId) -> io::Result<Vec<TaskPageState>> {
        match self.task(TaskCommand::Pages(task)).await? {
            TaskReply::Pages(pages) => Ok(pages),
            _ => Err(unexpected()),
        }
    }

    /// A closing page remains in task_pages until OnBeforeClose.
    pub async fn close_task_page(&self, page: TaskPage) -> io::Result<()> {
        match self.task(TaskCommand::Close(page)).await? {
            TaskReply::Closing => Ok(()),
            _ => Err(unexpected()),
        }
    }

    pub(crate) async fn start_carsi_entry(
        &self,
        page: TaskPage,
        action: TaskAction,
        limit: Duration,
        wayfless_idp: Option<&str>,
    ) -> io::Result<(PageOperation, std::time::SystemTime)> {
        loop {
            let deadline = std::time::SystemTime::now() + limit;
            match self
                .task(TaskCommand::StartCarsi(
                    page,
                    action.clone(),
                    deadline,
                    Box::new(match wayfless_idp {
                        Some(idp) => CarsiEntry::Wayfless {
                            idp: idp.to_owned(),
                        },
                        None => CarsiEntry::Portal,
                    }),
                ))
                .await?
            {
                TaskReply::Accepted(operation) => return Ok((operation, deadline)),
                // The host has not started a navigation. Keep the same turn
                // until dispatch, even when a later response extends cooldown.
                TaskReply::CoolingUntil(until) => {
                    tokio::time::sleep(
                        until
                            .duration_since(std::time::SystemTime::now())
                            .unwrap_or_default(),
                    )
                    .await;
                }
                _ => return Err(unexpected()),
            }
        }
    }

    pub async fn start_page_action(
        &self,
        page: TaskPage,
        action: TaskAction,
    ) -> io::Result<PageOperation> {
        match self.task(TaskCommand::Start(page, action)).await? {
            TaskReply::Accepted(operation) => Ok(operation),
            _ => Err(unexpected()),
        }
    }

    pub async fn page_result(&self, operation: PageOperation) -> io::Result<Option<PageResult>> {
        match self.task(TaskCommand::Poll(operation)).await? {
            TaskReply::Result(result) => Ok(result),
            TaskReply::NavigationReplaced => Err(io::Error::other(NavigationReplaced)),
            _ => Err(unexpected()),
        }
    }

    pub async fn wait_page_action(&self, operation: PageOperation) -> io::Result<PageResult> {
        self.wait(operation, true).await
    }

    /// Interrupting this wait leaves the independently managed work running.
    pub async fn wait_managed_page_action(
        &self,
        operation: PageOperation,
    ) -> io::Result<PageResult> {
        self.wait(operation, false).await
    }

    async fn wait(&self, operation: PageOperation, synchronous: bool) -> io::Result<PageResult> {
        use tokio::signal::unix::{SignalKind, signal};
        let mut interrupt = signal(SignalKind::interrupt())?;
        tokio::select! {
            _ = interrupt.recv() => {
                if synchronous {
                    self.status_reply(TaskCommand::Interrupt(operation)).await?;
                }
                Err(io::ErrorKind::Interrupted.into())
            }
            result = async {
                loop {
                    if let Some(result) = self.page_result(operation).await? {
                        return Ok(result);
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            } => result,
        }
    }

    async fn status_reply(&self, command: TaskCommand) -> io::Result<TaskStatus> {
        match self.task(command).await? {
            TaskReply::Status(status) => Ok(status),
            _ => Err(unexpected()),
        }
    }

    pub async fn finish_task(&self, task: TaskId) -> io::Result<TaskStatus> {
        self.status_reply(TaskCommand::Finish(task)).await
    }

    /// Acceptance initiates closure. Check wait_task_end for actual disposal.
    pub async fn cancel_task(&self, task: TaskId) -> io::Result<TaskStatus> {
        self.status_reply(TaskCommand::Cancel(task)).await
    }

    pub async fn task_status(&self, task: TaskId) -> io::Result<TaskStatus> {
        self.status_reply(TaskCommand::Status(task)).await
    }

    pub async fn wait_task_end(&self, task: TaskId) -> io::Result<TaskStatus> {
        loop {
            let status = self.task_status(task).await?;
            if matches!(status, TaskStatus::Finished | TaskStatus::Cancelled) {
                return Ok(status);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Intervention {
    pub id: InterventionId,
    pub page: TaskPage,
    pub document: String,
    pub step: String,
    pub reason: String,
    pub presented: bool,
    pub review_requested: bool,
    pub feedback: String,
    pub revision: InterventionRevision,
}

impl BrowserClient {
    pub async fn request_intervention(
        &self,
        page: TaskPage,
        document: &str,
        step: &str,
        reason: &str,
    ) -> io::Result<Intervention> {
        match self
            .task(TaskCommand::RequestIntervention(
                page,
                document.into(),
                step.into(),
                reason.into(),
            ))
            .await?
        {
            TaskReply::Requested(request) => Ok(request),
            _ => Err(unexpected()),
        }
    }

    pub async fn interventions(&self, task: TaskId) -> io::Result<Vec<Intervention>> {
        match self.task(TaskCommand::Interventions(task)).await? {
            TaskReply::Interventions(requests) => Ok(requests),
            _ => Err(unexpected()),
        }
    }

    /// Can be selected alongside a synchronous business result. Dropping this
    /// future detaches only the observer. The owner controls cancellation.
    pub async fn wait_for_intervention(&self, task: TaskId) -> io::Result<Intervention> {
        loop {
            if let Some(request) = self.interventions(task).await?.into_iter().next() {
                return Ok(request);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterventionAction {
    Present,
    Review,
    Cancel,
}

impl BrowserClient {
    async fn respond(&self, id: InterventionId, action: InterventionAction) -> io::Result<()> {
        match self.task(TaskCommand::Respond(id, action)).await? {
            TaskReply::Responded => Ok(()),
            _ => Err(unexpected()),
        }
    }

    pub(crate) async fn respond_at(
        &self,
        id: InterventionId,
        revision: InterventionRevision,
        action: InterventionAction,
    ) -> io::Result<()> {
        match self
            .task(TaskCommand::RespondAt(id, revision, action))
            .await?
        {
            TaskReply::Responded => Ok(()),
            _ => Err(unexpected()),
        }
    }

    pub async fn present_intervention(&self, id: InterventionId) -> io::Result<()> {
        self.respond(id, InterventionAction::Present).await
    }

    /// Asks the owner to check again. This never confirms the outcome.
    pub async fn review_intervention(&self, id: InterventionId) -> io::Result<()> {
        self.respond(id, InterventionAction::Review).await
    }

    /// The owner can also confirm automatically, without a review request.
    pub async fn resolve_intervention(
        &self,
        request: &Intervention,
        passed: bool,
    ) -> io::Result<()> {
        match self
            .task(TaskCommand::ResolveIntervention(
                request.id,
                request.revision,
                passed,
            ))
            .await?
        {
            TaskReply::Responded => Ok(()),
            _ => Err(unexpected()),
        }
    }
    /// Expire a request according to the caller's own deadline, keeping the task.
    pub async fn withdraw_intervention(&self, id: InterventionId) -> io::Result<()> {
        match self.task(TaskCommand::WithdrawIntervention(id)).await? {
            TaskReply::Responded => Ok(()),
            _ => Err(unexpected()),
        }
    }

    /// Cancel the owning task only if the specified request is still current.
    pub async fn cancel_intervention(&self, id: InterventionId) -> io::Result<()> {
        self.respond(id, InterventionAction::Cancel).await
    }
}

/// A reference to one retained target. A new retention, even for the same
/// service, always has a different identity. Never persisted across hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServicePage {
    pub service: Uuid,
    pub generation: ServiceGeneration,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServicePageState {
    pub main_document: MainDocument,
    pub page: ServicePage,
    pub address: String,
    pub document: Option<String>,
    pub occupied: bool,
    pub closing: bool,
    /// Latest task operation on this page. None until an outcome is available.
    pub last_operation: Option<Result<(), String>>,
    /// Main-frame load or page control error, independent of task outcomes.
    pub error: String,
}

impl BrowserClient {
    /// Retain the exact Document verified by the caller. Supply the previous
    /// reference for replacement. The task keeps control until it ends.
    pub async fn retain_service_page(
        &self,
        service: Uuid,
        previous: Option<ServicePage>,
        page: TaskPage,
        document: &str,
    ) -> io::Result<ServicePage> {
        match self
            .task(TaskCommand::Retain {
                service,
                previous,
                page,
                document: document.into(),
            })
            .await?
        {
            TaskReply::Retained(target) => Ok(target),
            _ => Err(unexpected()),
        }
    }

    /// Presence is distinct from a successful operation or authorization.
    pub async fn service_page(&self, service: Uuid) -> io::Result<Option<ServicePageState>> {
        match self.task(TaskCommand::Service(service)).await? {
            TaskReply::Service(state) => Ok(state),
            _ => Err(unexpected()),
        }
    }

    /// Borrow through task completion, including gaps between operations.
    pub async fn acquire_service_page(
        &self,
        task: TaskId,
        target: ServicePage,
    ) -> io::Result<TaskPage> {
        match self.task(TaskCommand::Acquire(task, target)).await? {
            TaskReply::Created(page) => Ok(page),
            _ => Err(unexpected()),
        }
    }

    pub(crate) async fn present_service_page(&self, target: ServicePage) -> io::Result<()> {
        match self.task(TaskCommand::Present(target)).await? {
            TaskReply::Responded => Ok(()),
            _ => Err(unexpected()),
        }
    }

    /// Request closure. The target remains visible as closing until OnBeforeClose.
    pub async fn release_service_page(&self, target: ServicePage) -> io::Result<()> {
        match self.task(TaskCommand::Release(target)).await? {
            TaskReply::Closing => Ok(()),
            _ => Err(unexpected()),
        }
    }
}
