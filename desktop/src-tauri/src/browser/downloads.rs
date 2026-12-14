use super::*;
use std::{fs, io, path::PathBuf};
use tempfile::TempDir;

#[derive(serde::Serialize)]
pub(super) struct Download {
    id: u32,
    pub(super) page: i32,
    received: i64,
    total: i64,
    pub(super) result: Option<String>,
    #[serde(skip)]
    dir: Option<TempDir>,
    cancelling: bool,
    #[serde(skip)]
    callback: Option<DownloadItemCallback>,
    pub(super) name: String,
}

impl Download {
    fn start(app: &AppHandle) -> io::Result<TempDir> {
        #[cfg(all(feature = "platform-review", not(feature = "desktop-test")))]
        let folder = app
            .path()
            .home_dir()
            .map_err(io::Error::other)?
            .join(".ai4ld-review/Downloads");
        #[cfg(any(not(feature = "platform-review"), feature = "desktop-test"))]
        let folder = app.path().download_dir().map_err(io::Error::other)?;
        fs::create_dir_all(&folder)?;
        tempfile::Builder::new()
            .prefix(".ai4ld-")
            .tempdir_in(folder)
    }

    fn new(page: i32, id: u32, name: &str) -> Self {
        let name = Path::new(name)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("download")
            .to_owned();
        Self {
            page,
            id,
            callback: None,
            cancelling: false,
            dir: None,
            name,
            received: 0,
            total: 0,
            result: None,
        }
    }

    pub(super) fn cancel(&mut self) -> Option<DownloadItemCallback> {
        self.cancelling = true;
        self.callback.take()
    }

    fn save(&self, dir: &TempDir, item: &DownloadItem) -> io::Result<PathBuf> {
        let file = dir.path().join("file");
        if file != Path::new(&CefString::from(&item.full_path()).to_string())
            || !file.symlink_metadata()?.is_file()
        {
            return Err(io::Error::other("无法核对下载文件"));
        }
        // Link inside the same volume. No check-then-overwrite window, even
        // when another browser (or Finder) chooses the same name mid-transfer.
        let target = dir.path().parent().unwrap().join(&self.name);
        let mut path = target.clone();
        let stem = target.file_stem().unwrap().to_string_lossy();
        let suffix = &self.name[stem.len()..];
        let mut count = 0;
        loop {
            match fs::hard_link(&file, &path) {
                Ok(()) => return Ok(path),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    count += 1;
                    path = target.with_file_name(format!("{stem} ({count}){suffix}"));
                }
                Err(e) => return Err(e),
            }
        }
    }
}

fn interrupted(reason: DownloadInterruptReason) -> String {
    use DownloadInterruptReason as Reason;
    let message = match reason {
        Reason::SERVER_CONTENT_LENGTH_MISMATCH | Reason::FILE_TOO_SHORT => "文件未完整接收",
        Reason::FILE_NO_SPACE => "磁盘空间不足",
        Reason::FILE_ACCESS_DENIED | Reason::FILE_FAILED => "无法写入文件",
        Reason::FILE_VIRUS_INFECTED | Reason::FILE_BLOCKED | Reason::FILE_SECURITY_CHECK_FAILED => {
            "浏览器已拦截文件"
        }
        Reason::NETWORK_TIMEOUT => "网络请求超时",
        Reason::NETWORK_FAILED | Reason::NETWORK_DISCONNECTED => "网络连接失败",
        Reason::SERVER_FORBIDDEN | Reason::SERVER_UNAUTHORIZED => "服务器拒绝访问",
        Reason::SERVER_UNREACHABLE | Reason::NETWORK_SERVER_DOWN => "无法连接服务器",
        Reason::SERVER_CERT_PROBLEM => "服务器证书异常",
        _ => return format!("下载中断 · 浏览器错误 {}", reason.get_raw()),
    };
    format!("下载中断 · {message}")
}

