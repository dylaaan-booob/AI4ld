use super::super::{invalid, openalex::Scope, valid_date, valid_operand};
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Keyword {
    pub search: String,
    pub issn: Option<Vec<String>>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub limit: Option<u64>,
}

pub(crate) struct KeywordPlan {
    journals: Vec<String>,
    query: Keyword,
}

impl Keyword {
    pub(crate) fn plan(&self, scope: Option<&Scope>) -> crate::Result<KeywordPlan> {
        let Some(Scope::Journal {
            source_id: None,
            issn: Some(issns),
        }) = scope
        else {
            return Err(invalid("缺少有效期刊范围"));
        };
        if self.limit == Some(0)
            || [&self.from, &self.to]
                .into_iter()
                .flatten()
                .any(|s| !valid_date(s))
            || matches!((&self.from,&self.to),(Some(start),Some(end)) if start>end)
        {
            return Err(invalid("请检查 PubMed 出版日期范围与取得量上限"));
        }
        if !valid_operand(&self.search, "NOT") || !valid_fields(&self.search) {
            return Err(invalid(
                "请检查 PubMed 检索式、布尔运算符、括号、引号与字段标签",
            ));
        }
        Ok(KeywordPlan {
            journals: issns.clone(),
            query: self.clone(),
        })
    }
}

fn valid_fields(text: &str) -> bool {
    let mut quoted = false;
    let mut field = None;
    for (i, ch) in text.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            _ if quoted => continue,
            '[' if field.is_none() => field = Some(i + 1),
            ']' if field
                .take()
                .is_some_and(|start| !text[start..i].trim().is_empty()) => {}
            '[' | ']' => return false,
            _ => (),
        }
    }
    field.is_none()
}

impl KeywordPlan {
    pub(crate) fn empty(&self) -> bool {
        self.journals.is_empty()
    }
}

const WINDOW: u64 = 9999;
const BATCH: usize = 100;
const JOURNALS_PER_GROUP: usize = 100;

struct History {
    count: u64,
    ids: Vec<String>,
    environment: String,
    key: String,
}

impl History {
    async fn search(
        client: &Coordinator,
        wait: Wait,
        term: String,
        maximum: u64,
        group: &mut Group,
    ) -> Result<Self, Problem> {
        let body = Utility::Search { term, maximum }
            .execute(client, wait)
            .await?;
        let mut data = doi::json(&body, "esearchresult")?;
        if data["count"] == "0"
            && data["warninglist"]["outputmessages"] == serde_json::json!(["No items found."])
        {
            data["warninglist"]["outputmessages"].take();
        }
        match doi::check(&data) {
            Err(Problem::EntrezWarning) => group.problems.push(Problem::EntrezWarning),
            result => result?,
        }
        let count = data["count"]
            .as_str()
            .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or(Problem::InvalidResponse)?;
        let ids = doi::identifiers(&data["idlist"])?;
        if data["retstart"] != "0"
            || ids.len() as u64 != count.min(maximum)
            || data["retmax"]
                .as_str()
                .and_then(|n| n.parse::<usize>().ok())
                != Some(ids.len())
        {
            return Err(Problem::InvalidResponse);
        }
        if group.problems.is_empty() {
            group.total = Some(count);
        }
        let environment = data["webenv"].as_str().unwrap_or_default().to_owned();
        let key = data["querykey"].as_str().unwrap_or_default().to_owned();
        if count != 0
            && (environment.is_empty()
                || environment.chars().any(char::is_whitespace)
                || !key.bytes().all(|b| b.is_ascii_digit())
                || key.parse::<u64>().unwrap_or_default() == 0)
        {
            return Err(Problem::MissingHistory);
        }
        Ok(Self {
            count,
            ids,
            environment,
            key,
        })
    }
}

#[derive(Clone, Copy)]
struct Day(u16, u8, u8);

impl Day {
    // Only called for YYYY-MM-DD bounds validated at submission.
    fn parse(s: &str) -> Self {
        Self(
            s[..4].parse().unwrap(),
            s[5..7].parse().unwrap(),
            s[8..].parse().unwrap(),
        )
    }
    fn dp(self) -> String {
        format!("{:04}/{:02}/{:02}", self.0, self.1, self.2)
    }
}

#[derive(Clone, Copy)]
struct Dates(Day, Day);
impl Dates {
    // Split at a calendar boundary. Adjacent inclusive ranges may still
    // contain the same PMID (for example online and print publication).
    fn split(self) -> Option<[Self; 2]> {
        let Self(Day(y, m, d), Day(yy, mm, dd)) = self;
        let (end, start) = if y != yy {
            let mid = y.midpoint(yy);
            (Day(mid, 12, 31), Day(mid + 1, 1, 1))
        } else if m != mm {
            let mid = m.midpoint(mm);
            let last = (28..=31)
                .rev()
                .find(|n| EventDate::Day(y, mid, *n).valid())
                .unwrap();
            (Day(y, mid, last), Day(y, mid + 1, 1))
        } else if d != dd {
            let mid = d.midpoint(dd);
            (Day(y, m, mid), Day(y, m, mid + 1))
        } else {
            return None;
        };
        Some([Self(self.0, end), Self(start, self.1)])
    }
}

