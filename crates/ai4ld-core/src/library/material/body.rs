mod response;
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
use discovery::{BodyRecord, Candidate};
use std::{collections::VecDeque, time::Duration};

enum Progress {
    Published(Box<Report<Material>>),
    Next(Vec<Step>),
}

enum Resume {
    Login,
    Challenge(String, AccessReason),
}

struct Step {
    request: Candidate,
    attempt: Option<usize>,
    scope: (String, String),
    recover: Option<Resume>,
    defer: bool,
    history: response::History,
}

impl Step {
    fn start(request: Candidate) -> Self {
        let endpoint = match &request.source {
            Source::Get(get) => get.url.split(['?', '#']).next().unwrap().to_owned(),
            Source::Native(action) => action.url.clone(),
        };
        // A Crossref or Meta link can also be the very publisher endpoint
        // that a template later generates.
        let mut history = response::History::default();
        let raw = request.source.url();
        history.record(raw);
        let rule = match crate::library::PdfPlatform::from_url(raw) {
            Some(crate::library::PdfPlatform::Ieee(_)) => "R025".into(),
            Some(crate::library::PdfPlatform::Pii(_)) => "R024".into(),
            _ => request
                .evidence
                .as_ref()
                .map(|e| e.rule.clone())
                .unwrap_or_default(),
        };
        Self {
            request,
            attempt: None,
            scope: (rule, endpoint),
            recover: None,
            defer: false,
            history,
        }
    }
}

struct Batch {
    entries: VecDeque<Step>,
    ready: VecDeque<Step>,
    paused: VecDeque<Step>,
}

impl Batch {
    fn new(candidates: Vec<Candidate>, registrations: &mut discovery::Registrations) -> Self {
        Self {
            ready: VecDeque::new(),
            entries: discovery::ordered(candidates, registrations)
                .map(Step::start)
                .collect(),
            paused: VecDeque::new(),
        }
    }

    // Only reorder alternatives we already have. The host rechecks the
    // selected origin at dispatch, including after any redirect or recovery.
    fn available(&mut self, session: &BodySession<'_>) -> Option<Step> {
        use crate::browser::task::{TaskCommand, TaskReply};
        if self.ready.len() + self.entries.len() + self.paused.len() < 2 {
            return self.next();
        }
        let mut cooling = std::collections::HashMap::new();
        let mut waiting = VecDeque::new();
        let mut earliest = None;
        let chosen = loop {
            let Some(step) = self.next() else {
                break earliest.and_then(|(_, index)| waiting.remove(index));
            };
            let address = step.request.source.url();
            let Ok(url) = reqwest::Url::parse(address) else {
                break Some(step);
            };
            let origin = url.origin().ascii_serialization();
            let until = if let Some(until) = cooling.get(&origin) {
                *until
            } else if let Ok(TaskReply::CoolingUntil(until)) = session
                .runtime
                .block_on(session.host.task(TaskCommand::SiteCooldown(origin.clone())))
            {
                cooling.insert(origin, until);
                until
            } else {
                break Some(step);
            };
            if earliest.is_none_or(|(best, _)| until < best) {
                earliest = Some((until, waiting.len()));
            }
            waiting.push_back(step);
        };
        while let Some(step) = waiting.pop_back() {
            self.ready.push_front(step);
        }
        chosen
    }

    fn next(&mut self) -> Option<Step> {
        if let Some(step) = self.ready.pop_front() {
            return Some(step);
        }
        if self.paused.is_empty() {
            return self.entries.pop_front();
        }
        // A query variant cannot overtake the reader for that same endpoint.
        if let Some(index) = self.entries.iter().position(|e| {
            !discovery::deferred(&e.request) && self.paused.iter().all(|r| r.scope != e.scope)
        }) {
            return self.entries.remove(index);
        }
        self.paused.pop_front()
    }
}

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

pub(super) struct BodySession<'a> {
    registrations: discovery::Registrations,
    pub(super) refresh_web: bool,
    pub(super) excluded: std::collections::HashSet<String>,
    pub(super) article_task: Option<crate::browser::task::TaskId>,
    pub(super) runtime: tokio::runtime::Runtime,
    pub(super) host: &'a BrowserClient,
    pub(super) recovery: RecordRecovery<'a>,
}

