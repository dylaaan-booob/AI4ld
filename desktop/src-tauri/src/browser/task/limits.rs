//! CEF owns these requests. Hold its original continuation so a form, popup
//! or redirect is dispatched once, without replaying an action or blocking IO.
use super::*;

pub(in crate::browser) fn retry_header(response: &Response) -> Option<SystemTime> {
    let mut headers = CefStringMultimap::new();
    response.header_map(Some(&mut headers));
    let values: Vec<_> = headers
        .into_iter()
        .filter(|(key, _)| key.eq_ignore_ascii_case("retry-after"))
        .flat_map(|(_, values)| values)
        .collect();
    retry_after(values.iter().map(String::as_str))
}

pub(in crate::browser) fn redirect(app: &AppHandle, request: &Request, response: &Response) {
    if request.identifier() == 0 || !matches!(response.status(), 301 | 302 | 303 | 307 | 308) {
        return;
    }
    let Some(until) = retry_header(response) else {
        return;
    };
    let state = app.state::<Mutex<BrowserSession>>();
    let mut session = state.lock().unwrap();
    let redirects = &mut session.tasks.redirects;
    redirects.retain(|_, end| *end > SystemTime::now());
    redirects.insert(request.identifier(), until);
}

pub(in crate::browser) fn before(
    app: &AppHandle,
    browser: &Browser,
    request: &Request,
    callback: Option<&mut Callback>,
    native: Option<native::Shared>,
) -> ReturnValue {
    let state = app.state::<Mutex<BrowserSession>>();
    let mut session = state.lock().unwrap();
    let id = browser.identifier();
    let Some(task) = session
        .pages
        .iter()
        .find(|p| p.id == id)
        .and_then(|p| p.owner)
    else {
        return ReturnValue::CONTINUE;
    };
    let address = CefString::from(&request.url()).to_string();
    let hop = session.tasks.redirects.remove(&request.identifier());
    let until = hop.max(session.tasks.cooldown(&address));
    let Some(until) = until.filter(|t| *t > SystemTime::now()) else {
        return ReturnValue::CONTINUE;
    };
    let Some(callback) = callback else {
        return ReturnValue::CANCEL;
    };
    let wait = Wait {
        app: app.clone(),
        page: TaskPage { task, id },
        address,
        hop,
        native,
        callback: callback.clone(),
    };
    if wait.schedule(until) {
        ReturnValue::CONTINUE_ASYNC
    } else {
        ReturnValue::CANCEL
    }
}

#[derive(Clone)]
struct Wait {
    app: AppHandle,
    page: TaskPage,
    address: String,
    hop: Option<SystemTime>,
    native: Option<native::Shared>,
    callback: Callback,
}

impl Wait {
    fn schedule(&self, until: SystemTime) -> bool {
        // Recheck ownership and cancellation even for a very long Retry-After.
        let ms = until
            .duration_since(SystemTime::now())
            .unwrap_or_default()
            .as_millis();
        post_delayed_task(
            ThreadId::IO,
            Some(&mut Resume::new(self.clone())),
            ms.min(100) as i64 + 1,
        ) != 0
    }

    fn resume(&self) {
        let state = self.app.state::<Mutex<BrowserSession>>();
        let mut session = state.lock().unwrap();
        let active = session.tasks.status(self.page.task) == Ok(TaskStatus::Active)
            && session.held(self.page).is_ok()
            && self
                .native
                .as_ref()
                .is_none_or(|pending| !pending.lock().unwrap().cancelled);
        let until = self.hop.max(session.tasks.cooldown(&self.address));
        drop(session);
        if !active {
            self.callback.cancel();
        } else if let Some(until) = until.filter(|t| *t > SystemTime::now()) {
            if !self.schedule(until) {
                self.callback.cancel();
            }
        } else {
            self.callback.cont();
        }
    }
}

wrap_task! {
    struct Resume { wait: Wait }
    impl Task {
        fn execute(&self) { self.wait.resume(); }
    }
}
