use cef::*;
use objc2_app_kit::{NSAutoresizingMaskOptions, NSView};
use std::{path::Path, sync::Mutex};
use tauri::{AppHandle, Manager, WebviewWindow};

#[derive(Default)]
pub struct BrowserSession {
    context: Option<RequestContext>,
    page: Option<Browser>,
    closing: bool,
    exiting: bool,
}

wrap_request_context_handler! {
    struct Initialized { app: AppHandle }
    impl RequestContextHandler {
        fn on_request_context_initialized(&self, context: Option<&mut RequestContext>) {
            let state = self.app.state::<Mutex<BrowserSession>>();
            let mut session = state.lock().unwrap();
            if !session.exiting {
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

wrap_life_span_handler! {
    struct Lifetime { app: AppHandle }
    impl LifeSpanHandler {
        fn on_before_popup(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
            _popup_id: i32, _target_url: Option<&CefString>, _name: Option<&CefString>,
            _disposition: WindowOpenDisposition, _gesture: i32, _features: Option<&PopupFeatures>,
            _info: Option<&mut WindowInfo>, _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>, _extra: Option<&mut Option<DictionaryValue>>,
            _no_js_access: Option<&mut i32>) -> i32 {
            1
        }

        fn do_close(&self, browser: Option<&mut Browser>) -> i32 {
            if let Some(browser) = browser {
                post_task(ThreadId::UI, Some(&mut RemoveChild::new(browser.clone())));
            }
            1
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            let Some(browser) = browser else { return };
            let state = self.app.state::<Mutex<BrowserSession>>();
            let mut session = state.lock().unwrap();
            if session.page.as_ref().is_none_or(|page| page.identifier() != browser.identifier()) {
                return;
            }
            session.page = None;
            session.closing = false;
            let exiting = session.exiting;
            drop(session);
            #[cfg(feature = "desktop-test")]
            println!("closed {}", browser.identifier());
            if exiting {
                self.app.exit(0);
            } else if let Some(window) = self.app.get_webview_window("browser") {
                let _ = window.eval("window.dispatchEvent(new Event('closed'))");
            }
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

fn notify(app: &AppHandle, browser: Option<&Browser>, event: &str, value: &str) {
    let state = app.state::<Mutex<BrowserSession>>();
    let session = state.lock().unwrap();
    if session.closing
        || !session
            .page
            .as_ref()
            .zip(browser)
            .is_some_and(|(page, current)| page.identifier() == current.identifier())
    {
        return;
    }
    drop(session);
    if let Some(window) = app.get_webview_window("browser") {
        let detail = serde_json::to_string(value).unwrap();
        let _ = window.eval(format!(
            "window.dispatchEvent(new CustomEvent('{event}', {{ detail: {detail} }}))"
        ));
    }
}

wrap_load_handler! {
    struct PageLoad { app: AppHandle }
    impl LoadHandler {
        fn on_load_error(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>,
            code: Errorcode, text: Option<&CefString>, _url: Option<&CefString>) {
            if code != Errorcode::ABORTED && frame.is_some_and(|f| f.is_main() != 0) {
                let reason = text.map(ToString::to_string)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("{code:?}"));
                notify(&self.app, browser.as_deref(), "load-error", &reason);
            }
        }
    }
}

wrap_display_handler! {
    struct Location { app: AppHandle }
    impl DisplayHandler {
        fn on_address_change(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, url: Option<&CefString>) {
            if let Some(url) = url && frame.is_some_and(|f|f.is_main() != 0) {
                notify(&self.app, browser.as_deref(), "address", &url.to_string());
            }
        }
    }
}

// Not a Tauri webview. No custom protocol factories, preload or command dispatcher.
wrap_client! {
    struct LiteratureClient { app: AppHandle }
    impl Client {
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
            Some(Lifetime::new(self.app.clone()))
        }
    }
}

impl BrowserSession {
    pub fn ready(&self) -> bool {
        self.context.is_some() && !self.exiting
    }

    pub fn initialize(app: &AppHandle, path: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(path)?;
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

    pub fn close(app: &AppHandle, exit: bool) -> bool {
        let state = app.state::<Mutex<Self>>();
        let mut session = state.lock().unwrap();
        session.exiting |= exit;
        if session.closing {
            return true;
        }
        let Some(browser) = session.page.clone() else {
            if exit {
                session.context = None;
            }
            return false;
        };
        session.closing = true;
        drop(session);
        if let Some(host) = browser.host() {
            host.close_browser(1);
        }
        true
    }

    pub fn navigate(window: &WebviewWindow, address: &str) -> Result<(), String> {
        let url = tauri::Url::parse(address).map_err(|e| e.to_string())?;
        if !matches!(url.scheme(), "https" | "http") {
            return Err("请输入 HTTP 或 HTTPS 网址".into());
        }
        let state = window.state::<Mutex<Self>>();
        let session = state.lock().unwrap();
        if session.closing || session.exiting {
            return Err("正在关闭页面".into());
        }
        let mut context = session.context.clone().ok_or("浏览器尚未就绪")?;
        let page = session.page.clone();
        drop(session);
        if let Some(browser) = page {
            browser
                .main_frame()
                .ok_or("页面不可用")?
                .load_url(Some(&url.as_str().into()));
            return Ok(());
        }
        let parent = window.ns_view().map_err(|e| e.to_string())?;
        // The Tauri window owns this content view throughout this main-thread call.
        let view = unsafe { parent.cast::<NSView>().as_ref() }.ok_or("窗口不可用")?;
        let size = view.bounds().size;
        let bounds = Rect {
            x: 0,
            y: if view.isFlipped() { 56 } else { 0 },
            width: size.width as i32,
            height: size.height as i32 - 56,
        };
        let info = WindowInfo {
            runtime_style: RuntimeStyle::ALLOY,
            ..Default::default()
        }
        .set_as_child(parent.cast(), &bounds);
        let browser = browser_host_create_browser_sync(
            Some(&info),
            Some(&mut LiteratureClient::new(window.app_handle().clone())),
            Some(&url.as_str().into()),
            Some(&BrowserSettings::default()),
            None,
            Some(&mut context),
        )
        .ok_or("无法创建文献页面")?;
        // CEF owns the native child view while this browser is live.
        if let Some(host) = browser.host()
            && let Some(child) = unsafe { host.window_handle().cast::<NSView>().as_ref() }
        {
            child.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
        }
        #[cfg(feature = "desktop-test")]
        crate::fixture::check_context(window, &browser);
        state.lock().unwrap().page = Some(browser);
        Ok(())
    }
}