struct Inspection<'a> {
    db: &'a Connection,
    target: &'a crate::library::Identifier,
    output: &'a PrivateOutput,
    identity: Option<Identity>,
    redirects: &'a [Response],
    excluded: &'a mut std::collections::HashSet<String>,
    history: &'a mut response::History,
    index: usize,
}

enum CheckedBody {
    Pdf(Identity, Option<String>),
    Blocked(Identity, Option<Resume>, i32),
    Continue(Identity, Vec<response::Next>),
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
        inspect: impl FnMut(CurrentResponse<'_>),
    ) -> Result<Report<Material>> {
        self.execute_acquisition(id, request.target(), accepted, |db, task| {
            task.article = Some(Box::new(request.article));
            self.transfer_body(
                db,
                task,
                vec![discovery::Candidate {
                    source: request.source,
                    version: request.version,
                    evidence: None,
                }],
                |_, _, _| Ok(Vec::new()),
                inspect,
            )
        })
    }

    pub(super) fn transfer_body(
        &self,
        db: &mut Connection,
        task: &mut Acquisition,
        requests: Vec<discovery::Candidate>,
        mut more: impl FnMut(
            &mut Connection,
            &mut Acquisition,
            &mut BodySession<'_>,
        ) -> Result<Vec<discovery::Candidate>>,
        mut inspect: impl FnMut(CurrentResponse<'_>),
    ) -> Result<Report<Material>> {
        let version = task.article.as_ref().unwrap().version.clone();
        self.check_body_access(db, task)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| Error::io(&self.path, e))?;
        let host = runtime
            .block_on(BrowserClient::connect())
            .map_err(|_| Error::new(ErrorKind::Runtime, "桌面宿主不可用", &self.path))?;
        let mut session = BodySession {
            article_task: None,
            registrations: Default::default(),
            refresh_web: false,
            excluded: Default::default(),
            runtime,
            host: &host,
            recovery: RecordRecovery::new(&host, task.paper_id, &version),
        };
        let mut result = (|| {
            let mut seen = std::collections::HashSet::new();
            let mut requests = Batch::new(requests, &mut session.registrations);
            let mut last_error = None;
            loop {
                let record = self.check_body_access(db, task)?;
                let Some(step) = requests.available(&session) else {
                    session.close_article(self)?;
                    let batch = more(db, task, &mut session)?;
                    if batch.is_empty() {
                        return Err(last_error.unwrap_or_else(|| {
                            Error::new(ErrorKind::NoBodySource, "未找到适用的正文来源", &self.path)
                        }));
                    }
                    requests = Batch::new(batch, &mut session.registrations);
                    continue;
                };
                let url = step.request.source.url();
                if !record.agrees(&step.history.ids)
                    || !record.accepts(step.request.evidence.as_ref(), url)
                {
                    continue;
                }
                if let Source::Get(get) = &step.request.source {
                    let key = get.request_key();
                    if session.excluded.contains(&key.0)
                        || (!seen.insert(key) && step.attempt.is_none())
                    {
                        continue;
                    }
                }
                let index = step.attempt.unwrap_or(task.attempts.len());
                let error = match self.try_source(
                    db,
                    task,
                    &mut session,
                    &record.target,
                    step,
                    &mut inspect,
                ) {
                    Ok(Progress::Published(report)) => return Ok(*report),
                    Ok(Progress::Next(steps)) => {
                        self.save_acquisition(db, task)?;
                        for step in steps {
                            if step.defer {
                                requests.paused.push_back(step);
                            } else {
                                requests.ready.push_back(step);
                            }
                        }
                        continue;
                    }
                    Err(error) => error,
                };
                let Some(last) = task.attempts.get_mut(index) else {
                    return Err(error);
                };
                if last.pdf_accepted {
                    return Err(error);
                }
                last.failure = Some(error.clone());

                if !matches!(
                    error.kind,
                    ErrorKind::InvalidBody
                        | ErrorKind::MaterialDownloadFailed
                        | ErrorKind::AccessConflict
                ) || !last.writer_closed
                    || task
                        .warnings
                        .iter()
                        .any(|warning| warning.kind == ErrorKind::MaterialCleanupFailed)
                {
                    return Err(error);
                }
                last_error = Some(error.clone());
                self.save_acquisition(db, task)?;
            }
        })();
        if let Err(error) = session.close_article(self) {
            match &mut result {
                Ok(report) => report.warnings.push(error),
                Err(_) => return Err(error),
            }
        }
        result
    }

