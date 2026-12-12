use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Keyword {
    pub search: Option<String>,
    pub category: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub sort_by: Option<String>,
    pub sort_order: Option<String>,
    pub limit: Option<u64>,
}

pub(crate) struct KeywordPlan {
    filter: String,
    query: Keyword,
}

pub(crate) fn category(raw: &str) -> Option<String> {
    use std::sync::LazyLock;
    static CATEGORY: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^[a-z][a-z0-9-]*(?:\.[A-Za-z0-9-]+)?$").unwrap());
    CATEGORY.is_match(raw).then(|| raw.to_owned())
}

// Preserve native field syntax. A closing delimiter must never end the
// operand before its last token, even when the net bracket count is zero.
fn valid_operand(text: &str) -> bool {
    let mut depth = 0;
    let mut quoted = false;
    let mut escaped = false;
    let mut operand = false;
    let mut word = String::new();
    for c in text.chars().chain([' ']) {
        if escaped {
            escaped = false;
            word.push(c);
        } else if c == '\\' {
            escaped = true;
            word.push(c);
        } else if c == '"' {
            quoted = !quoted;
            word.push(c);
        } else if !quoted && (c.is_whitespace() || matches!(c, '(' | ')')) {
            if !word.is_empty() {
                if matches!(word.as_str(), "AND" | "OR" | "ANDNOT") {
                    if !operand {
                        return false;
                    }
                    operand = false;
                } else {
                    operand = true;
                }
                word.clear();
            }
            if c == '(' {
                depth += 1;
                operand = false;
            } else if c == ')' {
                if depth == 0 || !operand {
                    return false;
                }
                depth -= 1;
            }
        } else {
            word.push(c);
        }
    }
    depth == 0 && !quoted && word.is_empty() && operand
}

impl Keyword {
    pub(crate) fn plan(&self) -> crate::Result<KeywordPlan> {
        use super::super::{invalid, valid_date};
        if self.limit == Some(0) {
            return Err(invalid("取得量上限应为正整数"));
        }
        if self
            .sort_by
            .as_deref()
            .is_some_and(|s| !matches!(s, "relevance" | "submittedDate" | "lastUpdatedDate"))
            || self
                .sort_order
                .as_deref()
                .is_some_and(|s| !matches!(s, "ascending" | "descending"))
        {
            return Err(invalid("请检查 arXiv 原生排序字段和方向"));
        }
        if self.search.as_deref().is_some_and(|s| !valid_operand(s)) {
            return Err(invalid(
                "请提供非空的 arXiv 表达式，检查布尔运算符、括号、引号与转义",
            ));
        }
        if self
            .category
            .as_deref()
            .is_some_and(|s| category(s).is_none())
        {
            return Err(invalid("需要有效的 arXiv 类别，如 cs.LG"));
        }
        if [&self.from, &self.to]
            .into_iter()
            .flatten()
            .any(|d| !valid_date(d))
            || self.from.as_deref().unwrap_or("1991-01-01")
                > self.to.as_deref().unwrap_or("9999-12-31")
        {
            return Err(invalid("提交日期应为 YYYY-MM-DD，下界不得晚于上界"));
        }
        let mut parts = vec![];
        if let Some(search) = &self.search {
            parts.push(format!("({search})"));
        }
        if let Some(category) = &self.category {
            parts.push(format!("cat:{category}"));
        }
        if self.from.is_some() || self.to.is_some() {
            let from = self
                .from
                .as_deref()
                .unwrap_or("1991-01-01")
                .replace('-', "");
            let to = self.to.as_deref().unwrap_or("9999-12-31").replace('-', "");
            parts.push(format!("submittedDate:[{from}0000 TO {to}2359]"));
        }
        if parts.is_empty() {
            return Err(invalid("请指定 arXiv 表达式、类别或提交日期"));
        }
        Ok(KeywordPlan {
            filter: parts.join(" AND "),
            query: self.clone(),
        })
    }
}

impl KeywordPlan {
    fn request(&self, start: u64, size: u64) -> Request {
        let mut params = vec![
            ("search_query".into(), self.filter.clone()),
            ("start".into(), start.to_string()),
            ("max_results".into(), size.to_string()),
        ];
        for (name, value) in [
            ("sortBy", &self.query.sort_by),
            ("sortOrder", &self.query.sort_order),
        ] {
            if let Some(value) = value {
                params.push((name.into(), value.clone()));
            }
        }
        Request::ArxivKeyword(params)
    }

