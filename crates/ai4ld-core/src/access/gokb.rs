//! Public, read-only GOKB /find lookup. Preserve each association by UUID,
//! so a shared platform never implies a journal identity or entitlement.
use crate::{
    Error, ErrorKind, Result,
    provider::{Coordinator, Failure, Request, Wait},
};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
enum Target {
    Journal(String),
    Tipp(String),
    Platform(String),
}
impl Target {
    fn component(&self) -> &'static str {
        match self {
            Self::Journal(_) => "JournalInstance",
            Self::Tipp(_) => "TitleInstancePackagePlatform",
            Self::Platform(_) => "Platform",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Page {
    target: Target,
    offset: usize,
}
impl Page {
    pub(crate) fn url(&self) -> std::result::Result<Url, Failure> {
        let mut url = Url::parse("https://gokb.org/gokb/api/find").unwrap();
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("componentType", self.target.component());
        match &self.target {
            Target::Journal(n) => {
                if crate::library::normalize_issn(n).as_ref() != Some(n) {
                    return Err(Failure::InvalidRequest);
                }
                pairs.append_pair("identifier", n);
            }
            Target::Tipp(id) => {
                pairs
                    .append_pair("linkedTitle", id)
                    .append_pair("status", "Current");
            }
            Target::Platform(id) => {
                pairs.append_pair("uuid", id);
            }
        }
        pairs
            .append_pair("max", "100")
            .append_pair("offset", &self.offset.to_string())
            .append_pair("sort", "uuid")
            .append_pair("order", "asc");
        drop(pairs);
        Ok(url)
    }
}

#[derive(Serialize, Deserialize)]
pub struct Discovery {
    issns: Vec<String>,
    status: Status,
    suggestion: Option<String>,
    journals: Vec<Journal>,
    tipps: Vec<Tipp>,
    platforms: Vec<Platform>,
    candidates: Vec<Candidate>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    NoResults,
    Unresolved,
    Unique,
    Ambiguous,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Journal {
    uuid: String,
    name: String,
    matched_issns: Vec<String>,
    #[serde(skip)]
    identifiers: BTreeSet<(String, String)>,
}
#[derive(Serialize, Deserialize)]
struct Tipp {
    uuid: String,
    journal_uuid: String,
    platform_uuid: String,
    package_uuid: String,
    package_name: String,
}
#[derive(Serialize, Deserialize)]
struct Platform {
    uuid: String,
    name: String,
    host: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Candidate {
    production: String,
    product_name: String,
    product_host: Option<String>,
    redirect_target_host: Option<String>,
    evidence: Vec<Evidence>,
    reliable: bool,
    ebook: bool,
    unavailable_reason: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Evidence {
    platform_uuid: String,
    host_match: bool,
    production_match: bool,
    product_name_match: bool,
    conflicting_hosts: bool,
}

fn failure(message: impl Into<String>) -> Error {
    Error {
        kind: ErrorKind::SearchFailed,
        message: message.into(),
        path: None,
        cause: None,
        run_id: None,
        search_id: None,
        completion_id: None,
    }
}

fn text<'a>(row: &'a Value, key: &str) -> Result<&'a str> {
    row[key]
        .as_str()
        .filter(|v| !v.trim().is_empty() && v.len() <= 8192)
        .ok_or_else(|| failure(format!("GOKB 字段 {key} 缺失或无效")))
}

fn uuid(row: &Value, key: &str) -> Result<String> {
    let id = text(row, key)?;
    if id.len() > 2048 || id.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(failure(format!("GOKB 标识 {key} 无效")));
    }
    Ok(id.into())
}

struct Lookup<'a> {
    client: &'a Coordinator,
    wait: Wait,
}

#[derive(Deserialize)]
struct Response {
    result: String,
    #[serde(default)]
    errors: Value,
    count: usize,
    max: usize,
    offset: usize,
    records: Vec<Value>,
}

impl Lookup<'_> {
    async fn records(&self, target: Target) -> Result<BTreeMap<String, Value>> {
        let mut total = None;
        let mut records = BTreeMap::new();
        loop {
            let offset = records.len();
            let response = self
                .client
                .execute(
                    Request::Gokb(Page {
                        target: target.clone(),
                        offset,
                    }),
                    self.wait.clone(),
                )
                .await
                .map_err(|problem| {
                    failure(format!("GOKB {} 查询失败", target.component()))
                        .because(serde_json::to_string(&problem).unwrap())
                })?;
            if response.status != 200 {
                return Err(failure(format!(
                    "GOKB {} 返回 HTTP {}",
                    target.component(),
                    response.status
                )));
            }
            let page: Response = serde_json::from_slice(&response.body)
                .map_err(|_| failure(format!("GOKB {} 响应无效", target.component())))?;
            if page.result != "OK"
                || !matches!(page.errors, Value::Null)
                    && page
                        .errors
                        .as_array()
                        .is_none_or(|errors| !errors.is_empty())
            {
                return Err(failure("GOKB 返回查询错误"));
            }
            if page.count > 10_000 {
                return Err(failure("GOKB 超过一万条完整查询窗口"));
            }
            if page.max != 100
                || page.offset != offset
                || total.is_some_and(|n| n != page.count)
                || page.records.len() != (page.count - offset).min(100)
            {
                return Err(failure(format!(
                    "GOKB {} 分页不完整或总量发生变化",
                    target.component()
                )));
            }
            total = Some(page.count);
            for row in page.records {
                if row["componentType"] != target.component()
                    || records.insert(uuid(&row, "uuid")?, row).is_some()
                {
                    return Err(failure("GOKB 记录类型错误或 UUID 重复"));
                }
            }
            if records.len() == page.count {
                return Ok(records);
            }
        }
    }
}

