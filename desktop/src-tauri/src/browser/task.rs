pub(super) mod download;
pub(super) mod limits;
pub(super) mod native;
use super::BrowserSession;
use ai4ld_core::{access::prepare::CarsiAction, browser::task::*, review};
use cef::*;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Mutex,
    time::{Duration, SystemTime},
};
use tauri::{AppHandle, Manager};

#[derive(Default)]
pub(super) struct Tasks {
    pub(super) live: HashMap<TaskId, TaskStatus>,
    reservations: HashSet<TaskId>,
    // A client can drop its polling future without notifying the host.
    // Only report its last capacity check, never infer a live waiter.
    pub(super) capacity_denied: HashSet<TaskId>,
    recent: VecDeque<(TaskId, TaskStatus)>,
    pub(super) cooldowns: HashMap<String, SystemTime>,
    pub(super) redirects: HashMap<u64, SystemTime>,
    // Only a verified, retained landing can teach subsequent CARSI visits
    // which origin to wait for. Pending details die with their owning task.
    visit_details: HashMap<TaskId, String>,
    pub(super) visit_origins: HashMap<String, String>,
}

impl Tasks {
    pub(super) fn remember(&mut self, address: &str, until: SystemTime) {
        let Ok(url) = tauri::Url::parse(address) else {
            return;
        };
        let now = SystemTime::now();
        self.cooldowns.retain(|_, t| *t > now);
        if until > now {
            let current = self
                .cooldowns
                .entry(url.origin().ascii_serialization())
                .or_insert(until);
            *current = (*current).max(until);
        }
    }

    pub(super) fn cooldown(&self, address: &str) -> Option<SystemTime> {
        let origin = tauri::Url::parse(address)
            .ok()?
            .origin()
            .ascii_serialization();
        self.cooldowns
            .get(&origin)
            .copied()
            .filter(|until| *until > SystemTime::now())
    }

    fn status(&self, id: TaskId) -> Result<TaskStatus, String> {
        self.live
            .get(&id)
            .copied()
            .or_else(|| {
                self.recent
                    .iter()
                    .find(|(task, _)| *task == id)
                    .map(|(_, status)| *status)
            })
            .ok_or_else(|| "任务引用已失效".into())
    }
}

// See docs/agents/samples/browser.md for the measured desktop workload.
const PAGE_LIMIT: usize = 12;
const ORDINARY_LIMIT: usize = PAGE_LIMIT - 2;
const RETAINED_LIMIT: usize = 6;

impl BrowserSession {
    pub(super) fn check_retention(&self) -> Result<(), String> {
        if self
            .pages
            .iter()
            .filter(|p| p.owner.is_none() || p.service.is_some())
            .count()
            + self.pending_user_popups()
            + self.tasks.reservations.len()
            >= RETAINED_LIMIT
        {
            return Err("页面容量不足，请先关闭不用的用户页和服务页".into());
        }
        Ok(())
    }

    pub(super) fn can_add_page(&self) -> bool {
        self.used_pages() < ORDINARY_LIMIT
    }

    fn task_capacity(&self, task: TaskId) -> Result<bool, String> {
        if self.tasks.status(task)? != TaskStatus::Active {
            return Err("任务已结束或正在结束".into());
        }
        if self.can_add_page() {
            return Ok(true);
        }
        // If every other active task finished, would a slot become free?
        // Include all pages of a task paused for human input, even helpers.
        let mut held = 0;
        let mut manual = false;
        for page in self.pages.iter().filter(|p| !p.closing) {
            if let Some(owner) = page.owner {
                if self.interventions.iter().any(|r| r.page.task == owner) {
                    manual = true;
                } else if owner != task && page.service.is_none() {
                    continue;
                }
            }
            held += 1;
        }
        if held >= ORDINARY_LIMIT {
            return Err(if manual {
                "页面容量不足，请先处理待人工介入的任务或释放保留页面"
            } else {
                "页面容量不足，请先释放当前任务页或保留页面"
            }
            .into());
        }
        Ok(false)
    }

    fn pending_user_popups(&self) -> usize {
        self.pages.iter().map(|p| p.user_popups.len()).sum()
    }

    fn used_pages(&self) -> usize {
        // Count admitted actions before sending a possibly one-shot script.
        // A native popup replaces its reservation once it has been registered.
        self.pages.len()
            + self.pending_user_popups()
            + self
                .pages
                .iter()
                .filter_map(|p| p.control.as_ref())
                .map(|c| {
                    c.manual_popups.len()
                        + usize::from(match c.opening {
                            Some(Opening::Requested) => c.result.is_none(),
                            Some(Opening::Creating(_)) => true,
                            _ => false,
                        })
                })
                .sum::<usize>()
    }

    pub(super) fn can_focus(&self, id: i32) -> bool {
        self.selected == Some(id)
            && self.pages.iter().any(|p| {
                p.id == id && !p.closing && (p.owner.is_none() || self.manual_request(id).is_some())
            })
    }

    pub(super) fn manual_request(&self, id: i32) -> Option<InterventionId> {
        let p = self.pages.iter().find(|p| p.id == id && !p.closing)?;
        let source = p.control.as_ref()?.origin.as_ref().map(|o| o.source);
        self.interventions
            .iter()
            .find(|r| {
                r.presented && (r.page.id == id || source == Some(PopupSource::Intervention(r.id)))
            })
            .map(|r| r.id)
    }

    pub(super) fn closed_intervention(&mut self, id: i32) -> Vec<Browser> {
        // The opener can still be waiting when a manual verification popup closes.
        if let Some(PopupSource::Intervention(request)) = self
            .pages
            .iter()
            .find(|page| page.id == id)
            .and_then(|page| page.control.as_ref()?.origin.as_ref())
            .map(|origin| origin.source)
            && let Some(request) = self.interventions.iter_mut().find(|r| r.id == request)
        {
            request.review_requested = false;
            request.revision = InterventionRevision::new_v4();
        }
        let Some(index) = self.interventions.iter().position(|r| r.page.id == id) else {
            return Vec::new();
        };
        let request = self.interventions[index].id;
        let children = self
            .pages
            .iter()
            .filter(|p| p.id != id && self.manual_request(p.id) == Some(request))
            .map(|p| p.browser.clone())
            .collect();
        let request = &mut self.interventions[index];
        request.presented = false;
        request.review_requested = false;
        request.feedback = "页面已关闭".into();
        request.revision = InterventionRevision::new_v4();
        children
    }

    pub(super) fn has_intervention(&self, page: TaskPage) -> bool {
        self.interventions.iter().any(|r| r.page == page) || self.manual_request(page.id).is_some()
    }

    pub(super) fn settle_task(&mut self, id: TaskId) {
        let ended = match self.tasks.live.get(&id) {
            Some(TaskStatus::Finishing) => TaskStatus::Finished,
            Some(TaskStatus::Cancelling) => TaskStatus::Cancelled,
            _ => return,
        };
        if !self.pages.iter().any(|p| p.owner == Some(id)) {
            self.tasks.live.remove(&id);
            self.tasks.visit_details.remove(&id);
            self.tasks.reservations.remove(&id);
            self.tasks.capacity_denied.remove(&id);
            if self.tasks.recent.len() == 16 {
                self.tasks.recent.pop_front();
            }
            self.tasks.recent.push_back((id, ended));
            review::task(
                id,
                0,
                if ended == TaskStatus::Cancelled {
                    "task.cancelled"
                } else {
                    "task.finished"
                },
            );
        }
    }

