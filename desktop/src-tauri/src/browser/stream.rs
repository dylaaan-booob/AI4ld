//! URLRequest callbacks run on the originating CEF thread. A synchronous
//! write per borrowed chunk bounds buffering without blocking the UI.
use super::transfer::{Output, Receiver};
use ai4ld_core::browser::transfer::{Get, Outcome, Response as Head, Status};
use cef::{sys::cef_urlrequest_flags_t as Flags, *};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    time::SystemTime,
};

type Handle = Arc<Mutex<Option<Urlrequest>>>;

pub(super) fn start(
    context: RequestContext,
    receiver: Receiver,
    path: PathBuf,
    get: Get,
) -> Result<Thread, String> {
    let thread = thread_create(
        Some(&"Material GET".into()),
        ThreadPriority::NORMAL,
        MessageLoopType::TYPE_DEFAULT,
        1,
        ComInitMode::default(),
    )
    .ok_or("无法启动传输线程")?;
    let runner = thread.task_runner().ok_or("无法取得传输线程")?;
    let handle = Handle::default();
    let (stop, cancelled) = mpsc::channel();
    let mut task = Start::new(
        context,
        receiver.clone(),
        path,
        Arc::new(get),
        handle.clone(),
        Arc::new(Mutex::new(cancelled)),
    );
    if runner.post_task(Some(&mut task)) == 0 {
        return Err("无法派发传输".into());
    }
    receiver.on_cancel(move || {
        let _ = stop.send(());
        runner.post_task(Some(&mut Cancel::new(handle)));
        #[cfg(feature = "desktop-test")]
        for gate in ["slow-write", "slow-close"] {
            if std::path::Path::new(gate).exists() {
                std::fs::write(format!("{gate}.cancel"), []).unwrap();
            }
        }
    });
    Ok(thread)
}

wrap_task! {
    struct Cancel { handle: Handle }
    impl Task {
        fn execute(&self) {
            let request = self.handle.lock().unwrap().take();
            if let Some(request) = request {
                request.cancel();
            }
        }
    }
}

struct State {
    output: Option<Output>,
    total: Option<u64>,
    failed: bool,
    markup: Option<bool>,
    observed: bool,
}

wrap_task! {
    struct Start { context: RequestContext, receiver: Receiver, path: PathBuf, get: Arc<Get>, handle: Handle, cancelled: Arc<Mutex<mpsc::Receiver<()>>> }
    impl Task {
        fn execute(&self) {
            let Ok(output) = Output::create(&self.path) else {
                self.receiver.finish(Outcome {
                    status: Status::WriteFailed,
                    file: None,
                    response: None,
                    writer_closed: false,
                });
                return;
            };
            let first_party = self
                .get
                .referer
                .clone()
                .unwrap_or_else(|| self.get.url.clone());
            let state = Arc::new(Mutex::new(State {
                output: Some(output),
                total: None,
                failed: false,
                markup:None,
                observed:false,
            }));
            let hop = Hop {
                get: (*self.get).clone(),
                first_party,
                redirects: 0,
                context: self.context.clone(),
                receiver: self.receiver.clone(),
                handle: self.handle.clone(),
                cancelled: self.cancelled.clone(),
            };
            hop.send(state, None);
        }
    }
}

#[derive(Clone)]
struct Hop {
    get: Get,
    first_party: String,
    redirects: u8,
    context: RequestContext,
    receiver: Receiver,
    handle: Handle,
    cancelled: Arc<Mutex<mpsc::Receiver<()>>>,
}

fn address(value: &str) -> Option<tauri::Url> {
    let mut url = tauri::Url::parse(value).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_fragment(None);
    Some(url)
}

impl Hop {
    fn request(&mut self) -> Option<Request> {
        let url = address(&self.get.url)?;
        let request = request_create()?;
        #[cfg(feature = "desktop-test")]
        let endpoint = crate::fixture::pdf_fixture(&url);
        #[cfg(feature = "desktop-test")]
        let endpoint = endpoint.as_ref().unwrap_or(&url);
        #[cfg(not(feature = "desktop-test"))]
        let endpoint = &url;
        request.set_url(Some(&endpoint.as_str().into()));
        request.set_method(Some(&"GET".into()));
        request.set_flags(
            (Flags::UR_FLAG_STOP_ON_REDIRECT
                | Flags::UR_FLAG_NO_RETRY_ON_5XX
                | Flags::UR_FLAG_ALLOW_STORED_CREDENTIALS)
                .0 as i32,
        );
        let first = address(&self.first_party)?;
        request.set_first_party_for_cookies(Some(&first.as_str().into()));
        let mut headers = CefStringMultimap::new();
        for (key, value) in &self.get.headers {
            let name = key.to_ascii_lowercase();
            if matches!(
                name.as_str(),
                "cookie" | "cookie2" | "host" | "referer" | "proxy-authorization" | "origin"
            ) || key.contains(['\r', '\n'])
                || value.contains(['\r', '\n'])
            {
                return None;
            }
            if !headers.append(key, value) {
                return None;
            }
        }
        request.set_header_map(Some(&mut headers));
        if let Some(referer) = self.get.referer.take() {
            let source = address(&referer)?;
            if !(source.scheme() == "https" && url.scheme() == "http") {
                let sent = if source.origin() == url.origin() {
                    source.to_string()
                } else {
                    format!("{}/", source.origin().ascii_serialization())
                };
                // Apply the actual publisher policy before mapping the test
                // request, so HTTPS fixtures do not simulate a downgrade.
                self.get.referer = Some(sent.clone());
                #[cfg(feature = "desktop-test")]
                let sent = crate::fixture::pdf_fixture(&address(&sent)?)
                    .map(String::from)
                    .unwrap_or(sent);
                request.set_referrer(
                    Some(&sent.as_str().into()),
                    ReferrerPolicy::REDUCE_REFERRER_GRANULARITY_ON_TRANSITION_CROSS_ORIGIN,
                );
            }
        }
        Some(request)
    }

