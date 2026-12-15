pub mod editing;
// Only the isolated desktop acceptance build reads these steps.
use std::io::BufRead;
use tauri::{AppHandle, Manager};

// Both ends run on the CEF UI thread. The script releases these native
// closes only after observing the actual event needed by the sample.
thread_local! {
    static DEFERRED: std::cell::RefCell<Vec<cef::Browser>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn defer_close(browser: cef::Browser) {
    DEFERRED.with_borrow_mut(|browsers| browsers.push(browser));
}

fn release_closes() {
    use cef::{ImplBrowser, ImplBrowserHost};
    for browser in DEFERRED.with(|browsers| browsers.take()) {
        if let Some(host) = browser.host() {
            host.close_browser(1);
        }
    }
}

#[tauri::command]
pub fn ui_state(view: serde_json::Value) {
    println!("view {view}");
}

pub fn drive(app: &AppHandle) {
    let Ok(url) = std::env::var("AI4LD_TEST_URL") else {
        return;
    };
    let window = app.get_webview_window("browser").unwrap();
    std::thread::spawn(move || {
        for step in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Some(command) = step.strip_prefix("edit ") {
                let command = command.to_owned();
                window
                    .run_on_main_thread(move || editing::send(&command))
                    .unwrap();
                continue;
            }
            if let Some(id) = step.strip_prefix("swap ") {
                let id = id.parse().unwrap();
                window
                    .run_on_main_thread(move || {
                        use cef::ImplBrowser;
                        cef::browser_host_get_browser_by_identifier(id)
                            .unwrap()
                            .reload();
                    })
                    .unwrap();
                continue;
            }
            if let Some(id) = step.strip_prefix("height ") {
                let id = id.parse().unwrap();
                window
                    .run_on_main_thread(move || {
                        use cef::{ImplBrowser, ImplBrowserHost};
                        use objc2_app_kit::NSView;
                        let browser = cef::browser_host_get_browser_by_identifier(id).unwrap();
                        let host = browser.host().unwrap();
                        // The live CEF browser owns this NSView on the main thread.
                        let view =
                            unsafe { host.window_handle().cast::<NSView>().as_ref() }.unwrap();
                        println!("height {id} {}", view.frame().size.height);
                    })
                    .unwrap();
                continue;
            }
            if let Some(id) = step.strip_prefix("block_downloads ") {
                let id = id.parse().unwrap();
                window
                    .run_on_main_thread(move || {
                        use cef::*;
                        let page = browser_host_get_browser_by_identifier(id).unwrap();
                        let site = CefString::from(&page.main_frame().unwrap().url());
                        let context = page.host().unwrap().request_context().unwrap();
                        let setting = ContentSettingTypes::AUTOMATIC_DOWNLOADS;
                        context.set_content_setting(
                            Some(&site),
                            Some(&site),
                            setting,
                            ContentSettingValues::BLOCK,
                        );
                        assert_eq!(
                            context.content_setting(Some(&site), Some(&site), setting),
                            ContentSettingValues::BLOCK
                        );
                        println!("blocked {id}");
                    })
                    .unwrap();
                continue;
            }
            if let Some(id) = step.strip_prefix("article ") {
                let id = id.parse().unwrap();
                window
                    .run_on_main_thread(move || {
                        use cef::{ImplBrowser, ImplBrowserHost, MouseButtonType, MouseEvent};
                        let page = cef::browser_host_get_browser_by_identifier(id).unwrap();
                        let point = MouseEvent {
                            x: 60,
                            y: 50,
                            ..Default::default()
                        };
                        for up in [0, 1] {
                            page.host().unwrap().send_mouse_click_event(
                                Some(&point),
                                MouseButtonType::LEFT,
                                up,
                                1,
                            );
                        }
                    })
                    .unwrap();
                continue;
            }
            let js = match step.as_str() {
                "release_closes" => {
                    window.run_on_main_thread(release_closes).unwrap();
                    continue;
                }
                "native_quit" => {
                    window.run_on_main_thread(|| {
                        objc2_app_kit::NSApplication::sharedApplication(
                            objc2::MainThreadMarker::new().unwrap()
                        ).terminate(None);
                    }).unwrap();
                    continue;
                }
                "narrow" | "restore" => {
                    let (width, height) = if step == "narrow" { (560., 320.) } else { (1050., 730.) };
                    window.set_size(tauri::LogicalSize::new(width, height)).unwrap();
                    continue;
                }
                "reload_ui" => "location.reload()".into(),
                "quit" => "document.querySelector('#exit').click()".into(),
                "hide" => {
                    window.close().unwrap();
                    continue;
                }
                "open" | "redirect" | "details" | "inline" => {
                    let address = if step == "open" { url.clone() } else { url.replace("/paper", &format!("/{step}")) };
                    format!("document.querySelector('input').value={};document.querySelector('form').requestSubmit()", serde_json::to_string(&address).unwrap())
                },
                "fail" => "document.querySelector('input').value='http://127.0.0.1:1/blocked';document.querySelector('form').requestSubmit()".into(),
                "exit" | "exit_on_failure" => format!(r#"
                    if ({} || document.querySelector('output').value.includes('ERR_UNSAFE_PORT')) {{
                      window.addEventListener('session', () => document.querySelector('#confirm').click(), {{ once:true }});
                      document.querySelector('#exit').click();
                    }}"#, step == "exit"),
                "view" => r#"window.__TAURI_INTERNALS__.invoke('ui_state', {view: {
                    width: innerWidth,
                    access: document.querySelector('#access-panel:not([hidden])')?.innerText ?? "",
                    mappingChoice: document.querySelector('#mapping-service')?.value,
                    setting: document.querySelector('#access')?.textContent,
                    buttonsVisible: ["keep", "confirm"].every(id => {
                        const button = document.getElementById(id);
                        const r = button.getBoundingClientRect();
                        return document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2) === button;
                    }),
                    available: innerHeight - Math.ceil(document.body.getBoundingClientRect().height),
                    address: document.querySelector('input').value,
                    cancellation: window.cancelSteps,
                    downloads: [...document.querySelectorAll('#downloads > div')].map(r=>r.innerText),
                    requests: [...document.querySelectorAll('#requests > div')].map(r=>r.textContent),
                    prompt: document.querySelector('#session:not([hidden])')?.innerText ?? "",
                    reason: document.querySelector('output').value,
                    focused: document.activeElement?.matches('.selected .title'),
                    back: document.querySelector('#back')?.matches(':enabled'),
                    forward: document.querySelector('#forward')?.matches(':enabled'),
                    reload: document.querySelector('#reload')?.matches(':enabled'),
                    closing: [...document.querySelectorAll('.tab .title:disabled')].map(t => t.textContent),
                    tabs: [...document.querySelectorAll('.tab .title')].map(t => t.textContent),
                    selected: document.querySelector('.selected .title')?.textContent,
                }})"#.into(),
                "expand-evidence" => "document.querySelector('#discovery-result details summary')?.click()".into(),
                "choose-mixed" => r#"{
                    const choices=[...document.querySelectorAll('.choose-service')];
                    for(const tail of ["INCITES 数据库","NATURE","/direct"]) choices.find(b=>b.title.endsWith(tail))?.click();
                }"#.into(),
                "choose-batch" => r#"{
                    const choices=[...document.querySelectorAll('.choose-service')];
                    for(const tail of ["/journal/0","/journal/1"]) choices.find(b=>b.title.endsWith(tail)).click();
                }"#.into(),
                "sample-previous" => "document.querySelector('#xmu-user').value='sample-user';document.querySelector('#xmu-password').value='prior-pass'".into(),
                "sample-account" => "document.querySelector('#xmu-user').value='sample-user';document.querySelector('#xmu-password').value='sample-pass'".into(),
                "edit-credentials" | "save-credentials" | "delete-credentials" |
                "prepare-batch" | "cancel-batch" | "retry-batch" |
                "access" | "choose-school" | "save-school" | "new-service" | "save-service" |
                "discover" | "new-mapping" | "save-mapping" | "resolve-paper" |
                "cancel-prepare" | "open-service" | "prepare-service" | "edit-service" | "remove-service" | "delete-service" | "refresh-access" =>
                    format!("document.querySelector('#{step},.{step}')?.click()"),
                "choose-paper-service" => r#"{
                    const box = document.querySelector('#paper-services select');
                    box.selectedIndex = 2;
                    box.dispatchEvent(new Event('change'));
                }"#.into(),
                "prepare-paper-service" => "document.querySelector('#paper-services .prepare-service')?.click()".into(),
                "choose-existing" => "{const box = document.getElementById('mapping-service'); box.value=box.querySelector('option[value]:not([value=\"\"])').value; box.dispatchEvent(new Event('change'));}".into(),
                "find-school" | "find-product" | "find-wos" | "enter-journal" | "enter-paper" | "shared-paper" => {
                    let (id, query) = match step.as_str() {
                        "find-school" => ("school-search", "Xiamen University"),
                        "find-wos" => ("product-search", "Web of Science"),
                        "find-product" => ("product-search", "VIP-CSTJ"),
                        "enter-journal" => ("mapping-issn", "0028-0836"),
                        "shared-paper" => ("lookup-paper", "10.1234/shared"),
                        _ => ("lookup-paper", "10.1234/example"),
                    };
                    format!("{{const input = document.getElementById('{id}');input.value='{query}';input.dispatchEvent(new Event('input'));}}")
                }
                "cancel_download" => r#"{
                    const button = document.querySelector('#downloads .cancel');
                    const row = button.parentElement;
                    window.cancelSteps = [];
                    const watch = new MutationObserver(() => {
                        window.cancelSteps.push(row.innerText);
                        if (!row.querySelector('.cancel')) watch.disconnect();
                    });
                    watch.observe(row, {childList:true, subtree:true});
                    button.click();
                }"#.into(),
                "dismiss_download" => "document.querySelector('#downloads .dismiss')?.click()".into(),
                "cancel_request" => "document.querySelector('.cancel-request')?.click()".into(),
                "review" => "document.querySelector('.review')?.click()".into(),
                "present" => "document.querySelector('.present')?.click()".into(),
                "focus" => "document.querySelector('.selected .title')?.focus()".into(),
                "first" => "document.querySelector('.tab .title')?.click()".into(),
                "second" => "document.querySelectorAll('.tab .title')[1]?.click()".into(),
                "clear" | "reset" | "keep" | "confirm" | "new" | "back" | "forward" | "reload" => format!("document.querySelector('#{step}')?.click()"),
                "close_second" => "document.querySelectorAll('.tab .close')[1]?.click()".into(),
                "close" => "document.querySelector('.selected .close')?.click()".into(),
                _ => panic!("unknown step"),
            };
            window.eval(js).unwrap();
        }
    });
}