    pub fn task(app: &AppHandle, command: TaskCommand) -> Result<TaskReply, String> {
        let state = app.state::<Mutex<Self>>();
        let mut session = state.lock().unwrap();
        if !session.ready() {
            return Err("浏览器尚未就绪或正在退出".into());
        }
        if let TaskCommand::VisitCarsi(page, action, visit) = &command {
            let TaskAction::OpenPopup { document, .. } = action else {
                return Err("无效的资源访问操作".into());
            };
            if page.task != visit.portal.task
                || session.tasks.status(page.task)? != TaskStatus::Active
            {
                return Err("无效的资源访问任务".into());
            }
            let (_, directory) = session.held(visit.portal)?;
            if !directory.current_document(&visit.portal_document, &visit.portal_url) {
                return Err("门户资源页已变化".into());
            }
            let (_, source) = session.held(*page)?;
            if !source.current_document(document, &visit.detail_url) {
                return Err("资源详情页已变化".into());
            }
            let target = session
                .tasks
                .visit_origins
                .get(&visit.detail_url)
                .or(visit.directory_origin.as_ref());
            let until = session
                .tasks
                .cooldown(&visit.detail_url)
                .max(target.and_then(|origin| session.tasks.cooldown(origin)));
            if let Some(until) = until {
                return Ok(TaskReply::CoolingUntil(until));
            }
            session
                .tasks
                .visit_details
                .insert(page.task, visit.detail_url.clone());
        }
        let mut wayfless = None;
        let entry = match &command {
            TaskCommand::VisitCarsi(_, _, visit) => Some((visit.deadline, CarsiAction::Visit)),
            TaskCommand::StartCarsi(page, action, deadline, route) => {
                if session.tasks.status(page.task)? != TaskStatus::Active {
                    return Err("准备任务已结束".into());
                }
                let TaskAction::Navigate(url) = action else {
                    return Err("无效的入口访问操作".into());
                };
                let phase = match route.as_ref() {
                    CarsiEntry::Wayfless { idp } => {
                        wayfless = Some(Wayfless {
                            idp: idp.clone(),
                            entry: url.clone(),
                            request: None,
                        });
                        CarsiAction::Start
                    }
                    CarsiEntry::Portal => CarsiAction::Start,
                    CarsiEntry::Fallback => CarsiAction::Fallback,
                };
                Some((*deadline, phase))
            }
            _ => None,
        };
        if let TaskCommand::RetireWayfless(page, document, address) = &command {
            let (_, control) = session.held(*page)?;
            if !control.current_document(document, address)
                || !control
                    .wayfless
                    .as_ref()
                    .is_some_and(|chain| chain.confirmed(control))
            {
                return Err("入口已变化或无法确认认证状态".into());
            }
        }
        match command {
            TaskCommand::RequestIntervention(page, document, step, reason) => {
                let (_, control) = session.held(page)?;
                if control.context.as_ref() != Some(&document) {
                    return Err("原文档已失效".into());
                }
                if control.busy() || session.has_intervention(page) {
                    return Err("页面操作尚未结束".into());
                }
                let request = Intervention {
                    id: InterventionId::new_v4(),
                    page,
                    document,
                    step,
                    reason,
                    presented: false,
                    review_requested: false,
                    feedback: String::new(),
                    revision: InterventionRevision::new_v4(),
                };
                session.interventions.push(request.clone());
                drop(session);
                super::publish(app);
                Ok(TaskReply::Requested(request))
            }
            TaskCommand::RespondAt(id, revision, action) => {
                if !session
                    .interventions
                    .iter()
                    .any(|r| r.id == id && r.revision == revision)
                {
                    return Err("介入请求已更新或结束，请重新查看".into());
                }
                // Both checks run on the same UI turn as the action.
                drop(session);
                Self::task(app, TaskCommand::Respond(id, action))
            }
            TaskCommand::Respond(id, InterventionAction::Review) => {
                let request = session
                    .interventions
                    .iter_mut()
                    .find(|r| r.id == id)
                    .ok_or("介入请求已失效")?;
                if !request.presented || request.review_requested {
                    return Err("当前无法请求复核".into());
                }
                request.review_requested = true;
                request.feedback.clear();
                request.revision = InterventionRevision::new_v4();
                drop(session);
                super::publish(app);
                Ok(TaskReply::Responded)
            }
            TaskCommand::Respond(id, InterventionAction::Cancel) => {
                let task = session
                    .interventions
                    .iter()
                    .find(|r| r.id == id)
                    .ok_or("介入请求已失效")?
                    .page
                    .task;
                drop(session);
                Self::task(app, TaskCommand::Cancel(task))?;
                Ok(TaskReply::Responded)
            }
            TaskCommand::ResolveIntervention(id, revision, passed) => {
                let index = session
                    .interventions
                    .iter()
                    .position(|r| r.id == id && r.revision == revision)
                    .ok_or("复核结果已失效")?;
                let request = session.interventions[index].clone();
                let (_, control) = session.held(request.page)?;
                if control.context.as_ref() != Some(&request.document) {
                    return Err("原文档已失效".into());
                }
                if passed {
                    drop(session);
                    return Self::task(app, TaskCommand::WithdrawIntervention(id));
                }
                let request = &mut session.interventions[index];
                request.review_requested = false;
                request.feedback = "复核未通过".into();
                request.revision = InterventionRevision::new_v4();
                drop(session);
                super::publish(app);
                Ok(TaskReply::Responded)
            }
            TaskCommand::WithdrawIntervention(id) => {
                if !session.interventions.iter().any(|r| r.id == id) {
                    return Err("介入请求已失效".into());
                }
                let browsers: Vec<_> = session
                    .pages
                    .iter()
                    .filter(|p| session.manual_request(p.id) == Some(id))
                    .map(|p| p.browser.clone())
                    .collect();
                drop(session);
                for browser in browsers {
                    super::input(&browser, false)?;
                }
                state.lock().unwrap().interventions.retain(|r| r.id != id);
                super::publish(app);
                Ok(TaskReply::Responded)
            }
            TaskCommand::Respond(id, InterventionAction::Present) => {
                let request = session
                    .interventions
                    .iter()
                    .find(|r| r.id == id)
                    .ok_or("介入请求已失效")?
                    .clone();
                let browser = session.held(request.page).and_then(|(browser, control)| {
                    control.ready()?;
                    if control.context.as_ref() != Some(&request.document) {
                        return Err("原文档已失效".into());
                    }
                    Ok(browser.clone())
                });
                drop(session);
                let result = browser.and_then(|browser| {
                    #[cfg(feature = "desktop-test")]
                    if std::env::var_os("AI4LD_TEST_WOS_PRESENT_FAILURE").is_some()
                        && request.step == "Web of Science"
                        && request.feedback.is_empty()
                    {
                        return Err("测试窗口不可用".into());
                    }
                    let window = app.get_webview_window("browser").ok_or("未找到浏览窗口")?;
                    window
                        .eval("window.dispatchEvent(new Event('service-presented'))")
                        .map_err(|_| "无法切换到介入页面")?;
                    crate::host::reopen(app)?;
                    super::input(&browser, true)?;
                    Ok(browser)
                });
                let mut session = state.lock().unwrap();
                let request = session
                    .interventions
                    .iter_mut()
                    .find(|r| r.id == id)
                    .ok_or("介入请求已失效")?;
                let browser = match result {
                    Ok(browser) => browser,
                    Err(reason) => {
                        request.feedback = format!("无法呈现，{reason}");
                        let message = format!("{}，{}", request.step, request.feedback);
                        drop(session);
                        super::publish(app);
                        return Err(message);
                    }
                };
                if !request.presented {
                    request.presented = true;
                    request.feedback.clear();
                    request.revision = InterventionRevision::new_v4();
                }
                let page_id = request.page.id;
                let previous = session.select(page_id);
                drop(session);
                if let Some(previous) = previous {
                    super::show(&previous, false);
                }
                super::show(&browser, true);
                super::publish(app);
                Ok(TaskReply::Responded)
            }
            TaskCommand::Interventions(task) => {
                if session.tasks.status(task)? != TaskStatus::Active {
                    return Err("任务已结束或正在结束".into());
                }
                Ok(TaskReply::Interventions(
                    session
                        .interventions
                        .iter()
                        .filter(|r| r.page.task == task)
                        .cloned()
                        .collect(),
                ))
            }
            TaskCommand::Retain {
                service,
                previous,
                page,
                document,
            } => {
                if session.has_intervention(page) {
                    return Err("正在等待人工介入".into());
                }
                let (_, control) = session.held(page)?;
                if !control.ready()? || control.context.as_ref() != Some(&document) {
                    return Err("原文档已失效".into());
                }
                if control.busy() {
                    return Err("页面操作尚未结束".into());
                }
                let index = session
                    .pages
                    .iter()
                    .position(|p| p.id == page.id && p.service.is_none())
                    .ok_or("页面已归属其他服务")?;
                let current = session
                    .pages
                    .iter()
                    .find_map(|p| p.service.filter(|s| s.service == service));
                if current != previous {
                    return Err("服务页已变更".into());
                }
                // Replace under the same lock as the ownership check. The old
                // browser stays in pages until its own OnBeforeClose.
                let closing = if let Some(old) = previous {
                    let old = session.idle_service(old)?;
                    let host = old.browser.host().ok_or("页面不可用")?;
                    old.closing = true;
                    old.service = None;
                    Some(host)
                } else {
                    if !session.tasks.reservations.remove(&page.task) {
                        session.check_retention()?;
                    }
                    None
                };
                let retained = ServicePage {
                    service,
                    generation: ServiceGeneration::new_v4(),
                };
                if let Some(detail) = session.tasks.visit_details.remove(&page.task)
                    && let Ok(url) = tauri::Url::parse(&session.pages[index].address)
                    && matches!(url.scheme(), "https" | "http")
                {
                    session
                        .tasks
                        .visit_origins
                        .insert(detail, url.origin().ascii_serialization());
                }
                session.pages[index].service = Some(retained);
                review::event(page.id, "service.retained");
                drop(session);
                super::publish(app);
                if let Some(host) = closing {
                    host.close_browser(1);
                }
                Ok(TaskReply::Retained(retained))
            }
            TaskCommand::Present(target) => {
                let id = session
                    .pages
                    .iter()
                    .find(|p| p.service == Some(target) && !p.closing)
                    .ok_or("服务页已关闭或替换")?
                    .id;
                drop(session);
                let window = app.get_webview_window("browser").ok_or("未找到浏览窗口")?;
                Self::apply(&window, super::PageAction::Select { id })?;
                window
                    .eval("window.dispatchEvent(new Event('service-presented'))")
                    .map_err(|e| e.to_string())?;
                crate::host::reopen(app)?;
                Ok(TaskReply::Responded)
            }
            TaskCommand::Service(service) => {
                let current = session.pages.iter().find_map(|p| {
                    let page = p.service.filter(|s| s.service == service)?;
                    let control = p.control.as_ref()?;
                    Some(ServicePageState {
                        main_document: control.main_document(),
                        page,
                        address: p.address.clone(),
                        document: control.context.clone(),
                        occupied: p.owner.is_some(),
                        closing: p.closing,
                        last_operation: control.outcome().map(|value| value.map(|_| ())),
                        error: control
                            .subscriptions
                            .as_ref()
                            .err()
                            .unwrap_or(&p.error)
                            .clone(),
                    })
                });
                Ok(TaskReply::Service(current))
            }
            TaskCommand::Acquire(task, target) => {
                if session.tasks.status(task)? != TaskStatus::Active {
                    return Err("任务已结束或正在结束".into());
                }
                let page = session.idle_service(target)?;
                page.control.as_ref().ok_or("页面不可用")?.ready()?;
                let browser = page.browser.clone();
                drop(session);
                super::input(&browser, false)?;
                let mut session = state.lock().unwrap();
                let page = session.idle_service(target)?;
                page.owner = Some(task);
                review::task(task, page.id, "service.acquired");
                let id = page.id;
                drop(session);
                super::publish(app);
                Ok(TaskReply::Created(TaskPage { task, id }))
            }
            TaskCommand::Release(target) => {
                let page = session.idle_service(target)?;
                let host = page.browser.host().ok_or("页面不可用")?;
                page.closing = true;
                drop(session);
                super::publish(app);
                host.close_browser(1);
                Ok(TaskReply::Closing)
            }
            TaskCommand::Begin => {
                if session.ending.is_some() {
                    return Err("正在结束浏览器会话".into());
                }
                let id = TaskId::new_v4();
                session.tasks.live.insert(id, TaskStatus::Active);
                Ok(TaskReply::Started(id))
            }
            TaskCommand::PageCapacity(task)
            | TaskCommand::NewPage(task)
            | TaskCommand::ReserveService(task)
            | TaskCommand::NewServicePage(task, _) => {
                let mut available = if matches!(command, TaskCommand::ReserveService(_)) {
                    if session.tasks.status(task)? != TaskStatus::Active {
                        return Err("准备任务已结束".into());
                    }
                    true
                } else {
                    session.task_capacity(task)?
                };
                if let TaskCommand::NewServicePage(_, Some(old)) = command {
                    session.idle_service(old)?;
                } else if matches!(
                    command,
                    TaskCommand::NewServicePage(_, None) | TaskCommand::ReserveService(_)
                ) && !session.tasks.reservations.contains(&task)
                {
                    if let Err(error) = session.check_retention() {
                        // An admitted service may fail, or a closing browser
                        // may release its slot. Never evict a retained page.
                        if session.tasks.reservations.is_empty()
                            && !session
                                .pages
                                .iter()
                                .any(|p| p.closing && (p.owner.is_none() || p.service.is_some()))
                        {
                            return Err(error);
                        }
                        available = false;
                    } else if available {
                        session.tasks.reservations.insert(task);
                    }
                }
                if available {
                    session.tasks.capacity_denied.remove(&task);
                } else {
                    session.tasks.capacity_denied.insert(task);
                }
                if !available
                    || matches!(
                        command,
                        TaskCommand::PageCapacity(_) | TaskCommand::ReserveService(_)
                    )
                {
                    return Ok(TaskReply::Capacity(available));
                }
                drop(session);
                let window = app.get_webview_window("browser").ok_or("未找到浏览窗口")?;
                let id = Self::create_page(&window, "about:blank".into(), Some(task))?;
                let page = TaskPage { task, id };
                if let Err(error) = Self::attach(app, page, None) {
                    let _ = Self::task(app, TaskCommand::Close(page));
                    return Err(error);
                }
                Ok(TaskReply::Created(page))
            }
            TaskCommand::SiteCooldown(origin) => Ok(session
                .tasks
                .cooldown(&origin)
                .map_or(TaskReply::Ready(true), TaskReply::CoolingUntil)),
            TaskCommand::Ready(page) => Ok(TaskReply::Ready(session.held(page)?.1.ready()?)),
            TaskCommand::Pages(task) => {
                session.tasks.status(task)?;
                let pages = session
                    .pages
                    .iter()
                    .filter(|p| p.owner == Some(task))
                    .map(|p| TaskPageState {
                        pdf_get: p.control.as_ref().is_some_and(|c| c.pdf_get),
                        main_document: p
                            .control
                            .as_ref()
                            .map(Control::main_document)
                            .unwrap_or_default(),
                        popup: p.control.as_ref().and_then(|c| c.origin.clone()),
                        page: TaskPage { task, id: p.id },
                        #[cfg(feature = "desktop-test")]
                        address: crate::fixture::article_sample(&p.address)
                            .unwrap_or_else(|| p.address.clone()),
                        #[cfg(not(feature = "desktop-test"))]
                        address: p.address.clone(),
                        document: p
                            .control
                            .as_ref()
                            .filter(|control| control.ready() == Ok(true))
                            .and_then(|control| control.context.clone()),
                        error: p.error.clone(),
                        closing: p.closing,
                    })
                    .collect();
                Ok(TaskReply::Pages(pages))
            }
            TaskCommand::Close(page) | TaskCommand::RetireWayfless(page, _, _) => {
                if session.has_intervention(page) {
                    return Err("正在等待人工介入".into());
                }
                let target = session
                    .pages
                    .iter_mut()
                    .find(|p| p.id == page.id && !p.closing && p.owner == Some(page.task))
                    .ok_or("任务没有该页面的使用权或页面已关闭")?;
                if target.service.is_some() {
                    return Err("服务页正由任务占用".into());
                }
                if target.control.as_ref().is_some_and(Control::busy) {
                    return Err("页面操作尚未结束".into());
                }
                let host = target.browser.host().ok_or("页面不可用")?;
                target.closing = true;
                drop(session);
                host.close_browser(1);
                Ok(TaskReply::Closing)
            }
            TaskCommand::Start(page, action)
            | TaskCommand::StartCarsi(page, action, _, _)
            | TaskCommand::VisitCarsi(page, action, _) => {
                if session.has_intervention(page) && !matches!(action, TaskAction::Evaluate { .. })
                {
                    return Err("正在等待人工介入".into());
                }
                if matches!(action, TaskAction::OpenPopup { .. })
                    && session.used_pages() >= PAGE_LIMIT
                {
                    return Err("弹窗容量不足，请先关闭不再使用的页面".into());
                }
                let cooldown = match &action {
                    TaskAction::Navigate(address) if entry.is_none() => {
                        if session.tasks.cooldown(address).is_some() {
                            return Err("站点冷却中，未发起导航".into());
                        }
                        None
                    }
                    TaskAction::Navigate(address)
                    | TaskAction::RepeatableNavigation { address, .. } => {
                        session.tasks.cooldown(address)
                    }
                    _ => None,
                };
                if entry.is_some()
                    && let Some(until) = cooldown
                {
                    return Ok(TaskReply::CoolingUntil(until));
                }
                let (browser, control) = session.held(page)?;
                let host = browser.host().ok_or("页面不可用")?;
                let download =
                    matches!(action, TaskAction::Download { .. }).then(|| browser.clone());
                let (sequence, message) = control.start(action, false)?;
                if wayfless.is_some() {
                    control.wayfless = wayfless;
                }
                let operation = PageOperation { page, sequence };
                if let Some(recovery) = &control.recovery {
                    let remaining = recovery
                        .deadline
                        .duration_since(SystemTime::now())
                        .unwrap_or_default();
                    let delay = i64::try_from(remaining.as_millis()).unwrap_or(i64::MAX);
                    if delay == 0
                        || post_delayed_task(
                            ThreadId::UI,
                            Some(&mut Expire::new(app.clone(), operation)),
                            delay,
                        ) == 0
                    {
                        let error = "超出导航时限或无法设置时限";
                        control.result = Some(Err(error.into()));
                        return Err(error.into());
                    }
                }
                if let Some(until) = cooldown {
                    control.defer(app, operation, until);
                    return Ok(TaskReply::Accepted(operation));
                }
                drop(session);
                if let Some(browser) = download {
                    // Chromium requires a separate interaction for each export.
                    // Send a non-printing key only to this controlled page, never
                    // to the OS. Restore input exclusion before the script checks
                    // the live controls and clicks Export exactly once.
                    super::input(&browser, true)?;
                    let sent = ["rawKeyDown", "keyUp"].into_iter().all(|kind| {
                        let key = json!({"id":8,"method":"Input.dispatchKeyEvent",
                            "params":{"type":kind,"key":"F24","code":"F24","windowsVirtualKeyCode":135}});
                        host.send_dev_tools_message(Some(key.to_string().as_bytes())) != 0
                    });
                    super::input(&browser, false)?;
                    review::event(
                        page.id,
                        if sent {
                            "export.gesture_sent"
                        } else {
                            "export.gesture_failed"
                        },
                    );
                    if !sent {
                        return Err("浏览器拒绝导出操作".into());
                    }
                }
                let send = || host.send_dev_tools_message(Some(&message)) != 0;
                let sent = match entry {
                    Some((deadline, phase)) => app
                        .state::<ai4ld_core::access::prepare::Session>()
                        .dispatch_carsi(page.task, deadline, phase, send),
                    None => send(),
                };
                if !sent {
                    state.lock().unwrap().held(page)?.1.result =
                        Some(Err("浏览器拒绝页面操作".into()));
                    return Err("浏览器拒绝页面操作".into());
                }
                Ok(TaskReply::Accepted(operation))
            }
            TaskCommand::Poll(operation) => {
                let (_, control) = session.held(operation.page)?;
                if control.sequence != operation.sequence {
                    return Err("操作已失效".into());
                }
                if control.navigation_replaced {
                    return Ok(TaskReply::NavigationReplaced);
                }
                // A completed operation remains part of the service history,
                // but only an explicit submission receipt survives navigation.
                let mut result = control.outcome().transpose()?.cloned();
                if let Some(completed) = &result
                    && control.context.as_ref() != Some(&completed.document)
                    && !(control.submitting && completed.value == "submitted")
                {
                    if !control.evaluating {
                        return Ok(TaskReply::NavigationReplaced);
                    }
                    return Err("原文档已失效".into());
                }
                if let Some(completed) = &mut result
                    && let Some(d) = &mut control.download
                {
                    match d
                        .result(completed)
                        .inspect_err(|_| review::event(operation.page.id, "download.rejected"))?
                    {
                        download::Progress::Waiting => return Ok(TaskReply::Result(None)),
                        download::Progress::Save(callback, path) => {
                            drop(session);
                            review::event(operation.page.id, "download.matched");
                            callback.cont(Some(&CefString::from(path.as_str())), 0);
                            return Ok(TaskReply::Result(None));
                        }
                        download::Progress::Ready => {}
                    }
                }
                if let Some(completed) = &mut result
                    && let Some(Opening::Created(page)) = control.opening
                {
                    if let Ok((_, popup)) = session.held(page)
                        && !popup.ready()?
                    {
                        return Ok(TaskReply::Result(None));
                    }
                    completed.popup = Some(page);
                }
                Ok(TaskReply::Result(result))
            }
            TaskCommand::Status(task) => Ok(TaskReply::Status(session.tasks.status(task)?)),
            TaskCommand::Interrupt(operation) => {
                let (_, control) = session.held(operation.page)?;
                if control.sequence != operation.sequence {
                    return Err("操作已失效".into());
                }
                drop(session);
                Self::task(app, TaskCommand::Cancel(operation.page.task))
            }
            TaskCommand::Finish(task) | TaskCommand::Cancel(task) => {
                let status = session.tasks.status(task)?;
                if status != TaskStatus::Active {
                    return Ok(TaskReply::Status(status));
                }
                let next = if matches!(command, TaskCommand::Cancel(_)) {
                    TaskStatus::Cancelling
                } else {
                    if session.interventions.iter().any(|r| r.page.task == task) {
                        return Err("正在等待人工介入".into());
                    }
                    if session
                        .pages
                        .iter()
                        .filter(|p| p.owner == Some(task))
                        .any(|p| p.control.as_ref().is_some_and(Control::busy))
                    {
                        return Err("页面操作尚未结束".into());
                    }
                    TaskStatus::Finishing
                };
                let revoke: Vec<_> = session
                    .pages
                    .iter()
                    .filter(|p| p.owner == Some(task) && session.manual_request(p.id).is_some())
                    .map(|p| p.browser.clone())
                    .collect();
                session.interventions.retain(|r| r.page.task != task);
                session.tasks.live.insert(task, next);
                review::task(
                    task,
                    0,
                    if next == TaskStatus::Cancelling {
                        "task.cancelling"
                    } else {
                        "task.finishing"
                    },
                );
                let mut released = Vec::new();
                for page in session
                    .pages
                    .iter_mut()
                    .filter(|p| p.owner == Some(task) && p.service.is_some() && !p.closing)
                {
                    if !page.control.as_ref().is_some_and(Control::busy) {
                        review::event(page.id, "service.released");
                        page.owner = None;
                        released.push(page.browser.clone());
                    }
                }
                let closing: Vec<_> = session
                    .pages
                    .iter_mut()
                    .filter(|p| p.owner == Some(task) && !p.closing)
                    .map(|p| {
                        p.closing = true;
                        p.browser.clone()
                    })
                    .collect();
                session.settle_task(task);
                let status = session.tasks.status(task)?;
                drop(session);
                for browser in revoke {
                    let _ = super::input(&browser, false);
                }
                for browser in released {
                    if let Err(error) = super::input(&browser, true) {
                        super::update(app, Some(&browser), |p| p.error = error);
                    }
                }
                super::publish(app);
                for browser in closing {
                    if !download::stop(app, &browser) {
                        super::session::close(browser, next == TaskStatus::Cancelling);
                    }
                }
                Ok(TaskReply::Status(status))
            }
        }
    }
}