    fn send(mut self, state: Arc<Mutex<State>>, not_before: Option<SystemTime>) {
        // This thread belongs to one transfer. Wake it directly on cancel:
        // its posted Cancel task can only run once this call has returned.
        while let Some(wait) = self
            .receiver
            .cooldown(&self.get.url)
            .max(not_before)
            .and_then(|until| until.duration_since(SystemTime::now()).ok())
        {
            if self.cancelled.lock().unwrap().recv_timeout(wait).is_ok() {
                if let Some(output) = state.lock().unwrap().output.take() {
                    self.receiver.finish(output.finish(Status::Cancelled, None));
                }
                return;
            }
        }
        let handle = self.request().and_then(|mut request| {
            let mut client = Stream::new(self.clone(), state.clone());
            urlrequest_create(
                Some(&mut request),
                Some(&mut client),
                Some(&mut self.context),
            )
        });
        if let Some(handle) = handle {
            *self.handle.lock().unwrap() = Some(handle);
        } else if let Some(output) = state.lock().unwrap().output.take() {
            self.receiver.finish(output.finish(Status::Failed, None));
        }
    }

    fn redirect(&self, head: &Head) -> Option<Self> {
        let from = address(&self.get.url)?;
        let to = address(&head.url)?;
        if self.redirects >= 20 || (from.scheme() == "https" && to.scheme() == "http") {
            return None;
        }
        let mut next = self.clone();
        next.redirects += 1;
        next.get = self.get.redirected(&from, &to);
        Some(next)
    }

    // Observe the first available response, even if its body is still in flight.
    fn observe(&self, state: &mut State, request: Option<&Urlrequest>) {
        if !state.observed
            && let Some(response) = request.and_then(|r| r.response())
        {
            self.receiver.observe(&self.get.url, &response);
            state.observed = true;
        }
    }
}

