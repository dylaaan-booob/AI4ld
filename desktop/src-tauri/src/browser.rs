mod downloads;
mod get;
pub mod session;
mod stream;
mod task;
mod transfer;
use ai4ld_core::browser::task::{
    InterventionAction, InterventionId, InterventionRevision, PopupOrigin, ServicePage,
    TaskCommand, TaskId,
};
use cef::*;
use objc2_app_kit::{NSAutoresizingMaskOptions, NSView};
use std::{path::Path, sync::Mutex};
use tauri::{AppHandle, Manager, WebviewWindow};

struct Page {
    browser: Browser,
    owner: Option<TaskId>,
    service: Option<ServicePage>,
    control: Option<task::Control>,
    id: i32,
    address: String,
    title: String,
    error: String,
    back: bool,
    forward: bool,
    closing: bool,
    // CEF scopes pending popup IDs to their opener.
    user_popups: Vec<i32>,
    popup_blocked: bool,
}

impl Page {
    fn view(&self) -> serde_json::Value {
        let managed = self.control.is_some() || self.owner.is_some();
        let address = if managed {
            ai4ld_core::access::display_address(&self.address)
        } else {
            self.address.clone()
        };
        // Chromium may use the destination itself as a provisional title.
        let title =
            if managed && (self.title.contains("://") || self.title.contains(['?', '#', '='])) {
                ""
            } else {
                &self.title
            };
        serde_json::json!({
            "id":self.id, "address":address, "title":title, "occupied":self.owner.is_some(),
            "popup_blocked":self.popup_blocked, "error":self.error, "back":self.back, "forward":self.forward, "closing":self.closing
        })
    }
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PageAction {
    CancelDownload {
        id: u32,
    },
    DismissDownload {
        id: u32,
    },
    Respond {
        request: InterventionId,
        revision: InterventionRevision,
        action: InterventionAction,
    },
    New,
    Select {
        id: i32,
    },
    Back {
        id: i32,
    },
    Forward {
        id: i32,
    },
    Reload {
        id: i32,
    },
    Navigate {
        id: Option<i32>,
        address: String,
    },
    Close {
        id: i32,
    },
}

#[derive(Default)]
pub struct BrowserSession {
    context: Option<RequestContext>,
    pages: Vec<Page>,
    gets: get::Requests,
    transfers: transfer::Transfers,
    downloads: std::collections::BTreeMap<u32, downloads::Download>,
    selected: Option<i32>,
    toolbar_height: i32,
    tasks: task::Tasks,
    interventions: Vec<ai4ld_core::browser::task::Intervention>,
    ending: Option<session::End>,
}

wrap_request_context_handler! {
    struct Initialized { app: AppHandle }
    impl RequestContextHandler {
        fn on_request_context_initialized(&self, context: Option<&mut RequestContext>) {
            let state = self.app.state::<Mutex<BrowserSession>>();
            let mut session = state.lock().unwrap();
            if session.ending.is_none() {
                session.context = context.cloned();
                #[cfg(feature = "desktop-test")]
                if session.context.is_some() { println!("context initialized"); }
            }
        }
    }
}

// Closing the native child must not let CEF close the shared NSWindow.
// Remove its view on a later CEF turn, after DoClose has returned.
wrap_task! {
    struct RemoveChild { browser: Browser }
    impl Task {
        fn execute(&self) {
            if let Some(host) = self.browser.host() {
                // CEF owns this view. Only use it on the UI thread until removal.
                if let Some(view) = unsafe { host.window_handle().cast::<NSView>().as_ref() } {
                    view.removeFromSuperview();
                }
            }
        }
    }
}

#[derive(Clone)]
enum NewWindow {
    User { opener: i32, popup_id: i32 },
    Task(PopupOrigin),
}

impl BrowserSession {
    fn reserve_window(
        &mut self,
        browser: &Browser,
        frame: &Frame,
        popup_id: i32,
        gesture: bool,
        target: &str,
        name: &str,
    ) -> Option<NewWindow> {
        let id = browser.identifier();
        if self.ending.is_some() || frame.is_valid() == 0 {
            return None;
        }
        let index = self.pages.iter().position(|p| p.id == id && !p.closing)?;
        if self.pages[index].owner.is_some() {
            return self
                .reserve_popup(browser, frame, popup_id, gesture, target, name)
                .map(NewWindow::Task);
        }
        if !gesture || self.selected != Some(id) {
            return None;
        }
        if !matches!(target, "" | "about:blank")
            && !tauri::Url::parse(target).is_ok_and(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.username().is_empty()
                    && url.password().is_none()
            })
        {
            return None;
        }
        if self.check_retention().is_err() || !self.can_add_page() {
            self.pages[index].popup_blocked = true;
            return None;
        }
        self.pages[index].popup_blocked = false;
        self.pages[index].user_popups.push(popup_id);
        Some(NewWindow::User {
            opener: id,
            popup_id,
        })
    }