impl BrowserSession {
    pub(super) fn reserve_popup(
        &mut self,
        browser: &Browser,
        frame: &Frame,
        popup_id: i32,
        gesture: bool,
        target: &str,
        name: &str,
    ) -> Option<PopupOrigin> {
        let id = browser.identifier();
        let manual = self
            .manual_request(id)
            .filter(|_| gesture && self.selected == Some(id));
        if let Some(request) = manual
            && self.used_pages() >= PAGE_LIMIT
        {
            let request = self.interventions.iter_mut().find(|r| r.id == request)?;
            request.feedback = "弹窗容量不足，请先关闭不用的页面".into();
            request.review_requested = false;
            request.revision = InterventionRevision::new_v4();
            return None;
        }
        let opener = self.pages.iter_mut().find(|p| p.id == id && !p.closing)?;
        let task = opener.owner?;
        let control = opener.control.as_mut()?;
        let source = if let Some(request) = manual {
            PopupSource::Intervention(request)
        } else if matches!(control.opening, Some(Opening::Requested))
            && (control.result.is_none() || control.native.is_some())
        {
            if let Some(d) = &control.native
                && !d.lock().unwrap().allows_popup(frame, target, name)
            {
                return None;
            }
            PopupSource::Action(control.sequence)
        } else {
            return None;
        };
        let origin = PopupOrigin {
            opener: TaskPage { task, id },
            source,
            document: control.context.clone()?,
            frame_id: CefString::from(&frame.identifier()).to_string(),
            main_frame: frame.is_main() != 0,
            popup_id,
        };
        if manual.is_some() {
            control.manual_popups.push(popup_id);
        } else {
            control.opening = Some(Opening::Creating(popup_id));
        }
        Some(origin)
    }

