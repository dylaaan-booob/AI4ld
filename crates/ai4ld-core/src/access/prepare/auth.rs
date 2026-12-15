//! Only the Prepare running in the desktop host can construct this action.
//! No credential data or command to request a login crosses Browser IPC.
use super::{AccessService, Session, carsi::VisitError};
use crate::{
    access::{credentials::XMU, settings},
    browser::{BrowserClient, task::*},
};
use reqwest::Url;
use std::{sync::Arc, time::Duration};

pub(super) type Dispatch = Arc<dyn Fn(Authorization) -> Option<PageOperation> + Send + Sync>;

pub struct Authorization {
    service: AccessService,
    idp: String,
    page: TaskPage,
    document: String,
    address: String,
    step: String,
}

impl Authorization {
    pub fn login(&self) -> bool {
        self.step == "login"
    }

    // Called on the CEF UI thread, after reading the Keychain. The native
    // page controller checks ownership, URL and current Document on this turn.
    pub fn command(
        self,
        session: &Session,
        credentials: Option<(&str, &str)>,
    ) -> Option<TaskCommand> {
        let mut state = session.0.lock().unwrap();
        let work = state.active.get(&self.service.id)?;
        let config = settings().ok()?;
        if work.task != Some(self.page.task)
            || work.stop.is_cancelled()
            || work.credentials.is_some_and(|rev| rev != state.credentials)
            || !config.services.contains(&self.service)
            || config.idp_entity_id.as_deref() != Some(&self.idp)
            || self.login() != credentials.is_some()
        {
            return None;
        }
        if self.login() {
            if state.active.values().any(|other| other.submitted) {
                return None;
            }
            state.active.get_mut(&self.service.id)?.submitted = true;
        }
        Some(TaskCommand::Start(
            self.page,
            TaskAction::Institution {
                document: self.document,
                address: self.address,
                function: SCRIPT.into(),
                step: self.step,
                credentials: credentials
                    .map(|(user, password)| (user.to_owned(), password.to_owned())),
            },
        ))
    }
}

impl Session {
    pub fn with_authenticator(
        dispatch: impl Fn(Authorization) -> Option<PageOperation> + Send + Sync + 'static,
    ) -> Self {
        let session = Self::default();
        session.0.lock().unwrap().authenticate = Some(Arc::new(dispatch));
        session
    }

    /// Only the old XMU CAS login GET may be upgraded, once, before submission.
    pub fn upgrade_cas(&self, task: TaskId, raw: &str) -> Option<String> {
        let mut url = Url::parse(raw).ok()?;
        if url.scheme() != "http" || !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        #[cfg(feature = "test-support")]
        let fixture = std::env::var("AI4LD_TEST_URL")
            .ok()
            .and_then(|s| Url::parse(&s).ok())
            .is_some_and(|base| {
                base.host_str() == Some("127.0.0.1")
                    && base.port().is_some()
                    && base.origin() == url.origin()
                    && url.path() == "/legacy"
            });
        #[cfg(not(feature = "test-support"))]
        let fixture = false;
        if fixture {
            url.set_path("/authserver/login");
        } else {
            if url.host_str() != Some("ids.xmu.edu.cn") || url.port().is_some() {
                return None;
            }
            url.set_scheme("https").ok()?;
        }
        if !trusted(XMU, url.as_str()) {
            return None;
        }
        let mut state = self.0.lock().unwrap();
        let (&service, work) = state
            .active
            .iter_mut()
            .find(|(_, w)| w.task == Some(task))?;
        if work.upgraded || work.submitted || work.stop.is_cancelled() {
            return None;
        }
        let current = settings().ok()?;
        if current.idp_entity_id.as_deref() != Some(XMU)
            || !current.services.iter().any(|s| {
                s.id == service
                    && matches!(s.entry, super::Entry::Carsi { .. })
                    && s.revision == state.histories[&service].revision
            })
        {
            return None;
        }
        state.active.get_mut(&service)?.upgraded = true;
        Some(url.to_string())
    }

    // Revoke under the credential store lock, then release that lock before
    // waiting for native closure. Only drain requests from the old revision.
    pub fn credentials_changed(&self) -> impl Future<Output = ()> + '_ {
        let mut state = self.0.lock().unwrap();
        let previous = state.credentials;
        state.credentials += 1;
        let super::State { active, calls, .. } = &mut *state;
        for work in active.values_mut() {
            if work.credentials != Some(previous) || work.stop.is_cancelled() || work.committing {
                continue;
            }
            work.stopped = Some(super::SchoolStop::InstitutionCredentialsChanged);
            for id in &work.calls {
                calls.get_mut(id).unwrap().1.result = super::Outcome::Cancelling;
            }
            work.stop.cancel();
        }
        async move {
            while self
                .0
                .lock()
                .unwrap()
                .active
                .values()
                .any(|w| w.credentials == Some(previous))
            {
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        }
    }
}

const SCRIPT: &str = include_str!("authentication.js");

fn trusted(idp: &str, address: &str) -> bool {
    let Ok(url) = Url::parse(address) else {
        return false;
    };
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let cas = idp == XMU && matches!(url.path(), "/authserver/login" | "/authserver/login/");
    let profile = url.path().starts_with("/idp/profile/");
    #[cfg(feature = "test-support")]
    if let Ok(raw) = std::env::var("AI4LD_TEST_URL") {
        return Url::parse(&raw).is_ok_and(|fixture| {
            fixture.scheme() == "http"
                && fixture.host_str() == Some("127.0.0.1")
                && fixture.port().is_some()
                && fixture.origin() == url.origin()
                && (cas || profile)
        });
    }
    url.scheme() == "https"
        && (cas && url.origin().ascii_serialization() == "https://ids.xmu.edu.cn"
            || profile && Url::parse(idp).is_ok_and(|id| id.origin() == url.origin()))
}

