//! Web of Science Core Collection advanced search.
pub(crate) mod query;
pub mod records;
use super::{invalid, openalex::Scope, valid_date};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub struct Keyword {
    pub search: String,
    pub issn: Option<Vec<String>>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub limit: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub native: Option<String>,
    pub total: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    #[serde(default)]
    pub batch: Option<Range>,
    #[serde(default)]
    pub batches: Vec<Batch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intervention: Option<crate::access::prepare::Pending>,
    pub limit: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Range {
    pub first: u64,
    pub last: u64,
    pub capacity: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Batch {
    #[serde(flatten)]
    pub range: Range,
    pub retrieved: u64,
    pub valid: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<super::pages::Problem>,
}

pub(crate) struct KeywordPlan {
    pub export: Option<records::Export>,
    pub native: Option<String>,
    pub issn: Vec<String>,
    pub limit: Option<u64>,
}

impl Keyword {
    pub(crate) fn plan(&self, scope: Option<&Scope>) -> crate::Result<KeywordPlan> {
        let Some(Scope::Journal {
            source_id: None,
            issn: Some(numbers),
        }) = scope
        else {
            return Err(invalid("缺少有效期刊范围"));
        };
        let mut issn = numbers.clone();
        issn.sort();
        issn.dedup();
        if self.limit == Some(0)
            || !match (&self.from, &self.to) {
                (None, None) => true,
                (Some(start), Some(end)) => valid_date(start) && valid_date(end) && start <= end,
                _ => false,
            }
        {
            return Err(invalid(
                "WoS 日期须同时提供有效的起止日，起日不得晚于止日，取得量上限须为正",
            ));
        }
        // Preserve field and proximity syntax. Only fold structural punctuation
        // before grouping, so a closing parenthesis cannot escape the IS filter.
        let mut quoted = false;
        let mut depth = 0i32;
        let mut expression = String::new();
        let invalid_expression = || invalid("请输入单个 WoS 高级检索式，检查括号、引号和分号");
        for c in self
            .search
            .trim()
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .chars()
        {
            let ch = match c {
                '“' | '”' | '＂' => '"',
                '（' => '(',
                '）' => ')',
                '；' => ';',
                '　' => ' ',
                _ => c,
            };
            match ch {
                '\\' | '＼' => return Err(invalid_expression()),
                _ if ch.is_control() && !matches!(ch, '\n' | '\t') => {
                    return Err(invalid_expression());
                }
                '"' => quoted = !quoted,
                _ if quoted => (),
                '(' => depth += 1,
                ')' if depth > 0 => depth -= 1,
                ')' | ';' => return Err(invalid_expression()),
                _ => (),
            }
            expression.push(ch);
        }
        if quoted || depth != 0 || expression.is_empty() {
            return Err(invalid_expression());
        }
        let mut native = format!("({expression}) AND IS=({})", issn.join(" OR "));
        if let (Some(start), Some(end)) = (&self.from, &self.to) {
            native.push_str(&format!(" AND DOP={start}"));
            if start != end {
                native.push_str(&format!("/{end}"));
            }
        }
        Ok(KeywordPlan {
            export: None,
            native: (!issn.is_empty()).then_some(native),
            issn,
            limit: self.limit,
        })
    }
}
