// A download lives on the exact Control which issued the Runtime action.
// The native callbacks may arrive before its script reply, in either order.
use super::*;
use tempfile::TempDir;

pub(super) struct Download {
    dir: TempDir,
    document: String,
    token: String,
    frame: Value,
    origin: tauri::Url,
    return_address: String,
    request: Option<String>,
    started: Option<String>,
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
        token: String,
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
            token,
            origin,
            return_address,
            frame: frame["id"].clone(),
            request: None,
            started: None,
            id: None,
            callback: None,
            destination: None,
            complete: None,
            terminal: false,
            failed: false,
        })
    }

    pub(super) fn pending(&self) -> bool {
        self.id.is_some() && !self.terminal
    }

    fn accepts(&self, url: &str) -> bool {
        tauri::Url::parse(url).is_ok_and(|url| {
            url.origin() == self.origin.origin() && url.fragment() == Some(&self.token)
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

    // Hold the native destination until both the JS receipt and the real
    // main-frame request agree. In particular an ambiguous click must never
    // race a late Chromium path creation against directory disposal.
    pub(super) fn destination(
        &mut self,
        reply: &PageResult,
    ) -> Option<(BeforeDownloadCallback, String)> {
        let url = reply.value.as_str()?;
        if self.failed
            || self.document != reply.document
            || self.request.as_deref() != Some(url)
            || self.started.as_deref() != Some(url)
            || !self.accepts(url)
        {
            return None;
        }
        let path = self.dir.path().join("export.txt");
        Some((self.destination.take()?, path.to_str()?.into()))
    }

    pub(super) fn result(&self, reply: &mut PageResult) -> Result<bool, String> {
        if self.failed || self.document != reply.document {
            return Err("下载来源或终态未确认".into());
        }
        let url = reply.value.as_str().ok_or("下载链接未确认")?;
        if matches!(url, "controls" | "results" | "range" | "authentication")
            && self.request.is_none()
            && self.id.is_none()
        {
            return Ok(true);
        }
        if !self.accepts(url) {
            return Err("下载链接不属于本次操作".into());
        }
        let Some(bytes) = self.complete else {
            return Ok(false);
        };
        if self.request.as_deref() != Some(url) || self.started.as_deref() != Some(url) {
            return Err("下载请求与导出操作不符".into());
        }
        let path = self.dir.path().join("export.txt");
        if !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == bytes as u64)
        {
            return Err("下载文件未写完".into());
        }
        reply.value = json!({"path":path,"bytes":bytes});
        Ok(true)
    }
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
        fn can_download(&self,browser:Option<&mut Browser>,url:Option<&CefString>,method:Option<&CefString>)->i32{
            let (Some(browser),Some(url))=(browser,url) else {return 0};
            let state=self.app.state::<Mutex<BrowserSession>>();
            let mut s=state.lock().unwrap();
            let Some(d)=page(&mut s,browser).filter(|p|!p.closing)
                .and_then(|p|p.control.as_mut()) .and_then(Control::active_download) else {return 0};
            let url=url.to_string();
            #[cfg(feature="desktop-test")]
            println!("download request {} {:?}",d.accepts(&url),method.map(ToString::to_string));
            if !d.accepts(&url) || !method.is_some_and(|m|m.to_string()=="GET") || d.request.replace(url).is_some() {
                d.failed=true;
            }
            if d.failed {return 0;}
            let origin=d.origin.origin().ascii_serialization();
            drop(s);
            allow_request(browser,origin);
            1
        }
        fn on_before_download(&self,browser:Option<&mut Browser>,item:Option<&mut DownloadItem>,
                _name:Option<&CefString>,callback:Option<&mut BeforeDownloadCallback>)->i32{
            let (Some(browser),Some(item),Some(callback))=(browser,item,callback) else {return 1};
            let state=self.app.state::<Mutex<BrowserSession>>();
            let mut s=state.lock().unwrap();
            let Some(d)=page(&mut s,browser).filter(|p|!p.closing).and_then(|p|p.control.as_mut()).and_then(Control::active_download) else {return 1};
            let original=CefString::from(&item.original_url()).to_string();
            let url=CefString::from(&item.url()).to_string();
            #[cfg(feature="desktop-test")]
            println!("download before {} {} {}",item.id(),d.accepts(&original),d.accepts(&url));
            if d.failed || item.is_valid()==0 || d.request.as_ref()!=Some(&original) || url!=original || d.id.is_some() {
                d.failed=true;
                return 1;
            }
            d.id=Some(item.id());
            d.destination=Some(callback.clone());
            1
        }
        fn on_download_updated(&self,browser:Option<&mut Browser>,item:Option<&mut DownloadItem>,callback:Option<&mut DownloadItemCallback>){
            let (Some(browser),Some(item))=(browser,item) else {return};
            let state=self.app.state::<Mutex<BrowserSession>>();
            let mut s=state.lock().unwrap();
            let Some(p)=page(&mut s,browser) else {return};
            let Some(d)=p.control.as_mut().and_then(|c|c.download.as_mut()) else {return};
            #[cfg(feature="desktop-test")]
            println!("download update {} {} {} {} {}",item.id(),item.is_in_progress(),item.is_complete(),item.is_canceled(),item.received_bytes());
            if d.id!=Some(item.id()){
                // CEF can send the initial update before OnBeforeDownload.
                if d.id.is_none() && item.is_in_progress()!=0 && d.accepts(&CefString::from(&item.original_url()).to_string()) {
                    d.callback=callback.as_deref().cloned();
                }
                return
            }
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
                && d.request.as_deref()==Some(&CefString::from(&item.url()).to_string()) {
                d.complete=Some(item.received_bytes());
            } else {d.failed=true;}
            drop(s);
            if closing {crate::browser::session::close(browser.clone(),true);}
        }
    }
}

// A hidden browser cannot present Chromium's multiple-download prompt.
// Limit the exception to this dispatch on the UI thread. The native
// handler still rejects every request not bound to this operation.
fn allow_request(browser: &Browser, origin: String) {
    let Some(context) = browser.host().and_then(|h| h.request_context()) else {
        return;
    };
    let site = CefString::from(origin.as_str());
    let kind = ContentSettingTypes::AUTOMATIC_DOWNLOADS;
    let prior = context.content_setting(Some(&site), Some(&site), kind);
    #[cfg(feature = "desktop-test")]
    println!("download setting {}", prior.get_raw());
    if prior == ContentSettingValues::ASK
        && post_task(
            ThreadId::UI,
            Some(&mut RestoreSetting::new(context.clone(), origin)),
        ) != 0
    {
        context.set_content_setting(Some(&site), Some(&site), kind, ContentSettingValues::ALLOW);
    }
}

wrap_task! {
    struct RestoreSetting {context:RequestContext, origin:String}
    impl Task {
        fn execute(&self) {
            let site=CefString::from(self.origin.as_str());
            let kind=ContentSettingTypes::AUTOMATIC_DOWNLOADS;
            if self.context.content_setting(Some(&site),Some(&site),kind)==ContentSettingValues::ALLOW {
                self.context.set_content_setting(Some(&site),Some(&site),kind,ContentSettingValues::DEFAULT);
            }
            #[cfg(feature="desktop-test")]
            println!("download restored {}",self.context.content_setting(Some(&site),Some(&site),kind).get_raw());
        }
    }
}
