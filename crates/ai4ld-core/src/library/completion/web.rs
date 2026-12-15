use super::*;
use crate::access::observation::{Evidence, Watch};
use crate::access::prepare::{self, AccessEvidence, Outcome, RecordRecovery, Recovery, SchoolStop};
use crate::{
    browser::{BrowserClient, task::*},
    library::{
        Discovery, EventDate, EventKind, LinkKind, Location, Metadata, Observation, PdfCoverage,
        PdfDiscoveryFacts, PdfPlatform, Publication, PublicationEvent, Revision, metadata,
        normalize_doi, pdf::eligible as eligible_url,
    },
};
use std::time::{Duration, SystemTime};
const PAGE_TIMEOUT: Duration = Duration::from_secs(600);
type Visit<T> = std::result::Result<T, Failure>;

#[derive(Debug, Serialize, Deserialize)]
pub struct Report {
    pub target: Article,
    pub problem: Option<Failure>,
    pub intervention: Option<crate::access::prepare::Pending>,
    pub abstract_result: Option<Field>,
    #[serde(default)]
    pub pdf: Option<PdfDiscoveryFacts>,
    pub dates_result: Option<Field>,
    pub dates: Vec<PublicationEvent>,
    pub observed_at: Option<u64>,
    pub service_id: Option<Uuid>,
    pub preparation: Option<prepare::Attempt>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Article {
    pub version: Identifier,
    pub revision: Option<Revision>,
    pub preprint: bool,
    pub address: Option<String>,
    pub identity: Option<Identifier>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    HostUnavailable,
    NoEntry,
    TargetChanged,
    IdentityUnconfirmed,
    PageUnavailable,
    PageChanged,
    Http(u16),
    Cancelled,
    TimedOut,
    ClosureUnconfirmed,
    NoDefaultService,
    ChooseService(Vec<Uuid>),
    RecoveryFailed,
    SharedSessionExpired,
    AuthenticationRequired,
    ProgressUnavailable,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Collected,
    AlreadyPresent,
    Missing,
    Invalid,
    Ambiguous,
}

pub(super) fn eligible(paper: &Paper) -> bool {
    paper.bibliography.abstract_text.is_none() && Article::current(paper).address.is_some()
}

impl Article {
    pub fn current(paper: &Paper) -> Self {
        let version = paper.primary_identity.clone();
        let draft = paper.preprint_of(&version);
        let revision = draft.and_then(|p| p.bibliography_revision.clone());
        let number = revision.as_ref().map_or("", |r| r.version.as_str());
        let ids = paper.direct_identifiers.iter().filter(|i| {
            paper.preprint_of(i).map(|d| &d.primary_identity) == draft.map(|d| &d.primary_identity)
        });
        let native = ids.clone().find_map(|id| {
            let address = match id {
                Identifier::Arxiv(id) => format!("https://arxiv.org/abs/{id}{number}"),
                Identifier::Biorxiv(id) => format!("https://www.biorxiv.org/content/{id}{number}"),
                Identifier::Medrxiv(id) => format!("https://www.medrxiv.org/content/{id}{number}"),
                Identifier::Pmlr(key) => {
                    let (volume, paper) = key.strip_prefix("pmlr-")?.split_once('-')?;
                    format!("https://proceedings.mlr.press/{volume}/{paper}.html")
                }
                _ => return None,
            };
            Some((id.clone(), address))
        });
        let doi = || {
            let mut options = ids.clone().filter_map(|i| match i {
                Identifier::Doi(d) => Some(d),
                _ => None,
            });
            let key = if let Some(r) = &revision
                && let Some(d) = &r.doi
            {
                options.find(|key| *key == d)?
            } else {
                let first = options.next()?;
                if options.next().is_some() {
                    return None;
                }
                first
            };
            let mut url = reqwest::Url::parse("https://doi.org").ok()?;
            url.set_path(key);
            if key.split('/').any(|p| matches!(p, "." | "..")) || key.contains('\\') {
                return None;
            }
            Some((Identifier::Doi(key.clone()), url.to_string()))
        };
        let biomedical = || {
            let key = revision.as_ref().map_or(&version, |r| &r.record);
            let address = match key {
                Identifier::Pmid(id) => format!("https://pubmed.ncbi.nlm.nih.gov/{id}/"),
                Identifier::Pmcid(id) => format!("https://pmc.ncbi.nlm.nih.gov/articles/{id}/"),
                Identifier::EuropePmc(id) => {
                    let (source, key) = id.split_once(':')?;
                    format!("https://europepmc.org/article/{source}/{key}")
                }
                _ => return None,
            };
            Some((key.clone(), address))
        };
        let (identity, address) = native.or_else(doi).or_else(biomedical).unzip();
        Self {
            version,
            revision,
            preprint: draft.is_some(),
            address,
            identity,
        }
    }
}

impl Report {
    pub fn new(paper: &Paper) -> Self {
        Self {
            target: Article::current(paper),
            problem: None,
            intervention: None,
            abstract_result: None,
            dates_result: None,
            pdf: None,
            dates: vec![],
            observed_at: None,
            service_id: None,
            preparation: None,
        }
    }
}

impl From<std::io::Error> for Failure {
    fn from(_: std::io::Error) -> Self {
        Self::PageUnavailable
    }
}

#[derive(Deserialize)]
struct Capture {
    landing: String,
    #[serde(default)]
    pdf: serde_json::Value,
    #[serde(skip)]
    address: String,
    dois: Vec<String>,
    abstracts: Option<Vec<String>>,
    dates: Option<Vec<(String, String)>>,
}

fn parse_date(raw: &str) -> Option<EventDate> {
    let mut parts = raw.trim().split(['/', '-', ' ']);
    let year = parts.next()?;
    if year.len() != 4 {
        return None;
    }
    let year = year.parse().ok()?;
    let date = match (parts.next(), parts.next(), parts.next()) {
        (None, None, None) => EventDate::Year(year),
        (Some(m), None, None) => EventDate::Month(year, EventDate::parse_month(m)?),
        (Some(m), Some(d), None) => {
            EventDate::Day(year, EventDate::parse_month(m)?, d.parse().ok()?)
        }
        _ => return None,
    };
    date.valid().then_some(date)
}

impl Article {
    fn verify(&self, capture: &Capture, address: &str) -> Visit<()> {
        let matches = match self.identity.as_ref() {
            Some(id @ Identifier::Doi(_)) => {
                !capture.dois.is_empty()
                    && capture
                        .dois
                        .iter()
                        .all(|s| normalize_doi(s).as_ref() == Some(id))
            }
            Some(_) => self.address.as_deref() == Some(address),
            None => false,
        };
        matches.then_some(()).ok_or(Failure::IdentityUnconfirmed)
    }
}

impl Report {
    fn merge(
        &mut self,
        db: &Connection,
        mut paper: Paper,
        capture: Capture,
    ) -> rusqlite::Result<()> {
        let abstracts_failed = capture.abstracts.is_none();
        let mut texts = capture.abstracts.unwrap_or_default();
        texts.retain(|s| !s.trim().is_empty());
        texts.sort();
        texts.dedup();
        let text = match texts.as_slice() {
            [] => {
                self.abstract_result = Some(if abstracts_failed {
                    Field::Invalid
                } else {
                    Field::Missing
                });
                None
            }
            [value] => {
                self.abstract_result = Some(if paper.bibliography.abstract_text.is_some() {
                    Field::AlreadyPresent
                } else {
                    Field::Collected
                });
                Some(value.as_str())
            }
            _ => {
                self.abstract_result = Some(Field::Ambiguous);
                None
            }
        };
        let revision = self
            .target
            .revision
            .as_ref()
            .and_then(|r| r.version.strip_prefix('v')?.parse().ok());
        let count = capture.dates.as_ref().map_or(0, Vec::len);
        let dates_failed = capture.dates.is_none();
        self.dates = capture
            .dates
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(label, raw)| {
                let date = parse_date(&raw)?;
                let kind = match label.as_str() {
                    "citation_received_date" => EventKind::Received,
                    "citation_accepted_date" => EventKind::Accepted,
                    "citation_publication_date"
                    | "citation_online_date"
                    | "prism.publicationdate"
                    | "citation_date"
                        if self.target.preprint =>
                    {
                        EventKind::Posted
                    }
                    "citation_online_date" => EventKind::PublishedOnline,
                    "citation_publication_date"
                    | "prism.publicationdate"
                    | "citation_cover_date" => EventKind::Published,
                    "citation_date" | "dc.date" => EventKind::SourceDate,
                    _ => return None,
                };
                Some(PublicationEvent {
                    kind,
                    date,
                    raw,
                    label,
                    native: true,
                    revision,
                    first_version: revision == Some(1),
                })
            })
            .collect();
        // A preprint page can give different publication and posting days for
        // one revision. Preserve both fields without inventing a first release.
        let mut postings = self.dates.iter().filter(|e| e.kind == EventKind::Posted);
        let conflict = postings
            .clone()
            .max_by_key(|e| match e.date {
                EventDate::Day(..) => 3,
                EventDate::Month(..) => 2,
                EventDate::Year(_) => 1,
            })
            .is_some_and(|specific| {
                postings.any(|e| e.date.precedes(specific.date) || specific.date.precedes(e.date))
            });
        if conflict {
            for event in &mut self.dates {
                if event.kind == EventKind::Posted {
                    event.kind = EventKind::SourceDate;
                    event.first_version = false;
                }
            }
        }
        self.dates_result = Some(if conflict {
            Field::Ambiguous
        } else if dates_failed {
            Field::Invalid
        } else if count == 0 {
            Field::Missing
        } else if self.dates.len() != count {
            Field::Invalid
        } else {
            Field::Collected
        });
        let source = Observation {
            provider: "web".into(),
            record_id: self.target.address.clone().unwrap(),
            observed_at: now(),
        };
        self.observed_at = Some(source.observed_at);
        self.pdf = Some(
            self.target
                .pdf(source.clone(), capture.pdf, &capture.address),
        );
        let discovery = Discovery {
            pdf: self.pdf.clone().map(Box::new),
            ..Default::default()
        };
        let record = Publication {
            source: Some(&source),
            metadata: Metadata {
                discovery: Some(&discovery),
                abstract_text: text,
                dates: &self.dates,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut book = paper.bibliography.clone();
        book.merge_observation(&self.target.version, record);
        book.merge_book(&paper.title, record);
        if book != paper.bibliography {
            if let Some(draft) = paper
                .preprints
                .iter_mut()
                .find(|d| d.primary_identity == self.target.version)
            {
                draft.bibliography = book;
                draft.save(db, paper.paper_id)?;
            } else {
                metadata::supplement(db, &mut paper, record, None)?;
            }
            db.execute(
                "UPDATE papers SET revision=?1 WHERE paper_id=?2",
                params![Uuid::new_v4(), paper.paper_id],
            )?;
        }
        Ok(())
    }
}

async fn action(client: &BrowserClient, page: TaskPage, action: TaskAction) -> Visit<PageResult> {
    let op = client.start_page_action(page, action).await?;
    Ok(client.wait_managed_page_action(op).await?)
}

async fn observe(
    client: &BrowserClient,
    page: TaskPage,
    document: &str,
    pdf_only: bool,
) -> Visit<(PageResult, Capture)> {
    let expression = include_str!("article.js")
        .replace("PDF_ONLY", if pdf_only { "true" } else { "false" })
        .replace("LANDING", include_str!("../../access/landing.js"));
    let mut observed = action(
        client,
        page,
        TaskAction::Evaluate {
            document: document.to_owned(),
            expression,
        },
    )
    .await?;
    let main = &observed.main_document;
    if !main.committed || !main.loaded || main.error.is_some() || main.status.is_none() {
        return Err(Failure::PageUnavailable);
    }
    let mut capture: Capture =
        serde_json::from_value(observed.value.take()).map_err(|_| Failure::PageUnavailable)?;
    match Evidence::classify(main, &capture.landing) {
        Evidence::ChallengeHeader | Evidence::ChallengePage => {
            capture.landing = "authentication".into()
        }
        Evidence::Error => capture.landing = "error".into(),
        _ => {}
    }
    crate::review::landing(page.id, &capture.landing);
    capture.address = observed.address.clone();
    Ok((observed, capture))
}

/// Read the caller's document without navigating or submitting its controls.
pub(in crate::library) async fn body_landing(
    client: &BrowserClient,
    action: &Native,
) -> Visit<(Evidence, String)> {
    let (page, capture) = observe(client, action.page, &action.document, true).await?;
    if page.document != action.document {
        return Err(Failure::PageChanged);
    }
    Ok((
        Evidence::classify(&page.main_document, &capture.landing),
        capture.landing,
    ))
}

// A DOI resolver may replace its document before CEF returns the navigation
// receipt. PubMed, PMC and IEEE can instead finish loading an empty document
// and navigate later. Only read the original task page, never resubmit.
async fn article_landing(
    client: &BrowserClient,
    page: TaskPage,
    address: String,
    from_document: Option<String>,
    deadline: SystemTime,
    pdf_only: bool,
) -> Visit<(PageResult, Capture)> {
    let op = client
        .start_page_action(
            page,
            TaskAction::RepeatableNavigation {
                address,
                from_document: from_document.clone(),
                deadline,
            },
        )
        .await?;
    let mut document = match client.wait_managed_page_action(op).await {
        Ok(result) => Some(result.document),
        Err(e)
            if e.get_ref()
                .is_some_and(|cause| cause.is::<NavigationReplaced>()) =>
        {
            None
        }
        Err(_) => return Err(Failure::PageUnavailable),
    };
    let mut watch = Watch::default();
    let mut last_document = document.clone();
    loop {
        let mut invalidated = None;
        if let Some(doc) = document.as_ref() {
            if document != last_document {
                watch = Watch::default();
                last_document = document.clone();
            }
            match observe(client, page, doc, pdf_only).await {
                Ok((result, capture)) => {
                    let evidence = Evidence::classify(&result.main_document, &capture.landing);
                    if !watch.waiting(evidence, true) {
                        let mut capture = capture;
                        if evidence == Evidence::Processing {
                            capture.landing = "authentication".into();
                        }
                        return Ok((result, capture));
                    }
                }
                Err(Failure::PageUnavailable) => invalidated = Some(doc),
                result => return result,
            }
        }
        if SystemTime::now() >= deadline {
            return Err(Failure::TimedOut);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        let state = client
            .task_pages(page.task)
            .await?
            .into_iter()
            .find(|p| p.page == page && !p.closing)
            .ok_or(Failure::PageUnavailable)?;
        let main = &state.main_document;
        if main.error.is_some() || !state.error.is_empty() || state.address == "about:blank" {
            return Err(Failure::PageUnavailable);
        }
        if let Some(current) = &state.document
            && (Some(current) == from_document.as_ref() || Some(current) == invalidated)
            && main.loaded
        {
            return Err(Failure::PageUnavailable);
        }
        document = state.document.filter(|_| main.committed && main.loaded);
    }
}

struct Operation<'a> {
    lib: &'a Library,
    db: &'a Connection,
    summary: &'a mut Summary,
    target: Article,
    wait: &'a Wait,
    deadline: SystemTime,
}

impl Operation<'_> {
    fn recheck(&self) -> Visit<()> {
        if self.wait.cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        if SystemTime::now() >= self.deadline {
            return Err(Failure::TimedOut);
        }
        let paper =
            read_paper(self.db, self.summary.paper_id).map_err(|_| Failure::TargetChanged)?;
        if Article::current(&paper) != self.target {
            return Err(Failure::TargetChanged);
        }
        Ok(())
    }

