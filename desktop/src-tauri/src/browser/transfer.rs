//! Keep a terminal result until the execution service has received it. A
//! session cancellation requests native cancellation and waits for finish().
use super::BrowserSession;
use ai4ld_core::browser::transfer::*;
use std::{collections::HashMap, io, path::Path, sync::Mutex};
use tauri::{AppHandle, Manager};

type Cancel = Box<dyn FnOnce() + Send>;
#[derive(Default)]
pub(super) struct Transfer {
    snapshot: Snapshot,
    cancel: Option<Cancel>,
    site: Option<String>,
    worker: Option<cef::Thread>,
    owner_lost: bool,
}

impl Transfer {
    pub(super) fn active(&self) -> bool {
        self.snapshot.outcome.is_none()
    }
    pub(super) fn cancel(&mut self) -> Option<Cancel> {
        self.cancel.take()
    }
    pub(super) fn site(&self) -> Option<String> {
        self.site.clone()
    }
}

pub(super) type Transfers = HashMap<Uuid, Transfer>;

#[derive(Clone)]
pub(super) struct Receiver {
    app: AppHandle,
    id: Uuid,
}

impl Receiver {
    // The service holds an exclusive lock on this transfer's private
    // directory. A crash releases it without requiring a heartbeat timeout.
    fn watch_owner(&self, path: &Path) -> io::Result<()> {
        let directory = std::fs::File::open(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        let app = self.app.clone();
        let id = self.id;
        std::thread::Builder::new()
            .name("material owner".into())
            .spawn(move || {
                let _ = directory.lock_shared();
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    let state = handle.state::<Mutex<BrowserSession>>();
                    let mut session = state.lock().unwrap();
                    let Some(t) = session.transfers.get_mut(&id) else {
                        return;
                    };
                    if t.active() {
                        t.owner_lost = true;
                        let cancel = t.cancel();
                        drop(session);
                        if let Some(stop) = cancel {
                            stop();
                        }
                    } else {
                        session.transfers.remove(&id);
                        drop(session);
                        BrowserSession::settled(&handle);
                    }
                });
            })?;
        Ok(())
    }

    pub(super) fn on_cancel(&self, f: impl FnOnce() + Send + 'static) {
        self.app
            .state::<Mutex<BrowserSession>>()
            .lock()
            .unwrap()
            .transfers
            .get_mut(&self.id)
            .unwrap()
            .cancel = Some(Box::new(f));
    }

    pub(super) fn cooldown(&self, url: &str) -> Option<std::time::SystemTime> {
        self.app
            .state::<Mutex<BrowserSession>>()
            .lock()
            .unwrap()
            .tasks
            .cooldown(url)
    }

    pub(super) fn observe(&self, url: &str, response: &cef::Response) {
        use cef::ImplResponse;
        if !matches!(response.status(), 429 | 503) {
            return;
        }
        if let Some(until) = super::task::limits::retry_header(response) {
            self.app
                .state::<Mutex<BrowserSession>>()
                .lock()
                .unwrap()
                .tasks
                .remember(url, until);
        }
    }

    pub(super) fn redirect(&self, head: Response) {
        let state = self.app.state::<Mutex<BrowserSession>>();
        let mut session = state.lock().unwrap();
        if let Some(t) = session.transfers.get_mut(&self.id).filter(|t| t.active()) {
            t.snapshot.redirects.push(head);
        }
    }

    pub(super) fn progress(&self, bytes: u64, total: Option<u64>) {
        let state = self.app.state::<Mutex<BrowserSession>>();
        let mut session = state.lock().unwrap();
        if let Some(t) = session.transfers.get_mut(&self.id).filter(|t| t.active()) {
            t.snapshot.bytes = bytes;
            t.snapshot.total = total;
        }
    }

    pub(super) fn finish(&self, outcome: Outcome) {
        self.finish_with_context(outcome, None)
    }

    pub(super) fn finish_with_context(&self, outcome: Outcome, access_context: Option<u64>) {
        let app = self.app.clone();
        let id = self.id;
        let _ = self.app.run_on_main_thread(move || {
            let state = app.state::<Mutex<BrowserSession>>();
            let mut session = state.lock().unwrap();
            let Some(t) = session.transfers.get_mut(&id).filter(|t| t.active()) else {
                return;
            };
            t.snapshot.access_context = access_context;
            t.snapshot.outcome = Some(outcome);
            let resources = (t.cancel.take(), t.worker.take());
            if t.owner_lost {
                session.transfers.remove(&id);
            }
            drop(session);
            drop(resources);
            BrowserSession::settled(&app);
        });
    }
}

