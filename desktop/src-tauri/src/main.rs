mod access;
mod browser;
mod credentials;
#[cfg(feature = "desktop-test")]
mod fixture;
mod host;

use browser::{BrowserSession, session::End};
use std::{cell::Cell, fs, io, os::unix::fs::MetadataExt, path::Path, rc::Rc};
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
        eprintln!("桌面宿主错误：{error}");
        std::process::exit(1);
    }
}

fn start() -> std::io::Result<()> {
    if std::env::args_os().nth(1).as_deref() == Some(ai4ld_core::run::SERVICE_MODE.as_ref()) {
        #[cfg(feature = "desktop-test")]
        return ai4ld_core::provider::serve_gokb_sample();
        #[cfg(not(feature = "desktop-test"))]
        return ai4ld_core::run::serve();
    }
    #[cfg(feature = "desktop-test")]
    fixture::editing::isolate();
    let background = std::env::args_os().any(|arg| arg == "--background");
    let Some(owner) = host::claim(background)? else {
        return Ok(());
    };
    let root = owner.root().to_owned();
    let profile = root.join("Literature");
    fs::create_dir_all(&profile)?;
    let opened = fs::File::open(&profile)?;
    let service = owner.service()?;
    let reset = Rc::new(Cell::new(false));
    let on_exit = reset.clone();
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
            let handle = app.handle().clone();
            app.manage(ai4ld_core::access::prepare::Session::with_authenticator(
                move |action| credentials::dispatch(&handle, action),
            ));
            BrowserSession::initialize(app.handle(), &profile)?;
            let builder =
                tauri::WebviewWindowBuilder::new(app, "browser", tauri::WebviewUrl::default())
                    .title(
                        if cfg!(all(
                            feature = "platform-review",
                            not(feature = "desktop-test")
                        )) {
                            "AI4ld · 平台验收"
                        } else {
                            "AI4ld"
                        },
                    )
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
            credentials::xmu_credentials,
            access::access_catalog,
            access::access_settings,
            access::access_service,
            access::access_batches,
            access::access_batch,
            access::access_resolve,
            access::access_discover,
            access::cancel_discovery,
            browser::sync_pages,
            browser::resize_page,
            browser::session::end_session,
            #[cfg(feature = "desktop-test")]
            fixture::ui_state
        ])
        .build(tauri::generate_context!())
        .unwrap()
        .run(move |app, event| match event {
            tauri::RunEvent::Reopen { .. } => {
                if let Err(error) = host::reopen(app) {
                    eprintln!("无法显示窗口：{error}");
                }
            }
            tauri::RunEvent::ExitRequested { api, .. } => {
                if let Some(action) = BrowserSession::exit_action(app) {
                    on_exit.set(action == End::Reset);
                } else {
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
    // The CEF runtime returns from run() only after cef::shutdown(). Keep
    // DesktopHost's endpoint and root cache locks through profile removal.
    if reset.get()
        && let Err(error) = remove_profile(&owner.root().join("Literature"), opened)
    {
        #[cfg(not(feature = "desktop-test"))]
        {
            use objc2_foundation::ns_string;
            let alert = objc2_app_kit::NSAlert::new(objc2::MainThreadMarker::new().unwrap());
            alert.setMessageText(ns_string!("文献浏览数据未能完整重置"));
            alert.setInformativeText(ns_string!("浏览器已经退出，网站数据可能仍然保留。"));
            alert.runModal();
        }
        return Err(io::Error::other(format!(
            "文献浏览数据未能完整重置：{error}"
        )));
    }
    Ok(())
}

fn remove_profile(path: &Path, opened: fs::File) -> io::Result<()> {
    let original = opened.metadata()?;
    let current = path.symlink_metadata()?;
    if !current.is_dir() || (original.dev(), original.ino()) != (current.dev(), current.ino()) {
        return Err(io::Error::other("文献浏览数据目录已更换"));
    }
    fs::remove_dir_all(path)
}