    fn progress(&self) -> Visit<()> {
        self.lib
            .save_completion(self.db, self.summary)
            .map_err(|_| Failure::ProgressUnavailable)
    }

    async fn recover(&mut self, client: &BrowserClient) -> Visit<()> {
        self.recheck()?;
        let mut recovery = RecordRecovery::new(client, self.summary.paper_id, &self.target.version);
        let mut saved = Ok(());
        let result = recovery
            .observe(
                AccessEvidence::AuthenticationRequired,
                Some(self.deadline),
                self.wait.cancel.clone(),
                |status| {
                    let web = self.summary.web.as_mut().unwrap();
                    web.service_id = Some(status.service_id);
                    web.preparation = status.latest.clone();
                    web.intervention = status
                        .latest
                        .as_ref()
                        .and_then(|a| a.interventions.first())
                        .cloned();
                    saved = self
                        .lib
                        .save_completion(self.db, self.summary)
                        .map_err(|_| Failure::ProgressUnavailable);
                },
            )
            .await
            .map_err(|_| Failure::RecoveryFailed)?;
        saved?;
        let web = self.summary.web.as_mut().unwrap();
        web.intervention = None;
        match result {
            Recovery::Resume(service) => {
                web.service_id = Some(service.service);
                web.preparation = None;
                self.recheck()?;
                self.progress()
            }
            Recovery::NoDefault(ids) if ids.is_empty() => Err(Failure::NoDefaultService),
            Recovery::NoDefault(ids) => Err(Failure::ChooseService(ids)),
            Recovery::NotResumed(status) => {
                web.service_id = Some(status.service_id);
                web.preparation = status.latest;
                Err(match web.preparation.as_ref().map(|a| &a.result) {
                    Some(Outcome::Failed {
                        reason: Some(SchoolStop::CarsiSessionExpired),
                        ..
                    }) => Failure::SharedSessionExpired,
                    Some(Outcome::Cancelled | Outcome::Cancelling) => Failure::Cancelled,
                    Some(Outcome::TimedOut | Outcome::TimingOut) => Failure::TimedOut,
                    _ => Failure::RecoveryFailed,
                })
            }
            _ => Err(Failure::RecoveryFailed),
        }
    }

