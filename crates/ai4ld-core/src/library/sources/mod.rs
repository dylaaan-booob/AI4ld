//! A Source has a native identity independent of a Search or a Paper.
use super::{
    Library, Observation,
    search::{decode, encode},
};
use crate::{
    Result,
    config::source_id,
    provider::{self, Coordinator, Wait, pages::Problem},
};
use rusqlite::{Connection, params};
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
    pub status: SourceStatus,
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

#[derive(Debug, Serialize)]
pub struct SharedIssn {
    pub issn: String,
    pub source_ids: Vec<String>,
}

fn name_key(name: &str) -> SourceTarget {
    use unicode_normalization::UnicodeNormalization;
    let text = name.nfkc().collect::<String>();
    SourceTarget::Name(caseless::default_case_fold_str(
        &text.split_whitespace().collect::<Vec<_>>().join(" "),
    ))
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

    pub(crate) async fn fetch(&self, client: &Coordinator, wait: Wait) -> SourceResults {
        provider::openalex::fetch_sources(&self.target, self.limit, client, wait).await
    }
}

fn remember(db: &Connection, item: &SourceEvidence) -> rusqlite::Result<i64> {
    let fact: i64 = db.query_row(
        "INSERT INTO source_facts(source_id,description,observed_at) VALUES (?1,?2,?3)
         ON CONFLICT(source_id,description) DO UPDATE SET observed_at=max(excluded.observed_at,observed_at)
         RETURNING fact_id",
        params![item.source.id, encode(&item.source)?, item.observation.observed_at as i64],
        |row| row.get(0),
    )?;
    let src = &item.source;
    let names = std::iter::once(&src.name)
        .chain(&src.aliases)
        .chain(&src.abbreviation);
    for key in std::iter::once(SourceTarget::Id(src.id.clone()))
        .chain(src.issns.iter().cloned().map(SourceTarget::Issn))
        .chain(names.map(|name| name_key(name)))
    {
        db.execute(
            "INSERT OR IGNORE INTO source_keys(lookup,fact_id) VALUES(?1,?2)",
            params![encode(&key)?, fact],
        )?;
    }
    Ok(fact)
}

fn known(db: &Connection, target: &SourceTarget) -> rusqlite::Result<Vec<(i64, SourceEvidence)>> {
    let mut stmt = db.prepare(
        "SELECT description,observed_at,source_id,fact_id FROM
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
                .prepare("SELECT description FROM source_facts WHERE fact_id=?1")
                .map_err(|e| self.problem(e))?;
            for (id, observed_at) in receipt.facts {
                let source: Source = stmt
                    .query_row([id], |r| decode(r, 0))
                    .map_err(|e| self.problem(e))?;
                let observation = Observation {
                    provider: "openalex".into(),
                    record_id: source.id.clone(),
                    observed_at,
                };
                sources.push(SourceEvidence {
                    source,
                    observation,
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
        let mut results = lookup.fetch(client, wait).await;
        let mut db = self.writer()?;
        let tx = self.initialize(&mut db)?;
        let ids = self.record_sources(&tx, &lookup, &mut results)?;
        let facts = ids
            .into_iter()
            .zip(results.sources)
            .take(lookup.limit)
            .map(|(id, item)| (id, item.observation.observed_at))
            .collect();
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(SourceReceipt {
            report: results.report,
            facts,
        })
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
        results.report.limited |= results.sources.len() > lookup.limit;
        Ok(ids)
    }
}
