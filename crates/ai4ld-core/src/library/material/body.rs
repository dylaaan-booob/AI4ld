use super::*;
use crate::{
    access::prepare::{self, AccessEvidence, RecordRecovery, Recovery},
    browser::{
        BrowserClient,
        task::{InterventionAction, InterventionId, InterventionRevision, Native},
        transfer::{Command, Outcome, Response, Source, Status, TransferRequest},
    },
    library::completion::web::Article,
    provider::CancellationToken,
};
use std::time::Duration;

#[derive(Serialize, Deserialize)]
pub struct BodyDownload {
    pub paper_id: Uuid,
    pub article: Article,
    pub source: Source,
    /// Only a version established by the candidate provider. The current
    /// bibliography alone says nothing about the version of this file.
    pub version: Option<String>,
}

pub struct CurrentResponse<'a> {
    pub response: &'a Response,
    pub redirects: &'a [Response],
    pub file: &'a mut File,
}

enum CheckedBody {
    Pdf(Identity, Option<String>),
    Login(Identity),
}

impl BodyDownload {
    pub(crate) fn target(&self) -> Target {
        Target::New {
            paper_id: self.paper_id,
            kind: Kind::Body,
        }
    }
}

impl Library {
    #[tokio::main(flavor = "current_thread")]
    pub async fn respond_material(
        &self,
        id: Uuid,
        request: InterventionId,
        revision: InterventionRevision,
        action: InterventionAction,
    ) -> Result<InterventionId> {
        let task = self.acquisition_status(id)?;
        if task.state != State::Running
            || task.cancel_requested
            || !task
                .intervention
                .is_some_and(|p| p.id == request && p.revision == revision)
            || matches!(action, InterventionAction::Cancel)
        {
            return Err(Error::new(
                ErrorKind::AccessConflict,
                "介入请求已更新或结束，请重新查看材料任务",
                &self.path,
            ));
        }
        BrowserClient::existing()
            .await
            .map_err(|_| Error::new(ErrorKind::Runtime, "无法连接原桌面宿主", &self.path))?
            .respond_at(request, revision, action)
            .await
            .map_err(|_| {
                Error::new(
                    ErrorKind::Runtime,
                    "无法确认介入操作，请查看材料任务与反馈",
                    &self.path,
                )
            })?;
        Ok(request)
    }