struct Retrieval<'a, F> {
    client: &'a Coordinator,
    wait: Wait,
    emit: F,
    groups: Vec<Group>,
    remaining: Option<u64>,
    stopped: bool,
}

impl KeywordPlan {
    pub(crate) async fn fetch_progress(
        &self,
        client: &Coordinator,
        wait: Wait,
        emit: impl FnMut(&Page, &Group) -> crate::Result<()>,
    ) -> crate::Result<Vec<Group>> {
        let q = &self.query;
        let mut run = Retrieval {
            client,
            wait,
            emit,
            groups: vec![],
            remaining: q.limit,
            stopped: false,
        };
        let dates = Dates(
            Day::parse(q.from.as_deref().unwrap_or("0001-01-01")),
            Day::parse(q.to.as_deref().unwrap_or("9999-12-31")),
        );
        for journals in self.journals.chunks(JOURNALS_PER_GROUP) {
            let list = journals.join("[ISSN] OR ");
            let base = format!("({}) AND ({list}[ISSN])", q.search);
            run.window(&base, journals, dates, q.from.is_some() || q.to.is_some())
                .await?;
        }
        Ok(run.groups)
    }
}

impl<F: FnMut(&Page, &Group) -> crate::Result<()>> Retrieval<'_, F> {
    async fn window(
        &mut self,
        base: &str,
        journals: &[String],
        dates: Dates,
        apply_dates: bool,
    ) -> crate::Result<Option<HashSet<String>>> {
        let term = if apply_dates {
            format!("{base} AND ({}:{}[dp])", dates.0.dp(), dates.1.dp())
        } else {
            base.into()
        };
        let position = self.groups.len();
        self.groups.push(Group {
            provider: "pubmed".into(),
            filter: Some(term.clone()),
            observed_at: 0,
            total: None,
            retrieved: 0,
            limited: false,
            relevance_paging_risk: false,
            targets: vec![],
            problems: vec![],
        });
        let group = &mut self.groups[position];
        let maximum = self.remaining.unwrap_or(WINDOW).min(WINDOW);
        if self.stopped {
            return Ok(None);
        }
        if maximum == 0 {
            group.limited = true;
            return Ok(None);
        }
        let result = History::search(self.client, self.wait.clone(), term, maximum, group).await;
        group.observed_at = now();
        let history = match result {
            Ok(history) => history,
            Err(p) => {
                group.problems.push(p);
                self.stopped = true;
                return Ok(None);
            }
        };
        if history.count > WINDOW
            && self.remaining.is_none_or(|n| n > WINDOW)
            && let Some([early, late]) = dates.split()
        {
            (self.emit)(
                &Page {
                    group: position,
                    index: 0,
                    total: history.count,
                    observed_at: group.observed_at,
                    targets: vec![],
                    rows: vec![],
                },
                group,
            )?;
            let first = Box::pin(self.window(base, journals, early, true)).await?;
            let second = Box::pin(self.window(base, journals, late, true)).await?;
            if let (Some(mut ids), Some(other)) = (first, second) {
                ids.extend(other);
                if ids.len() as u64 != history.count
                    || history.ids.iter().any(|id| !ids.contains(id))
                {
                    let parent = &mut self.groups[position];
                    parent.total = None;
                    parent.problems.push(Problem::TotalChanged);
                    return Ok(None);
                }
                return Ok(Some(ids));
            }
            return Ok(None);
        }
        let truncated = history.count > maximum;
        if truncated && self.remaining.is_none_or(|n| n > WINDOW) {
            group.problems.push(Problem::NativeWindow);
        } else {
            group.limited = truncated;
        }
        for (index, ids) in history.ids.chunks(BATCH).enumerate() {
            let result = Utility::History {
                environment: history.environment.clone(),
                key: history.key.clone(),
                offset: index * BATCH,
                size: ids.len(),
            }
            .execute(self.client, self.wait.clone())
            .await;
            let observed_at = now();
            let records = result.and_then(|body| article::parse(&body, observed_at));
            let records = match records {
                Ok(records) => records,
                Err(problem) => {
                    group.problems.push(problem);
                    self.stopped = true;
                    return Ok(None);
                }
            };
            let rows = verify_batch(Ok(records), ids, group, Batch::Keyword(journals));
            (self.emit)(
                &Page {
                    group: position,
                    index,
                    total: history.count,
                    observed_at,
                    targets: ids.to_vec(),
                    rows,
                },
                group,
            )?;
        }
        if let Some(left) = &mut self.remaining {
            *left -= history.ids.len() as u64
        }
        Ok((!truncated).then(|| history.ids.into_iter().collect()))
    }
}