    async fn visit(&mut self, client: &BrowserClient, task: TaskId) -> Visit<Capture> {
        let deadline = self.deadline;
        let page = match client.new_task_page(task).await {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                client.wait_for_page_capacity(task).await?;
                client.new_task_page(task).await?
            }
            other => other?,
        };
        let mut from_document = None;
        let (observed, capture) = loop {
            self.recheck()?;
            let address = self.target.address.clone().ok_or(Failure::NoEntry)?;
            let resumed = from_document.is_some();
            let (observed, capture) =
                article_landing(client, page, address, from_document, deadline, false).await?;
            let (observed, capture) = if capture.landing == "authentication" {
                self.target
                    .clone()
                    .intervene(client, page, observed.document, Goal::Web, |pending| {
                        if pending.is_none() {
                            self.recheck()?;
                        }
                        let slot = &mut self.summary.web.as_mut().unwrap().intervention;
                        if *slot != pending {
                            *slot = pending;
                            self.progress()?;
                        }
                        Ok(())
                    })
                    .await?
            } else {
                (observed, capture)
            };
            if capture.landing != "login" {
                break (observed, capture);
            }
            if resumed {
                return Err(Failure::AuthenticationRequired);
            }
            self.recover(client).await?;
            from_document = Some(observed.document);
        };
        self.target.checked(client, page, observed, capture).await
    }

