//! A batch owns one ordinary call per service. The shared work, native
//! settlement and session impact remain those of each individual call.
use super::*;

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Command {
    Submit {
        services: Vec<(Uuid, Uuid)>,
        deadline: Option<SystemTime>,
    },
    Retry {
        id: Uuid,
        deadline: Option<SystemTime>,
    },
    Progress {
        id: Uuid,
    },
    Cancel {
        id: Uuid,
    },
}

#[derive(Serialize, Deserialize)]
pub struct Report {
    pub batch_id: Option<Uuid>,
    pub settled: bool,
    pub items: Vec<Status>,
}

pub(super) struct Record {
    id: Uuid,
    generation: u64,
    // Capture the revision accepted for each call. A retry cannot silently
    // visit a different entry after an edit or a browser session reset.
    calls: Vec<(Uuid, Uuid)>,
    retried: bool,
}

impl State {
    fn unfinished(&self, id: Uuid) -> Result<Vec<(Uuid, Uuid)>> {
        let batch = self
            .batches
            .iter()
            .find(|b| b.id == id && b.generation == self.generation)
            .ok_or_else(unknown)?;
        if batch.retried {
            return Err(error(
                ErrorKind::AccessConflict,
                "此批次已经重试，请查看新批次",
            ));
        }
        let mut services = Vec::new();
        for &(call, revision) in &batch.calls {
            let (service, attempt) = &self.calls[&call];
            if !attempt.settled {
                return Err(error(
                    ErrorKind::AccessConflict,
                    "请等待整批准备结算后再重试",
                ));
            }
            if !matches!(attempt.result, Outcome::Opened { .. }) {
                services.push((*service, revision));
            }
        }
        if services.is_empty() {
            return Err(error(ErrorKind::AccessConflict, "本批次已全部打开"));
        }
        Ok(services)
    }
}

impl Command {
    pub fn submit(ids: Vec<Uuid>, timeout: Option<u64>) -> Result<Self> {
        let available = settings()?.services;
        let mut services = Vec::new();
        for id in ids {
            let current = available.iter().find(|s| s.id == id).ok_or_else(conflict)?;
            services.push((id, current.revision));
        }
        Ok(Self::Submit {
            services,
            deadline: timeout.map(|s| SystemTime::now() + Duration::from_secs(s.min(600))),
        })
    }
    async fn send(self, client: &BrowserClient) -> Result<Report> {
        match client.execute(BrowserCommand::Batch(self)).await {
            Ok(BrowserReply::Batch(result)) => *result,
            _ => Err(unknown()),
        }
    }
    pub async fn run(
        self,
        wait: bool,
        mut progress: impl FnMut(Option<Uuid>, &Status),
    ) -> Result<Report> {
        use tokio::signal::unix::{SignalKind, signal};
        let mut interrupt = signal(SignalKind::interrupt())
            .map_err(|_| error(ErrorKind::Runtime, "无法接收等待中断"))?;
        let waiting = matches!(self, Self::Progress { .. });
        let existing = !matches!(self, Self::Submit { .. });
        let client = if existing {
            BrowserClient::existing().await.map_err(|_| unknown())?
        } else {
            BrowserClient::connect()
                .await
                .map_err(|e| error(ErrorKind::Runtime, "无法连接桌面宿主").because(e))?
        };
        let mut report = self.send(&client).await?;
        if !wait {
            return Ok(report);
        }
        let id = report
            .batch_id
            .or_else(|| report.items.first()?.latest.as_ref().map(|a| a.id))
            .ok_or_else(unknown)?;
        let mut seen = HashMap::new();
        loop {
            for item in &report.items {
                let attempt = item.latest.as_ref().ok_or_else(unknown)?;
                if report.batch_id.is_none() && matches!(attempt.result, Outcome::Unconfirmed) {
                    return Err(unknown());
                }
                if seen.get(&attempt.id) != Some(attempt) {
                    progress(report.batch_id, item);
                    seen.insert(attempt.id, attempt.clone());
                }
            }
            // An unconfirmed native close cannot be retried or treated as
            // settled, but further polling cannot resolve it either.
            if report.items.iter().all(|item| {
                item.latest
                    .as_ref()
                    .is_some_and(|a| a.settled || matches!(a.result, Outcome::Unconfirmed))
            }) {
                return Ok(report);
            }
            tokio::select! {
                _=interrupt.recv()=>{
                    if waiting {
                        return Err(error(ErrorKind::Runtime,"已停止等待，托管准备未取消"));
                    }
                    return Self::Cancel{id}.send(&client).await;
                }
                _=tokio::time::sleep(Duration::from_millis(75))=>{
                    report=Self::Progress{id}.send(&client).await?;
                }
            }
        }
    }
}