pub(super) fn publish(app: &AppHandle) {
    let state = app.state::<Mutex<BrowserSession>>();
    let session = state.lock().unwrap();
    let detail = serde_json::json!(session.downloads.values().collect::<Vec<_>>());
    drop(session);
    if let Some(window) = app.get_webview_window("browser") {
        let _ = window.eval(format!(
            "window.dispatchEvent(new CustomEvent('downloads', {{ detail: {detail} }}))"
        ));
    }
}

wrap_download_handler! {
    pub(super) struct Receiver { app: AppHandle }
    impl DownloadHandler {
        fn can_download(&self, browser: Option<&mut Browser>, _url: Option<&CefString>,
            _method: Option<&CefString>) -> i32 {
            let Some(browser) = browser else { return 0 };
            let Some(context) = browser.host().and_then(|h| h.request_context()) else { return 0 };
            let Some(frame) = browser.main_frame() else { return 0 };
            let site = CefString::from(&frame.url());
            let policy = context.content_setting(Some(&site), Some(&site), ContentSettingTypes::AUTOMATIC_DOWNLOADS);
            if policy == ContentSettingValues::BLOCK {
                update(&self.app, Some(browser), |p| p.error = "此网站的自动下载权限已关闭".into());
                return 0;
            }
            1
        }

        fn on_before_download(&self, browser: Option<&mut Browser>, item: Option<&mut DownloadItem>,
            name: Option<&CefString>, callback: Option<&mut BeforeDownloadCallback>) -> i32 {
            let (Some(browser), Some(item), Some(callback)) = (browser, item, callback) else { return 0 };
            let state = self.app.state::<Mutex<BrowserSession>>();
            let mut session = state.lock().unwrap();
            if item.is_valid() == 0 || session.ending.is_some() || !session.pages.iter().any(|p| p.id == browser.identifier() && !p.closing && p.control.is_none()) {
                return 0;
            }
            let mut download = Download::new(browser.identifier(), item.id(), &name.map(ToString::to_string).unwrap_or_default());
            let path = match Download::start(&self.app) {
                Ok(dir) => {
                    let path = dir.path().join("file");
                    download.dir = Some(dir);
                    path.to_str().map(CefString::from)
                }
                Err(e) => {
                    download.result = Some(format!("无法创建下载目录 · {e}"));
                    None
                }
            };
            session.downloads.insert(item.id(), download);
            drop(session);
            publish(&self.app);
            if let Some(path) = path {
                callback.cont(Some(&path), 0);
            }
            1
        }

        fn on_download_updated(&self, browser: Option<&mut Browser>, item: Option<&mut DownloadItem>,
            callback: Option<&mut DownloadItemCallback>) {
            let Some(item) = item.filter(|i| i.is_valid()!=0) else { return };
            let state = self.app.state::<Mutex<BrowserSession>>();
            let mut session = state.lock().unwrap();
            let Some(download) = session.downloads.get_mut(&item.id()) else { return };
            if download.result.is_some() { return; }
            download.received = item.received_bytes();
            download.total = item.total_bytes();
            if item.is_in_progress()!=0 {
                download.callback = callback.as_deref().cloned();
            } else {
                download.callback = None;
                let Some(dir) = download.dir.take() else { return };
                download.result = Some(if item.is_complete()!=0 {
                    match download.save(&dir, item) {
                        Ok(path) => format!("已保存 · {}",path.display()),
                        Err(e) => format!("保存失败 · {e}"),
                    }
                } else if item.is_canceled()!=0 {
                    "已取消".into()
                } else {
                    interrupted(item.interrupt_reason())
                });
            }
            let stop = download.cancelling.then(|| download.callback.take()).flatten();
            let page = download.page;
            let drained = !session.downloading(page);
            let detach = drained && session.pages.iter().any(|p| p.id == page && p.closing);
            let close = drained && session.ending.is_some();
            drop(session);
            publish(&self.app);
            if let Some(browser) = browser {
                if detach {
                    post_task(ThreadId::UI, Some(&mut RemoveChild::new(browser.clone())));
                } else if close {
                    session::close(browser.clone(), false);
                }
            }
            if let Some(cb) = stop { cb.cancel(); }
        }
    }
}