    async fn collect(&mut self) -> Visit<Capture> {
        let wait = self.wait;
        if self.target.address.is_none() {
            return Err(Failure::NoEntry);
        }
        let client = tokio::select! {
            biased;
            _=wait.cancel.cancelled()=>return Err(Failure::Cancelled),
            client=BrowserClient::connect()=>client.map_err(|_|Failure::HostUnavailable)?,
        };
        let task = client.begin_task().await?;
        let limit = self
            .deadline
            .duration_since(SystemTime::now())
            .unwrap_or_default();
        let result = {
            let operation = self.visit(&client, task);
            tokio::pin!(operation);
            tokio::select! {
                biased;
                _=wait.cancel.cancelled()=>{
                    // Allow an outstanding shared Prepare to withdraw just this demand.
                    let _=client.cancel_task(task).await;
                    let _=tokio::time::timeout(Duration::from_secs(5),&mut operation).await;
                    Err(Failure::Cancelled)
                },
                value=tokio::time::timeout(limit,&mut operation)=>value.unwrap_or(Err(Failure::TimedOut)),
            }
        };
        if result.is_err() || client.finish_task(task).await.is_err() {
            let _ = client.cancel_task(task).await;
        }
        let end = tokio::time::timeout(Duration::from_secs(30), client.wait_task_end(task)).await;
        match end {
            Ok(Ok(TaskStatus::Finished)) => result,
            Ok(Ok(TaskStatus::Cancelled)) => result.and(Err(Failure::Cancelled)),
            _ => Err(Failure::ClosureUnconfirmed),
        }
    }
}