    fn window_created(app: &AppHandle, browser: &Browser, origin: &NewWindow) {
        let (opener, popup_id) = match origin {
            NewWindow::Task(task) => return Self::popup_created(app, browser, task),
            NewWindow::User { opener, popup_id } => (opener, popup_id),
        };
        let state = app.state::<Mutex<Self>>();
        let mut session = state.lock().unwrap();
        if session.pages.iter().any(|p| p.id == browser.identifier()) {
            return;
        }
        let valid = session
            .pages
            .iter_mut()
            .find(|p| p.id == *opener)
            .is_some_and(|p| {
                let Some(index) = p.user_popups.iter().position(|id| id == popup_id) else {
                    return false;
                };
                p.user_popups.swap_remove(index);
                !p.closing && p.owner.is_none()
            })
            && session.ending.is_none();
        let select = session.selected == Some(*opener);
        drop(session);
        if valid {
            Self::register(app, browser, String::new(), None, select);
            publish(app);
        } else if let Some(host) = browser.host() {
            host.close_browser(1);
        }
    }
}

wrap_life_span_handler! {
    struct Lifetime { app: AppHandle, origin: Option<NewWindow> }
    impl LifeSpanHandler {
        fn on_before_popup(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>,
            popup_id: i32, _target_url: Option<&CefString>, _name: Option<&CefString>,
            _disposition: WindowOpenDisposition, _gesture: i32, _features: Option<&PopupFeatures>,
            info: Option<&mut WindowInfo>, client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>, _extra: Option<&mut Option<DictionaryValue>>,
            _no_js_access: Option<&mut i32>) -> i32 {
            let (Some(browser), Some(frame), Some(info), Some(client)) =
                (browser, frame, info, client) else { return 1 };
            let Some(host) = browser.host() else { return 1 };
            // The opener shares the window's content view. Asking Tauri for
            // ns_view here would block the CEF callback on the event loop.
            let Some(parent) = (unsafe {
                host.window_handle().cast::<NSView>().as_ref().and_then(|v| v.superview())
            }) else { return 1 };
            let state = self.app.state::<Mutex<BrowserSession>>();
            let target = _target_url.map(|url| url.to_string()).unwrap_or_default();
            let origin = state.lock().unwrap().reserve_window(browser, frame, popup_id, _gesture!=0, &target, &_name.map(ToString::to_string).unwrap_or_default());
            let Some(origin) = origin else {
                if _gesture != 0 {
                    publish(&self.app);
                }
                return 1;
            };
            #[cfg(feature="desktop-test")]
            if std::env::var_os("AI4LD_TEST_DELAY_CLOSE").is_some()
                && _name.is_some_and(|n| n.to_string() == "cancelDuringCreation")
                && let NewWindow::Task(origin) = &origin {
                use ai4ld_core::browser::task::TaskCommand;
                BrowserSession::task(&self.app, TaskCommand::Cancel(origin.opener.task)).unwrap();
            }
            *info = state.lock().unwrap().child_window(&parent);
            *client = Some(LiteratureClient::new(self.app.clone(), matches!(origin, NewWindow::Task(_)), Some(origin)));
            0
        }

        fn on_before_popup_aborted(&self, browser: Option<&mut Browser>, popup_id: i32) {
            if let Some(browser) = browser {
                let id = browser.identifier();
                self.app.state::<Mutex<BrowserSession>>().lock().unwrap().popup_aborted(id, popup_id);
                #[cfg(feature="desktop-test")]
                println!("aborted {id} {popup_id}");
                #[cfg(feature="desktop-test")]
                if std::env::var_os("AI4LD_TEST_CAPACITY").is_some() {
                    self.app.state::<Mutex<BrowserSession>>().lock().unwrap().popup_aborted(id, popup_id);
                    println!("duplicate abort {id} {popup_id}");
                }
            }
        }

        fn on_after_created(&self, browser: Option<&mut Browser>) {
            if let (Some(origin), Some(browser)) = (&self.origin, browser) {
                BrowserSession::window_created(&self.app, browser, origin);
                #[cfg(feature="desktop-test")]
                if std::env::var_os("AI4LD_TEST_CAPACITY").is_some() {
                    BrowserSession::window_created(&self.app, browser, origin);
                }
            }
        }

        fn do_close(&self, browser: Option<&mut Browser>) -> i32 {
            if let Some(browser) = browser {
                // A popup can call window.close() during a transfer. Detaching
                // the NSView now would lose its final DownloadItem updates.
                let state = self.app.state::<Mutex<BrowserSession>>();
                let mut session = state.lock().unwrap();
                if session.downloading(browser.identifier())
                    && let Some(page) = session.pages.iter_mut().find(|p| p.id == browser.identifier())
                {
                    page.closing = true;
                    drop(session);
                    publish(&self.app);
                } else {
                    post_task(ThreadId::UI, Some(&mut RemoveChild::new(browser.clone())));
                }
            }
            1
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            let Some(browser) = browser else { return };
            let state = self.app.state::<Mutex<BrowserSession>>();
            let mut session = state.lock().unwrap();
            let id = browser.identifier();
            let Some(index) = session.pages.iter().position(|page| page.id == id) else { return };
            let revoked=session.closed_intervention(id);
            let removed = session.pages.remove(index);
            if removed.control.is_some() { ai4ld_core::review::event(id,"page.closed"); }
            if let Some(owner) = removed.owner {
                session.settle_task(owner);
            }
            let next = if session.selected == Some(id) {
                let page = session.pages.iter().rev().find(|page| !page.closing && page.owner.is_none());
                let next = page.map(|p| p.browser.clone());
                session.selected = page.map(|p| p.id);
                next
            } else { None };
            drop(session);
            for child in revoked { let _=input(&child,false); }
            if let Some(browser) = next { show(&browser, true); }
            publish(&self.app);
            #[cfg(feature = "desktop-test")]
            println!("closed {id}");
            BrowserSession::settled(&self.app);
        }
    }
}