#[tokio::main(flavor = "current_thread")]
pub async fn execute(
    command: Result<Command>,
    wait: bool,
    progress: impl FnMut(Option<Uuid>, &Status),
) -> Result<Report> {
    command?.run(wait, progress).await
}

impl Session {
    pub fn batch_ids(&self) -> Vec<String> {
        let state = self.0.lock().unwrap();
        state
            .batches
            .iter()
            .rev()
            .filter(|b| b.generation == state.generation && !b.retried)
            .map(|b| b.id.to_string())
            .collect()
    }

    pub async fn batch(&self, client: BrowserClient, command: Command) -> Result<Report> {
        let (batch_id, calls) = {
            let mut state = self.0.lock().unwrap();
            match command {
                Command::Submit { .. } | Command::Retry { .. } => {
                    let (services, deadline, origin) = match command {
                        Command::Submit { services, deadline } => (services, deadline, None),
                        Command::Retry { id, deadline } => {
                            (state.unfinished(id)?, deadline, Some(id))
                        }
                        _ => unreachable!(),
                    };
                    if services.is_empty() || state.ending {
                        return Err(error(
                            ErrorKind::AccessConflict,
                            "未选择服务或浏览器会话正在结束",
                        ));
                    }
                    let config = settings()?;
                    let current = config.services;
                    let mut selection = Vec::new();
                    let mut seen = std::collections::HashSet::new();
                    for (id, revision) in services {
                        if !seen.insert(id) {
                            return Err(error(ErrorKind::Config, "同一批次不能重复选择服务"));
                        }
                        let s = current
                            .iter()
                            .find(|s| s.id == id && s.revision == revision)
                            .ok_or_else(conflict)?;
                        state.check_work(id)?;
                        selection.push(s.clone());
                    }
                    if deadline.is_some_and(|d| d <= SystemTime::now()) {
                        return Err(error(ErrorKind::Runtime, "调用期限已到，未发起服务准备"));
                    }
                    let calls: Vec<_> = selection
                        .into_iter()
                        .map(|current| {
                            let revision = current.revision;
                            (
                                self.enqueue(
                                    &mut state,
                                    client.clone(),
                                    current,
                                    config.idp_entity_id.as_deref(),
                                    deadline,
                                    false,
                                ),
                                revision,
                            )
                        })
                        .collect();
                    let id = Uuid::new_v4();
                    if let Some(origin) = origin {
                        state
                            .batches
                            .iter_mut()
                            .find(|b| b.id == origin)
                            .unwrap()
                            .retried = true;
                    }
                    let generation = state.generation;
                    let ids = calls.iter().map(|c| c.0).collect::<Vec<_>>();
                    state.batches.push(Record {
                        id,
                        generation,
                        calls,
                        retried: false,
                    });
                    (Some(id), ids)
                }
                Command::Progress { id } | Command::Cancel { id } => {
                    let (batch, calls) = match state.batches.iter().find(|b| b.id == id) {
                        Some(batch) => (Some(id), batch.calls.iter().map(|c| c.0).collect()),
                        None if state.calls.contains_key(&id) => (None, vec![id]),
                        None => return Err(unknown()),
                    };
                    if matches!(command, Command::Cancel { .. }) {
                        for &call in &calls {
                            if batch.is_some()
                                && matches!(state.calls[&call].1.result, Outcome::Unconfirmed)
                            {
                                continue;
                            }
                            state.cancel(call, false)?;
                        }
                    }
                    (batch, calls)
                }
            }
        };
        let mut items = Vec::with_capacity(calls.len());
        for call in calls {
            items.push(
                self.handle(client.clone(), Request::new(call, Action::Progress)?)
                    .await?,
            );
        }
        let settled = items
            .iter()
            .all(|s| s.latest.as_ref().is_some_and(|a| a.settled));
        Ok(Report {
            batch_id,
            settled,
            items,
        })
    }
}