impl Library {
    pub(super) async fn complete_web(
        &self,
        db: &Connection,
        summary: &mut Summary,
        wait: Wait,
        caller: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let id = summary.paper_id;
        let target = summary.web.as_ref().unwrap().target.clone();
        let current = |db: &Connection| read_paper(db, id).optional().map_err(|e| self.problem(e));
        let mut operation = Operation {
            lib: self,
            db,
            summary,
            target,
            wait: &wait,
            deadline: SystemTime::now() + PAGE_TIMEOUT,
        };
        let result = match operation.recheck() {
            Ok(()) => operation.collect().await,
            Err(e) => Err(e),
        };
        let web = summary.web.as_mut().unwrap();
        web.intervention = None;
        let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        match result {
            Err(problem) => web.problem = Some(problem),
            Ok(_) if wait.cancel.is_cancelled() => web.problem = Some(Failure::Cancelled),
            Ok(capture) => match current(&tx)?.filter(|p| Article::current(p) == web.target) {
                None => web.problem = Some(Failure::TargetChanged),
                Some(paper) => web
                    .merge(&tx, paper, capture)
                    .map_err(|e| self.problem(e))?,
            },
        }
        let state =
            if wait.cancel.is_cancelled() || matches!(web.problem, Some(Failure::Cancelled)) {
                State::Cancelled
            } else if web.problem.is_some() {
                State::Failed
            } else if matches!(
                web.abstract_result,
                Some(Field::Collected | Field::AlreadyPresent)
            ) && matches!(web.dates_result, Some(Field::Collected))
                && web.pdf.as_ref().is_some_and(|p| {
                    matches!(p.coverage, PdfCoverage::Missing | PdfCoverage::Found)
                })
            {
                State::Completed
            } else if web
                .pdf
                .as_ref()
                .is_some_and(|p| p.locations.iter().any(|l| l.kind == LinkKind::Pdf))
                || !web.dates.is_empty()
                || matches!(
                    web.abstract_result,
                    Some(Field::Collected | Field::AlreadyPresent)
                )
            {
                State::Partial
            } else {
                State::Failed
            };
        summary.finish_web(state, caller.is_cancelled());
        self.save_completion(&tx, summary)?;
        tx.commit().map_err(|e| self.problem(e))
    }
}