// A popup gesture must not open a system file chooser on a background page.
wrap_dialog_handler! {
    struct BackgroundDialogs;
    impl DialogHandler {
        fn on_file_dialog(&self, _browser: Option<&mut Browser>, _mode: FileDialogMode,
            _title: Option<&CefString>, _path: Option<&CefString>, _filters: Option<&mut CefStringList>,
            _extensions: Option<&mut CefStringList>, _descriptions: Option<&mut CefStringList>,
            callback: Option<&mut FileDialogCallback>) -> i32 {
            if let Some(callback) = callback {
                #[cfg(feature="desktop-test")]
                if std::env::var_os("AI4LD_TEST_DELAY_CLOSE").is_some() {
                    crate::fixture::hold_chooser(callback);
                    return 1;
                }
                callback.cancel();
            }
            1
        }
    }
}

wrap_permission_handler! {
    struct DenyPermissions;
    impl PermissionHandler {
        fn on_request_media_access_permission(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            _origin: Option<&CefString>, _permissions: u32, callback: Option<&mut MediaAccessCallback>) -> i32 {
            if let Some(callback) = callback { callback.cancel(); }
            1
        }
        fn on_show_permission_prompt(&self, _browser: Option<&mut Browser>, _id: u64,
            _origin: Option<&CefString>, _permissions: u32, callback: Option<&mut PermissionPromptCallback>) -> i32 {
            if let Some(callback) = callback { callback.cont(PermissionRequestResult::DENY); }
            1
        }
    }
}

