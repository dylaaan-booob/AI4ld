use super::Failure;
use crate::library::{Evidence, Identifier, LookupStatus, Observation};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKey {
    EuropePmc(String),
    Arxiv(String),
    Doi(String),
    WorkId(String),
    Pmlr(String),
    Pmid(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Page {
    pub group: usize,
    pub index: usize,
    pub total: u64,
    pub targets: Vec<String>,
    pub observed_at: u64,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Row {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_id: Option<String>,
    pub problem: Option<Problem>,
    pub doi: Option<String>,
    pub evidence: Option<Evidence>,
}

/// A native occurrence retains its origin even when another request supplies its bibliography.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Relation {
    pub group: usize,
    pub page: usize,
    pub index: u64,
    pub direction: String,
    pub basis: String,
    pub problem: Option<Problem>,
    pub result_id: Option<uuid::Uuid>,
    #[serde(flatten)]
    pub native: RelationEvidence,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "lowercase")]
pub enum RelationEvidence {
    Pubmed {
        seed: String,
        pmid: Option<String>,
    },
    #[serde(rename = "europe_pmc")]
    EuropePmc(super::europe_pmc::Citation),
    OpenAlex(super::openalex::Endpoints),
    OpenCitations(super::opencitations::Citation),
}

pub(crate) type RelationRow<'a> = (Relation, Option<&'a Row>);
pub(crate) type EmitRelations<'a> =
    dyn FnMut(&Page, &Group, &mut [RelationRow<'_>]) -> crate::Result<()> + 'a;

#[derive(Debug, Serialize, Deserialize)]
pub struct Group {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub relevance_paging_risk: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub limited: bool,
    pub provider: String,
    pub problems: Vec<Problem>,
    pub observed_at: u64,
    pub total: Option<u64>,
    pub retrieved: u64,
    pub targets: Vec<Target>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Target {
    #[serde(flatten)]
    pub key: TargetKey,
    pub status: LookupStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub location_matches: Vec<LocationMatch>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LocationMatch {
    pub work_id: String,
    pub index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    WosServiceMissing,
    WosServiceAmbiguous,
    WosServiceError,
    WosAuthenticationRequired,
    WosHostUnavailable,
    WosPageBusy,
    WosResultUnconfirmed,
    WosNotExported,
    WosExportControls,
    WosExportRange,
    WosDownloadUnconfirmed,
    WosDownloadCleanup,
    WosStaleResults,
    WosExport(super::wos::records::Problem),
    Transport(Failure),
    InvalidResponse,
    InvalidRegistry,
    UnsupportedRegistryFormat,
    TargetLost,
    TotalChanged,
    TotalExceeded,
    NoProgress,
    NativeWindow,
    Duplicate,
    LocationOnly,
    TimedOut,
    IncompleteWork,
    UnexpectedSeed,
    MissingEndpoint,
    MissingOci,
    CompetingPublication,
    UnexpectedDoi,
    AmbiguousDoi,
    UnconfirmedDoi,
    MissingDoi,
    MissingPmid,
    MissingHistory,
    UnexpectedPmid,
    ConflictingArticleIds,
    EntrezError,
    EntrezWarning,
    UnexpectedWork,
    UnexpectedTerm,
    IncompleteTerm,
    MissingWork,
    UnresolvedWork,
    PossiblyTruncated,
    PossibleOverlap,
    UnconfirmedRanking,
    OutOfScope,
    MissingIssn,
    MissingIdentity,
    RevisionMismatch {
        target: usize,
        returned: Option<u32>,
    },
}

impl Group {
    /// Proofs of absence have a query target but no returned publication.
    pub fn empty_coverage(&self) -> impl Iterator<Item = crate::library::Coverage> + '_ {
        use crate::library::{Coverage, Lookup, LookupTarget};
        self.targets
            .iter()
            .filter(|t| t.status == LookupStatus::Empty)
            .filter_map(|t| {
                let direct = |key| Lookup {
                    target: LookupTarget::Direct(key),
                    purpose: "exact".into(),
                    status: t.status,
                };
                let (lookup, key) = match &t.key {
                    TargetKey::Arxiv(value) => {
                        (super::arxiv::Key::parse(value)?.lookup(t.status), value)
                    }
                    TargetKey::Doi(value) => {
                        let mut lookup = direct(Identifier::Doi(value.clone()));
                        if self.provider == "pubmed" {
                            lookup.purpose = "confirm_doi".into();
                        }
                        (lookup, value)
                    }
                    TargetKey::Pmlr(value) => (direct(Identifier::Pmlr(value.clone())), value),
                    TargetKey::EuropePmc(value) => {
                        (super::europe_pmc::lookup(value, t.status), value)
                    }
                    TargetKey::WorkId(_) | TargetKey::Pmid(_) => return None,
                };
                Some(Coverage {
                    source: Observation {
                        provider: self.provider.clone(),
                        record_id: key.clone(),
                        observed_at: self.observed_at,
                    },
                    lookup,
                })
            })
    }
}

/// Preserve observed spelling separately from the query's case-folded keys.
#[derive(Default)]
pub(crate) struct DoiSpellings(std::collections::HashMap<String, Vec<String>>);

impl DoiSpellings {
    pub fn new(input: &[String]) -> Self {
        let mut spellings = Self::default();
        for raw in input.iter().filter_map(|s| crate::library::doi_spelling(s)) {
            let values = spellings
                .0
                .entry(caseless::default_case_fold_str(raw))
                .or_default();
            if !values.iter().any(|s| s == raw) {
                values.push(raw.into());
            }
        }
        spellings
    }
    fn attach_to(&self, e: &mut Evidence) {
        if let Some(key) = &e.doi
            && let Some(values) = self.0.get(key)
        {
            for raw in values {
                e.discovery.observe_doi(raw, key);
            }
        }
    }
    pub fn attach(&self, mut row: Row) -> Row {
        if let Some(e) = &mut row.evidence {
            self.attach_to(e);
            for draft in &mut e.linked_preprints {
                self.attach_to(draft);
            }
        }
        row
    }
}