impl Summary {
    pub(super) fn finish_web(&mut self, state: State, cancelled: bool) {
        self.state = if cancelled || state == State::Cancelled {
            State::Cancelled
        } else if !self.attempts.is_empty() && self.api_state.as_ref() != Some(&state) {
            State::Partial
        } else {
            state.clone()
        };
        self.web_state = Some(state);
        self.finished_at_ms = Some(now());
    }
}

#[tokio::main(flavor = "current_thread")]
pub async fn respond(
    lib: &Library,
    completion: Uuid,
    request: InterventionId,
    revision: InterventionRevision,
    action: InterventionAction,
) -> Result<InterventionId> {
    let status = lib.completion_status(completion)?;
    if status.state != State::Running
        || !status
            .web
            .and_then(|w| w.intervention)
            .is_some_and(|p| p.id == request && p.revision == revision)
    {
        return Err(Error::new(
            ErrorKind::AccessConflict,
            "介入请求已更新或结束，请重新查看补全状态",
            &lib.path,
        ));
    }
    let client = BrowserClient::existing()
        .await
        .map_err(|_| Error::new(ErrorKind::Runtime, "无法连接原桌面宿主", &lib.path))?;
    client
        .respond_at(request, revision, action)
        .await
        .map_err(|_| {
            Error::new(
                ErrorKind::Runtime,
                "无法确认介入操作，请查看补全状态与反馈",
                &lib.path,
            )
        })?;
    Ok(request)
}

#[derive(Deserialize)]
struct Clues {
    #[serde(default)]
    unsupported: bool,
    #[serde(default)]
    preprint: bool,
    #[serde(default)]
    excluded: Vec<String>,
    rule: Option<String>,
    resource: Option<String>,
    #[serde(default)]
    platform: Vec<String>,
    action: Option<Control>,
    meta: Vec<String>,
    #[serde(default)]
    fulltext: Vec<String>,
    links: Vec<String>,
    #[serde(default)]
    dynamic: bool,
    #[serde(default)]
    truncated: bool,
}

impl Article {
    fn matches_location(&self, target: &Identifier, url: &str, kind: &LinkKind) -> bool {
        let version = self.revision.as_ref().map_or("", |r| r.version.as_str());
        if !matches!(
            target,
            Identifier::Arxiv(_)
                | Identifier::Biorxiv(_)
                | Identifier::Medrxiv(_)
                | Identifier::Pmlr(_)
        ) {
            return eligible_url(target, url, self.preprint);
        }
        if kind == &LinkKind::Landing {
            return self.address.as_deref() == Some(url);
        }
        match target {
            Identifier::Arxiv(id) => {
                url.trim_end_matches(".pdf") == format!("https://arxiv.org/pdf/{id}{version}")
            }
            Identifier::Biorxiv(_) | Identifier::Medrxiv(_) => self
                .address
                .as_ref()
                .is_some_and(|a| url == format!("{a}.full.pdf")),
            Identifier::Pmlr(key) => crate::provider::pmlr::pdf_matches(key, url),
            _ => false,
        }
    }

    fn pdf(&self, source: Observation, raw: serde_json::Value, address: &str) -> PdfDiscoveryFacts {
        self.document_pdf(source, raw, address).facts
    }

