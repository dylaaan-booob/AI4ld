//! Only fixed access categories cross the business boundary. Keep the
//! original status and document for each caller's own readiness checks.
use crate::browser::task::MainDocument;
use serde::{Deserialize, Serialize};
use tokio::time::{Duration, Instant};

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    Target,
    ChallengeHeader,
    ChallengePage,
    Authentication,
    Processing,
    Empty,
    Unconfirmed,
    Http,
    Error,
    Location,
}

impl Evidence {
    pub(crate) fn requires_intervention(self) -> bool {
        matches!(
            self,
            Self::ChallengeHeader | Self::ChallengePage | Self::Processing | Self::Authentication
        )
    }

    pub(crate) fn classify(main: &MainDocument, dom: &str) -> Self {
        use Evidence::*;
        if !main.loaded || !main.committed || main.error.is_some() || main.status.is_none() {
            return Unconfirmed;
        }
        if matches!(main.status, Some(418 | 429)) || dom == "institutional_sign_in_error" {
            return Error;
        }
        if dom == "challenge" {
            return ChallengePage;
        }
        if main.challenge {
            return ChallengeHeader;
        }
        match dom {
            "authentication" | "login" => Authentication,
            "error" => Error,
            "processing" => Processing,
            _ if matches!(main.status, Some(403 | 404 | 410 | 503)) => Http,
            "denied" => Error,
            _ if !matches!(main.status, Some(200..=299)) => Error,
            "empty" | "loading" | "wos_shell" => Empty,
            "target" => Target,
            _ => Unconfirmed,
        }
    }
}

// The existing WoS rendering grace covers provisional and ambiguous pages.
// Explicit progress gets the longer article redirect window. Neither changing
// text nor repeated probes buy more time. Outer cancellation/deadlines still win.
#[derive(Default)]
pub(crate) struct Watch {
    // Repeating the same transitions cannot keep a document alive.
    started: Option<Instant>,
    progress: Option<Instant>,
}

impl Watch {
    pub(crate) fn waiting(&mut self, evidence: Evidence, article: bool) -> bool {
        use Evidence::*;
        let (since, seconds) = match evidence {
            // When a progress prompt disappears, a provisional reading should
            // neither cut the original window short nor restart its clock.
            Empty | Unconfirmed | Http | Location if self.progress.is_some() => {
                (&mut self.progress, 10)
            }
            ChallengeHeader | Processing => (&mut self.progress, 10),
            Empty if article => (&mut self.started, 10),
            Empty | Unconfirmed | Http | Location => (&mut self.started, 2),
            _ => return false,
        };
        since.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(seconds)
    }
}
