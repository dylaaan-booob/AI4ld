// The opener and an admitted popup share the same physical transfer. Neither
// the Runtime reply nor the next action on the page owns the output.
use super::*;
use crate::browser::transfer::{Output, Receiver};
use ai4ld_core::browser::transfer::{Outcome, Response as Metadata, Status};
use std::{os::unix::fs::MetadataExt, path::PathBuf, sync::Arc, time::Instant};

pub(in crate::browser) type Shared = Arc<Mutex<Attempt>>;

pub(in crate::browser) struct Attempt {
    action: Native,
    receiver: Receiver,
    path: PathBuf,
    frame: Option<String>,
    pub(super) destination: Option<i32>,
    download: bool,
    ambiguous: bool,
    network: Option<bool>,
    inline: Option<Output>,
    write_error: bool,
    save: Option<BeforeDownloadCallback>,
    saving: Option<PathBuf>,
    request: Option<u64>,
    url: String,
    method: String,
    response: Option<Metadata>,
    item: Option<u32>,
    cancel: Option<DownloadItemCallback>,
    done: Option<Outcome>,
    failed: bool,
    pub(super) cancelled: bool,
    deadline: Instant,
}

fn frame_id(frame: &Frame) -> String {
    CefString::from(&frame.identifier()).to_string()
}

pub(in crate::browser) fn start(
    app: &AppHandle,
    receiver: Receiver,
    path: PathBuf,
    action: Native,
) -> Result<(), String> {
    let state = app.state::<Mutex<BrowserSession>>();
    let mut session = state.lock().unwrap();
    let page = action.page;
    if session.has_intervention(page) || session.tasks.status(page.task)? != TaskStatus::Active {
        return Err("正文页面正在介入或已失效".into());
    }
    let (browser, control) = session.held(page)?;
    let host = browser.host().ok_or("页面不可用")?;
    if !control.current_document(
        &action.document,
        control.frame["url"].as_str().unwrap_or_default(),
    ) || !matches!(action.method.as_str(), "GET" | "POST")
        || !tauri::Url::parse(&action.url).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
    {
        return Err("正文动作或原文档已失效".into());
    }
    let frame = match action.target.as_str() {
        "_self" | "_top" | "_parent" => Some(browser.main_frame().ok_or("未找到主文档")?),
        "_blank" => None,
        name => browser.frame_by_name(Some(&name.into())),
    };
    let popup = frame.is_none();
    if popup && session.used_pages() >= PAGE_LIMIT {
        return Err("弹窗容量不足".into());
    }
    let (_, control) = session.held(page)?;
    let expression = format!(
        "({})({})",
        include_str!("native.js"),
        json!({
            "selector": action.selector, "method": action.method, "url": action.url, "target":action.target
        })
    );
    let (_, message) = control.start(
        TaskAction::Evaluate {
            document: action.document.clone(),
            expression,
        },
        true,
    )?;
    control.opening = popup.then_some(Opening::Requested);
    let attempt = Arc::new(Mutex::new(Attempt {
        download: false,
        ambiguous: false,
        network: None,
        inline: None,
        write_error: false,
        save: None,
        saving: None,
        destination: frame.as_ref().map(|_| page.id),
        frame: frame.as_ref().map(frame_id),
        url: action.url.clone(),
        method: action.method.clone(),
        action,
        receiver: receiver.clone(),
        path,
        request: None,
        response: None,
        item: None,
        cancel: None,
        done: None,
        failed: false,
        cancelled: false,
        deadline: Instant::now() + Duration::from_secs(20),
    }));
    control.native = Some(attempt.clone());
    drop(session);
    let pending = Arc::downgrade(&attempt);
    receiver.on_cancel(move || {
        if let Some(attempt) = pending.upgrade() {
            attempt.lock().unwrap().cancelled = true;
        }
    });
    if host.send_dev_tools_message(Some(&message)) == 0 {
        attempt.lock().unwrap().failed = true;
    }
    settle(app, &attempt);
    Ok(())
}

pub(in crate::browser) fn current(app: &AppHandle, browser: &Browser) -> Option<Shared> {
    app.state::<Mutex<BrowserSession>>()
        .lock()
        .unwrap()
        .pages
        .iter()
        .find(|p| p.id == browser.identifier())
        .and_then(|p| p.control.as_ref())?
        .native
        .clone()
}