pub(super) struct Flow<'a> {
    pub(super) session: &'a Session,
    pub dispatched: bool,
    switched: Option<String>,
    forms: std::collections::HashSet<String>,
}

impl<'a> Flow<'a> {
    pub fn new(session: &'a Session) -> Self {
        Self {
            session,
            dispatched: false,
            switched: None,
            forms: Default::default(),
        }
    }

    pub async fn advance(
        &mut self,
        client: &BrowserClient,
        page: TaskPage,
        mut current: PageResult,
        service: &AccessService,
        idp: &str,
    ) -> Result<PageResult, VisitError> {
        let mut ready_by = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            let step = match inspect(client, page, &current, idp).await {
                Ok(step) => step,
                Err(error @ VisitError::Failed(_)) => {
                    // Only the read-only inspection may restart on a new document.
                    current =
                        super::intervention::replacement(client, page, Some(&current.document))
                            .await
                            .map_err(|_| error)?;
                    continue;
                }
                Err(error) => return Err(error),
            };
            let step = step.as_str();
            // CAS can render the switch and the password form after load.
            // Recheck the bound document only. Never repeat a click while waiting.
            let switched = self.switched.as_ref() == Some(&current.document);
            if (step == "pending" || (step == "account" && switched))
                && tokio::time::Instant::now() < ready_by
            {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
            if !matches!(current.main_document.status, Some(200..=299)) {
                break;
            }
            // Re-observe a newly committed document. A return to the same
            // login step must not restart the previous action, even on reload.
            match step {
                "account" if idp == XMU && self.forms.is_empty() && self.switched.is_none() => {
                    self.switched = Some(current.document.clone());
                }
                "login" if idp == XMU && self.forms.is_empty() => {
                    self.forms.insert(step.into());
                }
                "terms" | "release" if self.forms.insert(step.into()) => {}
                _ => break,
            }
            let action = Authorization {
                service: service.clone(),
                idp: idp.into(),
                page,
                document: current.document.clone(),
                address: current.address.clone(),
                step: step.into(),
            };
            let dispatch = self.session.0.lock().unwrap().authenticate.clone();
            let Some(dispatch) = dispatch else { break };
            let Some(operation) = tokio::task::spawn_blocking(move || dispatch(action))
                .await
                .map_err(|_| "无法确认认证操作")?
            else {
                break;
            };
            self.dispatched = true;
            crate::review::event(
                page.id,
                match step {
                    "account" => "auth.account_dispatched",
                    "login" => "auth.login_dispatched",
                    "terms" => "auth.terms_dispatched",
                    "release" => "auth.release_dispatched",
                    _ => "auth.other_dispatched",
                },
            );

            // A navigation can destroy the JS context before the reply.
            // Observe the same page; never repeat an uncertain form action.
            let _ = client.wait_managed_page_action(operation).await;
            let until = tokio::time::Instant::now()
                + Duration::from_millis(if step == "account" { 200 } else { 2000 });
            loop {
                tokio::time::sleep(Duration::from_millis(80)).await;
                let snapshot = client
                    .task_pages(page.task)
                    .await
                    .map_err(|_| "认证页面已关闭")?
                    .into_iter()
                    .find(|s| s.page == page && !s.closing)
                    .ok_or("认证页面已关闭")?;
                if snapshot.main_document.error.is_some() {
                    return Err("认证页面加载失败".into());
                }
                if let Some(document) = snapshot.document.filter(|_| snapshot.main_document.loaded)
                    && (document != current.document || tokio::time::Instant::now() >= until)
                {
                    ready_by = tokio::time::Instant::now() + Duration::from_secs(2);
                    current = PageResult {
                        document,
                        address: snapshot.address,
                        main_document: snapshot.main_document,
                        value: serde_json::Value::Null,
                        popup: None,
                    };
                    break;
                }
            }
        }
        Ok(current)
    }
}

pub(super) async fn inspect(
    client: &BrowserClient,
    page: TaskPage,
    current: &PageResult,
    idp: &str,
) -> Result<String, VisitError> {
    if current.main_document.challenge
        || !trusted(idp, &current.address)
        || !current.main_document.committed
        || !current.main_document.loaded
        || current.main_document.error.is_some()
    {
        return Ok(String::new());
    }
    let expression = format!(
        "({SCRIPT})({},null,null)",
        serde_json::to_string(&current.address).unwrap()
    );
    let probe = client
        .start_page_action(
            page,
            TaskAction::Evaluate {
                document: current.document.clone(),
                expression,
            },
        )
        .await
        .map_err(|_| "认证页面已变更")?;
    let checked = client
        .wait_managed_page_action(probe)
        .await
        .map_err(|_| "无法核实当前认证页面")?;
    if checked.address != current.address || checked.document != current.document {
        return Err("认证页面已变更".into());
    }
    if checked.value == "rejected" {
        return Err(VisitError::Stopped(
            super::SchoolStop::InstitutionCredentialsRejected,
        ));
    }
    Ok(checked.value.as_str().unwrap_or_default().to_owned())
}
