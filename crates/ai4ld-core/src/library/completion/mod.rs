//! Each target is checked against the original Paper at commit time.
//! The same transaction fixes the next target or the end of the plan.
//! Any journal preference update follows the commit and precedes settlement.
mod automatic;
mod medical;
mod source;
#[cfg(test)]
pub(super) mod tests;
pub mod web;
use super::{
    Identifier, Library, LookupStatus, LookupTarget, Paper, read_paper,
    search::{decode, encode, now},
};
use crate::{
    Error, ErrorKind, Result,
    provider::{Coordinator, Wait, arxiv, crossref, europe_pmc, openalex, pmlr, pubmed, rxiv},
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use super::search::{ExecutionProblem, State};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    Recorded,
    Accepted,
    Blocked,
    Unconfirmed,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    Provider(crossref::Problem),
    TargetLost,
    Conflict(super::IdentityConflict),
    InsufficientEvidence,
    MissingRelationFields,
    AmbiguousSource,
    SourceConflict,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Web,
    Complete,
    Automatic { excluded: Vec<Target> },
    Refresh(Refresh),
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Refresh {
    #[serde(default, skip_serializing_if = "<[String]>::is_empty")]
    pub pubmed_doi: Box<[String]>,
    #[serde(default, skip_serializing_if = "<[String]>::is_empty")]
    pub source_issn: Box<[String]>,
    #[serde(default, skip_serializing_if = "<[String]>::is_empty")]
    pub pubmed_summary: Box<[String]>,
    #[serde(default, skip_serializing_if = "<[String]>::is_empty")]
    pub pubmed_pmid: Box<[String]>,
    #[serde(flatten)]
    pub europe: Box<EuropePmcRefresh>,
    pub doi: Vec<String>,
    pub openalex_doi: Vec<String>,
    pub reverse: Vec<String>,
    pub work_id: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pmlr: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arxiv: Vec<String>,
    #[serde(flatten)]
    pub rxiv: Box<RxivRefresh>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct RxivRefresh {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub biorxiv: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub medrxiv: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct EuropePmcRefresh {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub europe_pmc: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub europe_pmc_reverse: Vec<String>,
}

impl Refresh {
    fn spellings(&self) -> impl Iterator<Item = &String> {
        self.reverse
            .iter()
            .chain(&self.doi)
            .chain(&self.openalex_doi)
            .chain(&self.pubmed_doi)
    }

    fn selectors(&self) -> impl Iterator<Item = (&str, String, Option<LookupTarget>)> {
        [
            ("biorxiv", "exact", &self.rxiv.biorxiv),
            ("medrxiv", "exact", &self.rxiv.medrxiv),
            ("crossref", "exact", &self.doi),
            ("crossref", "reverse", &self.reverse),
            ("openalex", "exact", &self.openalex_doi),
        ]
        .into_iter()
        .flat_map(|(provider, purpose, keys)| {
            keys.iter().map(move |key| {
                (
                    provider,
                    purpose.into(),
                    super::normalize_doi(key).map(LookupTarget::Direct),
                )
            })
        })
        .chain(self.source_issn.iter().map(|number| {
            (
                "openalex",
                "source".into(),
                super::normalize_issn(number).map(LookupTarget::Issn),
            )
        }))
        .chain(self.pubmed_doi.iter().map(|key| {
            (
                "pubmed",
                "confirm_doi".into(),
                pubmed::doi_target(key).map(LookupTarget::Direct),
            )
        }))
        .chain(
            [
                ("efetch", &self.pubmed_pmid),
                ("summary", &self.pubmed_summary),
            ]
            .into_iter()
            .flat_map(|(purpose, ids)| {
                ids.iter().map(move |key| {
                    (
                        "pubmed",
                        purpose.into(),
                        pubmed::pmid(key).map(LookupTarget::Direct),
                    )
                })
            }),
        )
        .chain(self.arxiv.iter().map(|raw| {
            let Some(key) = arxiv::Key::parse(raw) else {
                return ("arxiv", String::new(), None);
            };
            (
                "arxiv",
                key.purpose(),
                Some(LookupTarget::Direct(key.identity())),
            )
        }))
        .chain(self.europe.europe_pmc_reverse.iter().map(|raw| {
            (
                "europe_pmc",
                "reverse".into(),
                pubmed::pmid(raw).map(LookupTarget::Direct),
            )
        }))
        .chain(self.europe.europe_pmc.iter().map(|raw| {
            (
                "europe_pmc",
                "core".into(),
                super::normalize_europe_pmc(raw).map(LookupTarget::Direct),
            )
        }))
        .chain(self.pmlr.iter().map(|key| {
            (
                "pmlr",
                "exact".into(),
                super::pmlr::lookup(key.trim()).map(LookupTarget::Direct),
            )
        }))
        .chain(self.work_id.iter().map(|id| {
            (
                "openalex",
                "exact".into(),
                openalex::work_id(id).map(LookupTarget::OpenAlex),
            )
        }))
    }
}

impl Target {
    fn same_query(&self, other: &Target) -> bool {
        self.key == other.key && self.provider == other.provider && self.purpose == other.purpose
    }

    // A pending DOI can become a direct identity in this same round.
    // A Work ID, in contrast, can be associated with multiple publications.
    fn same_probe(&self, other: &Target) -> bool {
        self.same_query(other)
            && (matches!(self.key, LookupTarget::Direct(_)) || self.version == other.version)
    }

    // A verified link can consolidate two preprint records. Changing the
    // representative version does not make that record's existing queries new.
    fn was_planned(&self, paper: &Paper, prior: &[Target]) -> bool {
        prior.iter().any(|old| {
            self.same_query(old)
                && (self.version == old.version
                    || paper
                        .preprint_of(&old.version)
                        .is_some_and(|draft| draft.primary_identity == self.version))
        })
    }

    fn automatic(&self, paper: &Paper) -> bool {
        self.purpose != "summary" && (self.purpose != "reverse" || paper.preprints.is_empty())
    }

    fn selected(&self, (provider, purpose, key): (&str, String, Option<LookupTarget>)) -> bool {
        self.provider == provider && self.purpose == purpose && key.as_ref() == Some(&self.key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub version: Identifier,
    pub provider: String,
    pub key: LookupTarget,
    pub purpose: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Attempt {
    pub target: Target,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub satisfied: Vec<Target>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_lookup: Option<Box<super::sources::SourceResults>>,
    pub status: LookupStatus,
    pub problem: Option<Problem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_problems: Vec<Problem>,
}

impl Attempt {
    fn reject(&mut self, problem: Problem) {
        if !matches!(self.status, LookupStatus::Cancelled | LookupStatus::Partial) {
            self.status = LookupStatus::Failed;
        }
        if self.problem.is_some() {
            self.additional_problems.push(problem);
        } else {
            self.problem = Some(problem);
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Summary {
    pub completion_id: Uuid,
    pub paper_id: Uuid,
    pub mode: Mode,
    pub delivery: Delivery,
    pub delivery_cause: Option<String>,
    pub execution_problem: Option<ExecutionProblem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preference_warning: Option<Box<Error>>,
    pub current: Option<Target>,
    pub recorded_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub state: State,
    pub attempts: Vec<Attempt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<web::Report>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_state: Option<State>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_state: Option<State>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_web_with: Option<Uuid>,
}

fn independent_id(paper: &Paper, version: &Identifier, key: &Identifier) -> bool {
    matches!(
        key,
        Identifier::Doi(_) | Identifier::Pmid(_) | Identifier::Pmcid(_)
    ) && paper.direct_identifiers.contains(key)
        && paper
            .preprint_of(key)
            .map_or(&paper.primary_identity, |d| &d.primary_identity)
            == version
}

fn plan(p: &Paper) -> Vec<(Target, bool)> {
    let mut targets = Vec::new();
    let mut add = |version: &Identifier,
                   bib: &super::Bibliography,
                   provider: &str,
                   purpose: &str,
                   key: LookupTarget| {
        let target = Target {
            version: version.clone(),
            provider: provider.into(),
            key,
            purpose: purpose.into(),
        };
        let covered = bib.coverage.iter().any(|c| {
            c.source.provider == target.provider
                && c.lookup.target == target.key
                && c.lookup.purpose == target.purpose
        });
        if !targets.contains(&(target.clone(), covered)) {
            targets.push((target, covered));
        }
    };
    for key in &p.direct_identifiers {
        if let Identifier::EuropePmc(id) = key
            && europe_pmc::valid_key(id)
        {
            let (version, bib) = match p.preprint_of(key) {
                Some(d) => (&d.primary_identity, &d.bibliography),
                None => (&p.primary_identity, &p.bibliography),
            };
            add(
                version,
                bib,
                "europe_pmc",
                "core",
                LookupTarget::Direct(key.clone()),
            );
        }
        if matches!(key, Identifier::Pmlr(_)) {
            add(
                &p.primary_identity,
                &p.bibliography,
                "pmlr",
                "exact",
                LookupTarget::Direct(key.clone()),
            );
        }
    }
    for provider in ["crossref", "openalex"] {
        for key in &p.direct_identifiers {
            if !matches!(key, Identifier::Doi(_))
                || (provider == "crossref" && super::preprint::datacite(key).is_some())
            {
                continue;
            }
            let (version, bib) = match p.preprint_of(key) {
                Some(d) => (&d.primary_identity, &d.bibliography),
                None => (&p.primary_identity, &p.bibliography),
            };
            add(
                version,
                bib,
                provider,
                "exact",
                LookupTarget::Direct(key.clone()),
            );
        }
        if provider == "crossref" {
            if p.bibliography
                .publication_type
                .as_ref()
                .is_some_and(|t| t.value != super::PublicationType::Preprint)
            {
                for key in &p.direct_identifiers {
                    if matches!(key, Identifier::Doi(_)) && p.preprint_of(key).is_none() {
                        add(
                            &p.primary_identity,
                            &p.bibliography,
                            provider,
                            "reverse",
                            LookupTarget::Direct(key.clone()),
                        );
                    }
                }
            }
            let mut declarations = vec![];
            for (version, bib, doi) in p
                .preprints
                .iter()
                .flat_map(|d| {
                    d.published_dois
                        .iter()
                        .map(move |id| (&d.primary_identity, &d.bibliography, id.clone()))
                })
                .chain(
                    p.bibliography
                        .has_preprints
                        .iter()
                        .map(|f| (&p.primary_identity, &p.bibliography, f.value.clone())),
                )
                .chain(p.preprints.iter().flat_map(|d| {
                    d.revision_links()
                        .filter(|(_, target)| super::preprint::datacite(target).is_none())
                        .map(move |(_, target)| (&d.primary_identity, &d.bibliography, target))
                }))
            {
                if matches!(doi, Identifier::Doi(_))
                    && !p.direct_identifiers.contains(&doi)
                    && !declarations.contains(&doi)
                {
                    add(
                        version,
                        bib,
                        provider,
                        "exact",
                        LookupTarget::Direct(doi.clone()),
                    );
                    declarations.push(doi);
                }
            }
        }
    }
    for (version, bib, key) in medical::declarations(p) {
        if !p.direct_identifiers.contains(&key) {
            let (provider, purpose) = match key {
                Identifier::Pmid(_) => ("pubmed", "efetch"),
                Identifier::EuropePmc(_) => ("europe_pmc", "core"),
                _ => unreachable!(),
            };
            add(version, bib, provider, purpose, LookupTarget::Direct(key));
        }
    }
    for (version, bib) in p
        .preprints
        .iter()
        .map(|d| (&d.primary_identity, &d.bibliography))
        .chain((!p.is_preprint()).then_some((&p.primary_identity, &p.bibliography)))
    {
        let ids = p.direct_identifiers.iter().filter(|key| {
            p.preprint_of(key)
                .map_or(&p.primary_identity, |d| &d.primary_identity)
                == version
        });
        let pmid = ids.clone().find(|id| matches!(id, Identifier::Pmid(_)));
        if let Some(key) = pmid {
            for purpose in ["efetch", "summary"] {
                add(
                    version,
                    bib,
                    "pubmed",
                    purpose,
                    LookupTarget::Direct(key.clone()),
                );
            }
            if version == &p.primary_identity && !p.is_preprint() && bib.publication_type.is_some()
            {
                add(
                    version,
                    bib,
                    "europe_pmc",
                    "reverse",
                    LookupTarget::Direct(key.clone()),
                );
            }
        }
        if pmid.is_none()
            && ids
                .clone()
                .any(|id| matches!(id, Identifier::Doi(_) | Identifier::Pmcid(_)))
        {
            for clue in &bib.discovery {
                if clue
                    .source
                    .as_ref()
                    .is_some_and(|s| s.provider == "openalex")
                    && let Some(id) = clue
                        .value
                        .openalex
                        .as_ref()
                        .and_then(|w| w.pmid.as_deref())
                        .and_then(pubmed::pmid)
                {
                    add(version, bib, "pubmed", "efetch", LookupTarget::Direct(id));
                }
            }
        }
        if let Some(Identifier::Doi(doi)) = ids.clone().find(|id| matches!(id, Identifier::Doi(_)))
            && let Some(key) = pubmed::doi_target(doi)
            && ((pmid.is_none()
                && bib.abstract_text.is_none()
                && bib
                    .publication_type
                    .as_ref()
                    .is_some_and(|t| t.value == super::PublicationType::Journal))
                || bib.coverage.iter().any(|c| {
                    c.source.provider == "pubmed"
                        && c.lookup.purpose == "confirm_doi"
                        && c.lookup.target == LookupTarget::Direct(key.clone())
                }))
        {
            add(
                version,
                bib,
                "pubmed",
                "confirm_doi",
                LookupTarget::Direct(key),
            );
        }
        for fact in &bib.discovery {
            if let Some(source) = &fact.source
                && !fact.value.location_only()
                && !fact.value.secondary_position()
                && source.provider == "openalex"
                && let Some(work) = openalex::work_id(&source.record_id)
            {
                if let Some(pmcid) = fact.value.openalex.as_ref().and_then(|w| w.pmcid.as_ref())
                    && p.direct_identifiers
                        .iter()
                        .any(|key| independent_id(p, version, key))
                {
                    let key = Identifier::EuropePmc(format!("PMC:{pmcid}"));
                    if !p.direct_identifiers.contains(&key) {
                        add(
                            version,
                            bib,
                            "europe_pmc",
                            "core",
                            LookupTarget::Direct(key),
                        );
                    }
                }
                add(
                    version,
                    bib,
                    "openalex",
                    "exact",
                    LookupTarget::OpenAlex(work),
                );
            }
        }
    }
    for draft in &p.preprints {
        for key in &draft.direct_identifiers {
            if let Identifier::Doi(doi) = key
                && let Some(server) = rxiv::platform(draft, doi)
            {
                add(
                    &draft.primary_identity,
                    &draft.bibliography,
                    server.name(),
                    "exact",
                    LookupTarget::Direct(key.clone()),
                );
            }
            if matches!(key, Identifier::Arxiv(_)) {
                add(
                    &draft.primary_identity,
                    &draft.bibliography,
                    "arxiv",
                    "exact",
                    LookupTarget::Direct(key.clone()),
                );
                for c in &draft.bibliography.coverage {
                    if c.source.provider == "arxiv"
                        && c.lookup.purpose.starts_with("exact:v")
                        && c.lookup.target == LookupTarget::Direct(key.clone())
                    {
                        add(
                            &draft.primary_identity,
                            &draft.bibliography,
                            "arxiv",
                            &c.lookup.purpose,
                            c.lookup.target.clone(),
                        );
                    }
                }
            }
        }
    }
    for link in &p.bibliography.has_preprints {
        if super::preprint::is_ppr(&link.value) && !p.direct_identifiers.contains(&link.value) {
            add(
                &p.primary_identity,
                &p.bibliography,
                "europe_pmc",
                "core",
                LookupTarget::Direct(link.value.clone()),
            );
        }
        if matches!(link.value, Identifier::Arxiv(_)) && !p.direct_identifiers.contains(&link.value)
        {
            add(
                &p.primary_identity,
                &p.bibliography,
                "arxiv",
                "exact",
                LookupTarget::Direct(link.value.clone()),
            );
        }
    }
    for (version, bib) in p
        .preprints
        .iter()
        .map(|d| (&d.primary_identity, &d.bibliography))
        .chain((!p.is_preprint()).then_some((&p.primary_identity, &p.bibliography)))
    {
        for issn in bib.source_numbers() {
            add(version, bib, "openalex", "source", LookupTarget::Issn(issn));
        }
    }
    targets
}

impl Summary {
    fn interrupt(&mut self) {
        self.state = self.interrupted_state();
        if self.api_state == Some(State::Running) {
            self.api_state = Some(self.state.clone());
        }
        if self.web_state == Some(State::Running) {
            self.web_state = Some(State::Failed);
            if let Some(report) = &mut self.web {
                report.intervention = None;
            }
        }
    }

    fn interrupted_state(&self) -> State {
        if self.attempts.iter().any(|a| {
            matches!(
                a.status,
                LookupStatus::Matched | LookupStatus::Empty | LookupStatus::Partial
            )
        }) {
            State::Partial
        } else {
            State::Failed
        }
    }

    fn settle(&mut self, cancelled: bool) {
        let state = self.api_outcome(cancelled);
        self.api_state = Some(state.clone());
        if !matches!(self.mode, Mode::Automatic { .. }) || state == State::Cancelled {
            self.state = state;
            self.finished_at_ms = Some(now());
        }
    }

    fn api_outcome(&self, cancelled: bool) -> State {
        let good = self
            .attempts
            .iter()
            .filter(|a| matches!(a.status, LookupStatus::Matched | LookupStatus::Empty))
            .count();
        if cancelled
            || self
                .attempts
                .iter()
                .any(|a| a.status == LookupStatus::Cancelled)
        {
            State::Cancelled
        } else if good == self.attempts.len() {
            State::Completed
        } else if good == 0
            && !self
                .attempts
                .iter()
                .any(|a| a.status == LookupStatus::Partial)
        {
            State::Failed
        } else {
            State::Partial
        }
    }

    fn next(&self, p: &Paper, initial: Option<&[Target]>) -> Option<Target> {
        plan(p).into_iter().find_map(|(target, covered)| {
            let wanted = match &self.mode {
                Mode::Web => false,
                Mode::Complete => !covered && target.automatic(p),
                Mode::Automatic { excluded } => {
                    !covered && target.automatic(p) && !target.was_planned(p, excluded)
                }
                Mode::Refresh(refresh) => {
                    refresh.selectors().next().is_none()
                        || refresh.selectors().any(|s| target.selected(s))
                        || (!covered
                            && target.automatic(p)
                            && initial.is_some_and(|ts| !target.was_planned(p, ts)))
                }
            };
            (wanted
                && !self
                    .attempts
                    .iter()
                    .any(|a| a.target.same_probe(&target) || a.satisfied.contains(&target)))
            .then_some(target)
        })
    }
}

pub struct Pending {
    _owner: tempfile::NamedTempFile,
    pub completion_id: Uuid,
}

impl Library {
    fn missing_completion(&self, id: Uuid) -> Error {
        Error::new(ErrorKind::CompletionNotFound, "未找到补全记录", &self.path).because(id)
    }

    pub fn completion_history(&self, id: Uuid, page: super::search::Page) -> Result<Vec<Summary>> {
        let Some(db) = self.reader()? else {
            return Ok(vec![]);
        };
        let ids = db.prepare(
            "SELECT completion_id FROM completions WHERE paper_id=?1 ORDER BY rowid LIMIT ?2 OFFSET ?3"
        ).and_then(|mut stmt| {
            stmt.query_map(params![id,page.limit,page.offset],|r|r.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        }).map_err(|e|self.problem(e))?;
        ids.into_iter()
            .map(|id| self.completion_status(id))
            .collect()
    }

    fn read_completion(&self, db: &Connection, id: Uuid) -> Result<Summary> {
        db.query_row(
            "SELECT summary FROM completions WHERE completion_id=?1",
            [id],
            |r| decode(r, 0),
        )
        .optional()
        .map_err(|e| self.problem(e))?
        .ok_or_else(|| self.missing_completion(id))
    }

    fn completion_owner(&self, id: Uuid, recorded: bool) -> std::path::PathBuf {
        let stage = if recorded { "submit" } else { "execute" };
        self.path
            .with_file_name(format!("completion-{id}-{stage}.lock"))
    }

    pub fn completion_status(&self, id: Uuid) -> Result<Summary> {
        let mut summary = self.reconcile_completion(id, None)?;
        if summary.state == State::Running
            && let Some(owner) = summary.shared_web_with
        {
            let db = self.reader()?.ok_or_else(|| self.missing_completion(id))?;
            summary.web = self.read_completion(&db, owner)?.web;
        }
        Ok(summary)
    }

    pub(crate) fn reconcile_completion(
        &self,
        id: Uuid,
        handoff: Option<(Delivery, String)>,
    ) -> Result<Summary> {
        let summary = self.read_completion(
            &self.reader()?.ok_or_else(|| self.missing_completion(id))?,
            id,
        )?;
        let recorded = summary.state == State::Recorded;
        let path = self.completion_owner(id, recorded);
        if (!recorded && summary.state != State::Running)
            || (!(recorded && handoff.is_some()) && !self.owner_lost(&path)?)
        {
            return Ok(summary);
        }
        let mut db = self
            .open_existing(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_completion(id))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let mut latest = self.read_completion(&tx, id)?;
        if latest.state == summary.state {
            latest.interrupt();
            latest.execution_problem = Some(if recorded {
                let (delivery, cause) = handoff
                    .unwrap_or_else(|| (Delivery::Unconfirmed, "提交者已失联，未确认接管".into()));
                latest.delivery = delivery;
                latest.delivery_cause = Some(cause);
                ExecutionProblem::HandoffFailed
            } else {
                ExecutionProblem::ExecutorLost
            });
            self.save_completion(&tx, &latest)?;
            tx.commit().map_err(|e| self.problem(e))?;
            let _ = std::fs::remove_file(path);
        }
        Ok(latest)
    }

    /// An admission and its new automatic obligations become visible together.
    /// Deliver the returned responsibility only after a successful commit.
    pub fn admit_with_completion(
        &self,
        record: super::Publication<'_>,
    ) -> Result<(super::Admission, Option<Pending>)> {
        let mut db = self.writer()?;
        let tx = self.initialize(&mut db)?;
        let ids = record.identifiers();
        let proof = super::pmlr::verify(&tx, record).map_err(|e| self.problem(e))?;
        let before = match super::resolve(&tx, ids.clone(), record, proof.as_ref(), None)
            .map_err(|e| self.problem(e))?
        {
            super::RecordMatch::Matched(paper) => Some(paper),
            _ => None,
        };
        let result = super::admit_record(&tx, record, ids, None).map_err(|e| self.problem(e))?;
        let pending = match &result {
            super::Admission::Created(paper)
            | super::Admission::Supplemented { paper, .. }
            | super::Admission::Promoted { paper, .. } => {
                self.record_increment(&tx, before.as_ref(), paper)?
            }
            _ => None,
        };
        tx.commit().map_err(|e| self.problem(e))?;
        Ok((self.adopt_admission(result), pending))
    }

    /// Call inside the writer transaction with the Paper at both boundaries.
    pub(super) fn record_increment(
        &self,
        db: &Connection,
        before: Option<&Paper>,
        after: &Paper,
    ) -> Result<Option<Pending>> {
        let excluded: Vec<_> = before.into_iter().flat_map(plan).map(|(t, _)| t).collect();
        let new_article = web::eligible(after)
            && before.is_none_or(|prior| {
                let old = web::Article::current(prior);
                let new = web::Article::current(after);
                old.address.is_none() || old.version != new.version || old.revision != new.revision
            });
        if !new_article
            && !plan(after).iter().any(|(t, covered)| {
                !*covered && t.automatic(after) && !t.was_planned(after, &excluded)
            })
        {
            return Ok(None);
        }
        self.record(db, after, Mode::Automatic { excluded })
            .map(Some)
    }

    pub(crate) fn record_completion(&self, paper_id: Uuid, mode: Mode) -> Result<Pending> {
        let mut db = self
            .open_existing(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_paper(paper_id))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let paper = read_paper(&tx, paper_id)
            .optional()
            .map_err(|e| self.problem(e))?
            .ok_or_else(|| self.missing_paper(paper_id))?;
        if let Mode::Refresh(refresh) = &mode {
            let targets = plan(&paper);
            if refresh
                .selectors()
                .any(|s| !targets.iter().any(|(target, _)| target.selected(s.clone())))
            {
                return Err(Error::new(
                    ErrorKind::InvalidQuery,
                    "刷新目标须适用于该文献的出版记录或已知版本声明",
                    &self.path,
                ));
            }
        }
        let pending = self.record(&tx, &paper, mode)?;
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(pending)
    }

    fn record(&self, db: &Connection, paper: &Paper, mode: Mode) -> Result<Pending> {
        let completion_id = Uuid::new_v4();
        let mut summary = Summary {
            completion_id,
            paper_id: paper.paper_id,
            mode,
            delivery: Delivery::Recorded,
            delivery_cause: None,
            execution_problem: None,
            preference_warning: None,
            current: None,
            state: State::Recorded,
            attempts: vec![],
            web: None,
            api_state: None,
            web_state: None,
            shared_web_with: None,
            recorded_at_ms: now(),
            finished_at_ms: None,
        };
        if matches!(summary.mode, Mode::Web) {
            summary.web = Some(web::Report::new(paper));
        } else {
            summary.current = summary.next(paper, None);
        }
        db.execute(
            "INSERT INTO completions VALUES(?1,?2,?3)",
            params![
                completion_id,
                paper.paper_id,
                encode(&summary).map_err(|e| self.problem(e))?
            ],
        )
        .map_err(|e| self.problem(e))?;
        Ok(Pending {
            completion_id,
            _owner: self.claim_owner(self.completion_owner(completion_id, true))?,
        })
    }

    pub async fn execute_completion(
        &self,
        paper_id: Uuid,
        mode: Mode,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<Summary> {
        let pending = self.record_completion(paper_id, mode)?;
        self.run_completion(pending.completion_id, client, wait, || {})
            .await
    }

    pub(crate) async fn run_completion(
        &self,
        id: Uuid,
        client: &Coordinator,
        wait: Wait,
        accepted: impl FnOnce(),
    ) -> Result<Summary> {
        let mut db = self
            .open_existing(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.problem(id))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let mut summary = self.read_completion(&tx, id)?;
        if summary.state != State::Recorded {
            return Err(self.problem("不能重复接管补全"));
        }
        let paper_id = summary.paper_id;
        let paper = read_paper(&tx, paper_id)
            .optional()
            .map_err(|e| self.problem(e))?
            .ok_or_else(|| self.missing_paper(paper_id))?;
        let _owner = self.claim_owner(self.completion_owner(id, false))?;
        summary.delivery = Delivery::Accepted;
        summary.state = State::Running;
        let initial = matches!(&summary.mode, Mode::Refresh(_))
            .then(|| plan(&paper).into_iter().map(|(t, _)| t).collect::<Vec<_>>());
        if summary.web.is_none() {
            summary.api_state = Some(State::Running);
        } else {
            summary.web_state = Some(State::Running);
        }
        let next = summary.next(&paper, None);
        if next.is_none() && summary.web.is_none() {
            summary.settle(false);
        }
        summary.current = next;
        self.save_completion(&tx, &summary)?;
        tx.commit().map_err(|e| self.problem(e))?;
        accepted();
        let result = async {
            if summary.web.is_some() {
                return self
                    .complete_web(&db, &mut summary, wait.clone(), &wait.cancel)
                    .await;
            }
            self.complete_targets(&db, &mut summary, initial.as_deref(), client, wait.clone())
                .await?;
            if summary.state == State::Running {
                self.automatic_web(&db, &mut summary, wait).await?;
            }
            Ok(())
        }
        .await;
        if let Err(error) = &result {
            let mut saved = self.read_completion(&db, id)?;
            // The attempt may have rolled back. Only the warning arose outside SQLite.
            saved.preference_warning = summary.preference_warning.take();
            saved.interrupt();
            saved.execution_problem = Some(ExecutionProblem::local(error));
            saved.finished_at_ms = Some(now());
            self.save_completion(&db, &saved)?;
        }
        result.map(|()| summary)
    }

    async fn complete_targets(
        &self,
        db: &Connection,
        summary: &mut Summary,
        initial: Option<&[Target]>,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<()> {
        let paper_id = summary.paper_id;
        let begin = || {
            Transaction::new_unchecked(db, TransactionBehavior::Immediate)
                .map_err(|e| self.problem(e))
        };
        let commit_attempt = |tx: Transaction<'_>,
                              summary: &mut Summary,
                              attempt,
                              numbers: Vec<(String, String)>| {
            summary.attempts.push(attempt);
            let cancelled = self.advance(&tx, summary, initial, &wait, !numbers.is_empty())?;
            tx.commit().map_err(|e| self.problem(e))?;
            self.finish_preferences(db, summary, numbers, cancelled)
        };
        while let Some(target) = summary.current.take() {
            let refresh = match &summary.mode {
                Mode::Refresh(r) => Some(r),
                _ => None,
            };
            if let LookupTarget::Issn(number) = &target.key {
                let lookup = super::sources::SourceLookup {
                    target: super::sources::SourceTarget::Issn(number.clone()),
                    limit: 100,
                };
                let result = match lookup
                    .fetch_with_evidence(
                        self,
                        client,
                        wait.clone(),
                        refresh.is_none().then_some(db),
                    )
                    .await
                {
                    Ok(result) => result,
                    Err(error) if error.kind == ErrorKind::LibraryStore => return Err(error),
                    Err(error) => super::sources::SourceResults::registry_error(error),
                };
                let tx = begin()?;
                let attempt = self.apply_source(&tx, paper_id, target, &lookup, result)?;
                let numbers = attempt
                    .source_lookup
                    .as_ref()
                    .map(|result| result.journal_numbers())
                    .unwrap_or_default();
                commit_attempt(tx, summary, attempt, numbers)?;
                continue;
            }
            let spellings = || refresh.into_iter().flat_map(Refresh::spellings);
            let mut records: Vec<super::Evidence> = vec![];
            let mut disputed = std::collections::HashSet::new();
            let mut collect = |page: &crossref::Page| {
                for row in &page.rows {
                    if row.problem == Some(crossref::Problem::CompetingPublication) {
                        continue;
                    }
                    if target.purpose == "reverse"
                        && matches!(
                            row.problem,
                            Some(crossref::Problem::Duplicate | crossref::Problem::UnexpectedDoi)
                        )
                    {
                        // A rejected hit may be the same draft claiming a
                        // different publication under another spelling.
                        disputed.insert(row.doi.clone());
                    }
                    if let Some(record) = &row.evidence {
                        if target.purpose == "reverse"
                            && let Some(existing) = records.iter().find(|r| r.doi == record.doi)
                        {
                            let targets = |r: &super::Evidence| {
                                r.published_dois
                                    .iter()
                                    .cloned()
                                    .collect::<std::collections::HashSet<_>>()
                            };
                            if targets(existing) != targets(record) {
                                disputed.insert(record.doi.clone());
                            }
                        } else {
                            let mut record = record.clone();
                            if let Some(doi) = &record.doi {
                                for raw in spellings() {
                                    record.discovery.observe_doi(raw, doi);
                                }
                            }
                            records.push(record);
                        }
                    }
                }
                Ok(())
            };
            let groups = match &target.key {
                key if target.provider == "pubmed" => {
                    pubmed::Exact::probe(key, &target.purpose)
                        .map_err(|_| self.problem("无效 PubMed 目标"))?
                        .fetch_progress(client, wait.clone(), |page, _| collect(page))
                        .await?
                }
                LookupTarget::Direct(Identifier::Arxiv(key)) => {
                    let revision = target.purpose.strip_prefix("exact:").unwrap_or_default();
                    arxiv::Exact::new(&[format!("{key}{revision}")])
                        .map_err(|_| self.problem("无效 arXiv 编号"))?
                        .fetch_progress(client, wait.clone(), |page, _| collect(page))
                        .await?
                }
                LookupTarget::Direct(Identifier::Pmid(key)) => {
                    europe_pmc::Exact::new(&[format!("MED:{key}")])
                        .map_err(|_| self.problem("无效 Europe PMC PMID"))?
                        .fetch_progress(client, wait.clone(), |page, _| collect(page))
                        .await?
                }
                LookupTarget::Direct(Identifier::EuropePmc(key)) => {
                    europe_pmc::Exact::new(std::slice::from_ref(key))
                        .map_err(|_| self.problem("无效 Europe PMC 来源键"))?
                        .fetch_progress(client, wait.clone(), |page, _| collect(page))
                        .await?
                }
                LookupTarget::Direct(Identifier::Pmlr(key)) => {
                    pmlr::Exact::new(std::slice::from_ref(key))
                        .map_err(|_| self.problem("无效 PMLR 文章键"))?
                        .fetch_progress(client, wait.clone(), |page, _| collect(page))
                        .await?
                }
                LookupTarget::Direct(Identifier::Doi(doi))
                    if let Some(server) = rxiv::Server::from_name(&target.provider) =>
                {
                    rxiv::Exact::new(server, std::slice::from_ref(doi))
                        .map_err(|_| self.problem("无效预印本 DOI"))?
                        .fetch_progress(client, wait.clone(), |page, _| collect(page))
                        .await?
                }
                LookupTarget::Direct(Identifier::Doi(doi)) if target.purpose == "reverse" => {
                    let paper = read_paper(db, paper_id)
                        .optional()
                        .map_err(|e| self.problem(e))?;
                    let stored = paper.iter().flat_map(|p| &p.bibliography.doi_spellings);
                    crossref::reverse(
                        doi,
                        spellings().chain(stored),
                        client,
                        wait.clone(),
                        collect,
                    )
                    .await?
                }
                LookupTarget::Direct(Identifier::Doi(doi)) if target.provider == "crossref" => {
                    crossref::Exact::new(std::slice::from_ref(doi))
                        .map_err(|_| self.problem("无效 DOI"))?
                        .fetch(client, wait.clone(), collect)
                        .await?
                }
                key => {
                    let exact = match key {
                        LookupTarget::OpenAlex(work) => openalex::Exact::single_work(work),
                        LookupTarget::Direct(Identifier::Doi(doi)) => {
                            openalex::Exact::new(&[], std::slice::from_ref(doi))
                                .map_err(|_| self.problem("无效 DOI"))?
                        }
                        _ => unreachable!(),
                    };
                    exact
                        .fetch_progress(client, wait.clone(), |page, _| collect(page))
                        .await?
                }
            };
            let mut groups = groups;
            if records.iter().any(|record| disputed.contains(&record.doi)) {
                if !groups[0].problems.contains(&crossref::Problem::Duplicate) {
                    groups[0].problems.push(crossref::Problem::Duplicate);
                }
                if groups[0].targets[0].status != LookupStatus::Cancelled {
                    groups[0].targets[0].status = LookupStatus::Partial;
                }
            }
            let group = &groups[0];
            let tx = begin()?;
            let mut numbers = vec![];
            let mut attempt = Attempt {
                target,
                satisfied: vec![],
                source_lookup: None,
                status: group.targets[0].status,
                problem: group.problems.first().copied().map(Problem::Provider),
                additional_problems: group
                    .problems
                    .iter()
                    .skip(1)
                    .copied()
                    .map(Problem::Provider)
                    .collect(),
            };
            // Completion asked EFetch for one PMID. A mixed response cannot
            // verify that endpoint, even if one row happens to match it.
            if attempt.target.provider == "pubmed"
                && group.problems.contains(&crossref::Problem::UnexpectedPmid)
            {
                attempt.status = LookupStatus::Failed;
                records.clear();
            }
            let original = read_paper(&tx, paper_id)
                .optional()
                .map_err(|e| self.problem(e))?;
            if let Some(paper) = original
                && let Some((current, _)) = plan(&paper)
                    .into_iter()
                    .filter(|(t, _)| t.same_probe(&attempt.target))
                    .min_by_key(|(t, _)| t.version != attempt.target.version)
            {
                if let Some(first) = records.first()
                    && first.discovery.rxiv.is_some()
                    && records.len() > 1
                    && let Some(conflict) = super::search::revision_conflict(
                        &tx,
                        first,
                        records
                            .iter()
                            .flat_map(|e| e.published_dois.iter().cloned()),
                    )
                    .map_err(|e| self.problem(e))?
                {
                    attempt.reject(Problem::Conflict(conflict));
                    records.clear();
                }
                for record in records {
                    if disputed.contains(&record.doi) {
                        continue;
                    }
                    // A Work-level clue needs independent evidence on the original version.
                    if let LookupTarget::Direct(
                        key @ (Identifier::EuropePmc(_) | Identifier::Pmid(_)),
                    ) = &attempt.target.key
                        && !medical::declarations(&paper).any(|(version, _, id)| {
                            version == &attempt.target.version && &id == key
                        })
                        && !paper
                            .bibliography
                            .has_preprints
                            .iter()
                            .any(|link| &link.value == key && super::preprint::is_ppr(key))
                        && (!paper.direct_identifiers.contains(key)
                            || current.version != attempt.target.version)
                        && !record.with_publication(|r| {
                            r.identifiers()
                                .iter()
                                .any(|id| independent_id(&paper, &attempt.target.version, id))
                        })
                    {
                        attempt.reject(Problem::InsufficientEvidence);
                        continue;
                    }
                    if matches!(attempt.target.key, LookupTarget::OpenAlex(_))
                        && !std::iter::once(&record)
                            .chain(&record.linked_preprints)
                            .any(|e| {
                                e.with_publication(|r| {
                                    r.identifiers().iter().any(|id| {
                                        paper.direct_identifiers.contains(id)
                                            && paper
                                                .preprint_of(id)
                                                .map_or(&paper.primary_identity, |d| {
                                                    &d.primary_identity
                                                })
                                                == &attempt.target.version
                                    })
                                })
                            })
                    {
                        attempt.reject(Problem::InsufficientEvidence);
                        continue;
                    }
                    let result = medical::apply(&tx, &paper, &record, &current)
                        .map_err(|e| self.problem(e))?;
                    match result {
                        super::Admission::WithWarnings(_) => {
                            unreachable!("admission still in transaction")
                        }
                        super::Admission::Conflict(conflict) => {
                            attempt.reject(Problem::Conflict(conflict));
                        }
                        super::Admission::InsufficientEvidence => {
                            attempt.reject(Problem::InsufficientEvidence);
                        }
                        super::Admission::Reused(updated)
                        | super::Admission::Created(updated)
                        | super::Admission::Supplemented { paper: updated, .. }
                        | super::Admission::Promoted { paper: updated, .. } => {
                            if attempt.target.provider == "openalex" {
                                numbers = updated.bibliography.journal_numbers();
                            }
                            if attempt.target.provider == "europe_pmc"
                                && attempt.target.purpose == "reverse"
                            {
                                if let Some(link) =
                                    record.lookups.iter().find(|l| l.purpose == "reverse")
                                {
                                    attempt.status = link.status;
                                } else {
                                    attempt.status = LookupStatus::Partial;
                                    attempt.problem = Some(Problem::MissingRelationFields);
                                }
                            }
                            for lookup in &record.lookups {
                                if (matches!(lookup.target, LookupTarget::OpenAlex(_))
                                    || matches!(
                                        attempt.target.provider.as_str(),
                                        "pubmed" | "europe_pmc"
                                    ))
                                    && (lookup.target != attempt.target.key
                                        || lookup.purpose != attempt.target.purpose)
                                {
                                    attempt.satisfied.push(Target {
                                        version: match &lookup.target {
                                            LookupTarget::Direct(id) => {
                                                updated.preprint_of(id).map_or_else(
                                                    || updated.primary_identity.clone(),
                                                    |d| d.primary_identity.clone(),
                                                )
                                            }
                                            _ if record.linked_preprints.is_empty() => {
                                                attempt.target.version.clone()
                                            }
                                            _ => updated.primary_identity.clone(),
                                        },
                                        key: lookup.target.clone(),
                                        purpose: lookup.purpose.clone(),
                                        ..attempt.target.clone()
                                    });
                                }
                            }
                        }
                    }
                }
                if (attempt.status == LookupStatus::Empty
                    && group.targets[0].status == LookupStatus::Empty)
                    || (attempt.target.purpose == "reverse"
                        && attempt.target.provider == "crossref"
                        && attempt.status == LookupStatus::Matched)
                {
                    let coverage = super::Coverage {
                        lookup: super::Lookup {
                            target: attempt.target.key.clone(),
                            purpose: attempt.target.purpose.clone(),
                            status: attempt.status,
                        },
                        source: super::Observation {
                            provider: group.provider.clone(),
                            record_id: match &attempt.target.key {
                                LookupTarget::Direct(Identifier::Doi(d))
                                | LookupTarget::Direct(Identifier::Pmid(d))
                                | LookupTarget::Direct(Identifier::Arxiv(d))
                                | LookupTarget::Direct(Identifier::EuropePmc(d))
                                | LookupTarget::Direct(Identifier::Pmlr(d))
                                | LookupTarget::OpenAlex(d) => d.clone(),
                                _ => unreachable!(),
                            },
                            observed_at: group.observed_at,
                        },
                    };
                    let shared = plan(&paper).into_iter().filter_map(|(other, covered)| {
                        (other != current
                            && other.same_probe(&current)
                            && (!covered || refresh.is_some()))
                        .then_some(other)
                    });
                    attempt.satisfied.extend(shared);
                    let versions = std::iter::once(&current.version)
                        .chain(attempt.satisfied.iter().map(|other| &other.version));
                    super::metadata::record_coverage(&tx, paper, versions, &coverage)
                        .map_err(|e| self.problem(e))?;
                }
            } else {
                attempt.status = LookupStatus::Failed;
                attempt.problem = Some(Problem::TargetLost);
            }
            commit_attempt(tx, summary, attempt, numbers)?;
        }
        Ok(())
    }

    fn finish_preferences(
        &self,
        db: &Connection,
        summary: &mut Summary,
        numbers: Vec<(String, String)>,
        cancelled: bool,
    ) -> Result<()> {
        if numbers.is_empty() {
            return Ok(());
        }
        let warning = self
            .adopt_journal_numbers(numbers)
            .err()
            .filter(|_| summary.preference_warning.is_none());
        if let Some(error) = warning {
            summary.preference_warning = Some(Box::new(super::sources::preference_warning(error)));
        } else if summary.current.is_some() {
            return Ok(());
        }
        if summary.current.is_none() {
            summary.settle(cancelled);
        }
        self.save_completion(db, summary)
    }

    fn advance(
        &self,
        tx: &Connection,
        summary: &mut Summary,
        initial: Option<&[Target]>,
        wait: &Wait,
        pending_preferences: bool,
    ) -> Result<bool> {
        let attempt = summary.attempts.last().unwrap();
        let mut next = if matches!(attempt.problem, Some(Problem::TargetLost)) {
            None
        } else {
            let paper = read_paper(tx, summary.paper_id).map_err(|e| self.problem(e))?;
            summary.next(&paper, initial)
        };
        let cancelled = next.is_some() && wait.cancel.is_cancelled();
        if cancelled
            || attempt
                .problem
                .iter()
                .chain(&attempt.additional_problems)
                .any(|p| {
                    matches!(
                        p,
                        Problem::Provider(crossref::Problem::Transport(
                            crate::provider::Failure::BudgetExhausted
                        ))
                    )
                })
        {
            next = None;
        }
        summary.current = next;
        if summary.current.is_none() && !pending_preferences {
            summary.settle(cancelled);
        }
        self.save_completion(tx, summary)?;
        Ok(cancelled)
    }

    fn save_completion(&self, db: &Connection, summary: &Summary) -> Result<()> {
        db.execute(
            "UPDATE completions SET summary=?2 WHERE completion_id=?1",
            params![
                summary.completion_id,
                encode(summary).map_err(|e| self.problem(e))?
            ],
        )
        .map_err(|e| self.problem(e))?;
        Ok(())
    }
}
