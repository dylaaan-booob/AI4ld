use super::BrowserSession;
use ai4ld_core::access::prepare;
use ai4ld_core::browser::{
    GetId,
    task::{InterventionId, ServicePage, TaskId, TaskStatus},
};
use cef::{
    Browser, CefString, ImplBrowser, ImplBrowserHost, ImplDownloadItemCallback, ImplRequest,
    ImplUrlrequest,
};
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
    preparations: prepare::Impact,
    pages: Vec<i32>,
    services: Vec<ServicePage>,
    tasks: HashMap<TaskId, TaskUse>,
    requests: Vec<InterventionId>,
    gets: HashMap<GetId, Option<String>>,
    transfers: HashMap<ai4ld_core::browser::transfer::Uuid, Option<String>>,
    downloads: HashMap<u32, String>,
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
    pub fn change_access(
        app: &AppHandle,
        change: ai4ld_core::access::Change,
    ) -> ai4ld_core::Result<ai4ld_core::access::AccessSettings> {
        let state = app.state::<Mutex<Self>>();
        let mut session = state.lock().unwrap();
        let (result, invalid) =
            app.state::<ai4ld_core::access::prepare::Session>()
                .change(change, |id| {
                    session
                        .pages
                        .iter()
                        .any(|p| p.service.is_some_and(|s| s.service == id) && p.owner.is_some())
                })?;
        let closing = session
            .pages
            .iter_mut()
            .filter(|p| !p.closing && p.service.is_some_and(|s| invalid.contains(&s.service)))
            .map(|p| {
                p.closing = true;
                p.service = None;
                p.browser.clone()
            })
            .collect::<Vec<_>>();
        drop(session);
        for browser in closing {
            close(browser, false);
        }
        Ok(result)
    }

    fn impact(&self, preparations: &prepare::Session) -> Impact {
        Impact {
            preparations: preparations.impact(),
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
            downloads: self
                .downloads
                .iter()
                .filter(|(_, d)| d.result.is_none())
                .map(|(&id, d)| (id, d.name.clone()))
                .collect(),
            transfers: self
                .transfers
                .iter()
                .filter(|(_, t)| t.active())
                .map(|(id, t)| (*id, t.site()))
                .collect(),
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
        let preparations = app.state::<prepare::Session>().inner().clone();
        let impact = session.impact(&preparations);
        if confirmed.as_ref() != Some(&impact) || !preparations.begin_clear(&impact.preparations) {
            let impact = session.impact(&preparations);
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

        session.selected = None;
        session.interventions.clear();
        for task in impact.tasks.into_keys() {
            if session.tasks.live.get(&task) == Some(&TaskStatus::Active) {
                session.tasks.live.insert(task, TaskStatus::Cancelling);
                ai4ld_core::review::task(task, 0, "task.session_cancel");
                session.settle_task(task);
            }
        }
        let stops: Vec<_> = session
            .transfers
            .values_mut()
            .filter_map(super::transfer::Transfer::cancel)
            .collect();
        let gets: Vec<_> = session.gets.active.values().cloned().collect();
        // Keep each source attached until the last native item on it ends.
        let downloads: Vec<_> = session
            .downloads
            .values_mut()
            .filter(|d| d.result.is_none())
            .filter_map(super::downloads::Download::cancel)
            .collect();
        let BrowserSession {
            pages,
            downloads: items,
            ..
        } = &mut *session;
        let pages: Vec<_> = pages
            .iter_mut()
            .filter(|p| !p.closing)
            .filter_map(|p| {
                if items.values().any(|d| d.page == p.id && d.result.is_none()) {
                    return None;
                }
                p.closing = true;
                Some((p.browser.clone(), p.owner.is_some()))
            })
            .collect();
        drop(session);
        super::publish(app);
        for callback in downloads {
            callback.cancel();
        }
        for stop in stops {
            stop();
        }
        for get in gets {
            get.cancel();
        }
        for (browser, occupied) in pages {
            if !super::task::download::stop(app, &browser) {
                close(browser, occupied);
            }
        }
        if impact.preparations.is_empty() {
            Self::settled(app);
        } else {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                preparations.wait_drained().await;
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || Self::settled(&handle));
            });
        }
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
            || !session.transfers.is_empty()
            || session.downloads.values().any(|d| d.result.is_none())
            || !app.state::<prepare::Session>().clear()
        {
            return;
        }
        if session.ending != Some(End::Clear) {
            session.context = None;
            drop(session);
            app.exit(0);
            return;
        }
        session.downloads.clear();
        session.tasks.cooldowns.clear();
        session.tasks.redirects.clear();
        session.tasks.visit_origins.clear();
        session.ending = None;
        drop(session);
        super::downloads::publish(app);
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