    /// Called on the execution service's blocking worker. Consume the actual
    /// response while its private output is pinned. Never persist its URL.
    pub fn download_body(
        &self,
        id: Uuid,
        request: BodyDownload,
        inspect: impl FnMut(CurrentResponse<'_>),
    ) -> Result<Report<Material>> {
        self.execute_body(id, request, || {}, inspect)
    }

    pub(crate) fn execute_body(
        &self,
        id: Uuid,
        request: BodyDownload,
        accepted: impl FnOnce(),
        mut inspect: impl FnMut(CurrentResponse<'_>),
    ) -> Result<Report<Material>> {
        self.execute_acquisition(id, request.target(), accepted, |db, task| {
            let version = request.article.version.clone();
            task.article = Some(Box::new(request.article));
            self.check_body_access(db, task)?;
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| Error::io(&self.path, e))?;
            let host = runtime
                .block_on(BrowserClient::connect())
                .map_err(|_| Error::new(ErrorKind::Runtime, "桌面宿主不可用", &self.path))?;
            let mut recovery = RecordRecovery::new(&host, task.paper_id, &version);
            if let Source::Native(action) = &request.source {
                task.transfer = Transfer::NotStarted;
                self.save_acquisition(db, task)?;
                runtime.block_on(self.before_action(db, task, &host, action, &mut recovery))?;
                self.check_body_access(db, task)?;
                task.transfer = Transfer::Running;
                self.save_acquisition(db, task)?;
            }
            let mut source = request.source;
            loop {
                let repeatable = match &source {
                    Source::Get(get) => Some(get.clone()),
                    Source::Native(_) => None,
                };
                let output = self.private_output(task.paper_id)?;
                // The host can distinguish a slow owner from a dead one even
                // when the owner never acknowledges the terminal result.
                output.staging.try_lock().map_err(|e| {
                    cleanup_error(Error::io(&output.path, e.into()), output.clean_directory())
                })?;
                let result = runtime.block_on(self.receive_body(db, task, &host, &output, source));
                let (outcome, redirects) = match result {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        task.transfer = Transfer::Unconfirmed;
                        return Err(error);
                    }
                };
                task.writer_closed = outcome.writer_closed;
                task.transfer = match outcome.status {
                    Status::Completed => Transfer::Completed,
                    Status::Cancelled => Transfer::Cancelled,
                    Status::Failed | Status::WriteFailed => Transfer::Failed,
                    Status::Unconfirmed => Transfer::Unconfirmed,
                };
                let identity = outcome.file.map(|(device, inode)| Identity {
                    device: device as i64,
                    inode: inode as i64,
                });
                let verified = (|| {
                    let failed = |kind, message| Error::new(kind, message, &self.path);
                    match outcome.status {
                        Status::Completed if outcome.writer_closed => {}
                        Status::Cancelled => {
                            return Err(failed(ErrorKind::MaterialCancelled, "材料获取已取消"));
                        }
                        Status::Failed => {
                            return Err(failed(ErrorKind::InvalidBody, "正文传输失败"));
                        }
                        Status::Unconfirmed => {
                            return Err(failed(ErrorKind::Runtime, "无法确认正文传输终态"));
                        }
                        _ => {
                            return Err(failed(
                                ErrorKind::MaterialCopyFailed,
                                "正文写入或关闭失败",
                            ));
                        }
                    }
                    let (Some(identity), Some(response)) = (identity, outcome.response) else {
                        return Err(failed(ErrorKind::InvalidBody, "缺少正文响应或文件归属"));
                    };
                    let mut file = File::options()
                        .read(true)
                        .custom_flags(libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK)
                        .open(&output.path)
                        .map_err(|e| Error::io(&output.path, e))?;
                    let meta = file.metadata().map_err(|e| Error::io(&output.path, e))?;
                    if !meta.is_file()
                        || Identity::of(&meta) != identity
                        || meta.len() != task.bytes
                    {
                        return Err(failed(
                            ErrorKind::MaterialPublicationFailed,
                            "正文输出身份或长度已改变",
                        ));
                    }
                    use std::os::unix::fs::FileExt;
                    let mut prefix = [0; 5];
                    if !(200..300).contains(&response.status)
                        || file.read_exact_at(&mut prefix, 0).is_err()
                        || &prefix != b"%PDF-"
                    {
                        let login = blocking_login(&file);
                        inspect(CurrentResponse {
                            response: &response,
                            redirects: &redirects,
                            file: &mut file,
                        });
                        if login {
                            return Ok(CheckedBody::Login(identity));
                        }
                        return Err(failed(ErrorKind::InvalidBody, "响应不是可用的正文 PDF"));
                    }
                    if response.status == 206
                        && response.headers.iter().any(|(name, value)| {
                            name.eq_ignore_ascii_case("content-range")
                                && strict_subrange(value) == Some(true)
                        })
                    {
                        return Err(failed(ErrorKind::InvalidBody, "仅收到正文的一部分"));
                    }
                    let source = reqwest::Url::parse(&response.url)
                        .ok()
                        .filter(|u| matches!(u.scheme(), "http" | "https"))
                        .map(|u| u.origin().ascii_serialization());
                    Ok(CheckedBody::Pdf(identity, source))
                })();
                let (identity, source) = match verified {
                    Ok(CheckedBody::Pdf(id, origin)) => (id, origin),
                    Ok(CheckedBody::Login(id)) => {
                        output.clean(id)?;
                        let Some(get) = repeatable else {
                            return Err(Error::new(
                                ErrorKind::AccessConflict,
                                "正文动作已派发，响应要求认证，未重放",
                                &self.path,
                            ));
                        };
                        // Temporary grants go back to discovery for a fresh entry.
                        if crate::access::url::sensitive(&get.url) {
                            return Err(Error::new(
                                ErrorKind::InvalidBody,
                                "临时正文入口需要更新",
                                &self.path,
                            ));
                        }
                        runtime.block_on(self.recover_body(db, task, &mut recovery))?;
                        task.bytes = 0;
                        task.total = None;
                        task.writer_closed = false;
                        task.transfer = Transfer::Running;
                        self.save_acquisition(db, task)?;
                        source = Source::Get(get);
                        continue;
                    }
                    Err(error) if task.transfer == Transfer::Unconfirmed => return Err(error),
                    Err(error) => {
                        return Err(cleanup_error(
                            error,
                            match identity {
                                Some(id) => output.clean(id),
                                None => output.clean_directory(),
                            },
                        ));
                    }
                };
                let item = Material {
                    paper_id: task.paper_id,
                    material_id: task.material_id,
                    original_id: output.id,
                    kind: Kind::Body,
                    filename: "body.pdf".into(),
                    version: request.version,
                    is_pdf: true,
                    acquisition: "download".into(),
                    source,
                    availability: Availability::Missing,
                    path: None,
                };
                return self.publish_original(db, task, output, identity, item);
            }
        })
    }