impl Attempt {
    pub(super) fn allows_popup(&self, frame: &Frame, target: &str, name: &str) -> bool {
        self.destination.is_none()
            && frame.is_main() != 0
            && (self.action.target == name || self.action.target == "_blank" && name.is_empty())
            && (matches!(target, "" | "about:blank") || target == self.url)
    }

    pub(in crate::browser) fn request(
        &mut self,
        browser: &Browser,
        frame: &Frame,
        request: &Request,
    ) -> bool {
        #[cfg(feature = "desktop-test")]
        println!(
            "native request {} {} {} {}",
            Some(browser.identifier()) == self.destination,
            self.frame.as_ref() == Some(&frame_id(frame)),
            self.url == CefString::from(&request.url()).to_string(),
            self.method == CefString::from(&request.method()).to_string()
        );
        // A named target that did not yet exist can be created synchronously
        // by an onsubmit handler. It must belong to the opener itself.
        if self.destination.is_none()
            && browser.identifier() == self.action.page.id
            && !self.action.target.starts_with('_')
            && frame.parent().is_some_and(|parent| parent.is_main() != 0)
            && CefString::from(&frame.name()).to_string() == self.action.target
            && self.url == CefString::from(&request.url()).to_string()
            && self.method == CefString::from(&request.method()).to_string()
        {
            self.destination = Some(browser.identifier());
            self.frame = Some(frame_id(frame));
        }
        if Some(browser.identifier()) != self.destination || self.done.is_some() {
            return false;
        }
        if self
            .frame
            .as_ref()
            .map_or(frame.is_main() == 0, |id| *id != frame_id(frame))
        {
            // DownloadItem carries no frame ID. Another frame requesting the
            // same endpoints before item binding makes the match ambiguous.
            let other = CefString::from(&request.url()).to_string();
            if self.item.is_none() && (other == self.url || other == self.action.url) {
                self.ambiguous = true;
            }
            return false;
        }
        let url = CefString::from(&request.url()).to_string();
        if url == "about:blank" {
            return false;
        }
        if self.item.is_some() && self.request != Some(request.identifier()) {
            return false;
        }
        if self.request.is_some_and(|id| id != request.identifier())
            || request.identifier() == 0
            || url != self.url
            || self.method != CefString::from(&request.method()).to_string()
        {
            self.failed = true;
            return false;
        }
        self.request = Some(request.identifier());
        self.frame = Some(frame_id(frame));
        true
    }

    fn empty(&self, status: Status) -> Outcome {
        Outcome {
            status,
            response: self.response.clone(),
            file: None,
            writer_closed: true,
        }
    }
}

pub(in crate::browser) fn handler(
    app: &AppHandle,
    browser: &Browser,
    frame: &Frame,
    request: &Request,
) -> Option<ResourceRequestHandler> {
    let pending = current(app, browser)?;
    if !pending.lock().unwrap().request(browser, frame, request) {
        return None;
    }
    Some(Original::new(pending, app.clone()))
}

fn metadata(url: &str, response: &Response) -> Metadata {
    let mut map = CefStringMultimap::new();
    response.header_map(Some(&mut map));
    let headers = map
        .into_iter()
        .flat_map(|(k, vs)| vs.into_iter().map(move |v| (k.clone(), v)))
        .collect();
    Metadata {
        status: response.status(),
        url: url.to_owned(),
        headers,
        cached: false,
    }
}

