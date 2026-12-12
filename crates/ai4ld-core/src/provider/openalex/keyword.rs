use super::super::{invalid, valid_date};
use super::*;
use crate::{Sources, library::normalize_issn, normalized};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum Scope {
    Preprint,
    Journal {
        #[serde(skip_serializing_if = "Option::is_none")]
        issn: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        source_id: Option<Vec<String>>,
    },
    Conference {
        source_id: Vec<String>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Keyword {
    #[serde(flatten)]
    pub scope: Scope,
    pub search: Option<String>,
    pub search_exact: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    #[serde(default)]
    pub keyword_id: Vec<String>,
    #[serde(default)]
    pub topic_id: Vec<String>,
    #[serde(default)]
    pub primary_topic_id: Vec<String>,
    pub sort: Option<String>,
    pub limit: Option<u64>,
}

struct KeywordFilter {
    scope: Scope,
    filter: String,
    primary_topics: std::ops::Range<usize>,
}

pub(crate) struct KeywordPlan {
    filters: Vec<KeywordFilter>,
    params: Vec<(String, String)>,
    primary: Vec<String>,
    limit: Option<u64>,
}

impl Scope {
    pub(crate) fn resolve(&self, path: &Path) -> crate::Result<Self> {
        Ok(match self {
            Self::Preprint => Self::Preprint,
            Self::Conference { source_id } => {
                let ids = normalized(source_id, crate::source_id)
                    .ok_or_else(|| invalid("需要有效的会议 Source ID"))?;
                let configured = Sources::read(path)?.conference;
                if ids.is_empty() || ids.iter().any(|s| !configured.contains(s)) {
                    return Err(invalid("请显式选择已配置的会议 Source ID"));
                }
                Self::Conference { source_id: ids }
            }
            Self::Journal {
                issn,
                source_id: Some(raw),
            } => {
                if issn.is_some() || raw.is_empty() {
                    return Err(invalid("期刊 Source ID 列表不能为空且不能与 ISSN 同用"));
                }
                let ids = normalized(raw, crate::source_id)
                    .ok_or_else(|| invalid("需要有效的期刊 Source ID"))?;
                let configured = Sources::read(path)?.journals;
                if ids
                    .iter()
                    .any(|id| !configured.iter().any(|j| j.source_id == *id))
                {
                    return Err(invalid("请显式选择已关注的期刊 Source ID"));
                }
                Self::Journal {
                    issn: None,
                    source_id: Some(ids),
                }
            }
            Self::Journal {
                issn,
                source_id: None,
            } => Self::Journal {
                source_id: None,
                issn: Some(match issn {
                    None => Sources::read(path)?.issn,
                    Some(ids) => normalized(ids, normalize_issn)
                        .ok_or_else(|| invalid("需要有效的 ISSN 或 eISSN"))?,
                }),
            },
        })
    }
}

impl Keyword {
    pub(crate) fn plan(&self, scope: Option<&Scope>) -> crate::Result<KeywordPlan> {
        self.plan_with(scope, vec![])
    }

    pub(crate) fn plan_with(
        &self,
        scope: Option<&Scope>,
        mut params: Vec<(String, String)>,
    ) -> crate::Result<KeywordPlan> {
        let scope = scope.ok_or_else(|| invalid("缺少生效范围"))?;
        self.validate()?;
        let keywords = normalized(&self.keyword_id, keyword_id)
            .ok_or_else(|| invalid("需要有效的 Keyword ID"))?;
        let topics =
            normalized(&self.topic_id, topic_id).ok_or_else(|| invalid("需要有效的 Topic ID"))?;
        let primary = normalized(&self.primary_topic_id, topic_id)
            .ok_or_else(|| invalid("需要有效的 Primary Topic ID"))?;
        params.push(("corpus".into(), "core".into()));
        for (name, value) in [
            ("search", &self.search),
            ("search.exact", &self.search_exact),
            ("sort", &self.sort),
        ] {
            if let Some(v) = value {
                params.push((name.into(), v.clone()));
            }
        }
        let mut plan = KeywordPlan {
            filters: vec![],
            primary: vec![],
            params,
            limit: self.limit,
        };
        let sources: &[String] = match scope {
            Scope::Preprint => &[],
            Scope::Conference { source_id }
            | Scope::Journal {
                source_id: Some(source_id),
                ..
            } => source_id,
            Scope::Journal {
                issn: Some(ids), ..
            } if ids.is_empty() => return Ok(plan),
            Scope::Journal {
                issn: Some(ids), ..
            } => ids,
            _ => return Err(invalid("缺少生效范围")),
        };
        self.groups(&mut plan, [sources, &keywords, &topics, &primary], 0)?;
        plan.primary = primary;
        Ok(plan)
    }

    // Split one OR at a time. Every branch retains all other conjuncts.
    fn groups(
        &self,
        plan: &mut KeywordPlan,
        mut axes: [&[String]; 4],
        primary_start: usize,
    ) -> crate::Result<()> {
        if let Some(i) = axes.iter().position(|axis| axis.len() > 100) {
            for (index, chunk) in axes[i].chunks(100).enumerate() {
                axes[i] = chunk;
                self.groups(
                    plan,
                    axes,
                    primary_start + if i == 3 { index * 100 } else { 0 },
                )?;
            }
            return Ok(());
        }
        let [sources, keywords, topics, primary] = axes;
        let (scope, mut filter) = match &self.scope {
            Scope::Preprint => (Scope::Preprint, "type:preprint".into()),
            Scope::Conference { .. } => (
                Scope::Conference {
                    source_id: sources.to_vec(),
                },
                format!(
                    "locations.source.id:{},type:!preprint|paratext",
                    sources.join("|")
                ),
            ),
            Scope::Journal { source_id, .. } => {
                let (field, scope) = if source_id.is_some() {
                    (
                        "id",
                        Scope::Journal {
                            issn: None,
                            source_id: Some(sources.to_vec()),
                        },
                    )
                } else {
                    (
                        "issn",
                        Scope::Journal {
                            issn: Some(sources.to_vec()),
                            source_id: None,
                        },
                    )
                };
                (
                    scope,
                    format!(
                        "primary_location.source.{field}:{},primary_location.source.type:journal,primary_location.version:!submittedVersion,type:!preprint|paratext",
                        sources.join("|")
                    ),
                )
            }
        };
        for (name, value) in [
            ("from_publication_date", &self.from),
            ("to_publication_date", &self.to),
        ] {
            if let Some(v) = value {
                filter.push_str(&format!(",{name}:{v}"));
            }
        }
        for (name, values) in [
            ("keywords.id", keywords),
            ("topics.id", topics),
            ("primary_topic.id", primary),
        ] {
            if !values.is_empty() {
                filter.push_str(&format!(",{name}:{}", values.join("|")));
            }
        }
        let mut url = reqwest::Url::parse("https://api.openalex.org/works").unwrap();
        url.query_pairs_mut()
            .extend_pairs(&plan.params)
            .append_pair("filter", &filter)
            .append_pair("per_page", &self.limit.unwrap_or(100).min(100).to_string())
            .append_pair("cursor", "*");
        if url.as_str().len() <= MAX_URL {
            plan.filters.push(KeywordFilter {
                scope,
                filter,
                primary_topics: primary_start..primary_start + primary.len().max(1),
            });
            return Ok(());
        }
        let i = axes
            .iter()
            .position(|a| a.len() > 1)
            .ok_or_else(|| invalid("单组条件编码后仍超过 OpenAlex 请求长度上限"))?;
        let (left, right) = axes[i].split_at(axes[i].len() / 2);
        axes[i] = left;
        self.groups(plan, axes, primary_start)?;
        axes[i] = right;
        self.groups(
            plan,
            axes,
            primary_start + if i == 3 { left.len() } else { 0 },
        )
    }
}

impl KeywordPlan {
    // Only single-valued keys must themselves match the corresponding
    // filter. Other topics, ISSNs and publication positions can co-occur.
    pub(crate) fn matches_groups(&self, index: usize, rows: &[Bucket]) -> bool {
        let filter = &self.filters[index];
        rows.iter().all(|row| {
            let key = row.key.as_str().unwrap_or_default();
            let matches = match (&filter.scope, row.field.as_str()) {
                (_, "primary_topic.id") if !self.primary.is_empty() => topic_id(key)
                    .is_some_and(|id| self.primary[filter.primary_topics.clone()].contains(&id)),
                (
                    Scope::Journal {
                        source_id: Some(ids),
                        ..
                    },
                    "primary_location.source.id",
                ) => crate::source_id(key).is_some_and(|id| ids.contains(&id)),
                _ => true,
            };
            matches && self.matches_groups(index, &row.groups)
        })
    }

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
        for KeywordFilter { scope, filter, .. } in &self.filters {
            if remaining == Some(0) || stopped {
                groups.push(Group {
                    provider: "openalex".into(),
                    problems: vec![],
                    observed_at: 0,
                    total: None,
                    retrieved: 0,
                    targets: vec![],
                    relevance_paging_risk: false,
                    limited: remaining == Some(0),
                    filter: Some(filter.clone()),
                });
                continue;
            }
            let mut params = self.params.clone();
            params.push(("filter".into(), filter.clone()));
            let group = cursor::fetch(
                client,
                wait.clone(),
                params,
                groups.len(),
                remaining,
                |item, id, at| verify(item, id, at, scope),
                &mut emit,
            )
            .await?;
            remaining = remaining.map(|n| n - group.retrieved);
            stopped = group.problems.iter().any(|p| {
                matches!(
                    p,
                    Problem::Transport(_)
                        | Problem::InvalidResponse
                        | Problem::TimedOut
                        | Problem::NoProgress
                        | Problem::TotalChanged
                        | Problem::TotalExceeded
                )
            });
            groups.push(group);
        }
        Ok(groups)
    }
}

fn verify(item: &Value, id: &str, at: u64, scope: &Scope) -> Row {
    use crate::library::{PublicationPosition, PublicationType};
    let mut row = Row {
        work_id: Some(id.into()),
        doi: item["doi"].as_str().and_then(doi),
        problem: Some(Problem::OutOfScope),
        evidence: None,
    };
    if !item["type"].is_string() {
        row.problem = Some(Problem::InvalidResponse);
        return row;
    }
    if item["is_paratext"] == true || item["is_xpac"] == true || item["type"] == "paratext" {
        return row;
    }
    let truncated = item["is_authors_truncated"] == true
        || item["locations_count"]
            .as_u64()
            .is_some_and(|n| Some(n) != item["locations"].as_array().map(|a| a.len() as u64))
        || item["authors_count"]
            .as_u64()
            .is_some_and(|n| Some(n) != item["authorships"].as_array().map(|a| a.len() as u64));
    if truncated {
        row.problem = Some(Problem::IncompleteWork);
    }
    if matches!(scope, Scope::Preprint) {
        if item["type"] == "preprint" {
            let evidence = mapping::work(item, id, at, None);
            row.doi = evidence.doi.clone();
            row.problem = truncated.then_some(Problem::IncompleteWork);
            row.evidence = Some(evidence);
        }
        return row;
    }
    if matches!(item["type"].as_str(), Some("preprint" | "posted-content")) {
        return row;
    }
    let primary = mapping::position(&item["primary_location"]);
    let qualifies = |pos: &PublicationPosition| {
        if pos.version.as_deref() == Some("submittedVersion") {
            return false;
        }
        match scope {
            Scope::Journal {
                issn: Some(ids), ..
            } => {
                pos.source_type.as_deref() == Some("journal")
                    && pos.issns.iter().any(|s| ids.contains(s))
            }
            Scope::Journal {
                source_id: Some(ids),
                ..
            } => {
                pos.source_type.as_deref() == Some("journal")
                    && pos.source_id == primary.source_id
                    && pos.source_id.as_ref().is_some_and(|id| ids.contains(id))
            }
            Scope::Conference { source_id } => {
                pos.source_type.as_deref() == Some("conference")
                    && pos
                        .source_id
                        .as_ref()
                        .is_some_and(|id| source_id.contains(id))
            }
            _ => false,
        }
    };
    let selected = if qualifies(&primary) {
        None
    } else if matches!(scope, Scope::Conference { .. }) {
        let Some(i) = item["locations"].as_array().and_then(|locations| {
            locations
                .iter()
                .position(|l| qualifies(&mapping::position(l)))
        }) else {
            return row;
        };
        Some(i)
    } else {
        return row;
    };
    let evidence = mapping::work(item, id, at, selected);
    if evidence.publication_type == Some(PublicationType::Preprint)
        || evidence
            .discovery
            .openalex
            .as_ref()
            .and_then(|a| a.selected.and_then(|i| a.positions.get(i)))
            .is_some_and(|p| !qualifies(p))
    {
        return row;
    }
    row.doi = evidence.doi.clone();
    row.problem = truncated.then_some(Problem::IncompleteWork);
    row.evidence = Some(evidence);
    row
}

// https://help.openalex.org/api/searching/ distinguishes punctuation in
// pasted sentences from truncation in short, quoted and Boolean queries.
fn check_expression(text: &str, exact: bool) -> crate::Result<()> {
    if text.trim().is_empty() {
        return Err(invalid("文本检索需要非空表达式"));
    }
    let words = text.split_whitespace().count();
    let plain = !text.contains('"')
        && !text
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| matches!(w, "AND" | "OR" | "NOT"));
    let mut prefix = 0;
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '*' | '?') {
            let internal = chars.peek().is_some_and(|c| c.is_alphanumeric());
            let punctuation = match c {
                '?' => !internal && (words > 1 || prefix == 0),
                _ => {
                    plain
                        && words > 1
                        && (prefix < 3
                            || chars.peek() == Some(&'*')
                            || (!exact && words >= 4 && !internal))
                }
            };
            if !punctuation && (!exact || prefix < 3) {
                return Err(invalid(
                    "通配符需要 --search-exact 且在同一单词内至少有三个前导字符",
                ));
            }
        }
        if c.is_alphanumeric() {
            prefix += 1;
        } else {
            prefix = 0;
        }
    }
    Ok(())
}