    async fn before_action(
        &self,
        db: &Connection,
        task: &mut Acquisition,
        host: &BrowserClient,
        action: &Native,
        recovery: &mut RecordRecovery<'_>,
    ) -> Result<()> {
        let unavailable = || {
            Error::new(
                ErrorKind::AccessConflict,
                "无法确认正文动作的原文档",
                &self.path,
            )
        };
        let observe = || crate::library::completion::web::body_landing(host, action);
        // Only a read of the same live document precedes the first dispatch.
        // Never send a second action to recover a response to the first one.
        let mut landing = observe().await.map_err(|_| unavailable())?;
        if landing == "login" {
            self.recover_body(db, task, recovery).await?;
            landing = observe().await.map_err(|_| unavailable())?;
            if !matches!(landing.as_str(), "authentication" | "target") {
                return Err(Error::new(
                    ErrorKind::AccessConflict,
                    "服务准备后原文档仍不可用",
                    &self.path,
                ));
            }
        }
        if landing != "authentication" {
            return Ok(());
        }
        self.check_body_access(db, task)?;
        let page = action.page;
        let request = host
            .request_intervention(page, &action.document, "获取正文", "请研究者在原页完成验证")
            .await
            .map_err(|_| unavailable())?;
        let result = async {
            loop {
                self.check_body_access(db, task)?;
                let active = host
                    .interventions(page.task)
                    .await
                    .map_err(|_| unavailable())?
                    .into_iter()
                    .find(|r| r.id == request.id && r.page == page)
                    .ok_or_else(|| {
                        Error::new(ErrorKind::MaterialCancelled, "正文验证已取消", &self.path)
                    })?;
                let pending = prepare::Pending::from(active.clone());
                if task.intervention.as_ref() != Some(&pending) {
                    task.intervention = Some(pending);
                    self.save_acquisition(db, task)?;
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
                let passed = observe().await.map_err(|_| unavailable())? == "target";
                if !passed && !active.review_requested {
                    continue;
                }
                if host.resolve_intervention(&active, passed).await.is_ok() && passed {
                    return Ok(());
                }
            }
        }
        .await;
        task.intervention = None;
        if result.is_err() {
            let _ = host.withdraw_intervention(request.id).await;
        }
        result
    }

    fn check_body_access(&self, db: &Connection, task: &Acquisition) -> Result<()> {
        if self.cancel_requested(db, task.acquisition_id)? {
            return Err(Error::new(
                ErrorKind::MaterialCancelled,
                "材料获取已取消",
                &self.path,
            ));
        }
        self.check_article(db, task)
    }

    async fn recover_body(
        &self,
        db: &Connection,
        task: &mut Acquisition,
        recovery: &mut RecordRecovery<'_>,
    ) -> Result<()> {
        self.check_body_access(db, task)?;
        self.save_acquisition(db, task)?;
        let stop = CancellationToken::new();
        let id = task.acquisition_id;
        let mut saved = Ok(());
        let result = {
            let preparing = recovery.observe(
                AccessEvidence::AuthenticationRequired,
                None,
                stop.clone(),
                |status| {
                    task.intervention = status
                        .latest
                        .as_ref()
                        .and_then(|a| a.interventions.first())
                        .cloned();
                    if saved.is_ok() {
                        saved = self.save_acquisition(db, task);
                        if saved.is_err() {
                            stop.cancel();
                        }
                    }
                },
            );
            tokio::pin!(preparing);
            loop {
                tokio::select! {
                    result = &mut preparing => break result,
                    _ = tokio::time::sleep(Duration::from_millis(75)), if !stop.is_cancelled() => {
                        if self.cancel_requested(db, id).unwrap_or(true) {
                            // Keep polling the same demand until the host acknowledges withdrawal.
                            stop.cancel();
                        }
                    }
                }
            }
        };
        task.intervention = None;
        saved?;
        self.check_body_access(db, task)?;
        let reason = match result? {
            Recovery::Resume(_) => return Ok(()),
            Recovery::NoDefault(ids) if ids.is_empty() => "目标出版记录没有默认访问服务",
            Recovery::NoDefault(_) => "目标出版记录匹配多个访问服务，请先核对来源映射",
            Recovery::NotResumed(status) => match status.latest.map(|a| a.result) {
                Some(prepare::Outcome::Failed {
                    reason: Some(prepare::SchoolStop::CarsiSessionExpired),
                    ..
                }) => "CARSI 资源访问会话已失效，已停止恢复",
                Some(prepare::Outcome::Cancelled | prepare::Outcome::Cancelling) => {
                    return Err(Error::new(
                        ErrorKind::MaterialCancelled,
                        "服务准备已取消",
                        &self.path,
                    ));
                }
                _ => "未能完成服务准备",
            },
            _ => "服务准备后正文仍要求认证，已停止恢复",
        };
        Err(Error::new(ErrorKind::AccessConflict, reason, &self.path))
    }

    pub(super) fn check_article(&self, db: &Connection, task: &Acquisition) -> Result<()> {
        let Some(expected) = task.article.as_ref() else {
            return Ok(());
        };
        let paper = crate::library::read_paper(db, task.paper_id).map_err(|e| self.problem(e))?;
        let current = Article::current(&paper);
        // A DOI may be learned later for the same native release. Neither a
        // changed article address nor a new note selects a new publication.
        let same_revision = match (&expected.revision, &current.revision) {
            (None, None) => true,
            (Some(old), Some(new)) => {
                old.record == new.record
                    && old.version == new.version
                    && !matches!((&old.doi,&new.doi),(Some(a),Some(b)) if a!=b)
            }
            _ => false,
        };
        if current.version != expected.version
            || current.preprint != expected.preprint
            || !same_revision
        {
            return Err(Error::new(
                ErrorKind::MaterialAssociationFailed,
                "正文对应的出版记录或修订已过期",
                &self.path,
            ));
        }
        Ok(())
    }

    async fn receive_body(
        &self,
        db: &Connection,
        task: &mut Acquisition,
        host: &BrowserClient,
        output: &PrivateOutput,
        source: Source,
    ) -> Result<(Outcome, Vec<Response>)> {
        let id = output.id;
        let mut cmd = Command::Start(TransferRequest {
            id,
            path: output.path.clone(),
            source,
        });
        let mut cancelled = false;
        loop {
            let snapshot = host.transfer(cmd).await.map_err(|_| {
                Error::new(
                    ErrorKind::Runtime,
                    "无法确认桌面宿主的正文传输结果，保留现场",
                    &self.path,
                )
            })?;
            if (task.bytes, task.total) != (snapshot.bytes, snapshot.total) {
                task.bytes = snapshot.bytes;
                task.total = snapshot.total;
                self.save_acquisition(db, task)?;
            }
            if let Some(outcome) = snapshot.outcome {
                let _ = host.transfer(Command::Release(id)).await;
                return Ok((outcome, snapshot.redirects));
            }
            if !cancelled && self.cancel_requested(db, task.acquisition_id)? {
                cancelled = true;
                cmd = Command::Cancel(id);
            } else {
                tokio::time::sleep(Duration::from_millis(75)).await;
                cmd = Command::Poll(id);
            }
        }
    }
}

// Only a well-formed single range that positively identifies an incomplete
// representation rules out the response. This is not a range assembler.
fn strict_subrange(value: &str) -> Option<bool> {
    let (unit, range) = value.trim().split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (bounds, total) = range.split_once('/')?;
    let (start, end) = bounds.split_once('-')?;
    let number = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| s.parse::<u64>().ok())
            .flatten()
    };
    let (start, end, total) = (number(start)?, number(end)?, number(total)?);
    Some(start <= end && end < total && (start > 0 || end + 1 < total))
}

fn blocking_login(file: &File) -> bool {
    use scraper::{Html, Selector};
    use std::os::unix::fs::FileExt;
    let mut prefix = vec![0; 64 * 1024];
    let Ok(len) = file.read_at(&mut prefix, 0) else {
        return false;
    };
    let data = prefix[..len].trim_ascii_start();
    if !data.starts_with(b"<") {
        return false;
    }
    let html = Html::parse_document(&String::from_utf8_lossy(data));
    let is_login = |text: String| {
        matches!(
            text.trim().to_lowercase().as_str(),
            "sign in" | "log in" | "login" | "authentication required" | "登录" | "统一身份认证"
        )
    };
    let heading = Selector::parse("title, body > h1, main > h1").unwrap();
    let content = Selector::parse("article, main, [role=main]").unwrap();
    let h1 = Selector::parse("h1, h2").unwrap();
    let password =
        Selector::parse("body > form input[type=password], main > form input[type=password]")
            .unwrap();
    html.select(&heading).any(|e| is_login(e.text().collect()))
        && html.select(&password).next().is_some()
        && !html.select(&content).any(|area| {
            area.text().any(|t| !t.trim().is_empty())
                && !area.select(&h1).any(|e| is_login(e.text().collect()))
        })
}
