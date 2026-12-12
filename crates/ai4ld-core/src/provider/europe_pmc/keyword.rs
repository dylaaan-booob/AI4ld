use super::super::{check_operand, invalid, openalex::Scope, valid_date};
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub struct Keyword {
    #[serde(flatten)]
    pub scope: Scope,
    pub search: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub limit: Option<u64>,
}

pub(crate) struct KeywordPlan {
    filters: Vec<(Option<Vec<String>>, String)>,
    limit: Option<u64>,
}

impl Keyword {
    pub(crate) fn plan(&self, scope: Option<&Scope>) -> crate::Result<KeywordPlan> {
        if self.limit == Some(0)
            || [&self.from, &self.to]
                .into_iter()
                .flatten()
                .any(|date| !valid_date(date))
            || matches!((&self.from,&self.to),(Some(start),Some(end)) if start>end)
        {
            return Err(invalid("请检查 Europe PMC 出版日期范围与取得量上限"));
        }
        let mut query = String::new();
        if let Some(expr) = &self.search {
            if !check_operand(expr, "NOT", true) {
                return Err(invalid("请检查 Europe PMC 检索式、布尔运算符、括号与引号"));
            }
            query.push_str(&format!(" AND ({expr})"));
        }
        if self.from.is_some() || self.to.is_some() {
            query.push_str(&format!(
                " AND FIRST_PDATE:[{} TO {}]",
                self.from.as_deref().unwrap_or("*"),
                self.to.as_deref().unwrap_or("*")
            ));
        }
        let filters = match scope {
            Some(Scope::Preprint) => vec![(None, format!("SRC:PPR{query}"))],
            Some(Scope::Journal {
                source_id: None,
                issn: Some(ids),
            }) => ids
                .chunks(100)
                .map(|group| {
                    let sources = group
                        .iter()
                        .map(|id| format!(r#"ISSN:"{id}""#))
                        .collect::<Vec<_>>()
                        .join(" OR ");
                    (
                        Some(group.to_vec()),
                        format!("NOT SRC:PPR AND ({sources}){query}"),
                    )
                })
                .collect(),
            _ => return Err(invalid("Europe PMC 仅支持期刊和预印本")),
        };
        Ok(KeywordPlan {
            filters,
            limit: self.limit,
        })
    }
}

impl KeywordPlan {
    pub(crate) fn empty(&self) -> bool {
        self.filters.is_empty()
    }
    pub(crate) async fn fetch_progress(
        &self,
        client: &Coordinator,
        wait: Wait,
        mut emit: impl FnMut(&Page, &Group) -> crate::Result<()>,
    ) -> crate::Result<Vec<Group>> {
        let mut groups = vec![];
        let mut remaining = self.limit;
        let mut stopped = false;
        for (group, (ids, query)) in self.filters.iter().enumerate() {
            let mut progress = Group {
                provider: "europe_pmc".into(),
                problems: vec![],
                observed_at: 0,
                total: None,
                retrieved: 0,
                targets: vec![],
                relevance_paging_risk: false,
                limited: remaining == Some(0),
                filter: Some(query.clone()),
            };
            if progress.limited || stopped {
                groups.push(progress);
                continue;
            }
            let mut cursor = "*".to_owned();
            let mut cursors = HashSet::from([cursor.clone()]);
            for index in 0.. {
                let size = remaining.map_or(100, |n| (n - progress.retrieved).min(100));
                let request = Request::EuropePmcKeyword {
                    query: query.clone(),
                    cursor,
                    size,
                };
                let result = client.execute(request, wait.clone()).await;
                progress.observed_at = SystemTime::UNIX_EPOCH
                    .elapsed()
                    .unwrap_or_default()
                    .as_millis() as u64;
                let json = match result.map_err(Problem::Transport).and_then(core_response) {
                    Ok(json) => json,
                    Err(problem) => {
                        progress.problems.push(problem);
                        break;
                    }
                };
                let rows = json["resultList"]["result"].as_array().unwrap();
                let total = json["hitCount"].as_u64().unwrap();
                progress.retrieved += rows.len() as u64;
                if progress.total.is_some_and(|previous| previous != total) {
                    progress.total = None;
                    progress.problems.push(Problem::TotalChanged);
                    break;
                }
                if rows.len() as u64 > size || progress.retrieved > total {
                    progress.total = None;
                    progress.problems.push(Problem::TotalExceeded);
                    break;
                }
                progress.total = Some(total);
                if rows.is_empty() {
                    if total > 0 {
                        progress.problems.push(Problem::NoProgress);
                    }
                    break;
                }
                progress.limited =
                    remaining == Some(progress.retrieved) && total > progress.retrieved;
                let mut page = Page {
                    group,
                    index,
                    total,
                    targets: vec![],
                    observed_at: progress.observed_at,
                    rows: vec![],
                };
                for raw in rows {
                    let row = match verify(raw, ids.as_deref(), progress.observed_at) {
                        Ok(evidence) => Row {
                            work_id: None,
                            doi: evidence.doi.clone(),
                            problem: None,
                            evidence: Some(evidence),
                        },
                        Err(problem) => {
                            if !progress.problems.contains(&problem) {
                                progress.problems.push(problem);
                            }
                            Row {
                                work_id: None,
                                doi: record_doi(raw),
                                problem: Some(problem),
                                evidence: None,
                            }
                        }
                    };
                    page.rows.push(row);
                }
                emit(&page, &progress)?;

                if progress.retrieved == total || progress.limited {
                    break;
                }
                let Some(next) =
                    text(&json, "nextCursorMark").filter(|mark| cursors.insert(mark.clone()))
                else {
                    progress.problems.push(Problem::NoProgress);
                    break;
                };
                cursor = next;
            }
            remaining = remaining.map(|n| n.saturating_sub(progress.retrieved));
            stopped = progress.total != Some(progress.retrieved);
            groups.push(progress);
        }
        Ok(groups)
    }
}

fn verify(raw: &Value, journals: Option<&[String]>, at: u64) -> Result<Evidence, Problem> {
    let key = record_key(raw).ok_or(Problem::InvalidResponse)?;
    let evidence = map(raw, &key, at, None).ok_or(Problem::InvalidResponse)?;
    let in_scope = match journals {
        None => raw["source"] == "PPR",
        Some(ids) => {
            evidence.publication_type == Some(PublicationType::Journal)
                && evidence.issns.iter().any(|issn| ids.contains(issn))
        }
    };
    in_scope.then_some(evidence).ok_or(Problem::OutOfScope)
}
