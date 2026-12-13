//! https://help.openalex.org/data/sources/attributes/
use super::{Coordinator, Problem, Request, Value, Wait};
use crate::{
    config::source_id,
    library::{Observation, normalize_issn, sources::*},
};
use serde::Deserialize;

#[derive(Deserialize)]
struct NativeSource {
    id: String,
    display_name: String,
    #[serde(rename = "type")]
    kind: String,
    issn: Option<Vec<String>>,
    issn_l: Option<String>,
    host_organization: Option<String>,
    host_organization_name: Option<String>,
    alternate_titles: Option<Vec<String>>,
    abbreviated_title: Option<String>,
}

fn parse_source(
    row: Value,
    target: &SourceTarget,
    observed_at: u64,
) -> Result<SourceEvidence, Problem> {
    let ids = row.get("ids").cloned().unwrap_or(Value::Null);
    let native: NativeSource = serde_json::from_value(row).map_err(|_| Problem::InvalidResponse)?;
    let id = source_id(&native.id).ok_or(Problem::InvalidResponse)?;
    let issns = crate::config::normalized(&native.issn.unwrap_or_default(), normalize_issn)
        .ok_or(Problem::InvalidResponse)?;
    let issn_l = native
        .issn_l
        .as_deref()
        .map(|raw| normalize_issn(raw).ok_or(Problem::InvalidResponse))
        .transpose()?;
    if native.display_name.trim().is_empty()
        || !matches!(
            native.kind.as_str(),
            "journal"
                | "ebook platform"
                | "conference"
                | "repository"
                | "book series"
                | "other"
                | "metadata"
        )
        || (!ids.is_null() && !ids.is_object())
        || (!ids["openalex"].is_null()
            && ids["openalex"].as_str().and_then(source_id).as_ref() != Some(&id))
        || (!ids["issn_l"].is_null() && ids["issn_l"].as_str().and_then(normalize_issn) != issn_l)
    {
        return Err(Problem::InvalidResponse);
    }
    if !ids["issn"].is_null() {
        let repeated = ids["issn"].as_array().ok_or(Problem::InvalidResponse)?;
        let numbers = repeated
            .iter()
            .map(|v| v.as_str().and_then(normalize_issn))
            .collect::<Option<std::collections::HashSet<_>>>()
            .ok_or(Problem::InvalidResponse)?;
        if numbers.len() != issns.len() || !issns.iter().all(|n| numbers.contains(n)) {
            return Err(Problem::InvalidResponse);
        }
    }
    match target {
        SourceTarget::Id(expected) if *expected != id => return Err(Problem::OutOfScope),
        SourceTarget::Issn(expected) if !issns.contains(expected) => {
            return Err(Problem::OutOfScope);
        }
        _ => (),
    }
    Ok(SourceEvidence {
        registry_release: None,
        source: Source {
            id: id.clone(),
            name: native.display_name,
            kind: native.kind,
            issns,
            issn_l,
            publisher: native.host_organization_name.filter(|_| {
                native
                    .host_organization
                    .as_deref()
                    .map(|id| id.strip_prefix("https://openalex.org/").unwrap_or(id))
                    .and_then(|id| id.strip_prefix('P'))
                    .is_some_and(|n| {
                        !n.is_empty()
                            && !n.starts_with('0')
                            && n.bytes().all(|b| b.is_ascii_digit())
                    })
            }),
            aliases: native.alternate_titles.unwrap_or_default(),
            abbreviation: native.abbreviated_title,
        },
        observation: Observation {
            provider: "openalex".into(),
            record_id: id,
            observed_at,
        },
    })
}

pub(crate) async fn fetch_sources(
    target: &SourceTarget,
    limit: usize,
    client: &Coordinator,
    wait: Wait,
) -> SourceResults {
    let request = match target {
        SourceTarget::Id(id) => Request::OpenAlexSource(id.clone()),
        SourceTarget::Name(name) => Request::OpenAlexSources(vec![
            ("search".into(), name.clone()),
            ("per_page".into(), limit.to_string()),
        ]),
        SourceTarget::Issn(number) => Request::OpenAlexSources(vec![
            ("filter".into(), format!("issn:{number}")),
            ("per_page".into(), "100".into()),
        ]),
    };
    let response = client.execute(request, wait).await;
    let observed_at = std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_millis() as u64;
    let mut report = SourceReport {
        preference_warning: None,
        route: SourceRoute::Online,
        registry_release: None,
        status: SourceStatus::Failed,
        problems: vec![],
        total: None,
        observed_at,
        retrieved: 0,
        limited: false,
        competing_ids: vec![],
        previously_known: vec![],
    };
    let mut sources = vec![];
    let rows = response.map_err(Problem::Transport).and_then(|r| {
        report.status = SourceStatus::Incomplete;
        if r.status == 404 {
            if matches!(target, SourceTarget::Id(_)) {
                report.total = Some(0);
                return Ok(vec![]);
            }
            report.status = SourceStatus::Failed;
            return Err(Problem::Transport(super::Failure::Http(404)));
        }
        let mut body: Value =
            serde_json::from_slice(&r.body).map_err(|_| Problem::InvalidResponse)?;
        if matches!(target, SourceTarget::Id(_)) {
            report.total = Some(1);
            return Ok(vec![body]);
        }
        let meta = &body["meta"];
        let requested = if matches!(target, SourceTarget::Name(_)) {
            limit
        } else {
            100
        };
        if meta.get("page").is_some_and(|p| p.as_u64() != Some(1))
            || meta
                .get("per_page")
                .is_some_and(|p| p.as_u64() != Some(requested as u64))
            || meta.get("timed_out").is_some_and(|v| !v.is_boolean())
        {
            report.problems.push(Problem::InvalidResponse);
        }
        report.total = meta["count"].as_u64();
        if body["meta"]["timed_out"] == true {
            report.problems.push(Problem::TimedOut);
        }
        let Some(Value::Array(rows)) = body.get_mut("results").map(Value::take) else {
            return Err(Problem::InvalidResponse);
        };
        match report.total {
            Some(n)
                if n > rows.len() as u64
                    && matches!(target, SourceTarget::Name(_))
                    && rows.len() == limit =>
            {
                report.limited = true
            }
            Some(n) if n > rows.len() as u64 => report.problems.push(Problem::PossiblyTruncated),
            Some(n) if n < rows.len() as u64 || rows.len() > requested => {
                report.problems.push(Problem::TotalExceeded)
            }
            None => report.problems.push(Problem::InvalidResponse),
            _ => (),
        }
        Ok(rows)
    });
    let mut seen = std::collections::HashSet::new();
    match rows {
        Ok(rows) => {
            for row in rows {
                report.retrieved += 1;
                match parse_source(row, target, observed_at) {
                    Ok(item) if seen.insert(item.source.id.clone()) => sources.push(item),
                    Ok(_) => report.problems.push(Problem::Duplicate),
                    Err(p) => report.problems.push(p),
                }
            }
        }
        Err(p) => report.problems.push(p),
    }
    if report.problems.is_empty() {
        report.status = if sources.is_empty() {
            SourceStatus::Empty
        } else if matches!(target, SourceTarget::Name(_)) {
            SourceStatus::Discovery
        } else {
            SourceStatus::Confirmed
        }
    }
    SourceResults { report, sources }
}
