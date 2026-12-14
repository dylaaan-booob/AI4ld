//! URLRequest callbacks run on the originating CEF thread. A synchronous
//! write per borrowed chunk bounds buffering without blocking the UI.
use super::transfer::{Output, Receiver};
use ai4ld_core::browser::transfer::{Get, Outcome, Response as Head, Status};
use cef::{sys::cef_urlrequest_flags_t as Flags, *};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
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
    let mut task = Start::new(
        context,
        receiver.clone(),
        path,
        Arc::new(get),
        handle.clone(),
    );
    if runner.post_task(Some(&mut task)) == 0 {
        return Err("无法派发传输".into());
    }
    receiver.on_cancel(move || {
        runner.post_task(Some(&mut Cancel::new(handle)));
    });
    Ok(thread)
}

wrap_task! {
    struct Cancel { handle: Handle }
    impl Task {
        fn execute(&self){
            let request=self.handle.lock().unwrap().take();
            if let Some(request)=request {request.cancel();}
        }
    }
}

struct State {
    output: Option<Output>,
    total: Option<u64>,
    failed: bool,
}

wrap_task! {
    struct Start { context:RequestContext, receiver:Receiver,path:PathBuf,get:Arc<Get>,handle:Handle }
    impl Task {
        fn execute(&self){
            let Ok(output)=Output::create(&self.path) else {
                self.receiver.finish(Outcome{status:Status::WriteFailed,file:None,response:None,writer_closed:false});
                return
            };
            let state=Arc::new(Mutex::new(State{output:Some(output),total:None,failed:false}));
            let mut context=self.context.clone();
            let mut client=Stream::new(self.receiver.clone(),state.clone(),self.handle.clone());
            let handle=request_create().and_then(|mut request|{
                request.set_url(Some(&self.get.url.as_str().into()));
                request.set_method(Some(&"GET".into()));
                request.set_flags((Flags::UR_FLAG_STOP_ON_REDIRECT
                    | Flags::UR_FLAG_NO_RETRY_ON_5XX
                    | Flags::UR_FLAG_ALLOW_STORED_CREDENTIALS).0 as i32);
                urlrequest_create(Some(&mut request),Some(&mut client),Some(&mut context))
            });
            if handle.is_none() {
                if let Some(output)=state.lock().unwrap().output.take() {
                    self.receiver.finish(output.finish(Status::Failed,None));
                }
            } else {
                *self.handle.lock().unwrap()=handle;
            }
        }
    }
}

wrap_urlrequest_client! {
    struct Stream { receiver:Receiver,state:Arc<Mutex<State>>,handle:Handle }
    impl UrlrequestClient {
        fn on_download_progress(&self,_request:Option<&mut Urlrequest>,_current:i64,total:i64){
            self.state.lock().unwrap().total=u64::try_from(total).ok();
        }
        fn on_download_data(&self,request:Option<&mut Urlrequest>,data:*const u8,len:usize){
            if len==0 {return}
            let mut state=self.state.lock().unwrap();
            let Some(output)=state.output.as_mut() else{return};
            // SAFETY: CEF lends this chunk until the callback returns.
            if output.write(unsafe{std::slice::from_raw_parts(data,len)}).is_err(){
                state.failed=true;
                drop(state);
                if let Some(request)=request { request.cancel(); }
                return;
            }
            self.receiver.progress(output.bytes(),state.total);
        }
        fn on_request_complete(&self,request:Option<&mut Urlrequest>){
            self.handle.lock().unwrap().take();
            let mut state=self.state.lock().unwrap();
            let Some(output)=state.output.take() else{return};
            let head=request.as_ref().and_then(|r| {
                let response=r.response()?;
                let mut headers=CefStringMultimap::new();
                response.header_map(Some(&mut headers));
                Some(Head{
                    url:CefString::from(&response.url()).to_string(),status:response.status(),
                    headers:headers.into_iter().flat_map(|(k,values)|values.into_iter().map(move|v|(k.clone(),v))).collect(),
                    cached:r.response_was_cached()!=0,
                })
            });
            let status=match request {
                _ if state.failed=>Status::WriteFailed,
                Some(r) if r.request_status()==UrlrequestStatus::SUCCESS=>Status::Completed,
                Some(r) if r.request_status()==UrlrequestStatus::CANCELED=>Status::Cancelled,
                _=>Status::Failed,
            };
            self.receiver.progress(output.bytes(),state.total);
            self.receiver.finish(output.finish(status,head));
        }
    }
}