// AppKit can deliver Edit menu actions to a native first responder even
// when Chromium ignores keyboard and mouse events for this page.
fn resign_editor(host: &BrowserHost) {
    // The live CEF browser owns this view on the UI thread.
    if let Some(view) = unsafe { host.window_handle().cast::<NSView>().as_ref() }
        && let Some(window) = view.window()
        && let Some(responder) = window.firstResponder()
        && let Some(editor) = responder.downcast_ref::<NSView>()
        && editor.isDescendantOf(view)
    {
        window.makeFirstResponder(None);
    }
}

fn show(browser: &Browser, visible: bool) {
    // Keep the original child attached. Removing it destroys the browser on macOS.
    if let Some(host) = browser.host()
        && let Some(view) = unsafe { host.window_handle().cast::<NSView>().as_ref() }
    {
        if !visible {
            host.set_focus(0);
            resign_editor(&host);
        }
        view.setHidden(!visible);
    }
}

#[tauri::command]
pub async fn sync_pages(window: WebviewWindow) -> Result<(), String> {
    // Use the same main-thread event stream as all subsequent changes.
    // A snapshot returned in the command reply could overtake a newer event.
    window
        .app_handle()
        .clone()
        .run_on_main_thread_blocking(move || {
            publish(window.app_handle());
            downloads::publish(window.app_handle());
        })
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn resize_page(window: WebviewWindow, height: i32) -> Result<(), String> {
    let app = window.app_handle().clone();
    app.run_on_main_thread(move || {
        let state = window.state::<Mutex<BrowserSession>>();
        let mut session = state.lock().unwrap();
        session.toolbar_height = height.max(0);
        layout(session);
    })
    .map_err(|e| e.to_string())
}

fn layout(session: std::sync::MutexGuard<'_, BrowserSession>) {
    let selected = session
        .pages
        .iter()
        .find(|p| Some(p.id) == session.selected && !p.closing)
        .map(|p| p.browser.clone());
    let header = f64::from(session.toolbar_height);
    drop(session);
    // Resize the selected native child without detaching it from its parent.
    if let Some(host) = selected.and_then(|b| b.host())
        && let Some(view) = unsafe { host.window_handle().cast::<NSView>().as_ref() }
        && let Some(parent) = unsafe { view.superview() }
    {
        let mut frame = view.frame();
        let height = (parent.bounds().size.height - header).max(1.0);
        if frame.size.height != height {
            frame.origin.y = if parent.isFlipped() { header } else { 0.0 };
            frame.size.height = height;
            view.setFrame(frame);
        }
    }
}

fn publish(app: &AppHandle) {
    let state = app.state::<Mutex<BrowserSession>>();
    let mut session = state.lock().unwrap();
    // A task can also free a retained slot without closing a user page.
    if session.pages.iter().any(|p| p.popup_blocked)
        && session.can_add_page()
        && session.check_retention().is_ok()
    {
        for page in &mut session.pages {
            page.popup_blocked = false;
        }
    }
    let detail = serde_json::json!({"pages": session.pages.iter().map(Page::view).collect::<Vec<_>>(), "selected": session.selected,
        "requests": session.interventions, "ending": session.ending,
        "manual": session.selected.is_some_and(|id| session.manual_request(id).is_some())
    });
    layout(session);
    if let Some(window) = app.get_webview_window("browser") {
        let _ = window.eval(format!(
            "window.dispatchEvent(new CustomEvent('pages', {{ detail: {detail} }}))"
        ));
    }
}

fn update(app: &AppHandle, browser: Option<&Browser>, edit: impl FnOnce(&mut Page)) {
    let Some(browser) = browser else { return };
    let state = app.state::<Mutex<BrowserSession>>();
    let mut session = state.lock().unwrap();
    let Some(page) = session
        .pages
        .iter_mut()
        .find(|p| p.id == browser.identifier() && !p.closing)
    else {
        return;
    };
    edit(page);
    drop(session);
    publish(app);
}

wrap_load_handler! {
    struct PageLoad { app: AppHandle }
    impl LoadHandler {
        fn on_loading_state_change(&self, browser: Option<&mut Browser>, loading: i32, back: i32, forward: i32) {
            update(&self.app, browser.as_deref(), |page| {
                page.back = back != 0;
                page.forward = forward != 0;
                if loading != 0 {
                    page.error.clear();
                } else if !page.error.is_empty()
                    && let (Some(task), Some(control)) = (page.owner, &page.control)
                {
                    control.stop_auto_reload(&self.app, ai4ld_core::browser::task::TaskPage { task, id: page.id });
                }
            });
        }

        fn on_load_error(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>,
            code: Errorcode, text: Option<&CefString>, _url: Option<&CefString>) {
            if code != Errorcode::ABORTED && frame.is_some_and(|f| f.is_main() != 0) {
                let reason = text.map(ToString::to_string)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("{code:?}"));
                update(&self.app, browser.as_deref(), |page| page.error = reason);
            }
        }
    }
}

