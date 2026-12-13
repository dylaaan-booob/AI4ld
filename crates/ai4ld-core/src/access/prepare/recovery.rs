//! One recovery budget per downstream operation on a publication record.
use super::{
    Action, BrowserClient, CancellationToken, ErrorKind, Outcome, Request, Result, ServicePage,
    Status, SystemTime, Uuid, error,
};
use crate::{access, library::Identifier};

/// Evidence from the current operation, after trying the shared profile.
/// AuthenticationRequired requires a blocking authentication step and
/// a target the caller can safely resume.
#[derive(Clone, Copy, Debug)]
pub enum AccessEvidence {
    Accessible,
    HttpForbidden,
    OptionalSignIn,
    Unknown,
    AuthenticationRequired,
    SharedSessionExpired,
}

#[derive(Debug)]
pub enum Recovery {
    NotRequired,
    NoDefault(Vec<Uuid>),
    Stopped,
    /// Failure, withdrawal or cancellation still awaiting native settlement.
    NotResumed(Box<Status>),
    /// The caller may resume its operation once. This is not proof of access.
    Resume(ServicePage),
}

pub struct RecordRecovery<'a> {
    client: &'a BrowserClient,
    paper: Uuid,
    version: &'a Identifier,
    stopped: bool,
}

impl<'a> RecordRecovery<'a> {
    pub fn new(client: &'a BrowserClient, paper: Uuid, version: &'a Identifier) -> Self {
        Self {
            client,
            paper,
            version,
            stopped: false,
        }
    }

    fn record(&self) -> Result<access::RecordAccess> {
        access::resolve(&self.paper.to_string())?
            .into_iter()
            .find(|record| &record.version == self.version)
            .ok_or_else(|| error(ErrorKind::AccessConflict, "目标出版记录已变更或不存在"))
    }

    pub async fn observe(
        &mut self,
        evidence: AccessEvidence,
        deadline: Option<SystemTime>,
        stop: CancellationToken,
        progress: impl FnMut(&Status),
    ) -> Result<Recovery> {
        match evidence {
            AccessEvidence::SharedSessionExpired => self.stopped = true,
            AccessEvidence::AuthenticationRequired => {}
            _ => return Ok(Recovery::NotRequired),
        }
        if self.stopped {
            return Ok(Recovery::Stopped);
        }
        let record = self.record()?;
        let Some(id) = record.default_service_id else {
            return Ok(Recovery::NoDefault(record.service_ids));
        };
        self.stopped = true;
        if stop.is_cancelled() {
            return Ok(Recovery::Stopped);
        }
        let mut request = Request::new(id, Action::Prepare)?;
        request.deadline = deadline;
        let result = request
            .run_on(self.client, progress, stop.cancelled())
            .await?;
        let Some(Outcome::Opened { target_page_id, .. }) = result
            .latest
            .as_ref()
            .filter(|a| a.settled)
            .map(|a| &a.result)
        else {
            return Ok(Recovery::NotResumed(Box::new(result)));
        };
        // A completed call remains readable across clears and replacements.
        // Require its own target to be current under the original revision.
        let current = Request {
            action: Action::Status,
            ..request
        }
        .send(self.client)
        .await?;
        let page = current
            .page
            .filter(|p| p.id == *target_page_id && !p.closing && p.original_document)
            .ok_or_else(|| error(ErrorKind::AccessConflict, "恢复的服务页已关闭或变更"))?;
        if self.record()?.default_service_id != Some(id) {
            return Err(error(
                ErrorKind::AccessConflict,
                "目标出版记录的适用服务已变更",
            ));
        }
        if stop.is_cancelled() || deadline.is_some_and(|d| d <= SystemTime::now()) {
            return Ok(Recovery::NotResumed(Box::new(result)));
        }
        Ok(Recovery::Resume(ServicePage {
            service: id,
            generation: page.generation,
        }))
    }
}
