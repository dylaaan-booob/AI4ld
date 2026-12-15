//! A service attempt runs in the desktop host. Clients only submit or read
//! short requests, always against the original desktop instance.
mod auth;
pub mod batch;
pub use auth::Authorization;
mod carsi;
pub use carsi::PortalReason;
mod intervention;
mod portal;
mod recovery;
pub use super::observation::Evidence;
use super::{AccessService, Entry, settings};
use crate::{
    Error, ErrorKind, Result,
    browser::{BrowserClient, BrowserCommand, BrowserReply, task::*},
};
pub use intervention::{Receipt, respond};

pub use recovery::{AccessEvidence, RecordRecovery, Recovery};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryRoute {
    Direct,
    Wayfless,
    Portal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "stage")]
pub enum AccessEvent {
    Entry {
        route: EntryRoute,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<PortalReason>,
    },
    Waiting {
        evidence: Evidence,
        status: Option<u16>,
    },
    Observed {
        evidence: Evidence,
        status: Option<u16>,
    },
    Intervention {
        evidence: Evidence,
        status: Option<u16>,
    },
    DocumentReplaced,
}

pub(super) fn error(kind: ErrorKind, message: &str) -> Error {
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

fn unknown() -> Error {
    error(
        ErrorKind::Runtime,
        "桌面宿主失联或准备标识已失效，无法确认原操作结果",
    )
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
    Submit,
    Status,
    Progress,
    Wait,
    Cancel,
}

impl Action {
    pub fn prepare(background: bool) -> Self {
        if background {
            Self::Submit
        } else {
            Self::Prepare
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Request {
    pub id: Uuid,
    pub revision: Uuid,
    pub action: Action,
    #[serde(default)]
    pub portal: bool,
    pub deadline: Option<SystemTime>,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub access: Vec<AccessEvent>,
    /// A login action was authorized, not necessarily received by the school.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automatic_login_authorized: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interventions: Vec<Pending>,
    pub settled: bool,
    pub id: Uuid,
    #[serde(flatten)]
    pub result: Outcome,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome")]
pub enum Outcome {
    Queued,
    Preparing,
    TimingOut,
    TimedOut,
    Cancelling,
    Unconfirmed,
    Cancelled,
    Opened {
        target_opened: bool,
        target_page_id: i32,
    },
    Failed {
        error: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<SchoolStop>,
        dispatched: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SchoolStop {
    CarsiSessionExpired,
    InstitutionCredentialsRejected,
    InstitutionCredentialsChanged,
}

impl SchoolStop {
    fn code(self) -> &'static str {
        match self {
            Self::CarsiSessionExpired => "carsi_session_expired",
            Self::InstitutionCredentialsChanged => "institution_credentials_changed",
            Self::InstitutionCredentialsRejected => "institution_credentials_rejected",
        }
    }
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

#[tokio::main(flavor = "current_thread")]
pub async fn execute_with_timeout(
    request: Result<Request>,
    timeout_seconds: Option<u64>,
    progress: impl FnMut(&Status),
) -> Result<Status> {
    let mut request = request?;
    request.deadline = timeout_seconds.map(|s| SystemTime::now() + Duration::from_secs(s.min(600)));
    request.run(progress).await
}

impl Request {
    pub fn portal(ids: &[Uuid], background: bool) -> Result<Self> {
        let invalid = || error(ErrorKind::Config, "--portal 仅适用于单个 CARSI 服务");
        let [id] = ids else { return Err(invalid()) };
        let current = service(*id)?;
        if !matches!(current.entry, Entry::Carsi { .. }) {
            return Err(invalid());
        }
        Ok(Self {
            id: *id,
            revision: current.revision,
            action: Action::prepare(background),
            portal: true,
            deadline: None,
        })
    }

    pub fn new(id: Uuid, action: Action) -> Result<Self> {
        let revision = if matches!(action, Action::Progress | Action::Wait | Action::Cancel) {
            Uuid::nil()
        } else {
            service(id)?.revision
        };
        Ok(Self {
            id,
            revision,
            action,
            portal: false,
            deadline: None,
        })
    }
    pub(crate) async fn send(self, client: &BrowserClient) -> Result<Status> {
        match client.execute(BrowserCommand::Prepare(self)).await {
            Ok(BrowserReply::Prepared(report)) => *report,
            _ => Err(error(
                ErrorKind::Runtime,
                "宿主失联或回执无效，无法确认原操作结果",
            )),
        }
    }

    pub async fn run(self, progress: impl FnMut(&Status)) -> Result<Status> {
        use tokio::signal::unix::{SignalKind, signal};
        let mut interrupt = signal(SignalKind::interrupt())
            .map_err(|_| error(ErrorKind::Runtime, "无法接收等待中断"))?;
        let client = if matches!(
            self.action,
            Action::Progress | Action::Wait | Action::Cancel
        ) {
            BrowserClient::existing().await.map_err(|_| unknown())?
        } else {
            BrowserClient::connect()
                .await
                .map_err(|e| error(ErrorKind::Runtime, "无法连接桌面宿主").because(e))?
        };
        self.run_on(&client, progress, interrupt.recv()).await
    }

    pub(crate) async fn run_on(
        self,
        client: &BrowserClient,
        mut progress: impl FnMut(&Status),
        interrupt: impl Future,
    ) -> Result<Status> {
        tokio::pin!(interrupt);
        if matches!(
            self.action,
            Action::Status | Action::Progress | Action::Cancel
        ) {
            return self.send(client).await;
        }
        if matches!(self.action, Action::Open) {
            let mut state = Self {
                action: Action::Status,
                ..self
            }
            .send(client)
            .await?;
            if state.page.is_some() {
                state.present(client).await?;
                return Ok(state);
            }
        }
        let waiting = matches!(self.action, Action::Wait);
        let mut state = Self {
            action: if waiting {
                Action::Progress
            } else {
                Action::Prepare
            },
            ..self
        }
        .send(client)
        .await?;
        let id = state.latest.as_ref().ok_or_else(unknown)?.id;
        let query = Self::new(id, Action::Progress)?;
        let mut last = None;
        loop {
            let attempt = state
                .latest
                .as_ref()
                .filter(|a| a.id == id)
                .ok_or_else(unknown)?;
            if matches!(attempt.result, Outcome::Unconfirmed) {
                return Err(unknown());
            }
            if attempt.settled {
                break;
            }
            if last.as_ref() != Some(attempt) {
                progress(&state);
                last = Some(attempt.clone());
            }
            if matches!(self.action, Action::Submit) {
                return Ok(state);
            }
            tokio::select! {
                _ = &mut interrupt => {
                    if waiting {
                        return Err(error(ErrorKind::Runtime, "已停止等待，托管准备未取消"));
                    }
                    return Self { action: Action::Cancel, ..query }.send(client).await;
                }
                next = async {
                    tokio::time::sleep(Duration::from_millis(75)).await;
                    query.send(client).await
                } => state=next?,
            }
        }
        if matches!(self.action, Action::Open)
            && matches!(
                state.latest.as_ref().map(|a| &a.result),
                Some(Outcome::Opened { .. })
            )
        {
            state.present(client).await?;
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

// Several calls can need the same browser task. Keep individual receipts
// separate from the service's most recent attempt and last retained page.
#[derive(Default)]
struct State {
    credentials: u64,
    authenticate: Option<auth::Dispatch>,
    generation: u64,
    ending: bool,
    calls: HashMap<Uuid, (Uuid, Attempt)>,
    batches: Vec<batch::Record>,
    queue: std::collections::VecDeque<Uuid>,
    // The selected institution cannot change while any CARSI work is active.
    school: School,
    histories: HashMap<Uuid, History>,
    active: HashMap<Uuid, Work>,
}

#[derive(Default)]
struct School {
    active: Vec<Uuid>,
    opened: bool,
    stopped: Option<SchoolStop>,
}

struct History {
    revision: Uuid,
    latest: Uuid,
    success: Option<Success>,
}

#[derive(Default)]
struct Work {
    explicit_portal: bool,
    upgraded: bool,
    submitted: bool,
    credentials: Option<u64>,
    task: Option<TaskId>,
    executing: bool,
    calls: Vec<Uuid>,
    deadlines: Vec<(Uuid, SystemTime)>,
    stopped: Option<SchoolStop>,
    stop: CancellationToken,
    committing: bool,
}

#[derive(Default, Clone)]
pub struct Session(Arc<Mutex<State>>);

pub type Impact = HashMap<Uuid, Uuid>;

impl State {
    fn check_work(&self, id: Uuid) -> Result<()> {
        if self.unconfirmed(id) {
            return Err(unknown());
        }
        if self.active.get(&id).is_some_and(|w| {
            w.stop.is_cancelled()
                || w.credentials
                    .is_some_and(|version| version != self.credentials)
        }) {
            return Err(error(
                ErrorKind::AccessConflict,
                "原准备正在结算，请稍后再试",
            ));
        }
        Ok(())
    }
    fn unconfirmed(&self, id: Uuid) -> bool {
        self.histories
            .get(&id)
            .is_some_and(|h| matches!(self.calls[&h.latest].1.result, Outcome::Unconfirmed))
    }
    fn impact(&self) -> Impact {
        self.active
            .iter()
            .flat_map(|(&service, work)| work.calls.iter().map(move |&call| (call, service)))
            .collect()
    }

    fn cancel(&mut self, id: Uuid, timeout: bool) -> Result<()> {
        let (service, attempt) = self.calls.get_mut(&id).ok_or_else(unknown)?;
        if attempt.settled {
            return Ok(());
        }
        let work = self
            .active
            .get_mut(service)
            .filter(|work| work.calls.contains(&id))
            .ok_or_else(unknown)?;
        if work.stop.is_cancelled() || (work.committing && work.calls.len() == 1) {
            return Ok(());
        }
        if work.calls.len() > 1 {
            attempt.automatic_login_authorized = work.submitted;
            work.calls.retain(|&call| call != id);
            attempt.result = if timeout {
                Outcome::TimedOut
            } else {
                Outcome::Cancelled
            };
            attempt.settled = true;
            self.histories.get_mut(service).unwrap().latest = *work.calls.last().unwrap();
        } else {
            attempt.result = if timeout {
                Outcome::TimingOut
            } else {
                Outcome::Cancelling
            };
            work.stop.cancel();
        }
        Ok(())
    }

    fn stop_school(&mut self, reason: SchoolStop) {
        let reason = *self.school.stopped.get_or_insert(reason);
        for id in &self.school.active {
            let work = self.active.get_mut(id).unwrap();
            if !work.executing && !work.stop.is_cancelled() {
                work.stopped = Some(reason);
                work.stop.cancel();
            }
        }
    }

    fn started(&mut self, id: Uuid) {
        let work = self.active.get_mut(&id).unwrap();
        work.executing = true;
        if !work.stop.is_cancelled() {
            for call in &work.calls {
                self.calls.get_mut(call).unwrap().1.result = Outcome::Preparing;
            }
        }
    }

    fn settle(&mut self, id: Uuid, result: std::result::Result<Target, Failure>) {
        self.queue.retain(|s| *s != id);
        if self.school.active.contains(&id) {
            self.school.active.retain(|s| *s != id);
            if self.school.active.is_empty() {
                self.school = School::default();
            } else if result.is_ok() && !self.ending {
                self.school.opened = true;
            }
        }
        let work = self.active.remove(&id).unwrap();
        let result = if self.ending {
            Err("浏览器会话已结束".into())
        } else {
            result
        };
        let history = self.histories.get_mut(&id).unwrap();
        for call in work.calls {
            let (_, item) = self.calls.get_mut(&call).unwrap();
            item.automatic_login_authorized = work.submitted;
            item.settled = !matches!(result, Err(Failure::Unconfirmed));
            item.result = match &result {
                Err(Failure::Unconfirmed) => Outcome::Unconfirmed,
                Err(Failure::Cancelled) => Outcome::Cancelled,
                Ok((_, _, target)) => Outcome::Opened {
                    target_opened: true,
                    target_page_id: *target,
                },
                Err(_) if matches!(item.result, Outcome::TimingOut) => Outcome::TimedOut,
                Err(_) if let Some(reason) = work.stopped => Outcome::Failed {
                    reason: Some(reason),
                    dispatched: work.executing,
                    error: if work.executing {
                        reason.code().into()
                    } else {
                        format!("未发起 CARSI 访问（{}）", reason.code())
                    },
                },
                Err(_) if work.stop.is_cancelled() => Outcome::Cancelled,
                Err(Failure::Stopped(reason)) => Outcome::Failed {
                    reason: Some(*reason),
                    dispatched: true,
                    error: reason.code().into(),
                },
                Err(Failure::Known(reason)) => Outcome::Failed {
                    reason: None,
                    dispatched: work.executing,
                    error: reason.clone(),
                },
            };
        }
        if let Ok((page, document, target)) = result {
            history.success = Some(Success {
                page,
                document,
                id: target,
                attempt: self.calls[&history.latest].1.clone(),
            });
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CarsiAction {
    Start,
    Fallback,
    Visit,
}

impl Session {
    /// On the CEF UI thread, after checking page ownership and site cooldown.
    /// No await between the last applicability check and native dispatch.
    pub fn dispatch_carsi(
        &self,
        task: TaskId,
        deadline: SystemTime,
        action: CarsiAction,
        send: impl FnOnce() -> bool,
    ) -> bool {
        let mut state = self.0.lock().unwrap();
        let Some(&id) = state
            .school
            .active
            .iter()
            .find(|id| state.active[id].task == Some(task))
        else {
            return false;
        };
        if !matches!(service(id), Ok(s) if s.revision == state.histories[&id].revision) {
            return false;
        }
        let now = SystemTime::now();
        for (call, until) in state.active[&id].deadlines.clone() {
            if now >= until {
                let _ = state.cancel(call, true);
            }
        }
        let work = &state.active[&id];
        if now >= deadline
            || state.ending
            || work.executing != (action != CarsiAction::Start)
            || (action == CarsiAction::Fallback
                && (state.school.stopped.is_some() || work.submitted || work.upgraded))
            || work.stop.is_cancelled()
            || !send()
        {
            return false;
        }
        if action != CarsiAction::Start {
            return true;
        }
        #[cfg(feature = "test-support")]
        println!(
            "carsi-entry {id} {}",
            now.duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        state.started(id);
        true
    }

    async fn wait_for_school(&self, id: Uuid) {
        let parallel = loop {
            {
                let state = self.0.lock().unwrap();
                // Before Opened even a dispatched predecessor holds the turn
                // until native settlement. Afterwards only unsent entries wait.
                if state
                    .school
                    .active
                    .iter()
                    .find(|s| !state.school.opened || !state.active[s].executing)
                    == Some(&id)
                {
                    break state.school.opened;
                }
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        };
        if parallel {
            let delay = Duration::from_secs_f64(fastrand::f64());
            #[cfg(feature = "test-support")]
            println!("carsi-delay {id} {}", delay.as_nanos());
            tokio::time::sleep(delay).await;
        }
    }

    /// The host holds its page ownership lock until the invalidated pages
    /// are marked closing. Configuration publication can still fail safely.
    pub fn change(
        &self,
        change: super::Change,
        occupied: impl Fn(Uuid) -> bool,
    ) -> Result<(super::AccessSettings, Vec<Uuid>)> {
        let mut state = self.0.lock().unwrap();
        let mut invalid = Vec::new();
        let settings = crate::config::access_settings(Some(change), |affected| {
            for &id in affected {
                if let Some(work) = state.active.get(&id) {
                    let calls = work
                        .calls
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("、");
                    return Err(error(
                        ErrorKind::AccessConflict,
                        &format!("服务 {id} 的准备 {calls} 尚未结束，请等待或取消后再修改"),
                    ));
                }
                if state.unconfirmed(id) {
                    return Err(error(
                        ErrorKind::AccessConflict,
                        &format!("无法确认服务 {id} 的准备是否结束，请先检查浏览器会话"),
                    ));
                }
                if occupied(id) {
                    return Err(error(
                        ErrorKind::AccessConflict,
                        &format!("服务 {id} 的页面正由任务占用，请等待任务结束"),
                    ));
                }
            }
            invalid.extend_from_slice(affected);
            Ok(())
        })?;
        for id in &invalid {
            state.histories.remove(id);
        }
        Ok((settings, invalid))
    }

    pub fn impact(&self) -> Impact {
        self.0.lock().unwrap().impact()
    }

    pub fn begin_clear(&self, expected: &Impact) -> bool {
        let mut state = self.0.lock().unwrap();
        if state.ending || state.impact() != *expected {
            return false;
        }
        state.ending = true;
        state.generation += 1;
        for work in state.active.values() {
            work.stop.cancel();
        }
        for call in expected.keys() {
            let item = &mut state.calls.get_mut(call).unwrap().1;
            if !matches!(item.result, Outcome::TimingOut) {
                item.result = Outcome::Cancelling;
            }
        }
        true
    }

    pub async fn wait_drained(&self) {
        while !self.0.lock().unwrap().active.is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    // Keep completed receipts addressable for existing waiters. They do
    // not carry the page or Prepared state into the next browser session.
    pub fn clear(&self) -> bool {
        let mut state = self.0.lock().unwrap();
        if !state.active.is_empty() {
            return false;
        }
        state.histories.clear();
        state.ending = false;
        true
    }

    fn submit(&self, client: BrowserClient, generation: u64, request: Request) -> Result<Uuid> {
        let mut state = self.0.lock().unwrap();
        if state.ending || state.generation != generation {
            return Err(error(
                ErrorKind::AccessConflict,
                "浏览器会话已变更或正在结束",
            ));
        }
        if request.deadline.is_some_and(|d| d <= SystemTime::now()) {
            return Err(error(ErrorKind::Runtime, "调用期限已到，未发起服务准备"));
        }
        let id = request.id;
        let config = settings()?;
        let current = config
            .services
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(conflict)?;
        if current.revision != request.revision {
            return Err(conflict());
        }
        if request.portal && !matches!(current.entry, Entry::Carsi { .. }) {
            return Err(error(ErrorKind::Config, "--portal 仅适用于单个 CARSI 服务"));
        }
        state.check_work(id)?;
        // A default call can join either entry. An explicit Portal call
        // cannot skip WAYFless on a task that already selected it.
        if request.portal
            && state
                .active
                .get(&id)
                .is_some_and(|work| !work.explicit_portal)
            && carsi::route(&current, None).is_ok_and(|route| route.portal.is_none())
        {
            return Err(error(
                ErrorKind::AccessConflict,
                "当前准备已选择 WAYFless，请等待结算后再指定 Portal",
            ));
        }
        Ok(self.enqueue(
            &mut state,
            client,
            current,
            config.idp_entity_id.as_deref(),
            request.deadline,
            request.portal,
        ))
    }

    fn record(&self, service: Uuid, event: AccessEvent) {
        let mut state = self.0.lock().unwrap();
        let State { active, calls, .. } = &mut *state;
        for call in &active[&service].calls {
            let events = &mut calls.get_mut(call).unwrap().1.access;
            if events.last() != Some(&event) {
                events.push(event);
            }
        }
    }

    fn enqueue(
        &self,
        state: &mut State,
        client: BrowserClient,
        current: AccessService,
        idp: Option<&str>,
        deadline: Option<SystemTime>,
        portal: bool,
    ) -> Uuid {
        let id = current.id;
        let call = Uuid::new_v4();
        let start = !state.active.contains_key(&id);
        let work = state.active.entry(id).or_insert_with(|| Work {
            explicit_portal: portal,
            ..Default::default()
        });
        if start
            && matches!(current.entry, Entry::Carsi { .. })
            && idp == Some(super::credentials::XMU)
        {
            work.credentials = Some(state.credentials);
        }
        let access = work
            .calls
            .first()
            .map(|id| state.calls[id].1.access.clone())
            .unwrap_or_default();
        work.calls.push(call);
        if let Some(deadline) = deadline {
            work.deadlines.push((call, deadline));
        }
        let stop = work.stop.clone();
        let phase = if work.executing {
            Outcome::Preparing
        } else {
            Outcome::Queued
        };
        state.calls.insert(
            call,
            (
                id,
                Attempt {
                    access,
                    automatic_login_authorized: false,
                    id: call,
                    settled: false,
                    result: phase,
                    interventions: Vec::new(),
                },
            ),
        );
        if let Some(deadline) = deadline {
            let session = self.clone();
            let done = stop.clone();
            tokio::spawn(async move {
                tokio::select! {
                    _=done.cancelled()=>{},
                    _=tokio::time::sleep(deadline.duration_since(SystemTime::now()).unwrap_or_default().min(Duration::from_secs(600)))=>{
                        let _=session.0.lock().unwrap().cancel(call,true);
                    }
                }
            });
        }
        let history = state.histories.entry(id).or_insert(History {
            revision: current.revision,
            latest: call,
            success: None,
        });
        history.latest = call;
        if start {
            state.queue.push_back(id);
            if matches!(current.entry, Entry::Carsi { .. }) {
                state.school.active.push(id);
                if let Some(reason) = state.school.stopped {
                    state.stop_school(reason);
                }
            }
            let session = self.clone();
            tokio::spawn(async move {
                let done = stop.clone();
                let result = prepare(&client, &current, &session, stop).await;
                let result = if matches!(service(id),Ok(ref s) if *s==current) {
                    result
                } else {
                    if let Ok((page, _, _)) = result {
                        let _ = client.release_service_page(page).await;
                    }
                    Err("服务配置已变更".into())
                };
                session.0.lock().unwrap().settle(id, result);
                done.cancel();
            });
        }
        call
    }

    pub async fn handle(&self, client: BrowserClient, request: Request) -> Result<Status> {
        let generation = self.0.lock().unwrap().generation;
        let lookup = matches!(
            request.action,
            Action::Progress | Action::Wait | Action::Cancel
        );
        let id = if lookup {
            let mut state = self.0.lock().unwrap();
            if matches!(request.action, Action::Cancel) {
                state.cancel(request.id, false)?;
            }
            state.calls.get(&request.id).ok_or_else(unknown)?.0
        } else {
            let current = service(request.id)?;
            if current.revision != request.revision {
                return Err(conflict());
            }
            request.id
        };
        let task = self.0.lock().unwrap().active.get(&id).and_then(|w| w.task);
        let pending = if let Some(task) = task {
            client.interventions(task).await.unwrap_or_default()
        } else {
            Vec::new()
        };
        let page = client.service_page(id).await.map_err(|_| unknown())?;
        let call = if lookup {
            Some(request.id)
        } else if matches!(request.action, Action::Prepare) {
            Some(self.submit(client, generation, request)?)
        } else {
            None
        };
        let state = self.0.lock().unwrap();
        let history = state
            .histories
            .get(&id)
            .filter(|h| lookup || h.revision == request.revision);
        let mut latest = call
            .or_else(|| history.map(|h| h.latest))
            .map(|call| state.calls[&call].1.clone());
        if let Some(attempt) = latest.as_mut()
            && matches!(attempt.result, Outcome::Preparing)
            && task.is_some()
            && task == state.active.get(&id).and_then(|w| w.task)
        {
            attempt.interventions = pending.into_iter().map(Pending::from).collect();
        }
        let success = history.and_then(|h| h.success.as_ref());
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
            latest,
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
enum Failure {
    Known(String),
    Stopped(SchoolStop),
    Unconfirmed,
    Cancelled,
}
impl From<&str> for Failure {
    fn from(reason: &str) -> Self {
        Self::Known(reason.into())
    }
}

async fn prepare(
    client: &BrowserClient,
    service: &AccessService,
    session: &Session,
    stop: CancellationToken,
) -> std::result::Result<Target, Failure> {
    // Reserve the available slots in selection order. A CARSI service
    // waiting for school login must not block an admitted Direct service.
    loop {
        if stop.is_cancelled() {
            return Err("准备已取消".into());
        }
        if session.0.lock().unwrap().queue.front() == Some(&service.id) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    let previous = client
        .service_page(service.id)
        .await
        .map_err(|_| "无法确认服务页")?;
    if previous.as_ref().is_some_and(|p| p.occupied || p.closing) {
        return Err("服务页占用中或正在关闭，请稍后再试".into());
    }
    let previous = previous.map(|p| p.page);
    let limit = Duration::from_secs(600);
    let task = client.begin_task().await.map_err(|_| "无法启动准备任务")?;
    let portal = {
        let mut state = session.0.lock().unwrap();
        let work = state.active.get_mut(&service.id).unwrap();
        work.task = Some(task);
        work.explicit_portal
    };
    let dispatch = async {
        let route = if matches!(service.entry, Entry::Carsi { .. }) {
            let route = carsi::route(service, portal.then_some(PortalReason::Explicit))
                .map_err(carsi::VisitError::message)?;
            if previous.is_none() {
                client
                    .reserve_service(task)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            session.0.lock().unwrap().queue.pop_front();
            session.wait_for_school(service.id).await;
            Some(route)
        } else {
            None
        };
        let page = client
            .prepare_page(task, previous)
            .await
            .map_err(|e| e.to_string())?;
        let (op, deadline) = if let Some(route) = &route {
            // Both WAYFless and the preselected Portal entry start authentication.
            let action = TaskAction::Navigate(route.address.to_string());
            client
                .start_carsi_entry(
                    page,
                    action,
                    limit,
                    route.portal.is_none().then_some(route.idp.as_str()),
                )
                .await
                .map_err(|_| "无法访问入口")?
        } else {
            if !matches!(self::service(service.id),Ok(s) if s==*service) {
                return Err("服务配置已变更".to_owned());
            }
            let Entry::Direct { url } = &service.entry else {
                unreachable!()
            };
            let deadline = SystemTime::now() + limit;
            let op = client
                .start_page_action(
                    page,
                    TaskAction::RepeatableNavigation {
                        address: url.clone(),
                        from_document: None,
                        deadline,
                    },
                )
                .await
                .map_err(|_| "无法访问入口")?;
            let mut state = session.0.lock().unwrap();
            state.queue.pop_front();
            state.started(service.id);
            (op, deadline)
        };
        if let Some(route) = &route {
            crate::review::task(
                page.task,
                page.id,
                if route.portal.is_some() {
                    "entry.portal"
                } else {
                    "entry.wayfless"
                },
            );
        }
        session.record(
            service.id,
            AccessEvent::Entry {
                reason: route.as_ref().and_then(|r| r.portal),
                route: match &route {
                    None => EntryRoute::Direct,
                    Some(r) if r.portal.is_some() => EntryRoute::Portal,
                    Some(_) => EntryRoute::Wayfless,
                },
            },
        );
        Ok((page, route, op, deadline))
    };
    let visit = async {
        let (page, route, op, deadline) = dispatch.await?;
        let remaining = deadline
            .duration_since(SystemTime::now())
            .unwrap_or_default();
        let run = async {
            let mut flow = auth::Flow::new(session);
            let (page, document) = match route {
                Some(route) => {
                    let result = portal::arrival(client, op, "主文档导航失败").await?;
                    portal::visit(client, page, result, service, route, deadline, &mut flow).await?
                }
                None => {
                    let result = portal::arrival(client, op, "主文档导航失败").await?;
                    intervention::verify(
                        client,
                        page,
                        result,
                        service,
                        intervention::Goal::Service(None),
                        &mut flow,
                    )
                    .await?
                }
            };
            if !matches!(self::service(service.id),Ok(s) if s==*service) {
                return Err("服务配置已变更".into());
            }
            Ok((page, document))
        };
        match tokio::time::timeout(remaining, run).await {
            Ok(result) => result,
            Err(_) => {
                let mut state = session.0.lock().unwrap();
                for call in state.active[&service.id].calls.clone() {
                    let _ = state.cancel(call, true);
                }
                Err("服务准备超时".into())
            }
        }
    };
    let result = tokio::select! {
        biased;
        _=stop.cancelled()=>Err(carsi::VisitError::from("准备已取消")),
        result=visit=>result,
    };
    // Stop pending dispatches at detection, before waiting for native closure.
    if let Err(carsi::VisitError::Stopped(reason)) = &result {
        session.0.lock().unwrap().stop_school(*reason);
    }
    // Once retention is dispatched its receipt must be collected. Never
    // discard an in-flight replacement on a timeout or cancellation.
    let result = async {
        let (page, document) = result?;
        {
            let mut state = session.0.lock().unwrap();
            if stop.is_cancelled() {
                return Err(carsi::VisitError::from("准备已取消"));
            }
            state.active.get_mut(&service.id).unwrap().committing = true;
        }
        let retained = client
            .retain_service_page(service.id, previous, page, &document)
            .await
            .map_err(|_| "服务页占用中、已变更或无法保留")?;
        Ok((retained, document, page.id))
    }
    .await;
    let cancelled = !stop.is_cancelled()
        && result.is_err()
        && matches!(
            client.task_status(task).await,
            Ok(TaskStatus::Cancelling | TaskStatus::Cancelled)
        );
    let ending = if result.is_ok() {
        client.finish_task(task).await
    } else {
        client.cancel_task(task).await
    };
    ending.map_err(|_| Failure::Unconfirmed)?;
    let terminal = client
        .wait_task_end(task)
        .await
        .map_err(|_| Failure::Unconfirmed)?;
    if cancelled || (result.is_ok() && terminal == TaskStatus::Cancelled) {
        return Err(Failure::Cancelled);
    }
    result.map_err(|issue| match issue {
        carsi::VisitError::Stopped(reason) => Failure::Stopped(reason),
        other => Failure::Known(other.message()),
    })
}

/// A redirect to an institutional login no longer belongs to a plain
/// entry resolution, even if the login immediately redirects back.
pub fn authentication_redirect(idp: &str, url: &reqwest::Url) -> bool {
    authentication_page(url.as_str())
        || reqwest::Url::parse(idp).is_ok_and(|idp| idp.host() == url.host())
        || url.path().starts_with("/idp/profile/")
        || url
            .path()
            .to_ascii_lowercase()
            .split('/')
            .any(|part| part == "shibagent.aspx")
        || url.host_str() == Some("wayf.springernature.com")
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