impl BrowserSession {
    pub fn transfer(app: &AppHandle, cmd: Command) -> Result<Snapshot, String> {
        let state = app.state::<Mutex<Self>>();
        let mut session = state.lock().unwrap();
        match cmd {
            Command::Start(TransferRequest { id, path, source }) => {
                if session.ending.is_some() || session.transfers.contains_key(&id) {
                    return Err("正在结束会话或传输标识重复".into());
                }
                let context = session.context.clone().ok_or("浏览器尚未就绪")?;
                let receiver = Receiver {
                    app: app.clone(),
                    id,
                };
                receiver
                    .watch_owner(&path)
                    .map_err(|_| "无法确认传输目录")?;
                session.transfers.insert(id, Transfer::default());
                drop(session);
                let start = match source {
                    Source::Native(action) => {
                        super::task::native::start(app, receiver.clone(), path, action)
                    }
                    Source::Get(get) => {
                        let site = tauri::Url::parse(&get.url)
                            .ok()
                            .and_then(|url| url.host_str().map(str::to_owned));
                        state.lock().unwrap().transfers.get_mut(&id).unwrap().site = site;
                        super::stream::start(context, receiver.clone(), path, get).map(|worker| {
                            state.lock().unwrap().transfers.get_mut(&id).unwrap().worker =
                                Some(worker);
                        })
                    }
                };
                if start.is_err() {
                    receiver.finish(Outcome {
                        status: Status::Failed,
                        file: None,
                        writer_closed: false,
                        response: None,
                    });
                }
                Ok(Snapshot::default())
            }
            Command::Cancel(id) | Command::Poll(id) => {
                let transfer = session.transfers.get_mut(&id).ok_or("未找到传输")?;
                let snapshot = transfer.snapshot.clone();
                if matches!(cmd, Command::Cancel(_))
                    && let Some(cancel) = transfer.cancel()
                {
                    drop(session);
                    cancel();
                }
                Ok(snapshot)
            }
            Command::Release(id) => {
                if session.transfers.get(&id).is_some_and(|t| !t.active()) {
                    session.transfers.remove(&id);
                    drop(session);
                    BrowserSession::settled(app);
                }
                Ok(Snapshot::default())
            }
        }
    }
}

pub(super) struct Output {
    file: std::fs::File,
    identity: (u64, u64),
    bytes: u64,
}

impl Output {
    pub(super) fn create(path: &Path) -> io::Result<Self> {
        let (file, identity) = ai4ld_core::library::material::create_transfer_output(path)?;
        Ok(Self {
            file,
            identity,
            bytes: 0,
        })
    }

    pub(super) fn bytes(&self) -> u64 {
        self.bytes
    }

    pub(super) fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        use io::Write;
        #[cfg(feature = "desktop-test")]
        if Path::new("fail-write").is_file() {
            return Err(io::Error::other("injected transfer write failure"));
        }
        self.file.write_all(bytes)?;
        self.bytes += bytes.len() as u64;
        Ok(())
    }

    pub(super) fn finish(self, status: Status, response: Option<Response>) -> Outcome {
        let flushed = status != Status::Completed || self.file.sync_all().is_ok();
        let writer_closed = ai4ld_core::library::material::close_writer(self.file).is_ok();
        // Always close the real descriptor before simulating the failing return.
        #[cfg(feature = "desktop-test")]
        let writer_closed = writer_closed && !Path::new("fail-close").is_file();
        let status = if flushed && writer_closed {
            status
        } else {
            Status::WriteFailed
        };
        Outcome {
            status,
            file: Some(self.identity),
            writer_closed,
            response,
        }
    }
}
