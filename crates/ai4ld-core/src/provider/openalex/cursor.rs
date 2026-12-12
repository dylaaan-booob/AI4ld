//! OpenAlex Works list pagination for searches that count raw rows.
use super::*;

pub(crate) async fn fetch(
    client: &Coordinator,
    wait: Wait,
    params: Vec<(String, String)>,
    group_index: usize,
    limit: Option<u64>,
    mut map: impl FnMut(&Value, &str, u64) -> Row,
    mut emit: impl FnMut(&Page, &Group) -> crate::Result<()>,
) -> crate::Result<Group> {
    let mut group = Group {
        provider: "openalex".into(),
        problems: vec![],
        observed_at: 0,
        total: None,
        retrieved: 0,
        limited: false,
        relevance_paging_risk: false,
        filter: params
            .iter()
            .find(|(k, _)| k == "filter")
            .map(|(_, v)| v.clone()),
        targets: vec![],
    };
    let mut cursor = "*".to_owned();
    let mut cursors = HashSet::new();
    let mut seen = HashSet::new();
    loop {
        let index = cursors.len();
        if index > 0
            && params
                .iter()
                .any(|(k, _)| matches!(k.as_str(), "search" | "search.exact"))
        {
            group.relevance_paging_risk = params
                .iter()
                .find(|(k, _)| k == "sort")
                .is_none_or(|(_, v)| v.contains("relevance_score"));
        }
        cursors.insert(cursor.clone());
        let size = limit.map_or(100, |n| (n - group.retrieved).min(100));
        let mut query = params.clone();
        query.push(("per_page".into(), size.to_string()));
        query.push(("cursor".into(), cursor));
        let response = client
            .execute(Request::OpenAlexWorks(query), wait.clone())
            .await;
        let observed_at = SystemTime::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_millis() as u64;
        group.observed_at = observed_at;
        let batch = match response
            .map_err(Problem::Transport)
            .and_then(|r| parse(r, false))
        {
            Ok(batch) => batch,
            Err(problem) => {
                group.problems.push(problem);
                break;
            }
        };
        let total = batch.total;
        let initial = seen.len();
        let stop = if *group.total.get_or_insert(total) != total {
            Some(Problem::TotalChanged)
        } else if group.retrieved + batch.items.len() as u64 > total
            || batch.items.len() as u64 > size
        {
            Some(Problem::TotalExceeded)
        } else if batch.timed_out {
            Some(Problem::TimedOut)
        } else {
            None
        };
        if let Some(problem) = stop {
            group.problems.push(problem);
        }
        let mut rows = vec![];
        for item in batch.items.iter().take(size as usize) {
            let mut row = if let Some(work) = item["id"].as_str().and_then(work_id) {
                let mut row = map(item, &work, observed_at);
                if !seen.insert(work) {
                    row.problem = Some(Problem::Duplicate);
                }
                row
            } else {
                Row {
                    work_id: None,
                    doi: item["doi"].as_str().and_then(doi),
                    evidence: None,
                    problem: Some(Problem::MissingWork),
                }
            };
            if let Some(problem) = row.problem
                && problem != Problem::OutOfScope
                && !group.problems.contains(&problem)
            {
                group.problems.push(problem);
            }
            if stop.is_some() {
                row.problem = row.problem.or(stop);
                if let Some(ev) = &mut row.evidence {
                    ev.lookups.clear();
                }
            }
            rows.push(row);
        }
        group.retrieved += rows.len() as u64;
        group.limited = limit == Some(group.retrieved) && group.retrieved < total;
        emit(
            &Page {
                group: group_index,
                index,
                total,
                targets: vec![],
                observed_at,
                rows,
            },
            &group,
        )?;
        if stop.is_some() || group.retrieved == total || group.limited {
            break;
        }
        let Some(next) = batch
            .next
            .filter(|s| seen.len() > initial && !s.trim().is_empty() && !cursors.contains(s))
        else {
            group.problems.push(Problem::NoProgress);
            break;
        };
        cursor = next;
    }
    Ok(group)
}
