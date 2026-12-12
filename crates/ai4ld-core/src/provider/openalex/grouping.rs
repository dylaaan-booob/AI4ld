use super::*;
use crate::provider::invalid;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Grouping {
    pub group_by: Vec<String>,
    pub group_limit: Option<u32>,
    pub group_sort: Option<String>,
    #[serde(default)]
    pub include_unknown: bool,
    #[serde(default)]
    pub all_groups: bool,
}

// https://api.openalex.org/properties/works — group_by fields and additional
// numeric sort inputs (marked metric). Topic hierarchy and yes/no fields
// have further restrictions, https://help.openalex.org/api/grouping/.
fn field_type(field: &str) -> Option<&'static str> {
    include_str!("works-group.txt")
        .lines()
        .filter_map(|s| s.split_once(' '))
        .find_map(|(k, t)| (k == field).then_some(t))
}

impl Grouping {
    pub(crate) fn validate(&self, conditions: &Keyword) -> crate::Result<()> {
        if conditions.sort.is_some() || conditions.limit.is_some() {
            return Err(invalid("分组不接受书目限量或排序"));
        }
        let fields = &self.group_by;
        if !(1..=3).contains(&fields.len())
            || fields.iter().collect::<HashSet<_>>().len() != fields.len()
        {
            return Err(invalid("需要一至三个不同的 Works 分组字段"));
        }
        if self.group_limit.is_some_and(|n| !(1..=100).contains(&n)) {
            return Err(invalid("分组限量应为 1 至 100"));
        }
        if self.all_groups
            && (fields.len() != 1 || self.group_limit.is_some() || self.group_sort.is_some())
        {
            return Err(invalid(
                "完整分布仅支持单字段的键序游标，不能同时指定分组限量或排序",
            ));
        }
        for field in fields {
            let Some(ty) = field_type(field).filter(|t| *t != "metric") else {
                return Err(invalid("需要支持分组的 Works 字段"));
            };
            if ty == "boolean" && self.all_groups {
                return Err(invalid("布尔分组不支持游标"));
            }
            if fields.len() > 1
                && (ty == "boolean"
                    || matches!(
                        field.as_str(),
                        "primary_topic.field.id"
                            | "primary_topic.subfield.id"
                            | "primary_topic.domain.id"
                            | "topics.field.id"
                            | "topics.subfield.id"
                            | "topics.domain.id"
                    ))
            {
                return Err(invalid("布尔与主题层级字段只支持单字段分组"));
            }
        }
        if let Some(sort) = &self.group_sort {
            let (key, order) = sort.split_once(':').unwrap_or(("", ""));
            let metric = key.rsplit_once('.').is_some_and(|(name, stat)| {
                matches!(field_type(name), Some("number" | "metric"))
                    && matches!(stat, "mean" | "sum" | "min" | "max")
            });
            if !matches!(order, "asc" | "desc") || !(matches!(key, "count" | "key") || metric) {
                return Err(invalid(
                    "需要有效的分组排序，例如 count:desc、key:asc、cited_by_count.mean:desc",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bucket {
    pub field: String,
    pub key: Value,
    pub key_display_name: Value,
    pub count: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unknown: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups_count: Option<usize>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub limited: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Bucket>,
    #[serde(flatten)]
    pub metric: std::collections::BTreeMap<String, Value>,
}

impl Bucket {
    pub(crate) fn repeated_work(
        &self,
        part: usize,
        seen: &mut std::collections::HashMap<String, usize>,
    ) -> bool {
        if self.field == "ids.openalex" {
            return self
                .key
                .as_str()
                .and_then(work_id)
                .and_then(|id| seen.insert(id, part))
                .is_some_and(|first| first != part);
        }
        self.groups.iter().any(|b| b.repeated_work(part, seen))
    }

    pub(crate) fn truncated(&self) -> bool {
        self.limited || self.groups.iter().any(Self::truncated)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct GroupPage {
    pub part: usize,
    pub params: std::collections::BTreeMap<String, String>,
    pub observed_at_ms: u64,
    pub work_count: Option<u64>,
    pub groups_count: Option<usize>,
    pub limited: bool,
    pub problem: Option<Problem>,
    pub next_cursor: Option<String>,
}

impl Grouping {
    pub(crate) fn params(&self) -> Vec<(String, String)> {
        let fields = self
            .group_by
            .iter()
            .map(|field| {
                if self.include_unknown {
                    format!("{field}:include_unknown")
                } else {
                    field.clone()
                }
            })
            .collect::<Vec<_>>();
        let mut params = vec![("group_by".into(), fields.join(","))];
        if !self.all_groups {
            params.push((
                "sort".into(),
                self.group_sort
                    .clone()
                    .unwrap_or_else(|| "count:desc".into()),
            ));
        }
        params
    }

    pub(crate) async fn fetch(
        &self,
        client: &Coordinator,
        wait: Wait,
        part: usize,
        mut params: Vec<(String, String)>,
        cursor: &str,
    ) -> (GroupPage, Vec<Bucket>) {
        let limit = if self.all_groups {
            params.push(("cursor".into(), cursor.into()));
            100
        } else {
            self.group_limit.unwrap_or(25) as usize
        };
        params.push(("per_page".into(), limit.to_string()));
        let result = client
            .execute(Request::OpenAlexWorks(params.clone()), wait)
            .await;
        let mut page = GroupPage {
            part,
            params: params.into_iter().collect(),
            observed_at_ms: SystemTime::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_millis() as u64,
            work_count: None,
            groups_count: None,
            limited: false,
            problem: None,
            next_cursor: None,
        };
        let rows = match result
            .map_err(Problem::Transport)
            .and_then(|response| self.parse(response, limit, &mut page))
        {
            Ok(rows) => rows,
            Err(p) => {
                page.problem = Some(p);
                vec![]
            }
        };
        (page, rows)
    }

    fn parse(
        &self,
        response: super::super::Response,
        limit: usize,
        page: &mut GroupPage,
    ) -> Result<Vec<Bucket>, Problem> {
        if response.status != 200 {
            return Err(Problem::Transport(Failure::Http(response.status)));
        }
        let body: Value =
            serde_json::from_slice(&response.body).map_err(|_| Problem::InvalidResponse)?;
        let meta = &body["meta"];
        if meta["timed_out"] == true {
            return Err(Problem::TimedOut);
        }
        let total = meta["count"].as_u64().ok_or(Problem::InvalidResponse)?;
        let rows = body["group_by"]
            .as_array()
            .ok_or(Problem::InvalidResponse)?;
        if meta.get("timed_out").is_some_and(|v| !v.is_boolean())
            || meta.get("per_page").is_some_and(|size| *size != limit)
            || !(meta["groups_count"] == rows.len()
                || (rows.is_empty() && meta.get("groups_count") == Some(&Value::Null)))
        {
            return Err(Problem::InvalidResponse);
        }
        // OpenAlex can return both true and false even at per_page=1.
        let boolean = field_type(&self.group_by[0]) == Some("boolean");
        let mut groups = self.buckets(rows, total, if boolean { 3 } else { limit }, 0)?;
        page.next_cursor = match meta.get("next_cursor") {
            None if !self.all_groups => None,
            Some(Value::Null) => None,
            Some(Value::String(value)) => Some(value.clone()),
            _ => return Err(Problem::InvalidResponse),
        };
        page.work_count = Some(total);
        page.groups_count = Some(groups.len());
        page.limited = !self.all_groups
            && (page.next_cursor.is_some()
                || groups.len() > limit
                || (!boolean && groups.len() == limit)
                // A lone yes/no bucket at the page boundary can hide the
                // other answer. Some booleans can also have an unknown bucket.
                || (boolean && groups.len() == limit
                    && (groups.len() < 2 || (self.include_unknown && groups.len() < 3)))
                || (boolean && self.group_by[0].starts_with("has_")
                    && groups.iter().try_fold(0_u64, |n,b| n.checked_add(b.count)) != Some(total)));
        groups.truncate(limit);
        Ok(groups)
    }

    fn buckets(
        &self,
        rows: &[Value],
        parent: u64,
        limit: usize,
        depth: usize,
    ) -> Result<Vec<Bucket>, Problem> {
        if rows.len() > limit {
            return Err(Problem::InvalidResponse);
        }
        let field = &self.group_by[depth];
        let numeric = field_type(field) == Some("number");
        let metric_name = self
            .group_sort
            .as_deref()
            .and_then(|s| s.split_once(':'))
            .and_then(|(k, _)| k.rsplit_once('.'))
            .map(|(name, stat)| format!("{stat}_{}", name.replace('.', "_")));
        let mut keys = HashSet::new();
        let mut prior = None;
        let buckets = rows
            .iter()
            .map(|row| {
                let key = &row["key"];
                let label = &row["key_display_name"];
                if key.as_str().is_some_and(|s| s.trim().is_empty())
                    || ![key, label]
                        .iter()
                        .all(|v| v.is_boolean() || v.is_number() || v.is_string())
                {
                    return Err(Problem::InvalidResponse);
                }
                if !keys.insert(key) {
                    return Err(Problem::Duplicate);
                }
                let count = row["count"]
                    .as_u64()
                    .filter(|n| *n <= parent)
                    .ok_or(Problem::InvalidResponse)?;
                if !self.all_groups
                    && let Some(previous) = prior
                    && match self.group_sort.as_deref() {
                        Some("count:asc") => count < previous,
                        Some("count:desc") | None => count > previous,
                        _ => false,
                    }
                {
                    return Err(Problem::InvalidResponse);
                }
                prior = Some(count);
                let mut metric = std::collections::BTreeMap::new();
                if let Some(k) = &metric_name {
                    let value = row
                        .get(k)
                        .filter(|v| v.is_null() || v.is_number())
                        .ok_or(Problem::InvalidResponse)?;
                    metric.insert(k.clone(), value.clone());
                }
                let unknown = key == "unknown"
                    || key.as_str().is_some_and(|v| v.ends_with("/UNKNOWN"))
                    || (numeric
                        && (key.as_f64() == Some(-111.)
                            || matches!(key.as_str(), Some("-111" | "-111.0"))));
                let nested = depth + 1 < self.group_by.len();
                let groups = match (nested, row.get("groups")) {
                    (true, Some(Value::Array(children))) => {
                        self.buckets(children, count, limit, depth + 1)?
                    }
                    (false, None) => vec![],
                    _ => return Err(Problem::InvalidResponse),
                };
                Ok(Bucket {
                    field: field.clone(),
                    key: key.clone(),
                    key_display_name: label.clone(),
                    count,
                    unknown,
                    metric,
                    groups_count: nested.then_some(groups.len()),
                    limited: groups.len() == limit,
                    groups,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(order @ ("key:asc" | "key:desc")) = self.group_sort.as_deref()
            && buckets.windows(2).any(|pair| {
                let cmp = pair[0].key_order(&pair[1]);
                if order == "key:asc" {
                    !cmp.is_lt()
                } else {
                    !cmp.is_gt()
                }
            })
        {
            return Err(Problem::InvalidResponse);
        }
        Ok(buckets)
    }
}

#[derive(Default)]
pub(crate) struct Walk {
    total: Option<u64>,
    cursors: HashSet<String>,
    keys: HashSet<Value>,
    last: Option<Bucket>,
}

impl Walk {
    pub(crate) fn check(&mut self, page: &GroupPage, rows: &[Bucket]) -> Result<(), Problem> {
        let Some(total) = page.work_count else {
            return Ok(());
        };
        if *self.total.get_or_insert(total) != total {
            return Err(Problem::TotalChanged);
        }
        if let Some(next) = &page.next_cursor
            && (rows.is_empty()
                || next.trim().is_empty()
                || next == "*"
                || !self.cursors.insert(next.clone()))
        {
            return Err(Problem::NoProgress);
        }
        let mut previous = self.last.as_ref();
        for row in rows {
            if !self.keys.insert(row.key.clone()) {
                return Err(Problem::Duplicate);
            }
            if row.unknown && field_type(&row.field) != Some("number") {
                continue;
            }
            if let Some(last) = previous
                && last.key_order(row) != std::cmp::Ordering::Less
            {
                return Err(Problem::NoProgress);
            }
            previous = Some(row);
        }
        self.last = previous.cloned();
        Ok(())
    }
}

impl Bucket {
    fn key_order(&self, other: &Self) -> std::cmp::Ordering {
        let number = |v: &Value| v.as_f64().or_else(|| v.as_str()?.parse::<f64>().ok());
        if field_type(&self.field) == Some("number")
            && let (Some(a), Some(b)) = (number(&self.key), number(&other.key))
        {
            return a.total_cmp(&b);
        }
        match (self.key.as_str(), other.key.as_str()) {
            (Some(a), Some(b)) => a.cmp(b),
            _ => self.key.to_string().cmp(&other.key.to_string()),
        }
    }
}

// Combine siblings only under the same native parent. Any missing descendants
// or conflicting labels would invalidate the global distribution.
impl Grouping {
    pub(crate) fn merge(&self, rows: Vec<Bucket>) -> Result<(Vec<Bucket>, bool), Problem> {
        let mut merged = std::collections::HashMap::new();
        for mut row in rows {
            if !row.metric.is_empty() {
                return Err(Problem::UnconfirmedRanking);
            }
            let entry = merged.entry(row.key.clone());
            match entry {
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(row);
                }
                std::collections::hash_map::Entry::Occupied(mut slot) => {
                    let previous: &mut Bucket = slot.get_mut();
                    if previous.key_display_name != row.key_display_name {
                        return Err(Problem::InvalidResponse);
                    }
                    previous.count = previous
                        .count
                        .checked_add(row.count)
                        .ok_or(Problem::TotalExceeded)?;
                    previous.groups.append(&mut row.groups);
                }
            }
        }
        let mut rows: Vec<_> = merged.into_values().collect();
        let order = if self.all_groups {
            "key:asc"
        } else {
            self.group_sort.as_deref().unwrap_or("count:desc")
        };
        rows.sort_by(|a, b| match order {
            "key:asc" => a.key_order(b),
            "key:desc" => b.key_order(a),
            "count:asc" => a.count.cmp(&b.count).then_with(|| a.key_order(b)),
            _ => b.count.cmp(&a.count).then_with(|| a.key_order(b)),
        });
        let mut limited = false;
        if !self.all_groups && rows.len() > self.group_limit.unwrap_or(25) as usize {
            limited = true;
            rows.truncate(self.group_limit.unwrap_or(25) as usize);
        }
        for row in &mut rows {
            if row.groups_count.is_some() {
                let (children, cut) = self.merge(std::mem::take(&mut row.groups))?;
                row.groups_count = Some(children.len());
                row.groups = children;
                row.limited = cut;
            }
        }
        Ok((rows, limited))
    }
}