pub(crate) async fn query(
    issns: Vec<String>,
    client: &Coordinator,
    wait: Wait,
) -> Result<Discovery> {
    let lookup = Lookup { client, wait };
    let mut journals = BTreeMap::new();
    for n in &issns {
        for (id, row) in lookup.records(Target::Journal(n.clone())).await? {
            let mut matched_issns = vec![];
            let mut identifiers = BTreeSet::new();
            for entry in row["identifiers"]
                .as_array()
                .ok_or_else(|| failure("GOKB 期刊缺少标识"))?
            {
                let ns = text(entry, "namespace")?.to_ascii_lowercase();
                let value = text(entry, "value")?;
                identifiers.insert((ns.clone(), value.into()));
                if matches!(
                    ns.as_str(),
                    "issn" | "pissn" | "p-issn" | "eissn" | "e-issn"
                ) && let Some(value) = crate::library::normalize_issn(value)
                    && issns.contains(&value)
                    && !matched_issns.contains(&value)
                {
                    matched_issns.push(value);
                }
            }
            if !matched_issns.contains(n) {
                return Err(failure("GOKB 期刊标识与查询号码不符"));
            }
            matched_issns.sort();
            let journal = Journal {
                uuid: id.clone(),
                name: text(&row, "name")?.into(),
                matched_issns,
                identifiers,
            };
            if journals.get(&id).is_some_and(|prior| prior != &journal) {
                return Err(failure("GOKB 同一期刊的标识或名称发生变化"));
            }
            journals.insert(id, journal);
        }
    }
    let mut tipps = vec![];
    let mut seen = BTreeSet::new();
    let mut links = BTreeMap::new();
    let mut packages = BTreeMap::new();
    for id in journals.keys() {
        for (uuid_value, row) in lookup.records(Target::Tipp(id.clone())).await? {
            if !seen.insert(uuid_value.clone()) {
                return Err(failure("GOKB 同一 TIPP 关联多个期刊"));
            }
            if !row["url"].is_null() {
                text(&row, "url")?;
            }
            if row["status"] != "Current" || row["tippTitleUuid"] != *id {
                return Err(failure("GOKB TIPP 状态或期刊关联无效"));
            }
            let platform_uuid = uuid(&row, "hostPlatformUuid")?;
            let package_uuid = uuid(&row, "tippPackageUuid")?;
            let package_name = text(&row, "tippPackageName")?.to_string();
            let platform_name = text(&row, "hostPlatformName")?.to_string();
            if links
                .entry(platform_uuid.clone())
                .or_insert_with(|| platform_name.clone())
                != &platform_name
                || packages
                    .entry(package_uuid.clone())
                    .or_insert_with(|| package_name.clone())
                    != &package_name
            {
                return Err(failure("GOKB 同一平台或资源包的名称不一致"));
            }
            tipps.push(Tipp {
                uuid: uuid_value,
                journal_uuid: id.clone(),
                platform_uuid,
                package_uuid,
                package_name,
            });
        }
    }
    let mut platforms = vec![];
    for (id, name) in links {
        let mut records = lookup.records(Target::Platform(id.clone())).await?;
        let row = records
            .remove(&id)
            .ok_or_else(|| failure("GOKB 平台关联缺失"))?;
        if !records.is_empty() || row["name"] != name {
            return Err(failure("GOKB 平台身份不一致"));
        }
        let host = if row["primaryUrl"].is_null() {
            None
        } else {
            Some(host(text(&row, "primaryUrl")?).ok_or_else(|| failure("GOKB 平台地址无效"))?)
        };
        platforms.push(Platform {
            uuid: id,
            name,
            host,
        });
    }
    let candidates: Vec<_> = super::PRODUCTS
        .iter()
        .filter_map(|p| candidate(p, &platforms))
        .collect();
    let (status, suggestion) = match (journals.len(), candidates.as_slice()) {
        (0, _) => (Status::NoResults, None),
        (1, [only]) if only.reliable => (Status::Unique, Some(only.production.clone())),
        (1, [] | [_]) => (Status::Unresolved, None),
        _ => (Status::Ambiguous, None),
    };
    Ok(Discovery {
        issns,
        status,
        suggestion,
        journals: journals.into_values().collect(),
        tipps,
        platforms,
        candidates,
    })
}