    fn document_pdf(
        &self,
        source: Observation,
        raw: serde_json::Value,
        address: &str,
    ) -> DocumentPdf {
        let mut links = Vec::new();

        let target = self.identity.as_ref().unwrap();
        let mut facts = PdfDiscoveryFacts {
            platform: PdfPlatform::from_url(address),
            source,
            target: self.version.clone(),
            revision: self.revision.clone(),
            locations: vec![],
            limitations: vec![],
            coverage: PdfCoverage::Missing,
        };
        let Ok(clues) = serde_json::from_value::<Clues>(raw) else {
            facts.coverage = PdfCoverage::Failed;
            facts.limitations.push("document_read".into());
            return DocumentPdf {
                facts,
                links,
                action: None,
                excluded: vec![],
            };
        };
        if clues.unsupported || (clues.preprint && !self.preprint) {
            facts.platform = None;
            facts.coverage = PdfCoverage::Failed;
            facts.limitations.push("publication_role".into());
            return DocumentPdf {
                facts,
                links,
                action: None,
                excluded: vec![],
            };
        }
        if facts.platform.is_none()
            && let Some(id) = clues.resource
        {
            facts.platform = Some(PdfPlatform::Resource(id));
        }
        if clues.dynamic {
            facts.limitations.push("refresh_document".into());
        }
        if clues.truncated {
            facts.limitations.push("truncated".into());
        }
        let landing = vec![address.to_owned()];
        for (field, urls, kind) in [
            ("document", landing, LinkKind::Landing),
            ("citation_pdf_url", clues.meta, LinkKind::Pdf),
            ("fulltext_pdf_url", clues.fulltext, LinkKind::Pdf),
            (
                clues.rule.as_deref().unwrap_or("article_link"),
                clues.platform,
                LinkKind::Pdf,
            ),
            ("article_link", clues.links, LinkKind::Pdf),
        ] {
            for (index, url) in urls.into_iter().enumerate() {
                if !self.matches_location(target, &url, &kind)
                    || PdfPlatform::from_url(&url)
                        .is_some_and(|id| facts.platform.as_ref() != Some(&id))
                {
                    if !facts.limitations.iter().any(|s| s == field) {
                        facts.limitations.push(field.into());
                    }
                    continue;
                }
                let temporary = crate::provider::stable_url(&url).is_none();
                let location = Location {
                    target: Some(target.clone()),
                    field: field.into(),
                    index,
                    kind: kind.clone(),
                    url,
                    version: self.revision.as_ref().map(|r| r.version.clone()),
                };
                if kind == LinkKind::Pdf {
                    links.push(location.clone());
                }
                if !temporary {
                    facts.locations.push(location);
                } else if !facts.limitations.iter().any(|s| s == "refresh_document") {
                    facts.limitations.push("refresh_document".into());
                }
            }
        }
        if !facts.limitations.is_empty() {
            facts.coverage = PdfCoverage::Partial;
        } else if facts.locations.iter().any(|l| l.kind == LinkKind::Pdf) {
            facts.coverage = PdfCoverage::Found;
        }
        let action = clues.action.filter(|p| {
            self.matches_location(target, &p.url, &LinkKind::Pdf)
                && PdfPlatform::from_url(&p.url)
                    .is_none_or(|id| facts.platform.as_ref() == Some(&id))
        });
        DocumentPdf {
            facts,
            links,
            excluded: clues.excluded,
            action,
        }
    }
}

impl Article {
    /// Inspect an already loaded article on the caller's task. No navigation,
    /// metadata merge, persistence or ownership transfer.
    pub async fn collect_pdf(
        &self,
        client: &BrowserClient,
        page: TaskPage,
        document: &str,
    ) -> std::result::Result<PdfDiscoveryFacts, Failure> {
        let record_id = self.address.clone().ok_or(Failure::NoEntry)?;
        let (observed, capture) = observe(client, page, document, true).await?;
        let capture = self.checked(client, page, observed, capture).await?;
        Ok(self.pdf(
            Observation {
                provider: "web".into(),
                record_id,
                observed_at: now(),
            },
            capture.pdf,
            &capture.address,
        ))
    }

    async fn checked(
        &self,
        client: &BrowserClient,
        page: TaskPage,
        observed: PageResult,
        capture: Capture,
    ) -> Visit<Capture> {
        let status = observed.main_document.status.unwrap();
        if !(200..300).contains(&status) {
            return Err(Failure::Http(status));
        }
        if capture.landing != "target" {
            return Err(Failure::PageUnavailable);
        }
        self.verify(&capture, &observed.address)?;
        if !client.task_pages(page.task).await?.iter().any(|p| {
            p.page == page
                && !p.closing
                && p.document.as_ref() == Some(&observed.document)
                && p.address == observed.address
                && p.main_document == observed.main_document
        }) {
            return Err(Failure::PageChanged);
        }
        Ok(capture)
    }
}

#[derive(Deserialize)]
struct Control {
    method: String,
    selector: String,
    url: String,
    target: String,
}

pub(in crate::library) struct DocumentPdf {
    action: Option<Control>,
    pub facts: PdfDiscoveryFacts,
    pub links: Vec<Location>,
    pub excluded: Vec<String>,
}

pub(in crate::library) enum PdfVisit {
    Login(String),
    Ready(Box<DocumentPdf>, Option<Native>),
}

enum Goal {
    Web,
    Discovery,
    Verification,
}