    fn try_source(
        &self,
        db: &mut Connection,
        task: &mut Acquisition,
        session: &mut BodySession<'_>,
        target: &crate::library::Identifier,
        step: Step,
        inspect: &mut impl FnMut(CurrentResponse<'_>),
    ) -> Result<Progress> {
        let Step {
            mut request,
            attempt,
            scope,
            recover,
            mut history,
            ..
        } = step;
        let index = attempt.unwrap_or(task.attempts.len());
        let BodySession {
            host,
            runtime,
            recovery,
            ..
        } = session;
        if let Source::Native(action) = &request.source {
            task.transfer = Transfer::NotStarted;
            self.save_acquisition(db, task)?;
            runtime.block_on(self.before_action(db, task, host, action, recovery))?;
            self.check_body_access(db, task)?;
            task.transfer = Transfer::Running;
            self.save_acquisition(db, task)?;
        }
        if let Some(resume) = recover {
            let result = match resume {
                Resume::Login => runtime.block_on(self.recover_body(db, task, recovery)),
                Resume::Challenge(address, _) => {
                    runtime.block_on(article::verify(self, db, task, host, address))
                }
            }
            .and_then(|_| self.check_body_access(db, task));
            if let Some(event) = task
                .attempts
                .get_mut(index)
                .and_then(|a| a.access.last_mut())
            {
                event.result = if result.is_ok() {
                    AccessResult::Resumed
                } else {
                    AccessResult::Stopped
                };
            }
            result?;
        }
        let source = request.source;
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
        if attempt.is_none()
            && let Some(evidence) = &request.evidence
        {
            task.attempts.push(Attempt {
                evidence: evidence.clone(),
                origin: reqwest::Url::parse(source.url())
                    .unwrap()
                    .origin()
                    .ascii_serialization(),
                status: None,
                access: Vec::new(),
                pdf_accepted: false,
                failure: None,
                bytes: 0,
                transfer: Transfer::Running,
                writer_closed: false,
            });
            task.fallback = task.attempts.len() > 1;
        }
        if let Some(attempt) = task.attempts.get_mut(index) {
            attempt.status = None;
            attempt.bytes = 0;
            attempt.writer_closed = false;
            attempt.transfer = Transfer::Running;
            task.bytes = 0;
            task.total = None;
            task.writer_closed = false;
            task.transfer = Transfer::Running;
            self.save_acquisition(db, task)
                .map_err(|e| cleanup_error(e, output.clean_directory()))?;
        }
        let result = runtime.block_on(self.receive_body(db, task, host, &output, source, index));
        let (outcome, redirects, access_context) = match result {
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
        if let Some(attempt) = task.attempts.get_mut(index) {
            attempt.status = outcome.response.as_ref().map(|r| r.status);
            attempt.transfer = task.transfer;
            attempt.writer_closed = task.writer_closed;
            attempt.bytes = task.bytes;
        }
        // A temporary grant may have expired. Resolve it at the issuing
        // article after the other direct candidates, never replay the URL.
        if outcome.status == Status::Completed
            && outcome
                .response
                .as_ref()
                .is_some_and(|r| matches!(r.status, 401 | 403 | 410))
            && repeatable
                .as_ref()
                .is_some_and(|get| crate::provider::stable_url(&get.url).is_none())
            && request
                .evidence
                .as_ref()
                .is_some_and(|e| e.provider == "web")
        {
            session.refresh_web = true;
        }
        let identity = outcome.file.map(|(device, inode)| Identity {
            device: device as i64,
            inode: inode as i64,
        });
        let native_target = request.evidence.as_ref().map_or(target, |e| &e.target);
        if let Some(response) = &outcome.response
            && let Some(version) = discovery::preprint::endpoint(native_target, &response.url)
        {
            request.version = version;
        }
        if let Some(evidence) = &mut request.evidence {
            for response in redirects.iter().chain(outcome.response.iter()) {
                session
                    .registrations
                    .apply(&response.url, evidence, &mut request.version);
            }
        }
        history.access_context = access_context;
        let verified = self.check_body_response(
            task,
            outcome,
            Inspection {
                db,
                target,
                output: &output,
                identity,
                redirects: &redirects,
                excluded: &mut session.excluded,
                history: &mut history,
                index,
            },
            inspect,
        );

        let (identity, source) = match verified {
            Ok(CheckedBody::Pdf(id, origin)) => (id, origin),
            Ok(CheckedBody::Continue(id, next)) => {
                output.clean(id)?;
                let mut steps = Vec::new();
                let alternatives = history.alternative();
                for link in next {
                    let mut evidence = request.evidence.clone().unwrap();
                    let mut version = request.version.clone();
                    let page = reqwest::Url::parse(link.get.referer.as_deref().unwrap()).unwrap();
                    // A redirect can deliver a mirror. An HTML/JSON link selects
                    // a new resource. Explicit file registrations cover just
                    // that file, publisher rules can continue on the publisher.
                    let same_file = repeatable
                        .as_ref()
                        .is_some_and(|get| discovery::resource_key(&get.url) == link.get.url);
                    let publisher = evidence.version_of_record
                        && link.kind != response::Link::NewFile
                        && !matches!(evidence.rule.as_str(), "OPENALEX" | "API02")
                        && page.origin().ascii_serialization() == task.attempts[index].origin;
                    if !same_file && !publisher {
                        evidence.version_of_record = false;
                        version = None;
                    }
                    let mut context = if steps.is_empty() {
                        std::mem::take(&mut history)
                    } else {
                        alternatives.alternative()
                    };
                    if !context.record(&link.get.url) {
                        continue;
                    }
                    let candidate = Candidate {
                        source: Source::Get(link.get),
                        version,
                        evidence: Some(evidence),
                    };
                    let mut next = Step::start(candidate);
                    next.defer =
                        link.kind == response::Link::Reader || discovery::deferred(&next.request);
                    if steps.is_empty() {
                        next.scope = scope.clone();
                        next.attempt = Some(index);
                    }
                    next.history = context;
                    steps.push(next);
                }
                return Ok(Progress::Next(steps));
            }
            Ok(CheckedBody::Blocked(id, resume, status)) => {
                output.clean(id)?;
                let event = task.attempts.get_mut(index).map(|attempt| {
                    attempt.access.push(AccessEvent {
                        status,
                        reason: match resume {
                            Some(Resume::Login) => AccessReason::Login,
                            None => AccessReason::Denied,
                            Some(Resume::Challenge(_, reason)) => reason,
                        },
                        result: AccessResult::Stopped,
                    });
                    attempt.access.last_mut().unwrap()
                });
                let Some(resume) = resume else {
                    return Err(Error::new(
                        ErrorKind::InvalidBody,
                        "正文访问被拒绝",
                        &self.path,
                    ));
                };
                let Some(get) = repeatable else {
                    return Err(Error::new(
                        ErrorKind::AccessConflict,
                        "正文动作已派发，访问受阻，未重放",
                        &self.path,
                    ));
                };
                // Publisher grants must stay on the machine interface.
                if matches!(resume, Resume::Challenge(..))
                    && get.headers.iter().any(|(name, _)| {
                        !name.eq_ignore_ascii_case("accept")
                            && !name.eq_ignore_ascii_case("accept-language")
                    })
                {
                    return Err(Error::new(
                        ErrorKind::AccessConflict,
                        "受限接口要求站点验证，未转入页面",
                        &self.path,
                    ));
                }
                // Temporary grants go back to discovery for a fresh entry.
                if matches!(resume, Resume::Login)
                    && crate::provider::stable_url(&get.url).is_none()
                {
                    return Err(Error::new(
                        ErrorKind::InvalidBody,
                        "临时正文入口需要更新",
                        &self.path,
                    ));
                }
                // A redirect may mint a different verification token on every
                // visit. Only the original GET and its access state count here.
                if matches!(resume, Resume::Challenge(..))
                    && !history.challenges.insert((
                        get.url.clone(),
                        get.referer.clone(),
                        status,
                        access_context,
                    ))
                {
                    return Err(Error::new(
                        ErrorKind::AccessConflict,
                        "正文站点验证没有进展，已停止恢复",
                        &self.path,
                    ));
                }
                if let Some(event) = event {
                    event.result = AccessResult::Deferred;
                }
                request.source = Source::Get(get);
                return Ok(Progress::Next(vec![Step {
                    request,
                    attempt: Some(index),
                    scope,
                    recover: Some(resume),
                    defer: true,
                    history,
                }]));
            }
            Err(error) if task.transfer == Transfer::Unconfirmed => return Err(error),
            Err(error) => {
                let cleanup = match identity {
                    Some(id) => output.clean(id),
                    None => output.clean_directory(),
                };
                if let Err(warning) = cleanup {
                    task.warnings.push(warning.clone());
                    return Err(cleanup_error(error, Err(warning)));
                }
                return Err(error);
            }
        };
        if let Some(attempt) = task.attempts.get_mut(index) {
            attempt.pdf_accepted = true;
            if let Some(evidence) = &request.evidence {
                attempt.evidence.version_of_record = evidence.version_of_record;
            }
        }
        task.observed = history.ids;
        let metadata = OriginalMetadata {
            version_evidence: request.evidence,
            filename: "body.pdf".into(),
            version: request.version,
            is_pdf: true,
            acquisition: AcquisitionMethod::Download,
            source,
        };
        self.publish_original(db, task, output, identity, metadata)
            .map(|result| Progress::Published(Box::new(result)))
    }

    fn check_body_response(
        &self,
        task: &Acquisition,
        outcome: Outcome,
        context: Inspection<'_>,
        inspect: &mut impl FnMut(CurrentResponse<'_>),
    ) -> Result<CheckedBody> {
        let Inspection {
            db,
            target,
            output,
            identity,
            redirects,
            excluded,
            history,
            index,
        } = context;
        let failed = |kind, message| Error::new(kind, message, &self.path);
        match outcome.status {
            Status::Completed if outcome.writer_closed => {}
            Status::Cancelled => {
                return Err(failed(ErrorKind::MaterialCancelled, "材料获取已取消"));
            }
            Status::Failed => {
                return Err(failed(ErrorKind::MaterialDownloadFailed, "正文传输失败"));
            }
            Status::Unconfirmed => {
                return Err(failed(ErrorKind::Runtime, "无法确认正文传输终态"));
            }
            _ => {
                return Err(failed(ErrorKind::MaterialCopyFailed, "正文写入或关闭失败"));
            }
        }
        let (Some(identity), Some(response)) = (identity, outcome.response) else {
            return Err(failed(
                ErrorKind::MaterialPublicationFailed,
                "缺少正文响应或文件归属",
            ));
        };
        let mut file = output.open_verified(identity, task.bytes)?;
        use std::os::unix::fs::FileExt;
        let mut prefix = [0; 5];
        if task.bytes >= 5 {
            file.read_exact_at(&mut prefix, 0)
                .map_err(|e| Error::io(&output.path, e))?;
        }
        // Completion can add an identifier without changing the revision.
        // Check the entire route against the newly known ids before fallback.
        let record = BodyRecord {
            paper: crate::library::read_paper(db, task.paper_id).map_err(|e| self.problem(e))?,
            target: target.clone(),
        };
        let evidence = task.attempts.get(index).map(|a| &a.evidence);
        let target = evidence.map_or(&record.target, |e| &e.target);
        for step in redirects.iter().chain([&response]) {
            if excluded.contains(&discovery::resource_key(&step.url))
                || !history.record(&step.url)
                || !(record.accepts(evidence, &step.url)
                    || discovery::preprint::article_matches(target, &step.url))
            {
                return Err(failed(ErrorKind::InvalidBody, "正文响应与目标出版记录不符"));
            }
        }
        if !record.agrees(&history.ids) {
            return Err(failed(ErrorKind::InvalidBody, "正文响应与目标出版记录不符"));
        }
        if response.challenge() {
            inspect(CurrentResponse {
                response: &response,
                redirects,
                file: &mut file,
            });
            return Ok(CheckedBody::Blocked(
                identity,
                Some(Resume::Challenge(
                    response.url,
                    AccessReason::ChallengeHeader,
                )),
                response.status,
            ));
        }
        if !(200..300).contains(&response.status) || &prefix != b"%PDF-" {
            let login = page::blocked(&mut file, Kind::Body, &output.path)?;
            let current = response::Content::read(&response, &mut file)
                .map_err(|e| Error::io(&output.path, e))?;
            let access = current.access(login);
            if access.is_none()
                && let Some(attempt) = task.attempts.get(index)
            {
                let links = response::next(
                    &record,
                    &attempt.evidence,
                    current,
                    history,
                    excluded,
                    task.article.as_ref().and_then(|a| a.address.as_deref()),
                )
                .map_err(|e| Error::io(&output.path, e))?;
                if !links.is_empty() {
                    return Ok(CheckedBody::Continue(identity, links));
                }
            }
            inspect(CurrentResponse {
                response: &response,
                redirects,
                file: &mut file,
            });
            if let Some(reason @ AccessReason::ChallengePage) = access {
                return Ok(CheckedBody::Blocked(
                    identity,
                    Some(Resume::Challenge(response.url, reason)),
                    response.status,
                ));
            }
            if matches!(access, Some(AccessReason::Login))
                && !task
                    .article
                    .as_ref()
                    .is_some_and(|article| article.preprint && !task.attempts.is_empty())
            {
                return Ok(CheckedBody::Blocked(
                    identity,
                    Some(Resume::Login),
                    response.status,
                ));
            }
            if matches!(response.status, 401 | 403 | 407) {
                return Ok(CheckedBody::Blocked(identity, None, response.status));
            }
            return Err(failed(ErrorKind::InvalidBody, "响应不是可用的正文 PDF"));
        }
        if response.status == 206
            && response.headers.iter().any(|(name, value)| {
                name.eq_ignore_ascii_case("content-range") && strict_subrange(value) == Some(true)
            })
        {
            return Err(failed(ErrorKind::InvalidBody, "仅收到正文的一部分"));
        }
        if !record.accepts(evidence, &response.url) {
            return Err(failed(ErrorKind::InvalidBody, "正文响应与目标出版记录不符"));
        }
        let source = reqwest::Url::parse(&response.url)
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https"))
            .map(|u| u.origin().ascii_serialization());
        Ok(CheckedBody::Pdf(identity, source))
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
        // A bound form cannot follow a replacement. Observe only its original
        // document, and check cancellation before every read and dispatch.
        let observe = async |task: &Acquisition, initial: bool| {
            use crate::access::observation::{Evidence, Watch};
            let mut watch = Watch::default();
            loop {
                self.check_body_access(db, task)?;
                let (evidence, landing) =
                    crate::library::completion::web::body_landing(host, action)
                        .await
                        .map_err(|_| unavailable())?;
                if initial && watch.waiting(evidence, true) {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    continue;
                }
                return match evidence {
                    Evidence::ChallengeHeader | Evidence::ChallengePage | Evidence::Processing => {
                        Ok("authentication".to_owned())
                    }
                    Evidence::Authentication | Evidence::Target => Ok(landing),
                    _ => Err(unavailable()),
                };
            }
        };
        let mut landing = observe(task, true).await?;
        if landing == "login" {
            self.recover_body(db, task, recovery).await?;
            landing = observe(task, true).await?;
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
                let passed = observe(task, false).await? == "target";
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

    pub(super) fn check_body_access(
        &self,
        db: &Connection,
        task: &Acquisition,
    ) -> Result<BodyRecord> {
        if self.cancel_requested(db, task.acquisition_id)? {
            return Err(Error::new(
                ErrorKind::MaterialCancelled,
                "材料获取已取消",
                &self.path,
            ));
        }
        self.check_article(db, task)
    }

    pub(super) async fn recover_body(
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
            Recovery::NotResumed(status) if status.latest.as_ref().is_some_and(|a| !a.settled) => {
                return Err(Error::new(
                    ErrorKind::Runtime,
                    "尚未确认访问恢复任务结束",
                    &self.path,
                ));
            }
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

    pub(super) fn check_article(&self, db: &Connection, task: &Acquisition) -> Result<BodyRecord> {
        let expected = task.article.as_ref().unwrap();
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
        Ok(BodyRecord::current(paper, current))
    }

    async fn receive_body(
        &self,
        db: &Connection,
        task: &mut Acquisition,
        host: &BrowserClient,
        output: &PrivateOutput,
        source: Source,
        index: usize,
    ) -> Result<(Outcome, Vec<Response>, Option<u64>)> {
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
                if let Some(attempt) = task.attempts.get_mut(index) {
                    attempt.bytes = snapshot.bytes;
                    attempt.transfer = Transfer::Running;
                    attempt.writer_closed = false;
                }
                task.total = snapshot.total;
                self.save_acquisition(db, task)?;
            }
            if let Some(outcome) = snapshot.outcome {
                let _ = host.transfer(Command::Release(id)).await;
                return Ok((outcome, snapshot.redirects, snapshot.access_context));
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
    let (start, end) = (number(start)?, number(end)?);
    if start > end {
        return None;
    }
    if total == "*" {
        return Some(start > 0);
    }
    let total = number(total)?;
    Some(end < total && (start > 0 || end + 1 < total))
}