    pub(super) fn popup_aborted(&mut self, id: i32, popup_id: i32) {
        let Some(page) = self.pages.iter_mut().find(|p| p.id == id) else {
            return;
        };
        page.user_popups.retain(|pending| *pending != popup_id);
        if let Some(control) = page.control.as_mut() {
            control.manual_popups.retain(|pending| *pending != popup_id);
            if matches!(control.opening, Some(Opening::Creating(current)) if current == popup_id) {
                control.opening = Some(Opening::Aborted);
            }
        }
    }

    pub(super) fn popup_created(app: &AppHandle, browser: &Browser, origin: &PopupOrigin) {
        let state = app.state::<Mutex<Self>>();
        let id = browser.identifier();
        if state.lock().unwrap().pages.iter().any(|p| p.id == id) {
            return;
        }
        let opener = origin.opener;
        Self::register(app, browser, String::new(), Some(opener.task), false);
        let page = TaskPage {
            task: opener.task,
            id,
        };
        let valid = browser
            .host()
            .is_some_and(|host| host.opener_identifier() == opener.id)
            && {
                let mut session = state.lock().unwrap();
                let manual = session.manual_request(opener.id);
                session.held(opener).is_ok_and(|(_, control)| {
                    control.context.as_ref() == Some(&origin.document)
                        && match origin.source {
                            PopupSource::Action(sequence) => {
                                control.sequence == sequence
                                    && matches!(control.opening, Some(Opening::Creating(current)) if current == origin.popup_id)
                            }
                            PopupSource::Intervention(request) => manual == Some(request),
                        }
                })
            };
        let manual = matches!(origin.source, PopupSource::Intervention(_));
        if valid
            && Self::attach(app, page, Some(origin.clone())).is_ok()
            && (!manual || super::input(browser, true).is_ok())
        {
            let mut session = state.lock().unwrap();
            if manual && let Ok((_, control)) = session.held(opener) {
                control
                    .manual_popups
                    .retain(|pending| *pending != origin.popup_id);
            }
            if manual && session.selected == Some(opener.id) {
                let previous = session.select(page.id);
                drop(session);
                if let Some(previous) = previous {
                    super::show(&previous, false);
                }
                super::show(browser, true);
            } else {
                if !manual && let Ok((_, control)) = session.held(opener) {
                    control.opening = Some(Opening::Created(page));
                    if let Some(d) = control.native.clone()
                        && let Ok((_, popup)) = session.held(page)
                    {
                        d.lock().unwrap().destination = Some(page.id);
                        popup.native = Some(d);
                    }
                }
                drop(session);
            }
            super::publish(app);
        } else {
            let mut session = state.lock().unwrap();
            #[cfg(feature = "desktop-test")]
            if matches!(
                session.tasks.status(opener.task),
                Ok(TaskStatus::Cancelling)
            ) {
                println!("created-after-cancel {} {id}", opener.id);
            }
            session.popup_aborted(opener.id, origin.popup_id);
            if let Some(p) = session.pages.iter_mut().find(|p| p.id == id) {
                p.closing = true;
            }
            drop(session);
            if let Some(host) = browser.host() {
                host.close_browser(1);
            }
        }
    }

