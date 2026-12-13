// Only the isolated desktop acceptance build reads these steps.
use std::io::BufRead;
use tauri::{AppHandle, Manager};

pub fn drive(app: &AppHandle) {
    let Ok(url) = std::env::var("AI4LD_TEST_URL") else {
        return;
    };
    let window = app.get_webview_window("browser").unwrap();
    std::thread::spawn(move || {
        for step in std::io::stdin().lock().lines().map_while(Result::ok) {
            let js = match step.as_str() {
                "hide" => {
                    window.close().unwrap();
                    continue;
                }
                "open" => format!("document.querySelector('input').value={};document.querySelector('form').requestSubmit()", serde_json::to_string(&url).unwrap()),
                "fail" => "document.querySelector('input').value='http://127.0.0.1:1/blocked';document.querySelector('form').requestSubmit()".into(),
                "exit_on_failure" => "if(document.querySelector('output').value.includes('ERR_UNSAFE_PORT'))document.querySelector('#exit').click()".into(),
                "close" => "document.querySelector('#close').click()".into(),
                "exit" => "document.querySelector('#exit').click()".into(),
                _ => panic!("unknown step"),
            };
            window.eval(js).unwrap();
        }
    });
}

pub fn check_context(window: &tauri::WebviewWindow, browser: &cef::Browser) {
    use cef::{ImplBrowser, ImplBrowserHost, ImplRequestContext};
    use tauri_runtime_cef::WebviewCefExt;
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
                println!("isolated contexts");
            }
        })
        .unwrap();
}
