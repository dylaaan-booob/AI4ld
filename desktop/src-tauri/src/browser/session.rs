use super::BrowserSession;
use ai4ld_core::browser::{
    GetId,
    task::{InterventionId, ServicePage, TaskId, TaskStatus},
};
use cef::{Browser, CefString, ImplBrowser, ImplBrowserHost, ImplRequest, ImplUrlrequest};
use std::{
    collections::{BTreeSet, HashMap},
    sync::Mutex,
};
use tauri::{AppHandle, Manager, WebviewWindow};

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum End {
    Clear,
    Quit,
    Reset,
}

// Round trip the identities through the trusted UI. A matching count cannot
// authorize cancelling a different task, even while no page belongs to it.
#[derive(serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Impact {
    pages: Vec<i32>,
    services: Vec<ServicePage>,
    tasks: HashMap<TaskId, TaskUse>,
    requests: Vec<InterventionId>,
    gets: HashMap<GetId, Option<String>>,
}

#[derive(serde::Serialize, serde::Deserialize, PartialEq)]
struct TaskUse {
    status: TaskStatus,
    pages: usize,
    sites: BTreeSet<String>,
    steps: Vec<String>,
    capacity_denied: bool,
}

fn site(address: &str) -> Option<String> {
    tauri::Url::parse(address)
        .ok()?
        .host_str()
        .map(str::to_owned)
}

#[tauri::command]
pub async fn end_session(
    window: WebviewWindow,
    action: End,
    confirmed: Option<Impact>,
) -> Result<(), String> {
    let app = window.app_handle().clone();
    app.run_on_main_thread_blocking(move || BrowserSession::end(&window, action, confirmed))
        .map_err(|e| e.to_string())?
}

impl BrowserSession {
    fn impact(&self) -> Impact {
        Impact {
            pages: self.pages.iter().map(|p| p.id).collect(),
            services: self.pages.iter().filter_map(|p| p.service).collect(),
            tasks: self
                .tasks
                .live
                .iter()
                .map(|(&id, &status)| {
                    let pages = self.pages.iter().filter(|p| p.owner == Some(id));
                    (
                        id,
                        TaskUse {
                            status,
                            pages: pages.clone().count(),
                            sites: pages.filter_map(|p| site(&p.address)).collect(),
                            steps: self
                                .interventions
                                .iter()
                                .filter(|r| r.page.task == id)
                                .map(|r| r.step.clone())
                                .collect(),
                            capacity_denied: self.tasks.capacity_denied.contains(&id),
                        },
                    )
                })
                .collect(),
            requests: self.interventions.iter().map(|r| r.id).collect(),
            gets: self
                .gets
                .active
                .iter()
                .map(|(&id, handle)| {
                    let host = handle
                        .request()
                        .and_then(|r| site(&CefString::from(&r.url()).to_string()));
                    (id, host)
                })
                .collect(),
        }
    }

    // macOS Quit (including from the Dock) enters the same confirmation
    // flow, even with the last application window hidden.
    pub fn exit_action(app: &AppHandle) -> Option<End> {
        let state = app.state::<Mutex<Self>>();
        let session = state.lock().unwrap();
        session
            .ending
            .filter(|action| *action != End::Clear && session.context.is_none())
    }

    pub fn request_quit(app: &AppHandle) -> Result<(), String> {
        crate::host::reopen(app)?;
        let window = app.get_webview_window("browser").ok_or("未找到浏览窗口")?;
        Self::end(&window, End::Quit, None)
    }

    fn end(window: &WebviewWindow, action: End, confirmed: Option<Impact>) -> Result<(), String> {
        let app = window.app_handle();
        let state = app.state::<Mutex<Self>>();
        let mut session = state.lock().unwrap();
        if !session.ready() || session.ending.is_some() {
            return Err("浏览器尚未就绪或正在结束会话".into());
        }
        let impact = session.impact();
        if confirmed.as_ref() != Some(&impact) {
            let detail = serde_json::json!({"action": action, "impact": impact, "changed": confirmed.is_some()});
            drop(session);
            return window
                .eval(format!(
                    "window.dispatchEvent(new CustomEvent('session', {{detail:{detail}}}))"
                ))
                .map_err(|e| e.to_string());
        }

        // Mark everything before calling CEF. Cancel can synchronously call
        // OnRequestComplete and closing a browser can reenter the UI.
        session.ending = Some(action);
        app.state::<ai4ld_core::access::prepare::Session>().clear();
        session.selected = None;
        session.interventions.clear();
        for task in impact.tasks.into_keys() {
            if session.tasks.live.get(&task) == Some(&TaskStatus::Active) {
                session.tasks.live.insert(task, TaskStatus::Cancelling);
                session.settle_task(task);
            }
        }
        let gets: Vec<_> = session.gets.active.values().cloned().collect();
        let pages: Vec<_> = session
            .pages
            .iter_mut()
            .filter(|p| !p.closing)
            .map(|p| {
                p.closing = true;
                (p.browser.clone(), p.owner.is_some())
            })
            .collect();
        drop(session);
        super::publish(app);
        for get in gets {
            get.cancel();
        }
        for (browser, occupied) in pages {
            close(browser, occupied);
        }
        Self::settled(app);
        Ok(())
    }

    pub(super) fn settled(app: &AppHandle) {
        let state = app.state::<Mutex<Self>>();
        let mut session = state.lock().unwrap();
        if session.ending.is_none()
            || session.context.is_none()
            || !session.pages.is_empty()
            || !session.tasks.live.is_empty()
            || !session.gets.active.is_empty()
        {
            return;
        }
        if session.ending != Some(End::Clear) {
            session.context = None;
            drop(session);
            app.exit(0);
            return;
        }
        session.tasks.cooldowns.clear();
        session.ending = None;
        drop(session);
        super::publish(app);
    }
}

pub(super) fn close(browser: Browser, _cancelled: bool) {
    #[cfg(feature = "desktop-test")]
    if _cancelled && std::env::var_os("AI4LD_TEST_DELAY_CLOSE").is_some() {
        crate::fixture::defer_close(browser);
        return;
    }
    if let Some(host) = browser.host() {
        host.close_browser(1);
    }
}