    fn attach(app: &AppHandle, page: TaskPage, origin: Option<PopupOrigin>) -> Result<(), String> {
        let state = app.state::<Mutex<Self>>();
        let host = state
            .lock()
            .unwrap()
            .pages
            .iter()
            .find(|p| p.id == page.id)
            .and_then(|p| p.browser.host())
            .ok_or("页面不可用")?;
        let registration = host
            .add_dev_tools_message_observer(Some(&mut Events::new(app.clone(), page)))
            .ok_or("无法跟踪任务页")?;
        review::task(page.task, page.id, "page.attached");
        state
            .lock()
            .unwrap()
            .pages
            .iter_mut()
            .find(|p| p.id == page.id)
            .ok_or("页面已关闭")?
            .control = Some(Control {
            _registration: registration,
            origin,
            opening: None,
            pdf_get: false,
            manual_popups: Vec::new(),
            subscriptions: Ok(0),
            sequence: 10,
            context: None,
            evaluating: false,
            submitting: false,
            download: None,
            native: None,
            recovery: None,
            prior_failure: None,
            result: None,
            frame: Value::Null,
            target: None,
            navigation_replaced: false,
            navigation: Navigation::default(),
            wayfless: None,
            early: HashMap::new(),
            #[cfg(feature = "desktop-test")]
            held_events: Vec::new(),
        });
        for message in [
            json!({"id":5,"method":"Network.enable"}),
            json!({"id":4,"method":"Input.setIgnoreInputEvents","params":{"ignore":true}}),
            json!({"id":1,"method":"Page.enable"}),
            // A popup can commit before Page.enable. Snapshot its main frame
            // before Runtime.enable reports already-existing contexts.
            json!({"id":6,"method":"Page.getFrameTree"}),
            json!({"id":3,"method":"Runtime.enable"}),
            json!({"id":2,"method":"Page.setLifecycleEventsEnabled","params":{"enabled":true}}),
        ] {
            if host.send_dev_tools_message(Some(message.to_string().as_bytes())) == 0 {
                return Err("无法初始化任务页".into());
            }
        }
        Ok(())
    }

    fn idle_service(&mut self, target: ServicePage) -> Result<&mut super::Page, String> {
        let page = self
            .pages
            .iter_mut()
            .find(|p| p.service == Some(target) && !p.closing)
            .ok_or("服务页引用已失效")?;
        if page.owner.is_some() {
            return Err("服务页正由任务占用".into());
        }
        Ok(page)
    }

    fn held(&mut self, page: TaskPage) -> Result<(&Browser, &mut Control), String> {
        let current = self
            .pages
            .iter_mut()
            .find(|p| p.id == page.id && !p.closing)
            .ok_or("页面已关闭或正在关闭")?;
        let control = current
            .control
            .as_mut()
            .filter(|_| current.owner == Some(page.task))
            .ok_or("任务没有该页面的使用权")?;
        Ok((&current.browser, control))
    }
}

// CEF scopes popup_id to the opener. The reservation dies with its
// control, even if CEF cannot deliver OnBeforePopupAborted on shutdown.
enum Opening {
    Requested,
    Creating(i32),
    Created(TaskPage),
    Aborted,
}

pub(super) struct Control {
    _registration: Registration,
    origin: Option<PopupOrigin>,
    opening: Option<Opening>,
    pub(super) pdf_get: bool,
    manual_popups: Vec<i32>,
    subscriptions: Result<u8, String>,
    sequence: i32,
    context: Option<String>,
    evaluating: bool,
    submitting: bool,
    download: Option<download::Download>,
    native: Option<native::Shared>,
    recovery: Option<Recovery>,
    prior_failure: Option<String>,
    result: Option<Result<PageResult, String>>,
    frame: Value,
    target: Option<String>,
    navigation_replaced: bool,
    navigation: Navigation,
    wayfless: Option<Wayfless>,
    // A popup can already have child frames before getFrameTree identifies its root.
    early: HashMap<String, Navigation>,
    #[cfg(feature = "desktop-test")]
    held_events: Vec<Value>,
}

#[derive(Default)]
struct Navigation {
    frame: String,
    loader: String,
    request: Option<String>,
    evidence: MainDocument,
    pending_context: Option<String>,
    cooldown: Option<(String, SystemTime)>,
}

pub(super) fn retry_after<'a>(mut values: impl Iterator<Item = &'a str>) -> Option<SystemTime> {
    let raw = values.next()?.trim();
    if values.next().is_some() {
        return None;
    }
    if raw.bytes().all(|b| b.is_ascii_digit()) {
        SystemTime::now().checked_add(Duration::from_secs(raw.parse().ok()?))
    } else {
        httpdate::parse_http_date(raw).ok()
    }
}

fn cooldown(response: &Value) -> Option<(String, SystemTime)> {
    if !matches!(response["status"].as_u64(), Some(429 | 503)) {
        return None;
    }
    let url = response["url"].as_str()?;
    let values = response["headers"]
        .as_object()?
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
        .filter_map(|(_, v)| v.as_str());
    let until = retry_after(values).unwrap_or_else(|| SystemTime::now() + Duration::from_secs(1));
    Some((url.into(), until))
}

impl Navigation {
    fn matches(&self, frame: &Value) -> bool {
        frame["id"] == self.frame && frame["loaderId"] == self.loader
    }
}

impl Control {
    // CEF defers navigation actions taken inside OnLoadingStateChange.
    // Schedule our own check so an old error cannot stop a newer navigation.
    pub(super) fn stop_auto_reload(&self, app: &AppHandle, page: TaskPage) {
        let operation = PageOperation {
            page,
            sequence: self.sequence,
        };
        post_task(
            ThreadId::UI,
            Some(&mut StopAutoReload::new(
                app.clone(),
                operation,
                self.navigation.loader.clone(),
            )),
        );
    }

    fn commit(&mut self, frame: &Value) {
        if self.frame.is_null() {
            self.navigation = self
                .early
                .remove(frame["id"].as_str().unwrap_or_default())
                .unwrap_or_default();
            self.early.clear();
        }
        self.frame = frame.clone();
        if !self.navigation.matches(frame) {
            self.navigation = Navigation {
                frame: frame["id"].as_str().unwrap_or_default().into(),
                loader: frame["loaderId"].as_str().unwrap_or_default().into(),
                ..Default::default()
            };
        }
    }

    fn current_document(&self, document: &str, address: &str) -> bool {
        let main = self.main_document();
        main.committed
            && main.loaded
            && main.error.is_none()
            && self.context.as_deref() == Some(document)
            && self.frame["url"] == address
    }

    fn main_document(&self) -> MainDocument {
        let mut evidence = self.navigation.evidence.clone();
        evidence.committed = self.navigation.matches(&self.frame) && self.context.is_some();
        evidence
    }

    fn ready(&self) -> Result<bool, String> {
        self.subscriptions.clone().map(|count| count == 6)
    }

    fn outcome(&self) -> Option<Result<&PageResult, String>> {
        Some(match self.result.as_ref()? {
            Err(error) => Err(error.clone()),
            Ok(result) => match self.opening {
                Some(Opening::Creating(_)) => return None,
                Some(Opening::Aborted) => Err("弹窗创建中止".into()),
                Some(Opening::Requested) => Err("未发起弹窗".into()),
                _ => Ok(result),
            },
        })
    }

    fn busy(&self) -> bool {
        self.native.is_some()
            || self.download.is_some()
            || !self.manual_popups.is_empty()
            || self.sequence != 10
                && (self.result.is_none() || matches!(self.opening, Some(Opening::Creating(_))))
    }

