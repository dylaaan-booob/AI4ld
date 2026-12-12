//! A Source has a native identity independent of a Search or a Paper.
use super::{
    Library, Observation,
    search::{decode, encode},
};
use crate::{
    Result,
    config::source_id,
    provider::{self, Coordinator, Wait, pages::Problem},
    registry::{Registry, RegistryQuery},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceTarget {
    Id(String),
    Issn(String),
    Name(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceLookup {
    pub target: SourceTarget,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub issn_l: Option<String>,
    /// OpenAlex lists serial numbers without identifying the medium.
    pub issns: Vec<String>,
    pub publisher: Option<String>,
    pub aliases: Vec<String>,
    pub abbreviation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceEvidence {
    #[serde(flatten)]
    pub source: Source,
    pub observation: Observation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registry_release: Option<String>,
}

impl SourceEvidence {
    fn from_registry(source: Source, release: &str, observed_at: u64) -> Self {
        Self {
            observation: Observation {
                provider: "openalex".into(),
                record_id: source.id.clone(),
                observed_at,
            },
            source,
            registry_release: Some(release.into()),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SourceRoute {
    Online,
    Registry,
    Known,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SourceStatus {
    Confirmed,
    Ambiguous,
    Discovery,
    Empty,
    Incomplete,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preference_warning: Option<Box<crate::Error>>,
    pub status: SourceStatus,
    pub route: SourceRoute,
    /// Also recorded on an online fallback after an exact local miss.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registry_release: Option<String>,
    pub problems: Vec<Problem>,
    pub total: Option<u64>,
    pub retrieved: u64,
    pub observed_at: u64,
    pub limited: bool,
    pub competing_ids: Vec<String>,
    /// Matching identities known locally but absent from this response.
    pub previously_known: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SourceResults {
    #[serde(flatten)]
    pub report: SourceReport,
    pub sources: Vec<SourceEvidence>,
}

// TOML diagnostics can quote the offending line. Only carry the operation
// and resource to history and IPC when the preferences file is unreadable.
pub(crate) fn preference_warning(mut error: crate::Error) -> crate::Error {
    if error.kind == crate::ErrorKind::Config {
        error.cause = None;
    }
    error.message = format!("未能自动选用期刊号码，{}", error.message);
    error
}

impl SourceResults {
    pub(super) fn registry_error(error: crate::Error) -> Self {
        Self::registry_failure(match error.kind {
            crate::ErrorKind::UnsupportedRegistryFormat => Problem::UnsupportedRegistryFormat,
            crate::ErrorKind::InvalidRegistry => Problem::InvalidRegistry,
            _ => Problem::Transport(provider::Failure::LocalResource),
        })
    }

    fn registry_failure(problem: Problem) -> Self {
        Self {
            report: SourceReport {
                preference_warning: None,
                status: SourceStatus::Failed,
                route: SourceRoute::Registry,
                registry_release: None,
                total: None,
                retrieved: 0,
                observed_at: super::search::now(),
                limited: false,
                competing_ids: vec![],
                previously_known: vec![],
                problems: vec![problem],
            },
            sources: vec![],
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SharedIssn {
    pub issn: String,
    pub source_ids: Vec<String>,
}

fn name_key(name: &str) -> SourceTarget {
    SourceTarget::Name(crate::registry::name_key(name))
}

impl SourceTarget {
    fn local_key(&self) -> Self {
        match self {
            Self::Name(name) => name_key(name),
            _ => self.clone(),
        }
    }

    fn normalized(&self) -> Result<Self> {
        match self {
            Self::Name(raw) if !raw.trim().is_empty() => Ok(Self::Name(raw.trim().to_owned())),
            Self::Name(_) => Err(provider::invalid("请输入来源名、别名或缩写")),
            Self::Issn(raw) => super::normalize_issn(raw)
                .map(Self::Issn)
                .ok_or_else(|| provider::invalid("请提供有效的 ISSN 或 eISSN")),
            Self::Id(raw) => source_id(raw)
                .map(Self::Id)
                .ok_or_else(|| provider::invalid("请提供有效的 OpenAlex Source ID")),
        }
    }
}

impl SourceLookup {
    pub(crate) fn checked(&self) -> Result<Self> {
        if !(1..=100).contains(&self.limit) {
            return Err(provider::invalid("来源展示限量应为 1 至 100"));
        }
        Ok(Self {
            target: self.target.normalized()?,
            limit: self.limit,
        })
    }

    fn local(&self, library: &Library) -> Result<Option<SourceResults>> {
        let (query, limit) = match &self.target {
            SourceTarget::Name(name) => (RegistryQuery::Name(name), Some(self.limit)),
            SourceTarget::Issn(number) => (RegistryQuery::Issn(number), None),
            SourceTarget::Id(id) => (RegistryQuery::Id(id), None),
        };
        let Some(found) = library.source_registry().lookup(query, limit)? else {
            return Ok(None);
        };
        let observed_at = super::search::now();
        let status = if found.total == 0 {
            SourceStatus::Empty
        } else if matches!(self.target, SourceTarget::Name(_)) {
            SourceStatus::Discovery
        } else {
            SourceStatus::Confirmed
        };
        let report = SourceReport {
            preference_warning: None,
            status,
            route: SourceRoute::Registry,
            registry_release: Some(found.release.clone()),
            total: Some(found.total as u64),
            retrieved: found.sources.len() as u64,
            observed_at,
            limited: found.total > self.limit,
            competing_ids: vec![],
            previously_known: vec![],
            problems: vec![],
        };
        let sources = found
            .sources
            .into_iter()
            .map(|source| SourceEvidence::from_registry(source, &found.release, observed_at))
            .collect();
        Ok(Some(SourceResults { report, sources }))
    }

    pub(crate) async fn fetch(
        &self,
        library: &Library,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<SourceResults> {
        self.fetch_with_evidence(library, client, wait, None).await
    }

    pub(super) async fn fetch_with_evidence(
        &self,
        library: &Library,
        client: &Coordinator,
        wait: Wait,
        reuse: Option<&Connection>,
    ) -> Result<SourceResults> {
        let release = match self.local(library)? {
            Some(local) if wait.cancel.is_cancelled() => {
                let mut result = SourceResults::registry_failure(Problem::Transport(
                    provider::Failure::Cancelled,
                ));
                result.report.registry_release = local.report.registry_release;
                return Ok(result);
            }
            Some(local) if !local.sources.is_empty() => return Ok(local),
            Some(miss) => miss.report.registry_release,
            None => None,
        };
        if let (Some(db), SourceTarget::Issn(issn)) = (reuse, &self.target)
            && !wait.cancel.is_cancelled()
            && let Some(mut receipt) = db
                .query_row(
                    "SELECT receipt FROM source_checks WHERE issn=?1
                       AND json_extract(receipt,'$.report.status')='confirmed'",
                    [issn],
                    |row| decode::<SourceReceipt>(row, 0),
                )
                .optional()
                .map_err(|e| library.problem(e))?
        {
            receipt.report.route = SourceRoute::Known;
            receipt.report.limited = false;
            return library.read_sources(receipt);
        }
        if let Some(db) = reuse
            && !wait.cancel.is_cancelled()
        {
            let facts = known(db, &self.target).map_err(|e| library.problem(e))?;
            if facts.len() > 1 {
                let sources: Vec<_> = facts.into_iter().map(|(_, item)| item).collect();
                return Ok(SourceResults {
                    report: SourceReport {
                        preference_warning: None,
                        route: SourceRoute::Known,
                        status: SourceStatus::Ambiguous,
                        registry_release: release,
                        problems: vec![],
                        total: None,
                        retrieved: sources.len() as u64,
                        observed_at: super::search::now(),
                        limited: false,
                        competing_ids: vec![],
                        previously_known: vec![],
                    },
                    sources,
                });
            }
        }
        let mut results =
            provider::openalex::fetch_sources(&self.target, self.limit, client, wait).await;
        results.report.registry_release = release;
        Ok(results)
    }
}

/// Only a publication position already accepted for this record is eligible.
/// A Work can confirm a source ID and its numbers, never uniqueness by ISSN.
pub(super) fn remember_position(
    db: &Connection,
    venue: &super::PublicationSource,
    observation: Option<&Observation>,
) -> rusqlite::Result<()> {
    let (Some(observation), Some(id), Some(kind)) = (
        observation.filter(|o| o.provider == "openalex"),
        venue.source_id.as_ref(),
        venue.location.as_ref().and_then(|p| p.source_type.as_ref()),
    ) else {
        return Ok(());
    };
    let mut issns = vec![];
    let mut issn_l = None;
    for number in &venue.issns {
        if number.role == super::IssnRole::Linking {
            issn_l = Some(number.value.clone());
        } else if !issns.contains(&number.value) {
            issns.push(number.value.clone());
        }
    }
    remember(
        db,
        &SourceEvidence {
            observation: observation.clone(),
            registry_release: None,
            source: Source {
                id: id.clone(),
                kind: kind.clone(),
                name: venue.name.clone().unwrap_or_default(),
                issns,
                issn_l,
                publisher: None,
                aliases: vec![],
                abbreviation: None,
            },
        },
    )?;
    Ok(())
}

fn remember(db: &Connection, item: &SourceEvidence) -> rusqlite::Result<i64> {
    let fact: i64 = db.query_row(
        "INSERT INTO source_facts(source_id,description,observed_at,registry_release,record_id) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(source_id,description,registry_release,record_id) DO UPDATE SET observed_at=max(excluded.observed_at,observed_at)
         RETURNING fact_id",
        params![item.source.id, encode(&item.source)?, item.observation.observed_at as i64, item.registry_release.as_deref().unwrap_or_default(), item.observation.record_id],
        |row| row.get(0),
    )?;
    let src = &item.source;
    let names = std::iter::once(&src.name)
        .chain(&src.aliases)
        .chain(&src.abbreviation);
    for key in std::iter::once(SourceTarget::Id(src.id.clone()))
        .chain(src.issns.iter().cloned().map(SourceTarget::Issn))
        .chain(
            names
                .filter(|name| !name.is_empty())
                .map(|name| name_key(name)),
        )
    {
        db.execute(
            "INSERT OR IGNORE INTO source_keys(lookup,fact_id) VALUES(?1,?2)",
            params![encode(&key)?, fact],
        )?;
    }
    Ok(fact)
}

// A direct ID response can establish the ID's own numbers, but cannot
// rule out an unseen competitor from an incomplete ISSN lookup.
pub(super) fn incomplete_check(db: &Connection, issn: &str) -> rusqlite::Result<bool> {
    db.prepare(
        "SELECT 1 FROM source_checks WHERE issn=?1
                AND json_extract(receipt,'$.report.status')='incomplete'",
    )?
    .exists([issn])
}

// The latest display record alone cannot rule out a conflicting source type.
pub(super) fn identities(
    db: &Connection,
    target: &SourceTarget,
) -> rusqlite::Result<Vec<(String, String)>> {
    db.prepare(
        "SELECT DISTINCT source_id, json_extract(description, '$.kind')
         FROM source_facts WHERE source_id IN (
            SELECT f.source_id FROM source_keys k JOIN source_facts f USING(fact_id) WHERE k.lookup=?1
         )",
    )?.query_map([encode(target)?], |row| Ok((row.get(0)?,row.get(1)?)))?.collect()
}

pub(super) fn known(
    db: &Connection,
    target: &SourceTarget,
) -> rusqlite::Result<Vec<(i64, SourceEvidence)>> {
    let mut stmt = db.prepare(
        "SELECT description,observed_at,record_id,fact_id,NULLIF(registry_release,'') FROM
          (SELECT f.*, row_number() OVER(PARTITION BY source_id ORDER BY observed_at DESC,fact_id DESC) AS rank
           FROM source_keys k JOIN source_facts f USING(fact_id) WHERE k.lookup=?1)
         WHERE rank=1 ORDER BY source_id",
    )?;
    stmt.query_map([encode(&target.local_key())?], |row| {
        let observation = Observation {
            provider: "openalex".into(),
            record_id: row.get(2)?,
            observed_at: row.get::<_, i64>(1)? as u64,
        };
        Ok((
            row.get(3)?,
            SourceEvidence {
                source: decode(row, 0)?,
                observation,
                registry_release: row.get(4)?,
            },
        ))
    })?
    .collect()
}

// Keep the result payload out of the execution socket. Each reference points to
// an immutable description, with the time from this lookup, even across a race.
#[derive(Serialize, Deserialize)]
pub(crate) struct SourceReceipt {
    report: SourceReport,
    facts: Vec<(i64, u64)>,
}

impl Library {
    pub fn source_registry(&self) -> crate::registry::SourceRegistry {
        crate::registry::SourceRegistry::new(self.path.with_file_name("openalex-sources.sqlite"))
    }

    // A later observation may omit identifiers verified earlier for this ID.
    pub(crate) fn source_descriptions(&self, id: &str) -> Result<Vec<Source>> {
        let Some(db) = self.reader()? else {
            return Ok(vec![]);
        };
        db.prepare(
            "SELECT description FROM source_facts WHERE source_id=?1
                    ORDER BY observed_at DESC,fact_id DESC",
        )
        .and_then(|mut stmt| stmt.query_map([id], |row| decode(row, 0))?.collect())
        .map_err(|e| self.problem(e))
    }

    pub(crate) fn shared_issns(&self, numbers: &[String]) -> Result<Vec<SharedIssn>> {
        let mut shared = vec![];
        let Some(db) = self.reader()? else {
            return Ok(shared);
        };
        let tx = db.unchecked_transaction().map_err(|e| self.problem(e))?;
        let mut stmt = tx
            .prepare(
                "SELECT DISTINCT source_id FROM source_keys JOIN source_facts USING(fact_id)
             WHERE lookup=?1 ORDER BY source_id",
            )
            .map_err(|e| self.problem(e))?;
        for issn in numbers {
            let key = encode(&SourceTarget::Issn(issn.clone())).map_err(|e| self.problem(e))?;
            let source_ids = stmt
                .query_map([key], |row| row.get(0))
                .and_then(|ids| ids.collect::<rusqlite::Result<Vec<String>>>())
                .map_err(|e| self.problem(e))?;
            if source_ids.len() > 1 {
                shared.push(SharedIssn {
                    issn: issn.clone(),
                    source_ids,
                });
            }
        }
        Ok(shared)
    }

    pub fn known_sources(&self, target: &SourceTarget) -> Result<Vec<SourceEvidence>> {
        let target = target.normalized()?;
        let Some(db) = self.reader()? else {
            return Ok(vec![]);
        };
        Ok(known(&db, &target)
            .map_err(|e| self.problem(e))?
            .into_iter()
            .map(|(_, item)| item)
            .collect())
    }

    pub async fn lookup_sources(
        &self,
        lookup: &SourceLookup,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<SourceResults> {
        let receipt = self.source_receipt(lookup, client, wait).await?;
        self.read_sources(receipt)
    }

    pub(crate) fn read_sources(&self, receipt: SourceReceipt) -> Result<SourceResults> {
        let mut sources = Vec::new();
        if !receipt.facts.is_empty() {
            let db = self
                .reader()?
                .ok_or_else(|| self.problem("出版来源不存在"))?;
            let mut stmt = db
                .prepare("SELECT description,NULLIF(registry_release,''),record_id FROM source_facts WHERE fact_id=?1")
                .map_err(|e| self.problem(e))?;
            for (id, observed_at) in receipt.facts {
                let (source, registry_release, record_id): (Source, Option<String>, String) = stmt
                    .query_row([id], |r| Ok((decode(r, 0)?, r.get(1)?, r.get(2)?)))
                    .map_err(|e| self.problem(e))?;
                let observation = Observation {
                    provider: "openalex".into(),
                    record_id,
                    observed_at,
                };
                sources.push(SourceEvidence {
                    source,
                    observation,
                    registry_release,
                });
            }
        }
        Ok(SourceResults {
            report: receipt.report,
            sources,
        })
    }

    pub(crate) async fn source_receipt(
        &self,
        lookup: &SourceLookup,
        client: &Coordinator,
        wait: Wait,
    ) -> Result<SourceReceipt> {
        let lookup = lookup.checked()?;
        let results = lookup.fetch(self, client, wait).await?;
        self.save_lookup(&lookup, results)
    }

    pub(crate) fn local_source_receipt(
        &self,
        lookup: &SourceLookup,
    ) -> Result<Option<SourceReceipt>> {
        lookup
            .local(self)?
            .filter(|r| !r.sources.is_empty())
            .map(|r| self.save_lookup(lookup, r))
            .transpose()
    }

    fn save_lookup(
        &self,
        lookup: &SourceLookup,
        mut results: SourceResults,
    ) -> Result<SourceReceipt> {
        let mut db = self.writer()?;
        let tx = self.initialize(&mut db)?;
        let ids = self.record_sources(&tx, lookup, &mut results)?;
        let facts = ids
            .into_iter()
            .zip(&results.sources)
            .take(lookup.limit)
            .map(|(id, item)| (id, item.observation.observed_at))
            .collect();
        tx.commit().map_err(|e| self.problem(e))?;
        results.report.preference_warning = self
            .adopt_lookup(&results)
            .err()
            .map(preference_warning)
            .map(Box::new);
        Ok(SourceReceipt {
            report: results.report,
            facts,
        })
    }

    pub(super) fn adopt_admission(&self, result: super::Admission) -> super::Admission {
        use super::Admission;
        let paper = match &result {
            Admission::Created(paper)
            | Admission::Supplemented { paper, .. }
            | Admission::Promoted { paper, .. } => paper,
            _ => return result,
        };
        match self.adopt_journal_numbers(paper.bibliography.journal_numbers()) {
            Ok(()) => result,
            Err(error) => Admission::WithWarnings(Box::new(crate::Report {
                value: result,
                warnings: vec![preference_warning(error)],
            })),
        }
    }

    pub(crate) fn adopt_registry(&self, registry: &Registry) -> Result<()> {
        let pending = self.pending_journals()?;
        self.registry_numbers(registry, pending, None)
    }

    fn pending_journals(&self) -> Result<Vec<String>> {
        let settings = crate::Sources::read(&self.path.with_file_name("config.toml"))?;
        Ok(settings
            .journals
            .into_iter()
            .filter(|j| j.issn.is_empty())
            .map(|j| j.source_id)
            .collect())
    }

    pub(super) fn adopt_lookup(&self, result: &SourceResults) -> Result<()> {
        // A name match alone never enrolls a journal. Each returned Source
        // still carries its own ID, type and verified serial numbers.
        if result.report.limited
            || !matches!(
                result.report.status,
                SourceStatus::Confirmed | SourceStatus::Discovery
            )
        {
            return Ok(());
        }
        let numbers = result
            .sources
            .iter()
            .map(|e| &e.source)
            .filter(|s| s.kind == "journal")
            .flat_map(|s| s.issns.iter().map(|n| (s.id.clone(), n.clone())))
            .collect();
        self.adopt_journal_numbers(numbers)
    }

    pub(super) fn adopt_journal_numbers(&self, numbers: Vec<(String, String)>) -> Result<()> {
        if numbers.is_empty() {
            return Ok(());
        }
        // Persist the edition's competing identities when the source is
        // verified. A later explicit follow must see them even after removal.
        if self
            .source_registry()
            .read(|registry| {
                let ids = numbers
                    .iter()
                    .map(|(id, _)| id.clone())
                    .collect::<std::collections::BTreeSet<_>>();
                self.registry_numbers(&registry, ids.into_iter().collect(), Some(&numbers))
            })?
            .is_none()
        {
            self.apply_numbers(&numbers)?;
        }
        Ok(())
    }

    // An update supplies numbers for all pending journals. Otherwise, use the
    // installed edition to check the ID and each newly reported serial number.
    fn registry_numbers(
        &self,
        registry: &Registry,
        ids: Vec<String>,
        reported: Option<&[(String, String)]>,
    ) -> Result<()> {
        let mut evidence = std::collections::BTreeMap::new();
        let mut from_registry = vec![];
        for id in ids {
            for source in registry.lookup(RegistryQuery::Id(&id), None)?.sources {
                if reported.is_none() && source.kind == "journal" {
                    from_registry.extend(source.issns.iter().map(|n| (id.clone(), n.clone())));
                }
                evidence.insert(source.id.clone(), source);
            }
        }
        let numbers = reported.unwrap_or(&from_registry);
        // Keep competing IDs even after this edition is removed.
        for (_, n) in numbers {
            for other in registry.lookup(RegistryQuery::Issn(n), None)?.sources {
                evidence.insert(other.id.clone(), other);
            }
        }
        if !evidence.is_empty() {
            let observed_at = super::search::now();
            let mut db = self.writer()?;
            let tx = self.initialize(&mut db)?;
            for source in evidence.into_values() {
                let item = SourceEvidence::from_registry(source, registry.release(), observed_at);
                remember(&tx, &item).map_err(|e| self.problem(e))?;
            }
            tx.commit().map_err(|e| self.problem(e))?;
        }
        self.apply_numbers(numbers)
    }

    fn apply_numbers(&self, numbers: &[(String, String)]) -> Result<()> {
        if numbers.is_empty()
            || !self
                .pending_journals()?
                .iter()
                .any(|id| numbers.iter().any(|(source, _)| source == id))
        {
            return Ok(());
        }
        let path = self.path.with_file_name("config.toml");
        let Some(db) = self.reader()? else {
            return Ok(());
        };
        // The deferred read begins under the config lock. Hold that snapshot
        // through publication so a competing identity cannot commit in between.
        let tx = db.unchecked_transaction().map_err(|e| self.problem(e))?;
        crate::config::change_sources(
            &path,
            |sources| {
                for mut journal in sources
                    .journals
                    .clone()
                    .into_iter()
                    .filter(|j| j.issn.is_empty())
                {
                    for (source_id, n) in numbers {
                        if source_id != &journal.source_id || journal.issn.contains(n) {
                            continue;
                        }
                        let owners = identities(&tx, &SourceTarget::Issn(n.clone()))
                            .map_err(|e| self.problem(e))?;
                        if matches!(owners.as_slice(), [(id,kind)] if id == source_id && kind == "journal")
                            && !incomplete_check(&tx, n).map_err(|e| self.problem(e))?
                        {
                            journal.issn.push(n.clone());
                        }
                    }
                    if !journal.issn.is_empty() {
                        sources.select(journal);
                    }
                }
                Ok(())
            },
            |_| Ok(()),
        )
    }

    pub(super) fn record_sources(
        &self,
        tx: &Connection,
        lookup: &SourceLookup,
        results: &mut SourceResults,
    ) -> Result<Vec<i64>> {
        let mut ids = vec![];
        let target = &lookup.target;
        for item in &results.sources {
            ids.push(remember(tx, item).map_err(|e| self.problem(e))?);
        }
        if matches!(target, SourceTarget::Issn(_)) {
            let prior = known(tx, target).map_err(|e| self.problem(e))?;
            if prior.len() > 1 {
                results.report.competing_ids =
                    prior.iter().map(|(_, s)| s.source.id.clone()).collect();
                if results.report.problems.is_empty() {
                    results.report.status = SourceStatus::Ambiguous;
                }
            }
            for (fact, item) in prior {
                if !results
                    .sources
                    .iter()
                    .any(|s| s.source.id == item.source.id)
                {
                    results.report.previously_known.push(item.source.id.clone());
                    if results.report.competing_ids.len() > 1
                        && results.report.status != SourceStatus::Failed
                    {
                        ids.push(fact);
                        results.sources.push(item);
                    }
                }
            }
        }
        if let SourceTarget::Issn(issn) = target
            && results.report.route != SourceRoute::Known
            && (results.report.status == SourceStatus::Confirmed
                || (results.report.status == SourceStatus::Incomplete
                    && (results.report.retrieved > 0
                        || results.report.total.is_some_and(|n| n > 0))))
        {
            let time = results.report.observed_at;
            let receipt = SourceReceipt {
                report: results.report.clone(),
                facts: ids.iter().map(|&id| (id, time)).collect(),
            };
            tx.execute(
                "INSERT INTO source_checks VALUES(?1,?2,?3)
                 ON CONFLICT(issn) DO UPDATE SET observed_at=excluded.observed_at,receipt=excluded.receipt
                 WHERE excluded.observed_at >= observed_at",
                params![issn, time as i64, encode(&receipt).map_err(|e|self.problem(e))?],
            ).map_err(|e| self.problem(e))?;
        }
        results.report.limited |= results.sources.len() > lookup.limit;
        Ok(ids)
    }
}
