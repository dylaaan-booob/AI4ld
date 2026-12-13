//! OpenAlex aggregate evidence is independent of bibliography retrieval.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Aggregate {
    pub work_count: Option<u64>,
    pub planned: usize,
    pub possible_overlap: bool,
    pub verified: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups_count: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RequestCount {
    pub params: BTreeMap<String, String>,
    pub observed_at_ms: u64,
    pub work_count: Option<u64>,
    pub sample_work_id: Option<String>,
    pub problem: Option<Problem>,
}

pub(crate) async fn count(
    client: &Coordinator,
    wait: Wait,
    params: Vec<(String, String)>,
) -> RequestCount {
    let result = client
        .execute(Request::OpenAlexWorks(params.clone()), wait)
        .await
        .map_err(Problem::Transport)
        .and_then(parse_count);
    let (work_count, sample_work_id, problem) = match result {
        Ok((n, id)) => (Some(n), id, None),
        Err(p) => (None, None, Some(p)),
    };
    RequestCount {
        params: params.into_iter().collect(),
        observed_at_ms: SystemTime::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_millis() as u64,
        work_count,
        sample_work_id,
        problem,
    }
}

fn parse_count(response: super::super::Response) -> Result<(u64, Option<String>), Problem> {
    if response.status != 200 {
        return Err(Problem::Transport(Failure::Http(response.status)));
    }
    let data: Value =
        serde_json::from_slice(&response.body).map_err(|_| Problem::InvalidResponse)?;
    let meta = &data["meta"];
    if meta["timed_out"] == true {
        return Err(Problem::TimedOut);
    }
    let total = meta["count"].as_u64().ok_or(Problem::InvalidResponse)?;
    let rows = data["results"].as_array().ok_or(Problem::InvalidResponse)?;
    if meta.get("timed_out").is_some_and(|v| !v.is_boolean())
        || rows.len() != usize::from(total > 0)
    {
        return Err(Problem::InvalidResponse);
    }
    let sample = rows
        .first()
        .map(|row| {
            row["id"]
                .as_str()
                .and_then(work_id)
                .ok_or(Problem::InvalidResponse)
        })
        .transpose()?;
    Ok((total, sample))
}

impl Aggregate {
    pub(crate) fn verify_total(
        &mut self,
        plan: &KeywordPlan,
        counts: &[u64],
        duplicate: bool,
    ) -> Option<Problem> {
        self.verified = counts.len();
        if self.verified != self.planned {
            return None;
        }
        self.possible_overlap = duplicate || plan.possible_overlap(counts);
        if duplicate {
            return Some(Problem::Duplicate);
        }
        if self.possible_overlap {
            return Some(Problem::PossibleOverlap);
        }
        self.work_count = counts.iter().try_fold(0_u64, |n, v| n.checked_add(*v));
        self.work_count.is_none().then_some(Problem::TotalExceeded)
    }
}