    fn start(&mut self, action: TaskAction, native: bool) -> Result<(i32, Vec<u8>), String> {
        if !self.ready()? {
            return Err("任务页尚未就绪".into());
        }
        if let Some(d) = &self.download
            && !d.pending()
            && self.result.is_some()
        {
            self.download = None;
        }
        if self.busy() {
            return Err("页面操作尚未结束".into());
        }
        // Reserve the next CDP id for a single retry of this operation.
        let id = self.sequence.checked_add(2).ok_or("页面操作编号耗尽")?;
        let mut recovery = None;
        let deadline = match &action {
            TaskAction::RepeatableNavigation {
                deadline,
                from_document,
                ..
            } => {
                if from_document.is_some() && *from_document != self.context {
                    return Err("原文档已失效".into());
                }
                Some(*deadline)
            }
            _ => None,
        };
        let download = if let TaskAction::Download {
            document,
            return_address,
            ..
        } = &action
        {
            Some(download::Download::new(
                document.clone(),
                return_address.clone(),
                &self.frame,
            )?)
        } else {
            None
        };
        let popup = matches!(action, TaskAction::OpenPopup { .. });
        let submitting = matches!(action, TaskAction::SubmitQuery { .. });
        let evaluating = popup
            || submitting
            || matches!(
                action,
                TaskAction::Evaluate { .. }
                    | TaskAction::Download { .. }
                    | TaskAction::Institution { .. }
            );
        let message = match action {
            TaskAction::Institution {
                document,
                address,
                function,
                step,
                credentials,
            } => {
                if self.context.as_ref() != Some(&document)
                    || self.frame["url"] != address
                    || !self.navigation.matches(&self.frame)
                    || !self.main_document().loaded
                {
                    return Err("认证文档已失效".into());
                }
                json!({"id":id,"method":"Runtime.callFunctionOn","params":{
                    "functionDeclaration": function,"uniqueContextId":document,
                    "arguments":[{"value":address},{"value":step},{"value":credentials}],
                    "returnByValue":true
                }})
            }
            TaskAction::OpenPopup {
                document,
                expression,
            }
            | TaskAction::Download {
                document,
                expression,
                ..
            }
            | TaskAction::SubmitQuery {
                document,
                expression,
            }
            | TaskAction::Evaluate {
                document,
                expression,
            } => {
                if self.context.as_ref() != Some(&document) {
                    return Err("原文档已失效".into());
                }
                // window.open returns a WindowProxy. Serializing that graph can
                // fail even after the site has submitted its only request.
                let expression = if popup {
                    format!("(async () => {{\n{expression}\n}})().then(() => null)")
                } else {
                    expression
                };
                #[cfg(feature = "desktop-test")]
                let expression = match crate::fixture::article_sample(
                    self.frame["url"].as_str().unwrap_or_default(),
                ) {
                    Some(url) => format!("((location)=>{expression})(new URL({}))", json!(url)),
                    None => expression,
                };
                json!({"id":id,"method":"Runtime.evaluate","params":{
                    "expression":expression, "uniqueContextId":document,
                    "awaitPromise":true,"returnByValue":true,"userGesture":popup || native
                }})
            }
            TaskAction::Navigate(address) | TaskAction::RepeatableNavigation { address, .. } => {
                let url = tauri::Url::parse(&address).map_err(|e| e.to_string())?;
                if !matches!(url.scheme(), "https" | "http") {
                    return Err("请输入 HTTP 或 HTTPS 网址".into());
                }
                // Isolated, synthetic Direct entries must never depend on DNS or proxies.
                #[cfg(feature = "desktop-test")]
                let url = crate::fixture::loopback_entry(url);
                if let Some(deadline) = deadline {
                    recovery = Some(Recovery {
                        address: url.to_string(),
                        deadline,
                        request: None,
                        waiting: false,
                        failure: None,
                    });
                }
                navigate(id, url.as_str())
            }
        };
        self.download = download;
        self.sequence = id;
        self.evaluating = evaluating;
        self.submitting = submitting;
        self.opening = popup.then_some(Opening::Requested);
        self.recovery = recovery;
        self.prior_failure = None;
        self.target = None;
        self.navigation_replaced = false;
        self.result = None;
        Ok((id, message.to_string().into_bytes()))
    }

