use super::super::{invalid, openalex::Scope};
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
    filters: Vec<(Vec<String>, String)>,
    limit: Option<u64>,
}

impl Keyword {
    pub(crate) fn plan(&self, scope: Option<&Scope>) -> crate::Result<KeywordPlan> {
        let Some(Scope::Journal { issn: Some(ids) }) = scope else {
            return Err(invalid("缺少有效期刊范围"));
        };
        let sources = ids
            .iter()
            .map(|id| format!(r#"ISSN:"{id}""#))
            .collect::<Vec<_>>()
            .join(" OR ");
        let mut query = format!("NOT SRC:PPR AND ({sources})");
        if let Some(expr) = &self.search {
            query.push_str(&format!(" AND ({expr})"));
        }
        if self.from.is_some() || self.to.is_some() {
            query.push_str(&format!(
                " AND FIRST_PDATE:[{} TO {}]",
                self.from.as_deref().unwrap_or("*"),
                self.to.as_deref().unwrap_or("*")
            ));
        }
        Ok(KeywordPlan {
            filters: vec![(ids.clone(), query)],
            limit: self.limit,
        })
    }
}

impl KeywordPlan {
    pub(crate) async fn fetch_progress(
        &self,
        client: &Coordinator,
        wait: Wait,
        mut emit: impl FnMut(&Page, &Group) -> crate::Result<()>,
    ) -> crate::Result<Vec<Group>> {
        let mut groups = vec![];
        for (group, (ids, query)) in self.filters.iter().enumerate() {
            let mut progress = Group {
                provider: "europe_pmc".into(),
                problems: vec![],
                observed_at: 0,
                total: None,
                retrieved: 0,
                targets: vec![],
                relevance_paging_risk: false,
                limited: false,
                filter: Some(query.clone()),
            };
            let size = self.limit.unwrap_or(100).min(100);
            let request = Request::EuropePmcKeyword {
                query: query.clone(),
                cursor: "*".into(),
                size,
            };
            let result = client.execute(request, wait.clone()).await;
            progress.observed_at = SystemTime::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_millis() as u64;
            match result.map_err(Problem::Transport).and_then(core_response) {
                Ok(json) => {
                    let rows = json["resultList"]["result"].as_array().unwrap();
                    let total = json["hitCount"].as_u64().unwrap();
                    progress.total = Some(total);
                    progress.retrieved = rows.len() as u64;
                    progress.limited =
                        self.limit == Some(progress.retrieved) && total > progress.retrieved;
                    let mut page = Page {
                        group,
                        index: 0,
                        total,
                        targets: vec![],
                        observed_at: progress.observed_at,
                        rows: vec![],
                    };
                    for raw in rows {
                        let row = match verify(raw, ids, progress.observed_at) {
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
                }
                Err(problem) => progress.problems.push(problem),
            }
            groups.push(progress);
        }
        Ok(groups)
    }
}

fn verify(raw: &Value, ids: &[String], at: u64) -> Result<Evidence, Problem> {
    let key = record_key(raw).ok_or(Problem::InvalidResponse)?;
    let evidence = map(raw, &key, at, None).ok_or(Problem::InvalidResponse)?;
    if evidence.publication_type == Some(PublicationType::Journal)
        && evidence.issns.iter().any(|issn| ids.contains(issn))
    {
        Ok(evidence)
    } else {
        Err(Problem::OutOfScope)
    }
}