fn keyword_id(raw: &str) -> Option<String> {
    let slug = raw
        .strip_prefix("https://openalex.org/keywords/")
        .unwrap_or(raw);
    keyword_slug(slug)
}

pub(super) fn keyword_slug(slug: &str) -> Option<String> {
    (slug.starts_with(char::is_alphanumeric)
        && slug.chars().all(|c| c.is_alphanumeric() || c == '-'))
    .then(|| slug.to_string())
}

fn topic_id(raw: &str) -> Option<String> {
    topic_number(raw.strip_prefix("https://openalex.org/").unwrap_or(raw))
}

pub(super) fn topic_number(raw: &str) -> Option<String> {
    let id = raw.to_ascii_uppercase();
    let n = id.strip_prefix('T')?;
    (!n.is_empty() && !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

impl Keyword {
    fn validate(&self) -> crate::Result<()> {
        if self.limit == Some(0) {
            return Err(invalid("取得量上限应为正整数"));
        }
        let text = match (&self.search, &self.search_exact) {
            (Some(_), Some(_)) => return Err(invalid("search 与 search.exact 互斥")),
            (Some(t), _) | (_, Some(t)) => {
                check_expression(t, self.search_exact.is_some())?;
                true
            }
            _ => false,
        };
        if let Some(sort) = &self.sort {
            // Works properties with the sort action, https://api.openalex.org/properties/works
            for key in sort.split(',') {
                let (field, order) = key.split_once(':').unwrap_or((key, "asc"));
                if !matches!(order, "asc" | "desc")
                    || !(field == "relevance_score" && text
                        || include_str!("works-sort.txt").lines().any(|f| f == field))
                {
                    return Err(invalid(
                        "请检查 Works 排序字段和方向，relevance_score 需要文本检索",
                    ));
                }
            }
        }
        if [&self.from, &self.to]
            .into_iter()
            .flatten()
            .any(|d| !valid_date(d))
            || matches!((&self.from,&self.to),(Some(a),Some(b)) if a>b)
        {
            return Err(invalid("出版日期应为 YYYY-MM-DD，下界不得晚于上界"));
        }
        Ok(())
    }
}

impl KeywordPlan {
    // A Work has only one primary source and at most one primary topic.
    // ISSNs, conference locations, keywords and non-primary topics can overlap.
    // An unrestricted axis uses a common slot across all nonempty parts.
    pub(crate) fn possible_overlap(&self, counts: &[u64]) -> bool {
        let mut seen = HashSet::new();
        self.filters.iter().zip(counts).any(|(filter, part)| {
            *part > 0
                && filter
                    .primary_topics
                    .clone()
                    .any(|topic| match &filter.scope {
                        Scope::Journal {
                            source_id: Some(ids),
                            ..
                        } => ids.iter().any(|id| !seen.insert((topic, Some(id)))),
                        _ => !seen.insert((topic, None)),
                    })
        })
    }

    pub(crate) fn aggregate_requests(
        &self,
    ) -> impl ExactSizeIterator<Item = Vec<(String, String)>> {
        self.filters.iter().map(|KeywordFilter { filter, .. }| {
            let mut params = self.params.clone();
            params.push(("filter".into(), filter.clone()));
            params
        })
    }

    pub(crate) fn count_requests(&self) -> impl ExactSizeIterator<Item = Vec<(String, String)>> {
        self.aggregate_requests().map(|mut params| {
            params.extend([
                ("per_page".into(), "1".into()),
                ("select".into(), "id".into()),
            ]);
            params
        })
    }
}
