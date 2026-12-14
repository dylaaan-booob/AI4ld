use crate::BrowserSession;
use ai4ld_core::browser::{
    BrowserClient, BrowserCommand, BrowserReply, DesktopHost, DesktopService,
};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use std::{io, sync::Mutex};
use tauri::{AppHandle, Manager, async_runtime};

pub fn claim(background: bool) -> io::Result<Option<DesktopHost>> {
    let host = match DesktopHost::claim() {
        Ok(host) => host,
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
            if !background {
                async_runtime::block_on(async { BrowserClient::connect().await?.reopen().await })?;
            }
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    if background {
        // Winit requests activation before Tauri setup. Block it before the
        // event loop starts, even when the initial window is invisible.
        tauri_runtime_cef::prepare_macos_application();
        activation(NSApplicationActivationPolicy::Prohibited)?;
    }
    Ok(Some(host))
}

pub fn activation(policy: NSApplicationActivationPolicy) -> io::Result<()> {
    if NSApplication::sharedApplication(MainThreadMarker::new().unwrap())
        .setActivationPolicy(policy)
    {
        Ok(())
    } else {
        Err(io::Error::other("无法设置应用激活策略"))
    }
}

pub fn reopen(app: &AppHandle) -> Result<(), String> {
    let window = app.get_webview_window("browser").ok_or("未找到浏览窗口")?;
    window.unminimize().map_err(|e| e.to_string())?;
    window.show().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())
}

pub fn serve(app: &AppHandle, service: DesktopService) {
    let client = service.client();
    let check = app.clone();
    let handler = app.clone();
    async_runtime::spawn(service.run(
        move || {
            let app = check.clone();
            async move {
                let (tx, mut rx) = async_runtime::channel(1);
                let handle = app.clone();
                if app
                    .run_on_main_thread(move || {
                        let ready = handle
                            .state::<Mutex<BrowserSession>>()
                            .lock()
                            .unwrap()
                            .ready();
                        let _ = tx.try_send(ready);
                    })
                    .is_err()
                {
                    return false;
                }
                rx.recv().await.unwrap_or(false)
            }
        },
        move |command| {
            let app = handler.clone();
            let client = client.clone();
            async move {
                match command {
                    BrowserCommand::CredentialStatus => {
                        Ok(BrowserReply::CredentialStatus(crate::credentials::status()))
                    }
                    BrowserCommand::Batch(command) => {
                        let session = app.state::<ai4ld_core::access::prepare::Session>();
                        let submit = matches!(
                            command,
                            ai4ld_core::access::prepare::batch::Command::Submit { .. }
                                | ai4ld_core::access::prepare::batch::Command::Retry { .. }
                        );
                        let result = session.batch(client, command).await;
                        if submit
                            && result.is_ok()
                            && let Some(window) = app.get_webview_window("browser")
                        {
                            let _ = window.eval("window.dispatchEvent(new Event('preparation'))");
                        }
                        Ok(BrowserReply::Batch(Box::new(result)))
                    }
                    BrowserCommand::Prepare(request) => {
                        let session = app.state::<ai4ld_core::access::prepare::Session>();
                        let result = session.handle(client, request).await;
                        if result.is_ok()
                            && matches!(
                                request.action,
                                ai4ld_core::access::prepare::Action::Prepare
                            )
                            && let Some(window) = app.get_webview_window("browser")
                        {
                            let _ = window.eval("window.dispatchEvent(new Event('preparation'))");
                        }
                        Ok(BrowserReply::Prepared(Box::new(result)))
                    }
                    BrowserCommand::ChangeAccess(change) => {
                        let handle = app.clone();
                        app.run_on_main_thread_blocking(move || {
                            BrowserSession::change_access(&handle, change)
                        })
                        .map_err(|e| e.to_string())
                        .map(|result| BrowserReply::AccessChanged(Box::new(result)))
                    }
                    BrowserCommand::Task(command) => {
                        let handle = app.clone();
                        app.run_on_main_thread_blocking(move || {
                            BrowserSession::task(&handle, command)
                        })
                        .map_err(|e| e.to_string())?
                        .map(BrowserReply::Task)
                    }
                    BrowserCommand::Transfer(action) => {
                        let handle = app.clone();
                        app.run_on_main_thread_blocking(move || {
                            BrowserSession::transfer(&handle, action)
                        })
                        .map_err(|e| e.to_string())?
                        .map(BrowserReply::Transfer)
                    }
                    BrowserCommand::Get(action) => {
                        let handle = app.clone();
                        app.run_on_main_thread_blocking(move || {
                            BrowserSession::get(&handle, action)
                        })
                        .map_err(|e| e.to_string())?
                        .map(BrowserReply::Get)
                    }
                    BrowserCommand::Reopen => {
                        let handle = app.clone();
                        app.run_on_main_thread_blocking(move || reopen(&handle))
                            .map_err(|e| e.to_string())??;
                        Ok(BrowserReply::Reopened)
                    }
                }
            }
        },
    ));
}