impl Article {
    async fn intervene(
        &self,
        client: &BrowserClient,
        page: TaskPage,
        mut document: String,
        goal: Goal,
        mut progress: impl FnMut(Option<prepare::Pending>) -> Visit<()>,
    ) -> Visit<(PageResult, Capture)> {
        let pdf_only = !matches!(goal, Goal::Web);
        loop {
            let request = client
                .request_intervention(
                    page,
                    &document,
                    if pdf_only {
                        "获取正文"
                    } else {
                        "网页补全"
                    },
                    "请研究者在原页完成验证",
                )
                .await?;
            loop {
                let active = client
                    .interventions(page.task)
                    .await?
                    .into_iter()
                    .find(|r| r.id == request.id && r.page == page)
                    .ok_or(Failure::Cancelled)?;
                let pending = prepare::Pending::from(active.clone());
                progress(Some(pending))?;
                tokio::time::sleep(Duration::from_millis(200)).await;
                let states = client.task_pages(page.task).await?;
                let current = states
                    .iter()
                    .find(|p| p.page == page && !p.closing)
                    .ok_or(Failure::Cancelled)?;
                if current.main_document.error.is_some()
                    || (current.pdf_get && matches!(goal, Goal::Verification))
                {
                    return Err(Failure::PageUnavailable);
                }
                let Some(doc) = current
                    .document
                    .as_ref()
                    .filter(|_| current.main_document.loaded)
                else {
                    continue;
                };
                let Ok((latest, evidence)) = observe(client, page, doc, pdf_only).await else {
                    continue;
                };
                // A challenge may give way to an explicit login. Only the
                // article callers own a service recovery budget for that page.
                let recover_login =
                    evidence.landing == "login" && matches!(goal, Goal::Web | Goal::Discovery);
                let waiting = !recover_login
                    && Evidence::classify(&latest.main_document, &evidence.landing)
                        .requires_intervention();
                if *doc != active.document {
                    if active.presented {
                        continue;
                    }
                    client.withdraw_intervention(active.id).await?;
                    if waiting {
                        document = doc.clone();
                        break;
                    }
                } else {
                    if waiting && !active.review_requested {
                        continue;
                    }
                    let passed = recover_login
                        || !waiting
                            && latest
                                .main_document
                                .status
                                .is_some_and(|s| (200..300).contains(&s))
                            && evidence.landing == "target"
                            && (matches!(goal, Goal::Verification)
                                || self.verify(&evidence, &latest.address).is_ok());
                    if client.resolve_intervention(&active, passed).await.is_err() || waiting {
                        continue;
                    }
                    if !passed {
                        return Err(Failure::IdentityUnconfirmed);
                    }
                }
                progress(None)?;
                return Ok((latest, evidence));
            }
        }
    }

    // The page can establish access, never a new source. Even after
    // intervention only the original, qualified stream GET may resume.
    pub(in crate::library) async fn verify_access(
        &self,
        client: &BrowserClient,
        page: TaskPage,
        address: String,
        progress: impl FnMut(Option<prepare::Pending>) -> Visit<()>,
    ) -> Visit<()> {
        let document = async {
            let (observed, capture) = article_landing(
                client,
                page,
                address,
                None,
                SystemTime::now() + PAGE_TIMEOUT,
                true,
            )
            .await?;
            let (observed, capture) = if capture.landing == "authentication" {
                self.intervene(
                    client,
                    page,
                    observed.document,
                    Goal::Verification,
                    progress,
                )
                .await?
            } else {
                (observed, capture)
            };
            if !observed
                .main_document
                .status
                .is_some_and(|s| (200..300).contains(&s))
                || capture.landing != "target"
            {
                return Err(Failure::PageUnavailable);
            }
            Ok(())
        }
        .await;
        // Attachments are deliberately rejected by the task download
        // handler. They can still establish that the GET made progress.
        if matches!(
            document,
            Err(Failure::PageUnavailable | Failure::PageChanged)
        ) && client
            .task_pages(page.task)
            .await?
            .iter()
            .any(|p| p.page == page && !p.closing && p.pdf_get)
        {
            return Ok(());
        }
        document
    }

    pub(in crate::library) async fn visit_pdf(
        &self,
        client: &BrowserClient,
        page: TaskPage,
        from_document: Option<String>,
        progress: impl FnMut(Option<prepare::Pending>) -> Visit<()>,
    ) -> Visit<PdfVisit> {
        let record_id = self.address.clone().ok_or(Failure::NoEntry)?;
        let (observed, capture) = article_landing(
            client,
            page,
            record_id.clone(),
            from_document,
            SystemTime::now() + PAGE_TIMEOUT,
            true,
        )
        .await?;
        let (observed, capture) = if capture.landing == "authentication" {
            self.intervene(client, page, observed.document, Goal::Discovery, progress)
                .await?
        } else {
            (observed, capture)
        };
        if capture.landing == "login" {
            return Ok(PdfVisit::Login(observed.document));
        }
        let document = observed.document.clone();
        let capture = self.checked(client, page, observed, capture).await?;
        let mut current = self.document_pdf(
            Observation {
                provider: "web".into(),
                record_id,
                observed_at: now(),
            },
            capture.pdf,
            &capture.address,
        );
        let native = current.action.take().map(|p| Native {
            page,
            document,
            url: p.url,
            method: p.method,
            selector: p.selector,
            target: p.target,
        });
        Ok(PdfVisit::Ready(Box::new(current), native))
    }
}
