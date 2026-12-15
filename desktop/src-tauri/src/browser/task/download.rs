// A download lives on the exact Control which issued the Runtime action.
// The native callbacks may arrive before its script reply, in either order.
use super::*;
use tempfile::TempDir;

pub(super) fn not_dispatched(value: &str) -> bool {
    matches!(
        value,
        "controls" | "results" | "range" | "authentication" | "server"
    )
}

pub(super) struct Download {
    dir: TempDir,
    document: String,
    frame: Value,
    origin: tauri::Url,
    return_address: String,
    request: Option<String>,
    started: Option<String>,
    endpoints: Option<(String, String)>,
    id: Option<u32>,
    callback: Option<DownloadItemCallback>,
    destination: Option<BeforeDownloadCallback>,
    complete: Option<i64>,
    terminal: bool,
    failed: bool,
}

impl Download {
    pub(super) fn new(
        document: String,
        return_address: String,
        frame: &Value,
    ) -> Result<Self, String> {
        let origin = tauri::Url::parse(frame["url"].as_str().ok_or("下载来源不明")?)
            .map_err(|_| "来源无效")?;
        let dir = tempfile::Builder::new()
            .prefix("ai4ld-export-")
            .tempdir()
            .map_err(|_| "无法建立下载目录")?;
        Ok(Self {
            dir,
            document,
            origin,
            return_address,
            frame: frame["id"].clone(),
            request: None,
            started: None,
            endpoints: None,
            id: None,
            callback: None,
            destination: None,
            complete: None,
            terminal: false,
            failed: false,
        })
    }

    pub(super) fn pending(&self) -> bool {
        self.endpoints.is_some() && !self.terminal
    }

    fn accepts(&self, url: &str) -> bool {
        tauri::Url::parse(url).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https" | "blob")
                && url.origin() == self.origin.origin()
        })
    }

    pub(super) fn observe(&mut self, message: &Value) {
        let params = &message["params"];
        if message["method"] == "Page.navigatedWithinDocument"
            && params["frameId"] == self.frame
            && params["url"] != self.origin.as_str()
            && params["url"] != self.return_address
        {
            self.failed = true;
        }
        if message["method"] == "Page.downloadWillBegin" {
            let url = params["url"].as_str().unwrap_or_default();
            #[cfg(feature = "desktop-test")]
            println!(
                "download frame {} {}",
                self.frame == params["frameId"],
                self.accepts(url)
            );
            if params["frameId"] != self.frame
                || !self.accepts(url)
                || self.started.replace(url.into()).is_some()
            {
                self.failed = true;
            }
        }
    }

    // CEF exposes the original and final URL of one DownloadItem, not
    // Electron's URL chain. Chromium may omit fragments on the wire.
    fn matches_item(&self, url: &str) -> bool {
        self.endpoints.as_ref().is_some_and(|(original, target)| {
            [original, target]
                .iter()
                .any(|end| end.split('#').next() == url.split('#').next())
        })
    }

    pub(super) fn result(&mut self, reply: &mut PageResult) -> Result<Progress, String> {
        if self.failed || self.document != reply.document {
            return Err("下载来源或终态未确认".into());
        }
        let url = reply.value.as_str().ok_or("下载链接未确认")?;
        if not_dispatched(url)
            && self.request.is_none()
            && self.started.is_none()
            && self.id.is_none()
        {
            return Ok(Progress::Ready);
        }
        if !self.accepts(url) {
            return Err("下载链接不属于本次操作".into());
        }
        let (Some(request), Some(started), Some(_)) =
            (&self.request, &self.started, &self.endpoints)
        else {
            return Ok(Progress::Waiting);
        };
        if ![url, request, started]
            .into_iter()
            .all(|link| self.matches_item(link))
        {
            return Err("下载请求与导出操作不符".into());
        }
        // No file is created until the observed anchor, main frame and CEF
        // request agree on the same native item.
        if let Some(callback) = self.destination.take() {
            let path = self.dir.path().join("export.txt");
            return Ok(Progress::Save(
                callback,
                path.to_str().ok_or("下载路径无效")?.into(),
            ));
        }
        let Some(bytes) = self.complete else {
            return Ok(Progress::Waiting);
        };
        let path = self.dir.path().join("export.txt");
        if !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == bytes as u64)
        {
            return Err("下载文件未写完".into());
        }
        reply.value = json!({"path":path,"bytes":bytes});
        Ok(Progress::Ready)
    }
}

pub(super) enum Progress {
    Waiting,
    Save(BeforeDownloadCallback, String),
    Ready,
}

fn page<'a>(
    session: &'a mut BrowserSession,
    browser: &Browser,
) -> Option<&'a mut crate::browser::Page> {
    session
        .pages
        .iter_mut()
        .find(|p| p.id == browser.identifier() && p.owner.is_some())
}

// Called after marking the page closing and dropping the session lock.
// CEF may synchronously deliver the terminal update from cancel().
pub(crate) fn stop(app: &AppHandle, browser: &Browser) -> bool {
    if let Some(pending) = native::current(app, browser) {
        pending.lock().unwrap().cancelled = true;
        return true;
    }
    let state = app.state::<Mutex<BrowserSession>>();
    let mut s = state.lock().unwrap();
    let Some(d) = page(&mut s, browser)
        .and_then(|p| p.control.as_mut())
        .and_then(|c| c.download.as_mut())
        .filter(|d| d.pending())
    else {
        return false;
    };
    let cb = d.callback.clone();
    drop(s);
    if let Some(cb) = cb {
        cb.cancel();
    }
    true
}