    pub(crate) async fn fetch_progress(
        &self,
        client: &Coordinator,
        wait: Wait,
        mut emit: impl FnMut(&Page, &Group) -> crate::Result<()>,
    ) -> crate::Result<Vec<Group>> {
        let mut group = Group {
            provider: "arxiv".into(),
            filter: Some(self.filter.clone()),
            limited: false,
            relevance_paging_risk: false,
            observed_at: 0,
            total: None,
            retrieved: 0,
            problems: vec![],
            targets: vec![],
        };
        let mut seen = HashSet::new();
        for index in 0.. {
            let start = group.retrieved;
            // arXiv API manual §3.1.1.2, slice requests within the 30,000 result window.
            const WINDOW: u64 = 30_000;
            if start == WINDOW {
                group.problems.push(Problem::NativeWindow);
                break;
            }
            let size = (self.query.limit.unwrap_or(WINDOW).min(WINDOW) - start).min(1000);
            let response = client
                .execute(self.request(start, size), wait.clone())
                .await;
            group.observed_at = SystemTime::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_millis() as u64;
            let page = response.map_err(Problem::Transport).and_then(|r| {
                if r.status != 200 {
                    return Err(Problem::Transport(Failure::Http(r.status)));
                }
                let text = std::str::from_utf8(&r.body).map_err(|_| Problem::InvalidResponse)?;
                let doc = Document::parse(text).map_err(|_| Problem::InvalidResponse)?;
                let (entries, total, offset, items_per_page) =
                    atom_page(doc.root_element(), &mut group)?;
                if offset != start
                    || items_per_page == 0
                    || items_per_page > size
                    || entries.len() as u64 > items_per_page
                {
                    return Err(Problem::InvalidResponse);
                }
                if group.total.is_some_and(|old| old != total) {
                    group.total = None;
                    return Err(Problem::TotalChanged);
                }
                if group.retrieved > total {
                    return Err(Problem::TotalExceeded);
                }
                group.total = Some(total);
                let initial = seen.len();
                let mut rows = vec![];
                for node in entries {
                    let row = self.row(node, group.observed_at, &mut seen);
                    if let Some(p) = row.problem
                        && !group.problems.contains(&p)
                    {
                        group.problems.push(p);
                    }
                    rows.push(row);
                }
                if (start > 0 || total > 0) && seen.len() == initial {
                    group.problems.push(Problem::NoProgress);
                }
                group.limited =
                    self.query.limit == Some(group.retrieved) && group.retrieved < total;
                Ok(Page {
                    group: 0,
                    index,
                    total,
                    targets: vec![],
                    observed_at: group.observed_at,
                    rows,
                })
            });
            match page {
                Ok(page) => {
                    emit(&page, &group)?;
                    if group.retrieved >= page.total
                        || group.limited
                        || group.problems.contains(&Problem::NoProgress)
                    {
                        break;
                    }
                }
                Err(problem) => {
                    group.problems.push(problem);
                    break;
                }
            }
        }
        Ok(vec![group])
    }

    fn row(&self, node: Node<'_, '_>, at: u64, seen: &mut HashSet<String>) -> Row {
        let mut checked = || {
            let actual = entry_id(node)
                .filter(|k| k.revision.is_some())
                .ok_or(Problem::InvalidResponse)?;
            let duplicate = !seen.insert(actual.id.clone());
            let e = entry(node, &actual, actual.lookup(LookupStatus::Matched), at)?;
            if let Some(category) = &self.query.category
                && !e
                    .discovery
                    .arxiv
                    .as_ref()
                    .unwrap()
                    .categories
                    .contains(category)
            {
                return Err(Problem::OutOfScope);
            }
            Ok((duplicate, e))
        };
        match checked() {
            Ok((duplicate, e)) => Row {
                doi: e.doi.clone(),
                evidence: Some(e),
                problem: duplicate.then_some(Problem::Duplicate),
                work_id: None,
            },
            Err(problem) => Row {
                doi: None,
                evidence: None,
                problem: Some(problem),
                work_id: None,
            },
        }
    }
}