wrap_resource_request_handler! {
    struct Original {
        pending: Shared,
        app: AppHandle,
    }
    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            callback: Option<&mut Callback>,
        ) -> ReturnValue {
            let d = self.pending.lock().unwrap();
            if d.cancelled || d.failed { return ReturnValue::CANCEL; }
            drop(d);
            let (Some(browser), Some(request)) = (browser, request) else { return ReturnValue::CANCEL };
            limits::before(&self.app, browser, request, callback, Some(self.pending.clone()))
        }
        fn on_resource_redirect(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            response: Option<&mut Response>,
            to: Option<&mut CefString>,
        ) {
            let mut d = self.pending.lock().unwrap();
            if let (Some(request), Some(response), Some(to)) = (request, response, to)
                && d.request == Some(request.identifier())
                && matches!(response.status(), 301 | 302 | 303 | 307 | 308)
                && tauri::Url::parse(&to.to_string())
                    .is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
            {
                let from = metadata(&d.url, response);
                let receiver = d.receiver.clone();
                d.url = to.to_string();
                if matches!(response.status(), 301..=303) {
                    d.method = "GET".into();
                }
                drop(d);
                limits::redirect(&self.app, request, response);
                receiver.redirect(from);
            } else {
                d.failed = true;
            }
        }
        fn on_resource_response(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            response: Option<&mut Response>,
        ) -> i32 {
            let mut d = self.pending.lock().unwrap();
            if let (Some(request), Some(response)) = (request, response)
                && d.request == Some(request.identifier())
                && d.response.is_none()
                && d.url == CefString::from(&request.url()).to_string()
            {
                d.response = Some(metadata(&d.url, response));
                let receiver = d.receiver.clone();
                drop(d);
                receiver.observe(&CefString::from(&request.url()).to_string(), response);
            } else {
                d.failed = true;
            }
            0
        }
        fn resource_response_filter(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            response: Option<&mut Response>,
        ) -> Option<ResponseFilter> {
            let head = response?;
            let disposition =
                CefString::from(&head.header_by_name(Some(&"Content-Disposition".into()))).to_string();
            if disposition
                .split(';')
                .next()?
                .trim()
                .eq_ignore_ascii_case("attachment")
                || CefString::from(&head.mime_type()).to_string() == "application/octet-stream"
            {
                return None;
            }
            let mut d = self.pending.lock().unwrap();
            if d.failed || d.cancelled || d.response.is_none() {
                return None;
            }
            match Output::create(&d.path) {
                Ok(output) => d.inline = Some(output),
                Err(_) => d.write_error = true,
            }
            Some(Capture::new(self.pending.clone()))
        }
        fn on_resource_load_complete(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _response: Option<&mut Response>,
            status: UrlrequestStatus,
            _len: i64,
        ) {
            let mut d = self.pending.lock().unwrap();
            #[cfg(feature = "desktop-test")]
            println!("native terminal {:?} {}", status, _len);
            let success = request.is_some_and(|r| d.request == Some(r.identifier()))
                && status == UrlrequestStatus::SUCCESS;
            if let Some(output) = d.inline.take() {
                let status = if d.write_error {
                    Status::WriteFailed
                } else if success {
                    Status::Completed
                } else if d.cancelled {
                    Status::Cancelled
                } else {
                    Status::Failed
                };
                let head = d.response.take();
                drop(d);
                let outcome = output.finish(status, head);
                d = self.pending.lock().unwrap();
                d.done = Some(outcome);
            } else if d.write_error {
                d.done = Some(d.empty(Status::WriteFailed));
            }
            d.network = Some(success);
            // An interrupted DownloadItem can immediately retry even a POST
            // as GET outside the page request handler. Stop it on the native
            // network failure, without waiting for the next progress poll.
            if !success && !d.cancelled {
                d.failed = true;
                let stop = d.cancel.take();
                drop(d);
                if let Some(cb) = stop {
                    cb.cancel();
                }
            }
        }
    }
}

impl Attempt {
    pub(super) fn can_download(&mut self, browser: &Browser, url: &str, method: &str) -> bool {
        if self.destination != Some(browser.identifier())
            || url != self.url
            || method != self.method
        {
            return false;
        }
        if self.ambiguous || self.inline.is_some() || self.response.is_none() || self.download {
            self.failed = true;
        }
        self.download = true;
        !self.failed && !self.cancelled
    }

    fn matches(&self, browser: &Browser, item: &DownloadItem) -> bool {
        self.destination == Some(browser.identifier())
            && item.is_valid() != 0
            && self.url == CefString::from(&item.url()).to_string()
            && self.action.url == CefString::from(&item.original_url()).to_string()
    }

    pub(super) fn before(
        &mut self,
        browser: &Browser,
        item: &DownloadItem,
        cb: &BeforeDownloadCallback,
    ) {
        #[cfg(feature = "desktop-test")]
        println!(
            "native item {} {} {}",
            item.id(),
            self.matches(browser, item),
            self.download
        );
        if !self.matches(browser, item)
            || self.ambiguous
            || !self.download
            || self.save.is_some()
            || self.saving.is_some()
            || self.item.is_some_and(|id| id != item.id())
        {
            self.failed = true;
            return;
        }
        self.item = Some(item.id());
        self.save = Some(cb.clone());
    }