impl Control {
    fn active_download(&mut self) -> Option<&mut Download> {
        self.download
            .as_mut()
            .filter(|d| self.context.as_ref() == Some(&d.document))
    }
}

wrap_download_handler! {
    pub(crate) struct Receiver {app:AppHandle}
    impl DownloadHandler {
        fn can_download(&self,browser:Option<&mut Browser>,url:Option<&CefString>,_method:Option<&CefString>)->i32{
            let (Some(browser),Some(url))=(browser,url) else {return 0};
            if let Some(pending)=native::current(&self.app,browser) {
                return i32::from(pending.lock().unwrap().can_download(browser,&url.to_string(),&_method.map(ToString::to_string).unwrap_or_default()));
            }
            let state=self.app.state::<Mutex<BrowserSession>>();
            let mut s=state.lock().unwrap();
            let Some(d)=page(&mut s,browser).filter(|p|!p.closing)
                .and_then(|p|p.control.as_mut()) .and_then(Control::active_download) else {return 0};
            let url=url.to_string();
            #[cfg(feature="desktop-test")]
            println!("download request {} {:?}",d.accepts(&url),_method.map(ToString::to_string));
            review::event(browser.identifier(),"download.request");
            if !d.accepts(&url) || d.request.replace(url).is_some() {
                d.failed=true;
            }
            if d.failed {return 0;}
            let Some(context) = browser.host().and_then(|h| h.request_context()) else {
                d.failed=true;
                return 0;
            };
            let site = CefString::from(d.origin.origin().ascii_serialization().as_str());
            let policy = context.content_setting(Some(&site),Some(&site),ContentSettingTypes::AUTOMATIC_DOWNLOADS);
            #[cfg(feature="desktop-test")]
            println!("download setting at dispatch {}", policy.get_raw());
            if policy == ContentSettingValues::BLOCK {
                review::event(browser.identifier(),"download.blocked");
                d.failed=true;
                return 0;
            }
            1
        }
        fn on_before_download(&self,browser:Option<&mut Browser>,item:Option<&mut DownloadItem>,
                _name:Option<&CefString>,callback:Option<&mut BeforeDownloadCallback>)->i32{
            let (Some(browser),Some(item),Some(callback))=(browser,item,callback) else {return 1};
            if let Some(pending)=native::current(&self.app,browser) {
                pending.lock().unwrap().before(browser,item,callback);
                return 1;
            }
            let state=self.app.state::<Mutex<BrowserSession>>();
            let mut s=state.lock().unwrap();
            let Some(d)=page(&mut s,browser).filter(|p|!p.closing).and_then(|p|p.control.as_mut()).and_then(Control::active_download) else {return 1};
            let original=CefString::from(&item.original_url()).to_string();
            let url=CefString::from(&item.url()).to_string();
            #[cfg(feature="desktop-test")]
            println!("download before {} {} {}",item.id(),d.accepts(&original),d.accepts(&url));
            if d.failed || item.is_valid()==0 || !d.accepts(&original) || !d.accepts(&url)
                || d.endpoints.is_some() || d.id.is_some_and(|id| id!=item.id()) {
                d.failed=true;
                return 1;
            }
            review::event(browser.identifier(),"download.item");
            d.endpoints=Some((original,url));
            d.id=Some(item.id());
            d.destination=Some(callback.clone());
            1
        }
        fn on_download_updated(&self,browser:Option<&mut Browser>,item:Option<&mut DownloadItem>,callback:Option<&mut DownloadItemCallback>){
            let (Some(browser),Some(item))=(browser,item) else {return};
            if let Some(pending)=native::current(&self.app,browser) {
                pending.lock().unwrap().update(browser,item,callback.as_deref());
                return;
            }
            let state=self.app.state::<Mutex<BrowserSession>>();
            let mut s=state.lock().unwrap();
            let Some(p)=page(&mut s,browser) else {return};
            let Some(d)=p.control.as_mut().and_then(|c|c.download.as_mut()) else {return};
            #[cfg(feature="desktop-test")]
            println!("download update {} {} {} {} {}",item.id(),item.is_in_progress(),item.is_complete(),item.is_canceled(),item.received_bytes());
            // The first in-progress callback can precede OnBeforeDownload.
            // Never retain a cancellation callback for another native item.
            if d.id.is_some_and(|id|id!=item.id()) {
                d.failed=true;
                return;
            }
            d.id=Some(item.id());
            let closing=p.closing;
            if item.is_in_progress()!=0 {
                d.callback=callback.as_deref().cloned();
                drop(s);
                if closing && let Some(cb)=callback {cb.cancel();}
                return;
            }
            d.callback=None;
            d.terminal=true;
            let path=CefString::from(&item.full_path()).to_string();
            if item.is_valid()!=0 && item.is_complete()!=0
                && d.dir.path().join("export.txt")==std::path::Path::new(&path)
                && item.received_bytes()>=0
                && (item.total_bytes()<=0 || item.total_bytes()==item.received_bytes())
                && d.endpoints.as_ref().is_some_and(|(_,target)| *target==CefString::from(&item.url()).to_string()) {
                review::event(browser.identifier(),"download.completed");
                d.complete=Some(item.received_bytes());
            } else {
                review::event(browser.identifier(),if item.is_canceled()!=0 {"download.cancelled"} else {"download.incomplete"});
                d.failed=true;
            }
            drop(s);
            if closing {crate::browser::session::close(browser.clone(),true);}
        }
    }
}