pub fn check_context(window: &tauri::WebviewWindow, browser: &cef::Browser) {
    use cef::{ImplBrowser, ImplBrowserHost, ImplRequestContext};
    use tauri_runtime_cef::WebviewCefExt;
    let id = browser.identifier();
    let mut business = browser.host().unwrap().request_context().unwrap();
    window
        .with_cef_webview(move |ui| {
            let trusted = ui.browser().host().unwrap().request_context().unwrap();
            if trusted.is_sharing_with(Some(&mut business)) == 0
                && cef::CefString::from(&trusted.cache_path())
                    .to_string()
                    .is_empty()
                && cef::CefString::from(&business.cache_path())
                    .to_string()
                    .ends_with("/Chromium/Literature")
            {
                println!("isolated contexts {id}");
            }
        })
        .unwrap();
}

mod popup {
    use cef::*;

    wrap_task! {
        struct DismissChooser { callback: FileDialogCallback }
        impl Task {
            fn execute(&self) {
                self.callback.cancel();
                println!("chooser dismissed");
            }
        }
    }

    pub fn hold_chooser(callback: &FileDialogCallback) {
        println!("chooser pending");
        post_delayed_task(
            ThreadId::UI,
            Some(&mut DismissChooser::new(callback.clone())),
            1500,
        );
    }
}
pub use popup::hold_chooser;