    pub(super) fn update(
        &mut self,
        browser: &Browser,
        item: &DownloadItem,
        cb: Option<&DownloadItemCallback>,
    ) {
        #[cfg(feature = "desktop-test")]
        println!(
            "native progress {} {} {} {} {}",
            item.id(),
            self.matches(browser, item),
            item.is_complete(),
            item.is_canceled(),
            item.received_bytes()
        );
        if self.done.is_some() {
            return;
        }
        if !self.matches(browser, item) || self.item.is_some_and(|id| id != item.id()) {
            self.failed = true;
            return;
        }
        self.item = Some(item.id());
        let bytes = item.received_bytes();
        let total = item.total_bytes();
        // Chromium resets received_bytes to zero when it cancels the item.
        // Keep the last measured progress on terminal failure.
        if bytes > 0 || item.is_complete() != 0 {
            self.receiver
                .progress(bytes.max(0) as u64, (total > 0).then_some(total as u64));
        }
        if item.is_in_progress() != 0 {
            self.cancel = cb.cloned();
            return;
        }
        self.cancel = None;
        use DownloadInterruptReason as Reason;
        let mut outcome = self.empty(
            if item.is_interrupted() != 0
                && matches!(
                    item.interrupt_reason(),
                    Reason::FILE_NO_SPACE
                        | Reason::FILE_ACCESS_DENIED
                        | Reason::FILE_FAILED
                        | Reason::FILE_NAME_TOO_LONG
                        | Reason::FILE_TOO_LARGE
                )
            {
                Status::WriteFailed
            } else if item.is_canceled() != 0 && self.cancelled {
                Status::Cancelled
            } else {
                Status::Failed
            },
        );
        if item.is_complete() != 0
            && let Some(ref saved) = self.saving
            && bytes >= 0
            && (total <= 0 || total == bytes)
            && saved == std::path::Path::new(&CefString::from(&item.full_path()).to_string())
        {
            // The Chromium save path is private and unpredictable. Hand off
            // only the verified, closed item and never clobber an existing leaf.
            if let Ok(meta) = saved.symlink_metadata()
                && meta.is_file()
                && meta.len() == bytes as u64
                && let Ok(temp) = tempfile::TempPath::try_from_path(saved)
                && temp.persist_noclobber(&self.path).is_ok()
            {
                outcome.file = Some((meta.dev(), meta.ino()));
                outcome.status = Status::Completed;
            } else {
                outcome.status = Status::WriteFailed;
            }
        }
        self.done = Some(outcome);
    }
}

wrap_task! {
    struct Check {
        app: AppHandle,
        pending: Shared,
    }
    impl Task {
        fn execute(&self) {
            settle(&self.app, &self.pending);
        }
    }
}

