use super::BrowserSession;
use ai4ld_core::browser::task::*;
use cef::*;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
    time::SystemTime,
};
use tauri::{AppHandle, Manager};

#[derive(Default)]
pub(super) struct Tasks {
    live: HashMap<TaskId, TaskStatus>,
    recent: VecDeque<(TaskId, TaskStatus)>,
}

impl Tasks {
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

impl BrowserSession {
    pub(super) fn settle_task(&mut self, id: TaskId) {
        let ended = match self.tasks.live.get(&id) {
            Some(TaskStatus::Finishing) => TaskStatus::Finished,
            Some(TaskStatus::Cancelling) => TaskStatus::Cancelled,
            _ => return,
        };
        if !self.pages.iter().any(|p| p.owner == Some(id)) {
            self.tasks.live.remove(&id);
            if self.tasks.recent.len() == 16 {
                self.tasks.recent.pop_front();
            }
            self.tasks.recent.push_back((id, ended));
        }
    }

    pub fn task(app: &AppHandle, command: TaskCommand) -> Result<TaskReply, String> {
        let state = app.state::<Mutex<Self>>();
        let mut session = state.lock().unwrap();
        if !session.ready() {
            return Err("浏览器尚未就绪或正在退出".into());
        }
        match command {
            TaskCommand::Begin => {
                let id = TaskId::new_v4();
                session.tasks.live.insert(id, TaskStatus::Active);
                Ok(TaskReply::Started(id))
            }
            TaskCommand::NewPage(task) => {
                if session.tasks.status(task)? != TaskStatus::Active {
                    return Err("任务已结束或正在结束".into());
                }
                drop(session);
                let window = app.get_webview_window("browser").ok_or("未找到浏览窗口")?;
                let id = Self::create_page(&window, "about:blank".into(), Some(task))?;
                let page = TaskPage { task, id };
                if let Err(error) = Self::attach(app, page) {
                    let _ = Self::task(app, TaskCommand::Close(page));
                    return Err(error);
                }
                Ok(TaskReply::Created(page))
            }
            TaskCommand::Ready(page) => Ok(TaskReply::Ready(session.held(page)?.1.ready()?)),
            TaskCommand::Pages(task) => {
                session.tasks.status(task)?;
                let pages = session
                    .pages
                    .iter()
                    .filter(|p| p.owner == Some(task))
                    .map(|p| TaskPageState {
                        page: TaskPage { task, id: p.id },
                        address: p.address.clone(),
                        document: p
                            .control
                            .as_ref()
                            .and_then(|control| control.context.clone()),
                        error: p.error.clone(),
                        closing: p.closing,
                    })
                    .collect();
                Ok(TaskReply::Pages(pages))
            }
            TaskCommand::Close(page) => {
                let target = session
                    .pages
                    .iter_mut()
                    .find(|p| p.id == page.id && !p.closing && p.owner == Some(page.task))
                    .ok_or("任务没有该页面的使用权或页面已关闭")?;
                if target.control.as_ref().is_some_and(Control::busy) {
                    return Err("页面操作尚未结束".into());
                }
                let host = target.browser.host().ok_or("页面不可用")?;
                target.closing = true;
                drop(session);
                host.close_browser(1);
                Ok(TaskReply::Closing)
            }
            TaskCommand::Start(page, action) => {
                let (browser, control) = session.held(page)?;
                let host = browser.host().ok_or("页面不可用")?;
                let (sequence, message) = control.start(action)?;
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
                drop(session);
                if host.send_dev_tools_message(Some(&message)) == 0 {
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
                Ok(TaskReply::Result(control.result.clone().transpose()?))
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
                session.tasks.live.insert(task, next);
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
                for browser in closing {
                    #[cfg(feature = "desktop-test")]
                    if next == TaskStatus::Cancelling
                        && std::env::var_os("AI4LD_TEST_DELAY_CLOSE").is_some()
                    {
                        post_delayed_task(ThreadId::UI, Some(&mut LateClose::new(browser)), 1100);
                        continue;
                    }
                    if let Some(host) = browser.host() {
                        host.close_browser(1);
                    }
                }
                Ok(TaskReply::Status(status))
            }
        }
    }
}

impl BrowserSession {
    fn attach(app: &AppHandle, page: TaskPage) -> Result<(), String> {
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
        state
            .lock()
            .unwrap()
            .pages
            .iter_mut()
            .find(|p| p.id == page.id)
            .ok_or("页面已关闭")?
            .control = Some(Control {
            _registration: registration,
            subscriptions: Ok(0),
            sequence: 10,
            context: None,
            evaluating: false,
            recovery: None,
            prior_failure: None,
            result: None,
            frame: Value::Null,
            target: None,
            loaded: None,
        });
        for message in [
            json!({"id":5,"method":"Network.enable"}),
            json!({"id":4,"method":"Input.setIgnoreInputEvents","params":{"ignore":true}}),
            json!({"id":3,"method":"Runtime.enable"}),
            json!({"id":1,"method":"Page.enable"}),
            json!({"id":2,"method":"Page.setLifecycleEventsEnabled","params":{"enabled":true}}),
        ] {
            if host.send_dev_tools_message(Some(message.to_string().as_bytes())) == 0 {
                return Err("无法初始化任务页".into());
            }
        }
        Ok(())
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

pub(super) struct Control {
    _registration: Registration,
    subscriptions: Result<u8, String>,
    sequence: i32,
    context: Option<String>,
    evaluating: bool,
    recovery: Option<Recovery>,
    prior_failure: Option<String>,
    result: Option<Result<PageResult, String>>,
    frame: Value,
    target: Option<String>,
    loaded: Option<String>,
}

impl Control {
    fn ready(&self) -> Result<bool, String> {
        self.subscriptions.clone().map(|count| count == 5)
    }

    fn busy(&self) -> bool {
        self.sequence != 10 && self.result.is_none()
    }

    fn start(&mut self, action: TaskAction) -> Result<(i32, Vec<u8>), String> {
        if !self.ready()? {
            return Err("任务页尚未就绪".into());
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
        let evaluating = matches!(action, TaskAction::Evaluate { .. });
        let message = match action {
            TaskAction::Evaluate {
                document,
                expression,
            } => {
                if self.context.as_ref() != Some(&document) {
                    return Err("原文档已失效".into());
                }
                json!({"id":id,"method":"Runtime.evaluate","params":{
                    "expression":expression, "uniqueContextId":document,
                    "awaitPromise":true,"returnByValue":true
                }})
            }
            TaskAction::Navigate(address) | TaskAction::RepeatableNavigation { address, .. } => {
                let url = tauri::Url::parse(&address).map_err(|e| e.to_string())?;
                if !matches!(url.scheme(), "https" | "http") {
                    return Err("请输入 HTTP 或 HTTPS 网址".into());
                }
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
        self.sequence = id;
        self.evaluating = evaluating;
        self.recovery = recovery;
        self.prior_failure = None;
        self.target = None;
        self.result = None;
        Ok((id, message.to_string().into_bytes()))
    }

    fn observe(&mut self, message: &Value, app: &AppHandle, page: TaskPage) {
        if let Some(1..=5) = message["id"].as_i64() {
            if let Some(error) = message["error"]["message"].as_str() {
                self.subscriptions = Err(format!("任务页初始化失败：{error}"));
            } else if let Ok(count) = &mut self.subscriptions {
                *count += 1;
            }
            return;
        }
        let params = &message["params"];
        if self.busy()
            && let Some(recovery) = &mut self.recovery
        {
            if !recovery.waiting {
                recovery.observe(message);
            } else if recovery.replaced(message) {
                self.result = Some(Err("导航已被替换".into()));
            }
        }
        match message["method"].as_str() {
            Some("Page.frameNavigated") if params["frame"]["parentId"].is_null() => {
                self.invalidate();
                if self
                    .target
                    .as_ref()
                    .is_some_and(|id| params["frame"]["loaderId"] != id.as_str())
                {
                    self.result = Some(Err("导航已被替换".into()));
                }
                self.frame = params["frame"].clone();
                self.loaded = None;
            }
            Some("Page.lifecycleEvent")
                if params["name"] == "load" && params["frameId"] == self.frame["id"] =>
            {
                self.loaded = params["loaderId"].as_str().map(String::from);
            }
            Some("Runtime.executionContextCreated")
                if params["context"]["auxData"]["isDefault"] == true
                    && params["context"]["auxData"]["frameId"] == self.frame["id"] =>
            {
                self.context = params["context"]["uniqueId"].as_str().map(String::from);
            }
            Some("Runtime.executionContextsCleared") => self.invalidate(),
            Some("Inspector.detached" | "Inspector.targetCrashed") => {
                self.context = None;
                self.result = Some(Err("页面渲染进程已失联".into()));
                self.subscriptions = Err("页面渲染进程已失联".into());
            }
            Some("Runtime.executionContextDestroyed")
                if params["executionContextUniqueId"].as_str() == self.context.as_deref() =>
            {
                self.invalidate()
            }
            None if message["id"] == self.sequence + i32::from(self.prior_failure.is_some())
                && self.result.is_none() =>
            {
                let reply = &message["result"];
                if let Some(error) = reply["errorText"]
                    .as_str()
                    .or_else(|| message["error"]["message"].as_str())
                {
                    if let Some(recovery) = &mut self.recovery
                        && !recovery.waiting
                        && recovery.confirmed(reply, error)
                    {
                        recovery.waiting = true;
                        let operation = PageOperation {
                            page,
                            sequence: self.sequence,
                        };
                        if post_delayed_task(
                            ThreadId::UI,
                            Some(&mut Retry::new(app.clone(), operation)),
                            500,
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
            && self.loaded.as_ref() == Some(target)
            && self.frame["loaderId"] == target.as_str()
        {
            self.complete(Value::Null);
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
        if self.evaluating || matches!(self.result, Some(Ok(_))) {
            self.result = Some(Err("原文档已失效".into()));
        }
    }

    fn complete(&mut self, value: Value) {
        if let Some(document) = &self.context {
            self.result = Some(Ok(PageResult {
                address: self.frame["url"].as_str().unwrap_or_default().to_owned(),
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
                if let Ok((_, control)) = state.lock().unwrap().held(self.page) {
                    control.observe(&message, &self.app, self.page);
                }
            }
            1
        }
    }
}

#[cfg(feature = "desktop-test")]
wrap_task! {
    struct LateClose { browser: Browser }
    impl Task {
        fn execute(&self) {
            if let Some(host) = self.browser.host() {
                host.close_browser(1);
            }
        }
    }
}

fn navigate(id: i32, address: &str) -> Value {
    json!({"id":id, "method":"Page.navigate", "params":{"url":address}})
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
    fn replaced(&self, message: &Value) -> bool {
        let p = &message["params"];
        let Some((id, frame)) = &self.request else {
            return false;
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
            && matches!(
                error,
                "net::ERR_CONNECTION_RESET"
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
    struct Retry { app: AppHandle, operation: PageOperation }
    impl Task {
        fn execute(&self) {
            let state = self.app.state::<Mutex<BrowserSession>>();
            let mut session = state.lock().unwrap();
            let Ok((browser, control)) = session.held(self.operation.page) else { return };
            if control.sequence != self.operation.sequence || !control.busy() { return }
            if control.recovery.as_ref().is_some_and(|r| SystemTime::now() >= r.deadline) {
                control.expire();
                return;
            }
            let Some(recovery) = control.recovery.take() else { return };
            if !recovery.request.as_ref().is_some_and(|(id, frame)| {
                control.frame["loaderId"] == id.as_str() && control.frame["id"] == frame.as_str()
            })
                || control.context.is_none()
                || control.frame["unreachableUrl"] != recovery.address
            {
                control.result = Some(Err(recovery.failure.unwrap()));
                return;
            }
            control.prior_failure = recovery.failure;
            let message = navigate(control.sequence + 1, &recovery.address).to_string();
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
    struct Expire { app: AppHandle, operation: PageOperation }
    impl Task {
        fn execute(&self) {
            let state = self.app.state::<Mutex<BrowserSession>>();
            let mut session = state.lock().unwrap();
            let Ok((browser, control)) = session.held(self.operation.page) else { return };
            if control.sequence != self.operation.sequence || !control.busy() { return }
            control.expire();
            let browser = browser.clone();
            drop(session);
            browser.stop_load();
        }
    }
}

// Re-deliver the actual failed Page.navigate reply after the original backoff.
#[cfg(feature = "desktop-test")]
wrap_task! {
    struct LateError { app: AppHandle, page: TaskPage, message: Value }
    impl Task {
        fn execute(&self) {
            let state = self.app.state::<Mutex<BrowserSession>>();
            let mut session = state.lock().unwrap();
            let loader = &self.message["result"]["loaderId"];
            if let Ok((_, control)) = session.held(self.page) {
                control.observe(&self.message, &self.app, self.page);
                if loader != &control.frame["loaderId"] {
                    println!("late error after replacement {loader}");
                }
            } else {
                println!("late error after close {loader}");
            }
        }
    }
}
