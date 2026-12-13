mod access;
mod browser;
#[cfg(feature = "desktop-test")]
mod fixture;
mod host;

use browser::BrowserSession;
use tauri::{Manager, WebviewWindow};
use tauri_runtime_cef::{Cef, SandboxPolicy};

#[tauri::command]
async fn page(window: WebviewWindow, action: browser::PageAction) -> Result<(), String> {
    let app = window.app_handle().clone();
    app.run_on_main_thread_blocking(move || BrowserSession::apply(&window, action))
        .map_err(|e| e.to_string())?
}

#[tauri_runtime_cef::cef_entry_point]
fn main() {
    if let Err(error) = start() {
        eprintln!("无法启动桌面宿主：{error}");
        std::process::exit(1);
    }
}

fn start() -> std::io::Result<()> {
    let background = std::env::args_os().any(|arg| arg == "--background");
    let Some(owner) = host::claim(background)? else {
        return Ok(());
    };
    let root = owner.root().to_owned();
    let service = owner.service()?;
    let runtime = Cef::default()
        .root_cache_path(&root)
        .sandbox(SandboxPolicy::Required)
        .devtools(tauri_runtime_cef::DevToolsPolicy::Disallowed);
    #[cfg(feature = "desktop-test")]
    let runtime = runtime
        .secret_storage(tauri_runtime_cef::SecretStorage::Mock)
        .command_line_arg(
            "host-resolver-rules",
            Some("MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1"),
        )
        .command_line_arg("disable-background-networking", None::<String>);
    tauri::Builder::default()
        .runtime(runtime)
        .setup(move |app| {
            BrowserSession::initialize(app.handle(), &root.join("Literature"))?;
            let builder =
                tauri::WebviewWindowBuilder::new(app, "browser", tauri::WebviewUrl::default())
                    .title("AI4ld")
                    .visible(!background)
                    .focused(!background)
                    .inner_size(1050., 730.)
                    .min_inner_size(560., 320.)
                    .incognito(true)
                    .devtools(false)
                    .on_navigation(|url| {
                        matches!(url.scheme(), "http" | "https")
                            && url.host_str() == Some("tauri.localhost")
                            && url.port().is_none()
                    })
                    .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny);
            #[cfg(feature = "desktop-test")]
            let builder = builder.on_page_load(|_, payload| {
                if payload.url().host_str() == Some("tauri.localhost")
                    && matches!(payload.event(), tauri::webview::PageLoadEvent::Finished)
                {
                    println!("ui loaded");
                }
            });
            builder.build()?;
            if background {
                host::activation(objc2_app_kit::NSApplicationActivationPolicy::Regular)?;
            }
            host::serve(app.handle(), service);
            #[cfg(feature = "desktop-test")]
            fixture::drive(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            page,
            access::access_catalog,
            access::access_settings,
            browser::sync_pages,
            browser::resize_page,
            browser::session::end_session,
            #[cfg(feature = "desktop-test")]
            fixture::ui_state
        ])
        .build(tauri::generate_context!())
        .unwrap()
        .run(|app, event| match event {
            tauri::RunEvent::Reopen { .. } => {
                if let Err(error) = host::reopen(app) {
                    eprintln!("无法显示窗口：{error}");
                }
            }
            tauri::RunEvent::ExitRequested { api, .. } => {
                if !BrowserSession::can_exit(app) {
                    api.prevent_exit();
                    if let Err(error) = BrowserSession::request_quit(app) {
                        eprintln!("无法退出浏览器：{error}");
                    }
                }
            }
            tauri::RunEvent::WindowEvent {
                event: tauri::WindowEvent::CloseRequested { api, .. },
                label,
                ..
            } => {
                api.prevent_close();
                if let Some(window) = app.get_webview_window(&label) {
                    let _ = window.hide();
                }
            }
            _ => {}
        });
    Ok(())
}