fn settle(app: &AppHandle, pending: &Shared) {
    let state = app.state::<Mutex<BrowserSession>>();
    let mut session = state.lock().unwrap();
    let mut d = pending.lock().unwrap();
    let opener = d.action.page;
    let source = session
        .pages
        .iter()
        .find(|p| p.id == opener.id)
        .and_then(|p| p.control.as_ref());
    if d.request.is_none()
        && (Instant::now() >= d.deadline
            || !source.is_some_and(|c| {
                c.context.as_ref() == Some(&d.action.document)
                    && c.result
                        .as_ref()
                        .is_none_or(|r| r.as_ref().is_ok_and(|reply| reply.value == true))
                    && !matches!(c.opening, Some(Opening::Aborted))
            }))
    {
        d.failed = true;
    }
    if d.network.is_some() && d.done.is_none() && d.item.is_none() && Instant::now() >= d.deadline {
        d.failed = true;
    }
    let stop = d.failed || d.cancelled;
    let stopping = stop && d.done.is_none();
    let cancel = stopping.then(|| d.cancel.take()).flatten();
    let stop_load = (stopping && d.request.is_some() && d.network.is_none() && d.item.is_none())
        .then(|| {
            session
                .pages
                .iter()
                .find(|p| Some(p.id) == d.destination)
                .map(|p| p.browser.clone())
        })
        .flatten();
    let save = (!stop).then(|| d.save.take()).flatten().map(|cb| {
        let private = d
            .path
            .with_file_name(ai4ld_core::browser::transfer::Uuid::new_v4().to_string());
        d.saving = Some(private.clone());
        (cb, private)
    });
    if d.done.is_none() && stop && d.item.is_none() && (d.network.is_some() || d.request.is_none())
    {
        d.done = Some(d.empty(if d.cancelled {
            Status::Cancelled
        } else {
            Status::Failed
        }));
    }
    // Let the independent CLI deliver its cancellation after the actual CEF
    // completion, while the result is still pending handoff.
    #[cfg(feature = "desktop-test")]
    if d.done
        .as_ref()
        .is_some_and(|o| o.status == Status::Completed)
        && !d.cancelled
        && std::path::Path::new("hold-native").exists()
        && Instant::now() < d.deadline
    {
        std::fs::write("native-completed", []).unwrap();
        post_delayed_task(
            ThreadId::UI,
            Some(&mut Check::new(app.clone(), pending.clone())),
            40,
        );
        return;
    }
    if (d.network.is_some() || d.request.is_none())
        && let Some(mut outcome) = d.done.take()
    {
        if (d.failed || d.network != Some(true)) && outcome.status == Status::Completed {
            outcome.status = Status::Failed;
        }
        let mut closing = vec![];
        for page in &mut session.pages {
            if let Some(control) = &mut page.control
                && control
                    .native
                    .as_ref()
                    .is_some_and(|it| Arc::ptr_eq(it, pending))
            {
                control.native = None;
                if page.id == opener.id {
                    control.opening = None;
                    if control.result.is_none() {
                        control.result = Some(Err("正文动作未收到页面回执".into()));
                    }
                }
                if page.closing {
                    closing.push(page.browser.clone());
                }
            }
        }
        #[cfg(feature = "desktop-test")]
        println!(
            "native finished {} {} {} {} {}",
            d.failed,
            d.cancelled,
            d.download,
            d.saving.is_some(),
            outcome.status == Status::Completed
        );
        let receiver = d.receiver.clone();
        drop(d);
        drop(session);
        receiver.finish(outcome);
        for browser in closing {
            crate::browser::session::close(browser, true);
        }
        return;
    }
    drop(d);
    drop(session);
    if let Some(cb) = cancel {
        cb.cancel();
    }
    if let Some(browser) = stop_load {
        browser.stop_load();
    }
    if let Some((cb, path)) = save {
        cb.cont(Some(&CefString::from(path.to_str().unwrap())), 0);
    }
    post_delayed_task(
        ThreadId::UI,
        Some(&mut Check::new(app.clone(), pending.clone())),
        40,
    );
}

// Preserve the browser's response. The business reader gets the same bytes
// (including non-PDF HTML/JSON), without a second navigation or page scraping.
wrap_response_filter! {
    struct Capture {
        pending: Shared,
    }
    impl ResponseFilter {
        fn init_filter(&self) -> i32 {
            1
        }
        fn filter(
            &self,
            input: Option<&mut Vec<u8>>,
            read: Option<&mut usize>,
            out: Option<&mut Vec<u8>>,
            written: Option<&mut usize>,
        ) -> ResponseFilterStatus {
            let (Some(read), Some(written)) = (read, written) else {
                return ResponseFilterStatus::ERROR;
            };
            *read = 0;
            *written = 0;
            let Some(input) = input else {
                return ResponseFilterStatus::DONE;
            };
            let Some(out) = out else {
                return ResponseFilterStatus::ERROR;
            };
            let n = input.len().min(out.len());
            let mut d = self.pending.lock().unwrap();
            if d.cancelled || d.failed {
                return ResponseFilterStatus::ERROR;
            }
            let Some(output) = d.inline.as_mut() else {
                return ResponseFilterStatus::ERROR;
            };
            if output.write(&input[..n]).is_err() {
                d.write_error = true;
                return ResponseFilterStatus::ERROR;
            }
            let bytes = output.bytes();
            let receiver = d.receiver.clone();
            drop(d);
            receiver.progress(bytes, None);
            out[..n].copy_from_slice(&input[..n]);
            *read = n;
            *written = n;
            ResponseFilterStatus::DONE
        }
    }
}