    fn observe(&mut self, message: &Value, app: &AppHandle, page: Option<TaskPage>) {
        if let Some(1..=6) = message["id"].as_i64() {
            if message["id"] == 6 && self.frame.is_null() {
                self.commit(&message["result"]["frameTree"]["frame"]);
            }
            if let Some(error) = message["error"]["message"].as_str() {
                self.subscriptions = Err(format!("任务页初始化失败：{error}"));
            } else if let Ok(count) = &mut self.subscriptions {
                *count += 1;
            }
            return;
        }
        // Simulate losing the receipt after dispatch. A declined action
        // has no request to observe and must deliver its negative reply.
        #[cfg(feature = "desktop-test")]
        if self.native.is_some()
            && message["id"] == self.sequence
            && message["result"]["result"]["value"] == true
            && std::env::var_os("AI4LD_TEST_DROP_NATIVE_RECEIPT").is_some()
        {
            println!("dropped native receipt");
            return;
        }
        if let Some(d) = &mut self.download {
            d.observe(message);
        }
        let params = &message["params"];
        if self.busy()
            && let Some(recovery) = &mut self.recovery
        {
            if !recovery.waiting {
                recovery.observe(message);
            } else if recovery.replaced(message, &self.frame) {
                self.result = Some(Err("导航已被替换".into()));
            }
        }
        if message["method"] == "Network.requestWillBeSent"
            && let Some(chain) = &mut self.wayfless
            && !chain.observe(params, params["frameId"] == self.frame["id"])
        {
            self.wayfless = None;
        }
        match message["method"].as_str() {
            Some("Network.requestWillBeSent" | "Network.responseReceived")
                if params["type"] == "Document"
                    && (self.frame.is_null() || params["frameId"] == self.frame["id"]) =>
            {
                let (Some(frame), Some(loader), Some(request)) = (
                    params["frameId"].as_str(),
                    params["loaderId"].as_str(),
                    params["requestId"].as_str(),
                ) else {
                    return;
                };
                let start = message["method"] == "Network.requestWillBeSent";
                if start && let Some(page) = page {
                    review::request(
                        page.id,
                        params["request"]["method"] == "POST",
                        params["request"]["url"].as_str().unwrap_or_default(),
                    );
                }
                let nav = if self.frame.is_null() {
                    self.early.entry(frame.to_owned()).or_default()
                } else {
                    &mut self.navigation
                };
                if start || nav.loader.is_empty() {
                    *nav = Navigation {
                        frame: frame.into(),
                        loader: loader.into(),
                        request: Some(request.into()),
                        ..Default::default()
                    };
                }
                if !start
                    && nav.frame == frame
                    && nav.loader == loader
                    && nav.request.as_deref().is_none_or(|id| id == request)
                {
                    nav.request = Some(request.into());
                    nav.cooldown = cooldown(&params["response"]);
                    // CDP combines repeated header values with a newline.
                    let mut markers = params["response"]["headers"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter(|(k, _)| k.eq_ignore_ascii_case("cf-mitigated"))
                        .filter_map(|(_, v)| v.as_str())
                        .flat_map(|value| value.split('\n'));
                    nav.evidence.challenge = markers
                        .next()
                        .is_some_and(|v| v.trim().eq_ignore_ascii_case("challenge"))
                        && markers.next().is_none();
                    nav.evidence.status = params["response"]["status"]
                        .as_u64()
                        .filter(|code| (100..600).contains(code))
                        .map(|code| code as u16);
                    // Same-document changes can make the displayed URL
                    // look like the original entry after another page refused.
                    if let Some(chain) = &self.wayfless
                        && (nav.evidence.challenge
                            || (nav.evidence.status == Some(403)
                                && params["response"]["url"] != chain.entry)
                            || params["response"]["headers"]
                                .as_object()
                                .is_some_and(|headers| {
                                    headers
                                        .keys()
                                        .any(|key| key.eq_ignore_ascii_case("retry-after"))
                                }))
                    {
                        self.wayfless = None;
                    }
                    if let Some(page) = page {
                        review::record(page.id, "document.response", nav.evidence.status);
                        if nav.evidence.challenge {
                            review::record(page.id, "access.challenge_header", nav.evidence.status);
                        }
                    }
                }
            }
            Some("Network.loadingFailed")
                if params["type"] == "Document"
                    && self
                        .navigation
                        .request
                        .as_ref()
                        .is_some_and(|id| params["requestId"] == *id) =>
            {
                if let Some(page) = page {
                    review::event(page.id, "document.failed");
                }
                self.navigation.evidence.error = params["errorText"].as_str().map(String::from);
            }
            Some("Page.frameNavigated") if params["frame"]["parentId"].is_null() => {
                self.invalidate();
                if self.result.is_none()
                    && self
                        .target
                        .as_ref()
                        .is_some_and(|id| params["frame"]["loaderId"] != id.as_str())
                {
                    // A page can submit a form before its own load event. Report
                    // the same replacement as a document change before Poll.
                    self.navigation_replaced = true;
                    self.result = Some(Err("导航已被替换".into()));
                }
                if let Some(page) = page {
                    review::event(
                        page.id,
                        if self.frame.is_null() {
                            "document.commit"
                        } else {
                            "document.replace"
                        },
                    );
                }
                self.commit(&params["frame"]);
                self.context = self.navigation.pending_context.take();
            }
            Some("Page.navigatedWithinDocument") if params["frameId"] == self.frame["id"] => {
                if self.frame["url"] != params["url"] {
                    self.wayfless = None;
                }
                self.frame["url"] = params["url"].clone();
            }
            Some("Page.lifecycleEvent")
                if params["name"] == "load" && params["frameId"] == self.frame["id"] =>
            {
                if params["loaderId"] == self.navigation.loader {
                    self.navigation.evidence.loaded = true;
                }
            }
            Some("Runtime.executionContextCreated")
                if params["context"]["auxData"]["isDefault"] == true
                    && params["context"]["auxData"]["frameId"] == self.frame["id"] =>
            {
                let context = params["context"]["uniqueId"].as_str().map(String::from);
                if self.navigation.matches(&self.frame) {
                    self.context = context;
                } else {
                    // A new default world can arrive before its frame commit.
                    // Keep it with the provisional loader until both agree.
                    self.navigation.pending_context = context;
                }
            }
            Some("Runtime.executionContextsCleared") => {
                self.navigation.pending_context = None;
                self.invalidate();
            }
            Some("Runtime.executionContextDestroyed")
                if self
                    .navigation
                    .pending_context
                    .as_ref()
                    .is_some_and(|id| params["executionContextUniqueId"] == *id) =>
            {
                self.navigation.pending_context = None;
            }
            Some("Inspector.detached" | "Inspector.targetCrashed") => {
                self.context = None;
                if self.sequence != 10 && self.outcome().is_none() {
                    self.result = Some(Err("页面渲染进程已失联".into()));
                }
                self.subscriptions = Err("页面渲染进程已失联".into());
            }
            Some("Runtime.executionContextDestroyed")
                if params["executionContextUniqueId"].as_str() == self.context.as_deref() =>
            {
                self.invalidate()
            }
            // A duplicate failed reply can arrive while another page's
            // Retry-After is still delaying this operation's only retry.
            None if message["id"] == self.sequence + i32::from(self.prior_failure.is_some())
                && !self.recovery.as_ref().is_some_and(|r| r.waiting)
                && self.result.is_none() =>
            {
                let reply = &message["result"];
                if let Some(error) = reply["errorText"]
                    .as_str()
                    .or_else(|| message["error"]["message"].as_str())
                {
                    if let Some(recovery) = &mut self.recovery
                        && recovery.confirmed(reply, error)
                        && let Some(page) = page
                    {
                        recovery.waiting = true;
                        let operation = PageOperation {
                            page,
                            sequence: self.sequence,
                        };
                        if post_delayed_task(
                            ThreadId::UI,
                            Some(&mut Dispatch::new(
                                app.clone(),
                                operation,
                                recovery.address.clone(),
                            )),
                            fastrand::i64(450..=650),
                        ) != 0
                        {
                            return;
                        }
                    }
                    self.result = Some(Err(match &self.prior_failure {
                        Some(first) => format!("导航尝试 2 次均失败（{first}，{error}）"),
                        None => error.into(),
                    }));
                } else if self.evaluating {
                    if self.download.is_some()
                        && let Some(page) = page
                    {
                        review::event(
                            page.id,
                            match reply["result"]["value"].as_str() {
                                Some("invalid") => "export.link_missing",
                                Some(value) if download::not_dispatched(value) => {
                                    "export.not_dispatched"
                                }
                                Some(link) if link.starts_with("blob:") => "export.blob",
                                Some(_) => "export.link",
                                None => "export.receipt_error",
                            },
                        );
                    }
                    #[cfg(feature = "desktop-test")]
                    if reply["result"]["value"] == "submitted"
                        && std::env::var_os("AI4LD_TEST_AUTH_RECEIPT").is_some()
                    {
                        println!("authentication receipt dropped");
                        self.result = Some(Err("认证动作回执丢失".into()));
                        return;
                    }
                    if !reply["exceptionDetails"].is_null() {
                        self.result = Some(Err("页面脚本执行失败".into()));
                    } else {
                        self.complete(reply["result"]["value"].clone());
                    }
                } else {
                    self.target = reply["loaderId"].as_str().map(String::from);
                    if self.target.is_none() {
                        self.result = Some(Err("导航未产生新文档".into()));
                    }
                }
            }
            _ => return,
        }
        if let Some(target) = &self.target
            && self.result.is_none()
            && self.navigation.matches(&self.frame)
            && self.navigation.evidence.loaded
            && self.frame["loaderId"] == target.as_str()
        {
            self.complete(Value::Null);
        }
    }

    fn defer(&mut self, app: &AppHandle, operation: PageOperation, until: SystemTime) {
        let Some(recovery) = &mut self.recovery else {
            return;
        };
        let wait = until.duration_since(SystemTime::now()).unwrap_or_default();
        let delay = wait.as_millis().min(i32::MAX as u128) as i64 + 1;
        recovery.waiting = true;
        if until >= recovery.deadline
            || post_delayed_task(
                ThreadId::UI,
                Some(&mut Dispatch::new(
                    app.clone(),
                    operation,
                    recovery.address.clone(),
                )),
                delay,
            ) == 0
        {
            self.result = Some(Err("无法在导航时限内等待站点冷却，未发起导航".into()));
        }
    }

    fn expire(&mut self) {
        let error = self
            .prior_failure
            .as_ref()
            .or_else(|| self.recovery.as_ref()?.failure.as_ref())
            .map_or_else(
                || "超出导航时限".into(),
                |reason| format!("超出导航时限（{reason}）"),
            );
        self.result = Some(Err(error));
    }

    fn invalidate(&mut self) {
        self.context = None;
        if self.evaluating && self.outcome().is_none() {
            self.result = Some(Err("原文档已失效".into()));
        }
    }

    fn complete(&mut self, value: Value) {
        if let Some(document) = &self.context {
            let address = self.frame["url"].as_str().unwrap_or_default().to_owned();
            #[cfg(feature = "desktop-test")]
            let address = crate::fixture::article_sample(&address).unwrap_or(address);
            self.result = Some(Ok(PageResult {
                main_document: self.main_document(),
                popup: None,
                address,
                document: document.clone(),
                value,
            }));
        }
    }
}

wrap_dev_tools_message_observer! {
    struct Events { app: AppHandle, page: TaskPage }
    impl DevToolsMessageObserver {
        fn on_dev_tools_message(&self, _browser: Option<&mut Browser>, message: Option<&[u8]>) -> i32 {
            if let Some(bytes) = message && let Ok(message) = serde_json::from_slice::<Value>(bytes) {

                #[cfg(feature="desktop-test")]
                if message["method"] == "Network.requestWillBeSent" && message["params"]["type"] == "Document"
                    && std::env::var_os("AI4LD_TEST_NAVIGATION").is_some()
                    && let Some(url) = message["params"]["request"]["url"].as_str()
                    && let Ok(url) = tauri::Url::parse(url)
                    && url.host_str() == Some("127.0.0.1")
                {
                    println!("document {} {} {}", message["params"]["request"]["method"], url.path(), message["params"]["loaderId"]);
                }
                #[cfg(feature="desktop-test")]
                if message["result"]["errorText"].is_string()
                    && std::env::var_os("AI4LD_TEST_NAVIGATION").is_some() {
                    post_delayed_task(ThreadId::UI,
                        Some(&mut LateError::new(self.app.clone(), self.page, message.clone())), 700);
                }
                #[cfg(feature="desktop-test")]
                if message["result"]["result"]["value"] == "late" {
                    println!("late {}", self.page.id);
                }
                let state = self.app.state::<Mutex<BrowserSession>>();
                let mut session = state.lock().unwrap();
                // The observer follows the native page, including idle time and
                // subsequent tasks. CDP sequence numbers never reset on handoff.
                let BrowserSession { pages, tasks, .. } = &mut *session;
                if let Some(current) = pages.iter_mut().find(|p| p.id == self.page.id && !p.closing)
                    && let Some(control) = &mut current.control
                {
                    let holder = current.owner.map(|task| TaskPage {task, id: current.id});
                    let previous = control.context.clone();
                    #[cfg(feature="desktop-test")]
                    if message["result"]["result"]["value"] == "capacity-renderer-lost"
                        && std::env::var_os("AI4LD_TEST_CAPACITY").is_some()
                    {
                        // Exercise loss of the renderer without crashing macOS helpers.
                        control.observe(&json!({"method":"Inspector.targetCrashed"}), &self.app, holder);
                    }
                    #[cfg(feature="desktop-test")]
                    if std::env::var_os("AI4LD_TEST_NAVIGATION").is_some() {
                        let p = &message["params"];
                        if (message["method"] == "Network.responseReceived" && p["response"]["url"].as_str().is_some_and(|url| url.ends_with("/unobserved")))
                            || (message["method"] == "Page.frameNavigated" && p["frame"]["url"].as_str().is_some_and(|url| url.ends_with("/reordered")))
                        {
                            control.held_events.push(message);
                            return 1;
                        }
                    }
                    control.observe(&message, &self.app, holder);
                    #[cfg(feature="desktop-test")]
                    if control.held_events.len() == 2 && message["method"] == "Page.lifecycleEvent"
                        && message["params"]["name"] == "load" && message["params"]["frameId"] == control.frame["id"] {
                        println!("late response and commit after load");
                        for held in std::mem::take(&mut control.held_events) {
                            control.observe(&held, &self.app, holder);
                        }
                    }
                    if let Some((url, until)) = control.navigation.cooldown.take() {
                        tasks.remember(&url, until);
                    }
                    if previous != control.context {
                        let current = control.context.clone();
                        let manual = session.manual_request(self.page.id);
                        if let Some(request) = session.interventions.iter_mut()
                            .find(|r| Some(r.page) == holder || Some(r.id) == manual)
                        {
                            request.revision = InterventionRevision::new_v4();
                            request.review_requested = false;
                            if Some(request.page) == holder {
                                if request.presented {
                                    request.feedback.clear();
                                    if let Some(current) = current { request.document = current; }
                                } else {
                                    request.feedback = "原文档已失效".into();
                                }
                            }
                            drop(session);
                            super::publish(&self.app);
                        }
                    }
                }
            }
            1
        }
    }
}

fn navigate(id: i32, address: &str) -> Value {
    json!({"id":id, "method":"Page.navigate", "params":{"url":address}})
}

// Defense in depth for recognized one-use redirects. All other URLs
// still require explicit authorization by the calling workflow.
fn reusable(address: &str) -> bool {
    let Ok(url) = tauri::Url::parse(address) else {
        return false;
    };
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let path = format!("{}/", url.path().to_ascii_lowercase());
    ![
        "/shibboleth.sso/saml/",
        "/shibboleth.sso/saml2/",
        "/idp/profile/",
        "/saml/sso/",
        "/saml2/sso/",
    ]
    .iter()
    .any(|segment| path.contains(segment))
        && !url.query_pairs().any(|(key, _)| {
            matches!(
                key.to_ascii_lowercase().as_str(),
                "code" | "ticket" | "samlrequest" | "samlresponse" | "relaystate" | "execution"
            )
        })
}

// Keep only the configured entry and its first GET request identity.
// Chromium reuses that identity for server redirects, but not for a form
// submission or a new document started by a script.
struct Wayfless {
    idp: String,
    entry: String,
    request: Option<String>,
}

impl Wayfless {
    fn observe(&mut self, params: &Value, main_frame: bool) -> bool {
        let request = &params["request"];
        // A form can target a child frame. Its submission matters for replay
        // safety even though only the main frame can supply landing evidence.
        if !main_frame || params["type"] != "Document" {
            return !matches!(params["type"].as_str(), Some("Document" | "XHR" | "Fetch"))
                || matches!(request["method"].as_str(), Some("GET" | "HEAD" | "OPTIONS"));
        }
        let (Some(id), Some(url)) = (params["requestId"].as_str(), request["url"].as_str()) else {
            return false;
        };
        if request["method"] != "GET" || request["hasPostData"] == true || !reusable(url) {
            return false;
        }
        if let Some(original) = &self.request {
            return id == original
                && !params["redirectResponse"].is_null()
                && url != self.entry
                && tauri::Url::parse(url).is_ok_and(|url| {
                    !ai4ld_core::access::prepare::authentication_redirect(&self.idp, &url)
                });
        }
        self.request = Some(id.to_owned());
        params["redirectResponse"].is_null() && url == self.entry
    }