wrap_display_handler! {
    struct Location { app: AppHandle }
    impl DisplayHandler {
        fn on_title_change(&self, browser: Option<&mut Browser>, title: Option<&CefString>) {
            update(&self.app, browser.as_deref(), |page|
                page.title = title.map(ToString::to_string).unwrap_or_default());
        }

        fn on_address_change(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, url: Option<&CefString>) {
            if let Some(url) = url && frame.is_some_and(|f|f.is_main() != 0) {
                update(&self.app, browser.as_deref(), |page| page.address = url.to_string());
            }
        }
    }
}

fn accepts_focus(app: &AppHandle, browser: &Browser) -> bool {
    app.state::<Mutex<BrowserSession>>()
        .try_lock()
        .is_ok_and(|session| session.can_focus(browser.identifier()))
}

wrap_focus_handler! {
    struct ReadOnly {app: AppHandle}
    impl FocusHandler {
        fn on_got_focus(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser
                && !accepts_focus(&self.app, browser)
                && let Some(host) = browser.host()
            {
                resign_editor(&host);
            }
        }
        fn on_set_focus(&self, browser: Option<&mut Browser>, _source: FocusSource) -> i32 {
            i32::from(!browser.is_some_and(|b| accepts_focus(&self.app, b)))
        }
    }
}

wrap_request_handler! {
    struct InstitutionNavigation {app: AppHandle}
    impl RequestHandler {
        fn resource_request_handler(&self, _browser:Option<&mut Browser>, frame: Option<&mut Frame>,
            _request:Option<&mut Request>, navigation:i32, download:i32, _initiator:Option<&CefString>,
            _disable:Option<&mut i32>) -> Option<ResourceRequestHandler> {
            if navigation!=0 && download==0 && let (Some(browser),Some(f),Some(request))=(_browser,frame.as_deref(),_request)
                && let Some(handler)=task::native::handler(&self.app,browser,f,request) {
                return Some(handler);
            }
            (navigation!=0 && download==0 && frame.is_some_and(|f|f.is_main()!=0))
                .then(|| UpgradeLogin::new(self.app.clone()))
        }
    }
}