pub fn loopback_entry(mut url: tauri::Url) -> tauri::Url {
    if let Some(mapped) = pdf_fixture(&url) {
        return mapped;
    }
    if url.as_str() == "https://doi.org/10.1234/recovery"
        && let Ok(port) = std::env::var("AI4LD_TEST_ARTICLE_PORT")
        && let Ok(port) = port.parse::<u16>()
    {
        return tauri::Url::parse(&format!("http://127.0.0.1:{port}/article")).unwrap();
    }
    if url.host_str() == Some("entry.test") && url.scheme() == "http" && url.port().is_some() {
        url.set_host(Some("127.0.0.1")).unwrap();
    }
    url
}

// Only the desktop-test package has this route. Keep publication identities
// in Core and map the actual CEF request at the transport boundary.
pub fn pdf_fixture(url: &tauri::Url) -> Option<tauri::Url> {
    let port = std::env::var("AI4LD_TEST_PDF_PORT")
        .ok()?
        .parse::<u16>()
        .ok()?;
    let mut mapped = tauri::Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    mapped.set_path(&format!(
        "/{}/{}{}",
        url.scheme(),
        url.host_str()?,
        url.path()
    ));
    mapped.set_query(url.query());
    Some(mapped)
}

// Supply the original article address to the selector and the caller. The
// document, control and network requests remain on the isolated server.
pub fn article_sample(address: &str) -> Option<String> {
    std::env::var_os("AI4LD_TEST_ARTICLE_HOSTS")?;
    let port = std::env::var("AI4LD_TEST_PDF_PORT")
        .ok()?
        .parse::<u16>()
        .ok()?;
    let tail = address.strip_prefix(&format!("http://127.0.0.1:{port}/https/"))?;
    Some(format!("https://{tail}"))
}