wrap_urlrequest_client! {
    struct Stream { hop: Hop, state: Arc<Mutex<State>> }
    impl UrlrequestClient {
        fn on_download_progress(&self, _request: Option<&mut Urlrequest>, _current: i64, total: i64) {
            let mut state = self.state.lock().unwrap();
            self.hop.observe(&mut state,_request.as_deref());
            state.total = u64::try_from(total).ok();
        }
        fn on_download_data(&self, request: Option<&mut Urlrequest>, data: *const u8, len: usize) {
            if len == 0 {
                return;
            }
            let mut state = self.state.lock().unwrap();
            self.hop.observe(&mut state,request.as_deref());
            // SAFETY: CEF lends this chunk until the callback returns.
            let bytes=unsafe {std::slice::from_raw_parts(data,len)};
            if state.markup.is_none() {
                state.markup=bytes.trim_ascii_start().first().map(|byte|matches!(byte,b'<'|b'{'|0xef));
            }
            let Some(output) = state.output.as_mut() else {
                return;
            };
            #[cfg(feature = "desktop-test")]
            pause("slow-write");
            if output
                .write(bytes)
                .is_err()
            {
                state.failed = true;
                drop(state);
                if let Some(request) = request {
                    request.cancel();
                }
                return;
            }
            self.hop.receiver.progress(output.bytes(), state.total);
        }
        fn on_request_complete(&self, request: Option<&mut Urlrequest>) {
            let cancelled = self.hop.handle.lock().unwrap().take().is_none();
            let mut state = self.state.lock().unwrap();
            let Some(output) = state.output.take() else {
                return;
            };
            self.hop.observe(&mut state,request.as_deref());
            let head = request.as_ref().and_then(|r| {
                let response = r.response()?;
                let mut headers = CefStringMultimap::new();
                response.header_map(Some(&mut headers));
                let url = CefString::from(&response.url()).to_string();
                #[cfg(feature = "desktop-test")]
                let url = match address(&self.hop.get.url).and_then(|u|crate::fixture::pdf_fixture(&u)) {
                    Some(mapped) if mapped.as_str() == url => self.hop.get.url.clone(),
                    _ => url,
                };
                Some(Head {
                    url,
                    status: response.status(),
                    headers: headers
                        .into_iter()
                        .flat_map(|(k, values)| values.into_iter().map(move |v| (k.clone(), v)))
                        .collect(),
                    cached: r.response_was_cached() != 0,
                })
            });
            if !cancelled
                && !state.failed
                && output.bytes() == 0
                && request
                    .as_ref()
                    .is_some_and(|r| r.request_status() == UrlrequestStatus::CANCELED)
                && let Some(head) = head.as_ref()
                && matches!(head.status, 301 | 302 | 303 | 307 | 308)
                && head
                    .headers
                    .iter()
                    .any(|(k, v)| k.eq_ignore_ascii_case("location") && !v.is_empty())
            {
                if let Some(next) = self.hop.redirect(head) {
                    let mut response = head.clone();
                    response.url = self.hop.get.url.clone();
                    self.hop.receiver.redirect(response);
                    state.output = Some(output);
                    state.total = None;
                    state.observed = false;
                    drop(state);
                    let not_before = super::task::retry_after(head.headers.iter()
                        .filter(|(key, _)| key.eq_ignore_ascii_case("retry-after"))
                        .map(|(_,value)| value.as_str()));
                    next.send(self.state.clone(), not_before);
                } else {
                    self.hop
                        .receiver
                        .finish(output.finish(Status::Failed, None));
                }
                return;
            }
            let status = match request.as_ref() {
                _ if state.failed => Status::WriteFailed,
                Some(r) if r.request_status() == UrlrequestStatus::SUCCESS => Status::Completed,
                Some(r) if r.request_status() == UrlrequestStatus::CANCELED => Status::Cancelled,
                _ => Status::Failed,
            };
            self.hop.receiver.progress(output.bytes(), state.total);
            #[cfg(feature = "desktop-test")]
            pause("slow-close");
            let outcome=output.finish(status,head);
            if outcome.status==Status::Completed
                && outcome.response.as_ref().is_some_and(|head|
                    state.markup==Some(true) || head.challenge())
                && let Some(manager)=self.hop.context.cookie_manager(None)
                && let Some(url)=request.and_then(|r|r.request()).map(|r|r.url()) {
                let mut visitor=AccessVisitor::new(Arc::new(AccessContext{
                    receiver:self.hop.receiver.clone(),
                    outcome:Some(outcome),
                    stamps:Mutex::new(Vec::new()),
                }));
                manager.visit_url_cookies(Some(&CefString::from(&url)),1,Some(&mut visitor));
            } else {
                self.hop.receiver.finish(outcome);
            }
        }
    }
}

// Hold the actual CEF callback, outside the session lock, until a separate
// CLI has requested cancellation and the host has posted it to this thread.
#[cfg(feature = "desktop-test")]
fn pause(gate: &str) {
    let path = std::path::Path::new(gate);
    if !path.is_file() {
        return;
    }
    std::fs::write(path.with_extension("paused"), []).unwrap();
    for _ in 0..1000 {
        if !path.is_file() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

// URLRequest applies Set-Cookie without exposing the change in response
// headers. Compare only the current URL's state, never timestamps or event
// counts. Hash CEF's borrowed slices in place with a per-process random key.
// No cookie data leaves this callback. See Allfold body-stream.cjs:348–356.
use std::{
    hash::{BuildHasher, RandomState},
    sync::LazyLock,
};
static CONTEXT_KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);

struct AccessContext {
    receiver: Receiver,
    outcome: Option<Outcome>,
    stamps: Mutex<Vec<u64>>,
}

wrap_cookie_visitor! {
    struct AccessVisitor { context: Arc<AccessContext> }
    impl CookieVisitor {
        fn visit(&self, cookie:Option<&Cookie>, _count:i32,_total:i32,_delete:Option<&mut i32>)->i32 {
            if let Some(cookie)=cookie {
                let stamp=CONTEXT_KEY.hash_one((cookie.domain.as_slice(),cookie.path.as_slice(),cookie.name.as_slice(),cookie.value.as_slice()));
                self.context.stamps.lock().unwrap().push(stamp);
            }
            1
        }
    }
}

// CEF releases the visitor after enumeration even when nothing matches.
impl Drop for AccessContext {
    fn drop(&mut self) {
        let values = self.stamps.get_mut().unwrap();
        values.sort_unstable();
        let outcome = self.outcome.take().unwrap();
        // The caller compares request addresses separately. A changing URL
        // alone says nothing about progress in this URL's applicable cookies.
        let context = CONTEXT_KEY.hash_one(values);
        self.receiver.finish_with_context(outcome, Some(context));
    }
}