wrap_resource_request_handler! {
    struct UpgradeLogin {app: AppHandle}
    impl ResourceRequestHandler {
        // A task-page attachment can be refused by the DownloadHandler
        // without committing a document. Only record the response fact.
        fn on_resource_response(&self, browser:Option<&mut Browser>, _frame:Option<&mut Frame>,
            request:Option<&mut Request>, response:Option<&mut Response>) -> i32 {
            if let (Some(browser), Some(request), Some(response)) = (browser,request,response)
                && let Some(control) = self.app.state::<Mutex<BrowserSession>>().lock().unwrap().pages.iter_mut()
                    .find(|p|p.id==browser.identifier() && !p.closing && p.owner.is_some()).and_then(|p|p.control.as_mut())
            {
                control.pdf_get = (200..300).contains(&response.status())
                    && CefString::from(&request.method()).to_string()=="GET"
                    && CefString::from(&response.mime_type()).to_string().eq_ignore_ascii_case("application/pdf");
            }
            0
        }
        fn on_before_resource_load(&self, browser:Option<&mut Browser>, _frame:Option<&mut Frame>,
            request:Option<&mut Request>, _callback:Option<&mut Callback>) -> ReturnValue {
            let (Some(browser), Some(request)) = (browser, request) else { return ReturnValue::CONTINUE };
            if CefString::from(&request.method()).to_string()=="GET"
                && let Some(task) = self.app.state::<Mutex<BrowserSession>>().lock().unwrap().pages.iter()
                    .find(|p|p.id==browser.identifier() && !p.closing).and_then(|p|p.owner)
                && let Some(url) = self.app.state::<ai4ld_core::access::prepare::Session>().upgrade_cas(
                    task,&CefString::from(&request.url()).to_string())
            {
                request.set_url(Some(&CefString::from(url.as_str())));
            }
            task::limits::before(&self.app,browser,request,_callback,None)
        }

        fn on_resource_redirect(&self, _browser:Option<&mut Browser>, _frame:Option<&mut Frame>,
            request:Option<&mut Request>, response:Option<&mut Response>, _to: Option<&mut CefString>) {
            if let (Some(request), Some(response)) = (request, response) {
                task::limits::redirect(&self.app,request,response);
            }
        }
    }
}

// Not a Tauri webview. No custom protocol factories, preload or command dispatcher.
wrap_client! {
    struct LiteratureClient { app: AppHandle, occupied: bool, origin: Option<NewWindow> }
    impl Client {
        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(if self.occupied {
                task::download::Receiver::new(self.app.clone())
            } else {
                downloads::Receiver::new(self.app.clone())
            })
        }
        fn request_handler(&self)->Option<RequestHandler> { self.occupied.then(||InstitutionNavigation::new(self.app.clone())) }
        fn dialog_handler(&self) -> Option<DialogHandler> {
            self.occupied.then(BackgroundDialogs::new)
        }
        fn focus_handler(&self) -> Option<FocusHandler> { self.occupied.then(|| ReadOnly::new(self.app.clone())) }
        fn load_handler(&self) -> Option<LoadHandler> { Some(PageLoad::new(self.app.clone())) }
        fn display_handler(&self) -> Option<DisplayHandler> { Some(Location::new(self.app.clone())) }
        fn permission_handler(&self) -> Option<PermissionHandler> {
            Some(DenyPermissions::new())
        }
        // The packaged Tauri renderer also exposes a transport in untrusted
        // frames. Discard those messages here, without parsing their payload.
        fn on_process_message_received(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            _source: ProcessId, _message: Option<&mut ProcessMessage>) -> i32 {
            #[cfg(feature = "desktop-test")]
            if let (Some(frame), Some(message)) = (_frame, _message)
                && CefString::from(&message.name()).to_string() == "tauri:ipc" {
                println!("discarded {}", if frame.is_main() != 0 { "main" } else { "frame" });
            }
            1
        }
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(Lifetime::new(self.app.clone(), self.origin.clone()))
        }
    }
}

impl BrowserSession {
    pub fn initialize(app: &AppHandle, path: &Path) -> std::io::Result<()> {
        app.manage(Mutex::new(Self::default()));
        let settings = RequestContextSettings {
            cache_path: path
                .to_str()
                .ok_or_else(|| std::io::Error::other("浏览数据路径不是 UTF-8"))?
                .into(),
            ..Default::default()
        };
        request_context_create_context(Some(&settings), Some(&mut Initialized::new(app.clone())))
            .ok_or_else(|| std::io::Error::other("无法创建文献浏览上下文"))?;
        Ok(())
    }

    pub fn ready(&self) -> bool {
        self.context.is_some()
    }

    fn downloading(&self, id: i32) -> bool {
        self.downloads
            .values()
            .any(|d| d.page == id && d.result.is_none())
    }