    fn confirmed(&self, control: &Control) -> bool {
        self.request.is_some() && self.request == control.navigation.request
    }
}

struct Recovery {
    address: String,
    deadline: SystemTime,
    request: Option<(String, String)>,
    waiting: bool,
    failure: Option<String>,
}

impl Recovery {
    fn observe(&mut self, message: &Value) {
        let p = &message["params"];
        if p["type"] != "Document" {
            return;
        }
        match message["method"].as_str() {
            Some("Network.requestWillBeSent") => {
                self.failure = None;
                if p["request"]["method"] == "GET"
                    && p["request"]["url"] == self.address
                    && p["request"]["hasPostData"] != true
                    && p["redirectResponse"].is_null()
                    && p["requestId"] == p["loaderId"]
                    && let (Some(loader), Some(frame)) =
                        (p["loaderId"].as_str(), p["frameId"].as_str())
                {
                    self.request = Some((loader.into(), frame.into()));
                } else {
                    self.request = None;
                }
            }
            Some("Network.loadingFailed")
                if self
                    .request
                    .as_ref()
                    .is_some_and(|(id, _)| p["requestId"] == id.as_str())
                    && p["canceled"] == false =>
            {
                self.failure = p["errorText"].as_str().map(String::from);
            }
            _ => {}
        }
    }

    // A replacement can be in flight while the old error page is still visible.
    fn replaced(&self, message: &Value, current: &Value) -> bool {
        let p = &message["params"];
        let Some((id, frame)) = &self.request else {
            return match message["method"].as_str() {
                Some("Page.frameStartedNavigating" | "Page.navigatedWithinDocument") => {
                    p["frameId"] == current["id"]
                }
                Some("Network.requestWillBeSent") => {
                    p["type"] == "Document" && p["frameId"] == current["id"]
                }
                Some("Page.frameNavigated") => p["frame"]["parentId"].is_null(),
                Some("Runtime.executionContextsCleared") => true,
                _ => false,
            };
        };
        match message["method"].as_str() {
            Some("Page.frameStartedNavigating" | "Network.requestWillBeSent") => {
                p["frameId"] == frame.as_str() && p["loaderId"] != id.as_str()
            }
            Some("Page.frameNavigated") => {
                p["frame"]["parentId"].is_null() && p["frame"]["loaderId"] != id.as_str()
            }
            _ => false,
        }
    }

    fn confirmed(&self, reply: &Value, error: &str) -> bool {
        self.failure.as_deref() == Some(error)
            && reusable(&self.address)
            && matches!(
                error,
                "net::ERR_CONNECTION_CLOSED"
                    | "net::ERR_EMPTY_RESPONSE"
                    | "net::ERR_CONNECTION_RESET"
                    | "net::ERR_TIMED_OUT"
                    | "net::ERR_CONNECTION_TIMED_OUT"
                    | "net::ERR_NETWORK_CHANGED"
            )
            && self.request.as_ref().is_some_and(|(loader, frame)| {
                reply["loaderId"] == loader.as_str() && reply["frameId"] == frame.as_str()
            })
    }
}

wrap_task! {
    struct Dispatch { app: AppHandle, operation: PageOperation, address: String }
    impl Task {
        fn execute(&self) {
            let state = self.app.state::<Mutex<BrowserSession>>();
            let mut session = state.lock().unwrap();
            let cooldown = session.tasks.cooldown(&self.address);
            let Ok((browser, control)) = session.held(self.operation.page) else { return };
            if control.sequence != self.operation.sequence || !control.busy() { return }
            if control.recovery.as_ref().is_some_and(|r| SystemTime::now() >= r.deadline) {
                control.expire();
                return;
            }
            if let Some(until) = cooldown {
                control.defer(&self.app, self.operation, until);
                return;
            }
            let Some(recovery) = control.recovery.as_mut() else { return };
            if !recovery.waiting { return }
            if let Some((id, frame)) = &recovery.request {
                if control.frame["loaderId"] != id.as_str() || control.frame["id"] != frame.as_str()
                    || control.context.is_none() || control.frame["unreachableUrl"] != recovery.address {
                    control.result = Some(Err(recovery.failure.take().unwrap()));
                    return;
                }
                #[cfg(feature="desktop-test")]
                if std::env::var_os("AI4LD_TEST_NAVIGATION").is_some()
                    && let Ok(url) = tauri::Url::parse(&self.address)
                    && url.host_str() == Some("127.0.0.1")
                {
                    println!("host retry {}", url.path());
                }
                control.prior_failure = recovery.failure.take();
                control.recovery = None;
            } else {
                recovery.waiting = false;
            }
            let message = navigate(control.sequence + i32::from(control.prior_failure.is_some()), &self.address).to_string();
            let host = browser.host();
            drop(session);
            if !host.is_some_and(|host| host.send_dev_tools_message(Some(message.as_bytes())) != 0)
                && let Ok((_, control)) = state.lock().unwrap().held(self.operation.page)
                && control.sequence == self.operation.sequence && control.busy()
            {
                control.result = Some(Err("浏览器拒绝页面操作".into()));
            }
        }
    }
}

wrap_task! {
    struct StopAutoReload { app: AppHandle, operation: PageOperation, loader: String }
    impl Task {
        fn execute(&self) {
            let state = self.app.state::<Mutex<BrowserSession>>();
            let session = state.lock().unwrap();
            let Some(page) = session.pages.iter().find(|p| p.id == self.operation.page.id &&
                p.owner == Some(self.operation.page.task) && !p.closing && !p.error.is_empty())
            else { return };
            let Some(control) = &page.control else { return };
            if control.sequence != self.operation.sequence || control.navigation.loader != self.loader {
                return;
            }
            let browser = page.browser.clone();
            drop(session);
            // Chromium's NetErrorAutoReloader resets on NavigationStopped.
            // Only the task decides whether and when another attempt is safe.
            if browser.is_loading() == 0 {
                browser.stop_load();
            }
        }
    }
}

wrap_task! {
    struct Expire { app: AppHandle, operation: PageOperation }
    impl Task {
        fn execute(&self) {
            let state = self.app.state::<Mutex<BrowserSession>>();
            let mut session = state.lock().unwrap();
            let Ok((browser, control)) = session.held(self.operation.page) else { return };
            if control.sequence != self.operation.sequence || !control.busy() { return }
            control.expire();
            if control.recovery.as_ref().is_some_and(|r| r.waiting) { return }
            let browser = browser.clone();
            drop(session);
            browser.stop_load();
        }
    }
}

// Re-deliver the actual failed Page.navigate reply after the initial jittered delay.
#[cfg(feature = "desktop-test")]
wrap_task! {
    struct LateError { app: AppHandle, page: TaskPage, message: Value }
    impl Task {
        fn execute(&self) {
            let state = self.app.state::<Mutex<BrowserSession>>();
            let mut session = state.lock().unwrap();
            let loader = &self.message["result"]["loaderId"];
            if let Ok((_, control)) = session.held(self.page) {
                control.observe(&self.message, &self.app, Some(self.page));
                if loader != &control.frame["loaderId"] {
                    println!("late error after replacement {loader}");
                }
            } else {
                println!("late error after close {loader}");
            }
        }
    }
}
