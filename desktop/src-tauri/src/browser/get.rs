use super::BrowserSession;
use ai4ld_core::browser::{
    GetCancellation, GetCommand, GetId, GetOutcome, GetReply, GetResponse, MAX_GET_BYTES,
};
use cef::{sys::cef_urlrequest_flags_t as Flags, *};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};
use tauri::{AppHandle, Manager};

#[derive(Default)]
pub(super) struct Requests {
    pub(super) active: HashMap<GetId, Urlrequest>,
    completed: VecDeque<(GetId, GetOutcome)>,
}

impl BrowserSession {
    pub fn get(app: &AppHandle, action: GetCommand) -> Result<GetReply, String> {
        let state = app.state::<Mutex<Self>>();
        let session = state.lock().unwrap();
        if !session.ready() {
            return Err("浏览器尚未就绪或正在退出".into());
        }
        match action {
            GetCommand::Cancel(id) => {
                if let Some(handle) = session.gets.active.get(&id).cloned() {
                    drop(session);
                    // Cancel can synchronously enter OnRequestComplete.
                    handle.cancel();
                    Ok(GetReply::Cancellation(GetCancellation::Accepted))
                } else if session.gets.completed.iter().any(|(key, _)| *key == id) {
                    Ok(GetReply::Cancellation(GetCancellation::AlreadyFinished))
                } else {
                    Err("未找到 GET 记录".into())
                }
            }
            GetCommand::Poll(id) => {
                if session.gets.active.contains_key(&id) {
                    return Ok(GetReply::Pending);
                }
                session
                    .gets
                    .completed
                    .iter()
                    .find(|(key, _)| *key == id)
                    .map(|(_, outcome)| GetReply::Complete(outcome.clone()))
                    .ok_or_else(|| "未找到 GET 记录".into())
            }
            GetCommand::Start { id, url, limit } => {
                if session.ending.is_some() {
                    return Err("正在结束浏览器会话".into());
                }
                if limit > MAX_GET_BYTES {
                    return Err(format!("GET 响应大小上限不能超过 {MAX_GET_BYTES} 字节"));
                }
                let url = tauri::Url::parse(&url).map_err(|e| e.to_string())?;
                if !matches!(url.scheme(), "https" | "http") || url.as_str().len() > 65536 {
                    return Err("需要有效的 HTTP 或 HTTPS 网址".into());
                }
                if session.gets.active.contains_key(&id)
                    || session.gets.completed.iter().any(|(key, _)| *key == id)
                {
                    return Err("GET 已发起".into());
                }
                let mut context = session.context.clone().ok_or("浏览器尚未就绪")?;
                drop(session);
                let mut request = request_create().ok_or("无法创建 GET 请求")?;
                request.set_url(Some(&url.as_str().into()));
                request.set_method(Some(&"GET".into()));
                request.set_flags(
                    (Flags::UR_FLAG_STOP_ON_REDIRECT
                        | Flags::UR_FLAG_NO_RETRY_ON_5XX
                        | Flags::UR_FLAG_ALLOW_STORED_CREDENTIALS)
                        .0 as i32,
                );
                let mut client = NativeGet::new(
                    app.clone(),
                    id,
                    limit,
                    Arc::new(Mutex::new(Some(Vec::new()))),
                );
                let handle =
                    urlrequest_create(Some(&mut request), Some(&mut client), Some(&mut context))
                        .ok_or("无法发起 GET 请求")?;
                state.lock().unwrap().gets.active.insert(id, handle);
                Ok(GetReply::Started)
            }
        }
    }
}

wrap_urlrequest_client! {
    struct NativeGet { app: AppHandle, id: GetId, limit: usize, body: Arc<Mutex<Option<Vec<u8>>>> }
    impl UrlrequestClient {
        fn on_download_data(&self, request: Option<&mut Urlrequest>, data: *const u8, len: usize) {
            if len == 0 { return }
            let mut body = self.body.lock().unwrap();
            let Some(bytes) = body.as_mut() else { return };
            if len > self.limit - bytes.len() {
                *body = None;
                drop(body);
                if let Some(request) = request { request.cancel(); }
                return;
            }
            // CEF owns this chunk for the duration of OnDownloadData.
            bytes.extend_from_slice(unsafe { std::slice::from_raw_parts(data, len) });
        }

        fn on_request_complete(&self, request: Option<&mut Urlrequest>) {
            let outcome = match (request, self.body.lock().unwrap().take()) {
                (_, None) => GetOutcome::TooLarge,
                // CEF reports STOP_ON_REDIRECT as a cancelled request with
                // the resolved target in Response::url. A 3xx without a
                // Location is an ordinary complete HTTP response.
                (Some(request), _) if request.request_status() == UrlrequestStatus::CANCELED
                    && let Some(response) = request.response()
                    && matches!(response.status(), 301 | 302 | 303 | 307 | 308)
                    && !CefString::from(&response.header_by_name(Some(&"Location".into()))).to_string().is_empty()
                    => GetOutcome::Redirect {
                        status: response.status(),
                        location: CefString::from(&response.url()).to_string(),
                    },
                (Some(request), Some(body)) if request.request_status() == UrlrequestStatus::SUCCESS
                    && let Some(response) = request.response() => GetOutcome::Response(GetResponse {
                        status: response.status(),
                        url: CefString::from(&response.url()).to_string(),
                        body,
                    }),
                (Some(request), _) if request.request_status() == UrlrequestStatus::CANCELED => GetOutcome::Cancelled,
                (Some(request), _) => GetOutcome::Failed(format!("{:?}", request.request_error())),
                _ => GetOutcome::Failed("无法取得原生请求".into()),
            };
            let state = self.app.state::<Mutex<BrowserSession>>();
            let mut session = state.lock().unwrap();
            session.gets.active.remove(&self.id);
            if session.gets.completed.len() >= 16 { session.gets.completed.pop_front(); }
            session.gets.completed.push_back((self.id, outcome));
            drop(session);
            BrowserSession::settled(&self.app);
        }
    }
}