    fn select(&mut self, id: i32) -> Option<Browser> {
        let previous = self.selected.replace(id)?;
        self.pages
            .iter()
            .find(|p| p.id == previous && previous != id)
            .map(|p| p.browser.clone())
    }

    pub fn apply(window: &WebviewWindow, action: PageAction) -> Result<(), String> {
        let state = window.state::<Mutex<Self>>();
        let mut session = state.lock().unwrap();
        if !session.ready() || session.ending.is_some() {
            return Err("浏览器尚未就绪或正在结束会话".into());
        }
        let target = match &action {
            PageAction::CancelDownload { id } => {
                let callback = session
                    .downloads
                    .get_mut(id)
                    .filter(|d| d.result.is_none())
                    .and_then(downloads::Download::cancel);
                drop(session);
                downloads::publish(window.app_handle());
                if let Some(cb) = callback {
                    cb.cancel();
                }
                return Ok(());
            }
            PageAction::DismissDownload { id } => {
                if session
                    .downloads
                    .get(id)
                    .is_some_and(|d| d.result.is_some())
                {
                    session.downloads.remove(id);
                }
                drop(session);
                downloads::publish(window.app_handle());
                return Ok(());
            }
            PageAction::Respond {
                request,
                revision,
                action,
            } => {
                drop(session);
                return Self::task(
                    window.app_handle(),
                    TaskCommand::RespondAt(*request, *revision, *action),
                )
                .map(|_| ());
            }
            PageAction::New | PageAction::Select { .. } => None,
            PageAction::Navigate { id, .. } => *id,
            PageAction::Back { id }
            | PageAction::Forward { id }
            | PageAction::Reload { id }
            | PageAction::Close { id } => Some(*id),
        };
        if session
            .pages
            .iter()
            .any(|page| Some(page.id) == target && page.owner.is_some())
        {
            return Err("任务占用中，仅可查看".into());
        }
        let url = match action {
            PageAction::CancelDownload { .. }
            | PageAction::DismissDownload { .. }
            | PageAction::Respond { .. } => unreachable!(),
            PageAction::New => "about:blank".to_string(),
            PageAction::Select { id } => {
                let page = session
                    .pages
                    .iter()
                    .find(|p| p.id == id && !p.closing)
                    .ok_or("页面已关闭")?;
                let browser = page.browser.clone();
                let occupied = page.owner.is_some();
                let previous = session.select(id);
                drop(session);
                if let Some(previous) = previous {
                    show(&previous, false);
                }
                show(&browser, true);
                if occupied {
                    ai4ld_core::review::event(id, "page.selected");
                }
                publish(window.app_handle());
                return Ok(());
            }
            PageAction::Back { id } | PageAction::Forward { id } | PageAction::Reload { id } => {
                let page = session
                    .pages
                    .iter()
                    .find(|p| p.id == id && !p.closing && Some(id) == session.selected)
                    .ok_or("当前页面已切换或关闭")?;
                let browser = page.browser.clone();
                drop(session);
                match action {
                    PageAction::Back { .. } if browser.can_go_back() != 0 => browser.go_back(),
                    PageAction::Forward { .. } if browser.can_go_forward() != 0 => {
                        browser.go_forward()
                    }
                    PageAction::Reload { .. } => browser.reload(),
                    _ => return Err("无法前往该历史记录".into()),
                }
                return Ok(());
            }
            PageAction::Close { id } => {
                if session.downloading(id) {
                    return Err("此页仍在下载，请等待或取消下载".into());
                }
                let page = session
                    .pages
                    .iter_mut()
                    .find(|p| p.id == id && !p.closing)
                    .ok_or("页面已关闭")?;
                let host = page.browser.host().ok_or("页面不可用")?;
                page.closing = true;
                drop(session);
                publish(window.app_handle());
                host.close_browser(1);
                return Ok(());
            }
            PageAction::Navigate { id, address } => {
                if id != session.selected {
                    return Err("当前页面已切换".into());
                }
                let url = tauri::Url::parse(&address).map_err(|e| e.to_string())?;
                if !matches!(url.scheme(), "https" | "http") {
                    return Err("请输入 HTTP 或 HTTPS 网址".into());
                }
                if let Some(id) = id {
                    let page = session
                        .pages
                        .iter_mut()
                        .find(|p| p.id == id && !p.closing)
                        .ok_or("页面已关闭")?;
                    page.error.clear();
                    let browser = page.browser.clone();
                    drop(session);
                    browser
                        .main_frame()
                        .ok_or("页面不可用")?
                        .load_url(Some(&url.as_str().into()));
                    return Ok(());
                }
                url.to_string()
            }
        };
        session.check_retention()?;
        if !session.can_add_page() {
            return Err("页面容量不足，已为弹窗预留空间".into());
        }
        drop(session);
        Self::create_page(window, url, None).map(|_| ())
    }

