use super::BrowserSession;
use ai4ld_core::browser::task::*;
use cef::*;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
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
                if let Err(error) = Self::attach(app, page, None) {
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
                        popup: p.control.as_ref().and_then(|c| c.origin.clone()),
                        page: TaskPage { task, id: p.id },
                        address: p.address.clone(),
                        document: p
                            .control
                            .as_ref()
                            .filter(|control| control.ready() == Ok(true))
                            .and_then(|control| control.context.clone()),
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
                drop(session);
                if host.send_dev_tools_message(Some(&message)) == 0 {
                    state.lock().unwrap().held(page)?.1.result =
                        Some(Err("浏览器拒绝页面操作".into()));
                    return Err("浏览器拒绝页面操作".into());
                }
                Ok(TaskReply::Accepted(PageOperation { page, sequence }))
            }
            TaskCommand::Poll(operation) => {
                let (_, control) = session.held(operation.page)?;
                if control.sequence != operation.sequence {
                    return Err("操作已失效".into());
                }
                let mut result = control.result.clone().transpose()?;
                if let Some(completed) = &mut result {
                    match control.opening {
                        Some(Opening::Created(page)) => {
                            if let Ok((_, popup)) = session.held(page)
                                && !popup.ready()?
                            {
                                return Ok(TaskReply::Result(None));
                            }
                            completed.popup = Some(page)
                        }
                        Some(Opening::Creating(_)) => return Ok(TaskReply::Result(None)),
                        Some(Opening::Aborted) => return Err("弹窗创建中止".into()),
                        Some(Opening::Requested) => return Err("未发起弹窗".into()),
                        None => {}
                    }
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
    pub(super) fn reserve_popup(
        &mut self,
        browser: &Browser,
        frame: &Frame,
        popup_id: i32,
    ) -> Option<PopupOrigin> {
        let id = browser.identifier();
        let opener = self.pages.iter_mut().find(|p| p.id == id && !p.closing)?;
        let task = opener.owner?;
        let control = opener.control.as_mut()?;
        if !matches!(control.opening, Some(Opening::Requested))
            || control.result.is_some()
            || frame.is_valid() == 0
        {
            return None;
        }
        let origin = PopupOrigin {
            operation: PageOperation {
                page: TaskPage { task, id },
                sequence: control.sequence,
            },
            document: control.context.clone()?,
            frame_id: CefString::from(&frame.identifier()).to_string(),
            main_frame: frame.is_main() != 0,
            popup_id,
        };
        control.opening = Some(Opening::Creating(popup_id));
        Some(origin)
    }

    pub(super) fn popup_aborted(&mut self, id: i32, popup_id: i32) {
        if let Some(control) = self
            .pages
            .iter_mut()
            .find(|p| p.id == id)
            .and_then(|p| p.control.as_mut())
            && matches!(control.opening, Some(Opening::Creating(current)) if current == popup_id)
        {
            control.opening = Some(Opening::Aborted);
        }
    }

    pub(super) fn popup_created(app: &AppHandle, browser: &Browser, origin: &PopupOrigin) {
        let opener = origin.operation.page;
        let id = Self::register(app, browser, String::new(), Some(opener.task));
        let page = TaskPage {
            task: opener.task,
            id,
        };
        let state = app.state::<Mutex<Self>>();
        let valid = browser.host().is_some_and(|host| host.opener_identifier()==opener.id)
            && state.lock().unwrap().held(opener).is_ok_and(|(_, c)| {
            c.sequence == origin.operation.sequence
                && c.context.as_ref() == Some(&origin.document)
                && matches!(c.opening, Some(Opening::Creating(current)) if current == origin.popup_id)
        });
        if valid && Self::attach(app, page, Some(origin.clone())).is_ok() {
            if let Ok((_, control)) = state.lock().unwrap().held(opener) {
                control.opening = Some(Opening::Created(page));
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
            subscriptions: Ok(0),
            sequence: 10,
            context: None,
            evaluating: false,
            result: None,
            frame: Value::Null,
            target: None,
            loaded: None,
        });
        for message in [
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
    subscriptions: Result<u8, String>,
    sequence: i32,
    context: Option<String>,
    evaluating: bool,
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
        self.sequence != 10
            && (self.result.is_none() || matches!(self.opening, Some(Opening::Creating(_))))
    }

    fn start(&mut self, action: TaskAction) -> Result<(i32, Vec<u8>), String> {
        if !self.ready()? {
            return Err("任务页尚未就绪".into());
        }
        if self.busy() {
            return Err("页面操作尚未结束".into());
        }
        let id = self.sequence.checked_add(1).ok_or("页面操作编号耗尽")?;
        let popup = matches!(action, TaskAction::OpenPopup { .. });
        let evaluating = popup || matches!(action, TaskAction::Evaluate { .. });
        let message = match action {
            TaskAction::OpenPopup {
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
                json!({"id":id,"method":"Runtime.evaluate","params":{
                    "expression":expression, "uniqueContextId":document,
                    "awaitPromise":true,"returnByValue":true,"userGesture":popup
                }})
            }
            TaskAction::Navigate(address) => {
                let url = tauri::Url::parse(&address).map_err(|e| e.to_string())?;
                if !matches!(url.scheme(), "https" | "http") {
                    return Err("请输入 HTTP 或 HTTPS 网址".into());
                }
                json!({"id":id,"method":"Page.navigate","params":{"url":url.as_str()}})
            }
        };
        self.sequence = id;
        self.evaluating = evaluating;
        self.opening = popup.then_some(Opening::Requested);
        self.target = None;
        self.result = None;
        Ok((id, message.to_string().into_bytes()))
    }

    fn observe(&mut self, message: &Value) {
        if let Some(1..=4 | 6) = message["id"].as_i64() {
            if message["id"] == 6 && self.frame.is_null() {
                self.frame = message["result"]["frameTree"]["frame"].clone();
            }
            if let Some(error) = message["error"]["message"].as_str() {
                self.subscriptions = Err(format!("任务页初始化失败：{error}"));
            } else if let Ok(count) = &mut self.subscriptions {
                *count += 1;
            }
            return;
        }
        let params = &message["params"];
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
            None if message["id"] == self.sequence && self.result.is_none() => {
                let reply = &message["result"];
                if let Some(error) = reply["errorText"]
                    .as_str()
                    .or_else(|| message["error"]["message"].as_str())
                {
                    self.result = Some(Err(error.into()));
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

    fn invalidate(&mut self) {
        self.context = None;
        if self.evaluating || matches!(self.result, Some(Ok(_))) {
            self.result = Some(Err("原文档已失效".into()));
        }
    }

    fn complete(&mut self, value: Value) {
        if let Some(document) = &self.context {
            self.result = Some(Ok(PageResult {
                popup: None,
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
                if message["result"]["result"]["value"] == "late" {
                    println!("late {}", self.page.id);
                }
                let state = self.app.state::<Mutex<BrowserSession>>();
                if let Ok((_, control)) = state.lock().unwrap().held(self.page) {
                    control.observe(&message);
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