fn host(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if !super::url::public(raw) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    let host = url.host_str()?.trim_end_matches('.');
    let mut normalized = host.strip_prefix("www.").unwrap_or(host).to_string();
    if let Some(port) = url.port() {
        normalized.push_str(&format!(":{port}"));
    }
    Some(normalized)
}

fn normalized_name(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    caseless::default_case_fold_str(&name.nfkc().collect::<String>())
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn candidate(p: &super::Product, platforms: &[Platform]) -> Option<Candidate> {
    let product_host = if p.url.contains("://") {
        host(&p.url)
    } else {
        host(&format!("https://{}", p.url))
    };
    let router = product_host.as_deref() == Some("wayf.springernature.com");
    let redirect_target_host = if router {
        let url = Url::parse(&p.url).ok()?;
        let targets: Vec<_> = url
            .query_pairs()
            .filter(|(k, _)| k == "redirect_uri")
            .collect();
        match targets.as_slice() {
            [(_, target)] => {
                host(target).filter(|h| matches!(h.as_str(), "nature.com" | "link.springer.com"))
            }
            _ => None,
        }
    } else {
        None
    };
    let destination = if router {
        &redirect_target_host
    } else {
        &product_host
    };
    let mut evidence = vec![];
    let product_name = normalized_name(&p.product_name);
    let production = normalized_name(&p.production);
    for platform in platforms {
        let name = normalized_name(&platform.name);
        let host_match = destination.is_some() && *destination == platform.host;
        let product_name_match = !name.is_empty() && name == product_name;
        let production_match = !name.is_empty() && name == production;
        if host_match || product_name_match || production_match {
            let conflicting_hosts = platform.host.is_some() && destination.is_some() && !host_match;
            evidence.push(Evidence {
                platform_uuid: platform.uuid.clone(),
                host_match,
                product_name_match,
                production_match,
                conflicting_hosts,
            });
        }
    }
    if evidence.is_empty() {
        return None;
    }
    let description = format!("{} {} {}", p.production, p.product_name, p.url).to_lowercase();
    let ebook = description.contains("电子书")
        || description.replace(['-', ' '], "").contains("ebook")
        || description
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word == "books");
    let reliable = !ebook
        && p.unavailable_reason.is_none()
        && destination.is_some()
        && !evidence.iter().any(|e| e.conflicting_hosts);
    Some(Candidate {
        production: p.production.clone(),
        product_name: p.product_name.clone(),
        product_host,
        redirect_target_host,
        evidence,
        reliable,
        ebook,
        unavailable_reason: p.unavailable_reason.clone(),
    })
}