    fn create_page(
        window: &WebviewWindow,
        url: String,
        owner: Option<TaskId>,
    ) -> Result<i32, String> {
        let state = window.state::<Mutex<Self>>();
        let mut context = state
            .lock()
            .unwrap()
            .context
            .clone()
            .ok_or("浏览器尚未就绪")?;
        let parent = window.ns_view().map_err(|e| e.to_string())?;
        // The Tauri window owns this content view throughout this main-thread call.
        let view = unsafe { parent.cast::<NSView>().as_ref() }.ok_or("窗口不可用")?;
        let info = state.lock().unwrap().child_window(view);
        let browser = browser_host_create_browser_sync(
            Some(&info),
            Some(&mut LiteratureClient::new(
                window.app_handle().clone(),
                owner.is_some(),
                None,
            )),
            Some(&url.as_str().into()),
            Some(&BrowserSettings::default()),
            None,
            Some(&mut context),
        )
        .ok_or("无法创建文献页面")?;
        let id = Self::register(window.app_handle(), &browser, url, owner, owner.is_none());
        publish(window.app_handle());
        #[cfg(feature = "desktop-test")]
        if owner.is_none() {
            crate::fixture::check_context(window, &browser);
        }
        Ok(id)
    }

    fn child_window(&self, view: &NSView) -> WindowInfo {
        let size = view.bounds().size;
        let bounds = Rect {
            x: 0,
            y: if view.isFlipped() {
                self.toolbar_height
            } else {
                0
            },
            width: size.width as i32,
            height: (size.height as i32 - self.toolbar_height).max(1),
        };
        WindowInfo {
            runtime_style: RuntimeStyle::ALLOY,
            ..Default::default()
        }
        .set_as_child(std::ptr::from_ref(view).cast_mut().cast(), &bounds)
    }

    fn register(
        app: &AppHandle,
        browser: &Browser,
        url: String,
        owner: Option<TaskId>,
        select: bool,
    ) -> i32 {
        // CEF owns the native child view while this browser is live.
        if let Some(host) = browser.host()
            && let Some(child) = unsafe { host.window_handle().cast::<NSView>().as_ref() }
        {
            child.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
        }
        let id = browser.identifier();
        let state = app.state::<Mutex<Self>>();
        let mut session = state.lock().unwrap();
        let previous = if select { session.select(id) } else { None };
        session.pages.push(Page {
            owner,
            service: None,
            control: None,
            browser: browser.clone(),
            id,
            address: url,
            title: String::new(),
            error: String::new(),
            back: false,
            forward: false,
            closing: false,
            user_popups: Vec::new(),
            popup_blocked: false,
        });
        drop(session);
        if let Some(previous) = previous {
            show(&previous, false);
        }
        if !select {
            show(browser, false);
        }
        id
    }
}

fn input(browser: &Browser, enabled: bool) -> Result<(), String> {
    let host = browser.host().ok_or("页面不可用")?;
    if !enabled {
        host.set_focus(0);
        resign_editor(&host);
    }
    let message = serde_json::json!({"id":7,"method":"Input.setIgnoreInputEvents","params":{"ignore":!enabled}});
    if host.send_dev_tools_message(Some(message.to_string().as_bytes())) == 0 {
        return Err("浏览器拒绝切换页面输入".into());
    }
    Ok(())
}
