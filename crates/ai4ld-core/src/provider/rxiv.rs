//! Native bioRxiv and medRxiv records from the shared details service.
use super::{Coordinator, Failure, Request, Wait, pages::*};
use crate::library::{
    Discovery, EventDate, EventKind, Evidence, Identifier, LinkKind, Location, Lookup,
    LookupStatus, LookupTarget, Observation, PublicationEvent, PublicationType, normalize_doi,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Server {
    Biorxiv,
    Medrxiv,
}

impl Server {
    pub fn name(self) -> &'static str {
        match self {
            Self::Biorxiv => "biorxiv",
            Self::Medrxiv => "medrxiv",
        }
    }
    fn identity(self, doi: String) -> Identifier {
        match self {
            Self::Biorxiv => Identifier::Biorxiv(doi),
            Self::Medrxiv => Identifier::Medrxiv(doi),
        }
    }
}

pub(crate) fn native_doi(raw: &str) -> Option<String> {
    let Identifier::Doi(key) = normalize_doi(raw)? else {
        return None;
    };
    let record = crate::library::rxiv(Identifier::Biorxiv, &key, None)?;
    record.revisions.is_empty().then_some(key)
}

pub(crate) struct Exact {
    server: Server,
    targets: Vec<String>,
    spellings: DoiSpellings,
}
impl Exact {
    pub(crate) fn new(server: Server, ids: &[String]) -> Result<Self, Failure> {
        let mut seen = HashSet::new();
        let mut targets = vec![];
        for raw in ids {
            let key = native_doi(raw).ok_or(Failure::InvalidRequest)?;
            if seen.insert(key.clone()) {
                targets.push(key)
            }
        }
        if targets.is_empty() {
            return Err(Failure::InvalidRequest);
        }
        Ok(Self {
            server,
            targets,
            spellings: DoiSpellings::new(ids),
        })
    }
    pub(crate) fn identities(&self) -> impl Iterator<Item = Identifier> + '_ {
        self.targets.iter().cloned().map(Identifier::Doi)
    }
    pub(crate) async fn fetch_progress(
        &self,
        client: &Coordinator,
        wait: Wait,
        mut emit: impl FnMut(&Page, &Group) -> crate::Result<()>,
    ) -> crate::Result<Vec<Group>> {
        let mut groups = vec![];
        for (group, key) in self.targets.iter().enumerate() {
            let mut progress = progress(self.server);
            let request = Request::RxivExact(self.server, key.clone());
            let mut target = Target {
                key: TargetKey::Doi(key.clone()),
                status: LookupStatus::Failed,
                location_matches: vec![],
            };
            let response = fetch(client, wait.clone(), request, &mut progress)
                .await
                .and_then(|(msg, collection)| {
                    if ["count", "total"].iter().any(|k| {
                        msg.get(k)
                            .is_some_and(|v| count(v) != Some(progress.retrieved))
                    }) || msg.get("cursor").is_some_and(|v| count(v) != Some(0))
                        || msg.get("category").is_some_and(|v| v != "all")
                    {
                        return Err(Problem::InvalidResponse);
                    }
                    if msg["status"] == "no posts found" && collection.is_empty() {
                        return Ok(vec![]);
                    }
                    if msg["status"] != "ok" || collection.is_empty() {
                        return Err(Problem::InvalidResponse);
                    }
                    let mut seen = HashSet::new();
                    collection
                        .iter()
                        .map(|row| {
                            let mut evidence = entry(self.server, row, progress.observed_at)?;
                            if evidence.doi.as_ref() != Some(key) {
                                return Err(Problem::UnexpectedDoi);
                            }
                            if !seen.insert(evidence.source.record_id.clone()) {
                                return Err(Problem::Duplicate);
                            }
                            evidence.lookups.push(Lookup {
                                target: LookupTarget::Direct(Identifier::Doi(key.clone())),
                                purpose: "exact".into(),
                                status: LookupStatus::Matched,
                            });
                            Ok(self.spellings.attach(Row {
                                doi: evidence.doi.clone(),
                                evidence: Some(evidence),
                                problem: None,
                                work_id: None,
                            }))
                        })
                        .collect::<Result<Vec<_>, Problem>>()
                });
            match response {
                Ok(mut rows) => {
                    target.status = if rows.is_empty() {
                        LookupStatus::Empty
                    } else if check_declarations(&mut rows, &mut progress) {
                        LookupStatus::Partial
                    } else {
                        LookupStatus::Matched
                    };
                    progress.targets.push(target);
                    emit(
                        &Page {
                            group,
                            index: 0,
                            total: progress.retrieved,
                            observed_at: progress.observed_at,
                            targets: vec![key.clone()],
                            rows,
                        },
                        &progress,
                    )?;
                }
                Err(problem) => {
                    if problem == Problem::Transport(Failure::Cancelled) {
                        target.status = LookupStatus::Cancelled
                    }
                    progress.problems.push(problem);
                    progress.targets.push(target);
                }
            }
            groups.push(progress);
        }
        Ok(groups)
    }
}

fn progress(server: Server) -> Group {
    Group {
        provider: server.name().into(),
        filter: None,
        limited: false,
        relevance_paging_risk: false,
        observed_at: 0,
        total: None,
        retrieved: 0,
        problems: vec![],
        targets: vec![],
    }
}
async fn fetch(
    client: &Coordinator,
    wait: Wait,
    request: Request,
    progress: &mut Group,
) -> Result<(Value, Vec<Value>), Problem> {
    let response = client.execute(request, wait).await;
    progress.observed_at = std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_millis() as u64;
    let response = response.map_err(Problem::Transport)?;
    if response.status != 200 {
        return Err(Problem::Transport(Failure::Http(response.status)));
    }
    #[derive(Deserialize)]
    struct Details {
        messages: [Value; 1],
        collection: Vec<Value>,
    }
    let Details {
        messages: [message],
        collection,
    } = serde_json::from_slice(&response.body).map_err(|_| Problem::InvalidResponse)?;
    progress.retrieved += collection.len() as u64;
    Ok((message, collection))
}

fn entry(server: Server, row: &Value, observed_at: u64) -> Result<Evidence, Problem> {
    let field = |name: &str| row[name].as_str().map(str::trim).filter(|s| !s.is_empty());
    let required = |key: &str| field(key).ok_or(Problem::InvalidResponse);
    if !required("server")?.eq_ignore_ascii_case(server.name()) {
        return Err(Problem::OutOfScope);
    }
    let raw = required("doi")?;
    let doi = native_doi(raw).ok_or(Problem::UnexpectedDoi)?;
    let number = required("version")?;
    let revision = number
        .parse::<u32>()
        .ok()
        .filter(|v| *v > 0 && v.to_string() == number)
        .ok_or(Problem::InvalidResponse)?;
    let version = format!("v{revision}");
    let date = required("date")?;
    if !super::valid_date(date) {
        return Err(Problem::InvalidResponse);
    }
    let posted = PublicationEvent {
        kind: if revision == 1 {
            EventKind::Posted
        } else {
            EventKind::Revised
        },
        date: EventDate::Day(
            date[..4].parse().unwrap(),
            date[5..7].parse().unwrap(),
            date[8..].parse().unwrap(),
        ),
        label: "date".into(),
        raw: date.into(),
        native: true,
        revision: Some(revision),
        first_version: revision == 1,
    };
    let mut published_dois = vec![];
    if let Some(target) = field("published").filter(|v| !v.eq_ignore_ascii_case("NA")) {
        let Some(Identifier::Doi(key)) = normalize_doi(target) else {
            return Err(Problem::UnexpectedDoi);
        };
        if key == doi || key.starts_with("10.48550/arxiv.") {
            return Err(Problem::UnexpectedDoi);
        }
        published_dois.push(key);
    }
    let mut discovery = Discovery {
        rxiv: Some(Box::new(crate::library::RxivEntry {
            category: field("category").map(str::to_owned),
            published: field("published").map(str::to_owned),
        })),
        raw_type: field("type").map(str::to_owned),
        version: Some(version.clone()),
        locations: vec![Location {
            target: Some(server.identity(doi.clone())),
            field: "doi".into(),
            index: 0,
            kind: LinkKind::Landing,
            url: format!("https://www.{}.org/content/{doi}{version}", server.name()),
            version: Some(version),
        }],
        ..Default::default()
    };
    discovery.observe_doi(raw, &doi);
    let authors = field("authors")
        .into_iter()
        .flat_map(|s| s.split(';'))
        .map(|s| s.trim())
        .map(|s| (!s.is_empty()).then(|| s.to_owned()))
        .collect::<Vec<_>>();
    if authors.is_empty() || authors.iter().any(Option::is_none) {
        discovery.partial_authors = authors.clone();
        discovery.gaps.push("authors".into());
    }
    for key in ["title", "abstract", "category"] {
        if field(key).is_none() {
            discovery.gaps.push(key.into())
        }
    }
    Ok(Evidence {
        source: Observation {
            provider: server.name().into(),
            record_id: format!("{doi}v{revision}"),
            observed_at,
        },
        doi: Some(doi),
        title: field("title").map(str::to_owned),
        authors,
        abstract_text: field("abstract").map(str::to_owned),
        publication_type: Some(PublicationType::Preprint),
        source_name: Some(
            match server {
                Server::Biorxiv => "bioRxiv",
                Server::Medrxiv => "medRxiv",
            }
            .into(),
        ),
        keywords: field("category").map(str::to_owned).into_iter().collect(),
        source_id: None,
        volume: None,
        issue: None,
        pages: None,
        article_number: None,
        citation_count: None,
        issns: vec![],
        discovery,
        dates: vec![posted],
        relations: vec![],
        published_dois,
        has_preprints: vec![],
        linked_preprints: vec![],
        lookups: vec![],
    })
}

// Assess all returned revisions of each manuscript before any declaration
// can bind it to a publication. Preserve the individual claims for review.
fn check_declarations(rows: &mut [Row], progress: &mut Group) -> bool {
    let mut targets = std::collections::HashMap::new();
    let mut disputed = HashSet::new();
    for e in rows.iter().filter_map(|r| r.evidence.as_ref()) {
        for key in &e.published_dois {
            if targets.insert(&e.doi, key).is_some_and(|old| old != key) {
                disputed.insert(e.doi.clone());
            }
        }
    }
    if disputed.is_empty() {
        return false;
    }
    for row in rows.iter_mut().filter(|r| disputed.contains(&r.doi)) {
        row.problem = Some(Problem::CompetingPublication);
        if let Some(e) = &mut row.evidence {
            e.lookups.clear()
        }
    }
    progress.problems.push(Problem::CompetingPublication);
    true
}

fn count(raw: &Value) -> Option<u64> {
    raw.as_u64().or_else(|| raw.as_str()?.parse().ok())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Interval {
    pub server: Server,
    pub from: String,
    pub to: String,
    pub category: Option<String>,
    pub limit: Option<u64>,
}

pub(crate) fn category(raw: &str) -> Option<String> {
    let value = raw
        .replace('_', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    (value != "all"
        && value.contains(|c: char| c.is_ascii_alphabetic())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " -,&()/'.:".contains(c)))
    .then_some(value)
}

impl Interval {
    pub(crate) fn checked(&self) -> crate::Result<Self> {
        if !super::valid_date(&self.from)
            || !super::valid_date(&self.to)
            || self.from > self.to
            || self.limit == Some(0)
        {
            return Err(super::invalid(
                "需要完整有效的发布区间，起日不得晚于止日，取得量上限须为正整数",
            ));
        }
        let mut query = self.clone();
        if let Some(raw) = &self.category {
            query.category =
                Some(category(raw).ok_or_else(|| super::invalid("需要平台原生类别名称"))?);
        }
        Ok(query)
    }
    pub(super) fn url(&self, cursor: u64) -> Result<reqwest::Url, Failure> {
        let query = self.checked().map_err(|_| Failure::InvalidRequest)?;
        let mut url = reqwest::Url::parse(&format!(
            "https://api.biorxiv.org/details/{}/{}/{}/{cursor}/json",
            self.server.name(),
            self.from,
            self.to
        ))
        .unwrap();
        if let Some(value) = query.category {
            url.query_pairs_mut()
                .append_pair("category", &value.replace(' ', "_"));
        }
        Ok(url)
    }
    fn rows(
        &self,
        msg: &Value,
        collection: Vec<Value>,
        cursor: u64,
        progress: &mut Group,
    ) -> Result<Vec<Row>, Problem> {
        let size = collection.len() as u64;
        if msg["status"] == "no posts found" && cursor == 0 && size == 0 {
            progress.total = Some(0);
            return Ok(vec![]);
        }
        if msg["status"] != "ok"
            || msg["interval"] != format!("{}:{}", self.from, self.to)
            || count(&msg["cursor"]) != Some(cursor)
            || count(&msg["count"]) != Some(size)
        {
            return Err(Problem::InvalidResponse);
        }
        let applied = msg["category"].as_str().ok_or(Problem::InvalidResponse)?;
        if self
            .category
            .as_ref()
            .map_or(applied != "all", |c| category(applied).as_ref() != Some(c))
        {
            return Err(Problem::OutOfScope);
        }
        let total = count(&msg["total"]).ok_or(Problem::InvalidResponse)?;
        if progress.total.is_some_and(|old| old != total) {
            progress.total = None;
            return Err(Problem::TotalChanged);
        }
        if cursor + size > total {
            return Err(Problem::TotalExceeded);
        }
        progress.total = Some(total);
        if size == 0 && cursor < total {
            return Err(Problem::NoProgress);
        }
        let included = self.limit.map_or(size, |limit| (limit - cursor).min(size));
        progress.limited = self
            .limit
            .is_some_and(|limit| cursor + included == limit && limit < total);
        let mut rows = vec![];
        for row in collection.iter().take(included as usize) {
            let parsed = entry(self.server, row, progress.observed_at).and_then(|e| {
                if e.dates[0].raw < self.from
                    || e.dates[0].raw > self.to
                    || self.category.as_ref().is_some_and(|c| {
                        e.keywords.first().and_then(|k| category(k)).as_ref() != Some(c)
                    })
                {
                    return Err(Problem::OutOfScope);
                }
                Ok(e)
            });
            let problem = parsed.as_ref().err().copied();
            if let Some(issue) = problem {
                progress.problems.push(issue)
            }
            rows.push(Row {
                work_id: None,
                doi: row["doi"].as_str().and_then(native_doi),
                problem,
                evidence: parsed.ok(),
            });
        }
        Ok(rows)
    }
    pub(crate) async fn fetch_progress(
        &self,
        client: &Coordinator,
        wait: Wait,
        mut emit: impl FnMut(&Page, &Group) -> crate::Result<()>,
    ) -> crate::Result<Vec<Group>> {
        let mut group = progress(self.server);
        group.filter = Some(format!(
            "{}:{};category={}",
            self.from,
            self.to,
            self.category.as_deref().unwrap_or("all")
        ));
        let mut previous = Vec::new();
        for index in 0.. {
            let cursor = group.retrieved;
            let request = Request::RxivInterval(self.clone(), cursor);
            let response = fetch(client, wait.clone(), request, &mut group)
                .await
                .and_then(|(message, collection)| {
                    self.rows(&message, collection, cursor, &mut group)
                });
            let rows = match response {
                Ok(rows) => rows,
                Err(problem) => {
                    group.problems.push(problem);
                    break;
                }
            };
            let ids = rows
                .iter()
                .filter_map(|row| row.evidence.as_ref().map(|e| e.source.record_id.clone()))
                .collect::<Vec<_>>();
            if !ids.is_empty() && ids == previous {
                group.problems.push(Problem::NoProgress);
                break;
            }
            previous = ids;
            let total = group.total.unwrap();
            emit(
                &Page {
                    group: 0,
                    index,
                    total,
                    targets: vec![],
                    observed_at: group.observed_at,
                    rows,
                },
                &group,
            )?;
            if group.limited || group.retrieved == total {
                break;
            }
        }
        Ok(vec![group])
    }
}

impl Server {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "biorxiv" => Some(Self::Biorxiv),
            "medrxiv" => Some(Self::Medrxiv),
            _ => None,
        }
    }
}

// Shared DOI registrants do not identify the server. Prefer native evidence.
// For other providers, only use the source position belonging to this DOI.
pub(crate) fn platform(draft: &crate::library::Preprint, doi: &str) -> Option<Server> {
    native_doi(doi)?;
    for id in &draft.direct_identifiers {
        match id {
            Identifier::Biorxiv(key) if key == doi => return Some(Server::Biorxiv),
            Identifier::Medrxiv(key) if key == doi => return Some(Server::Medrxiv),
            _ => (),
        }
    }
    let mut server = None;
    let mut observe = |value| -> Option<()> {
        if server.replace(value).is_some_and(|old| old != value) {
            return None;
        }
        Some(())
    };
    let bib = &draft.bibliography;
    if let Some(source) = &bib.source_name
        && let Some(value) = Server::from_name(&source.value)
    {
        observe(value)?;
    }
    for fact in &bib.discovery {
        if let Some(work) = &fact.value.openalex
            && let Some(pos) = work.selected.and_then(|index| work.positions.get(index))
            && pos.doi.as_deref() == Some(doi)
            && pos.conflicting_dois.is_empty()
            && let Some(value) = pos.source_name.as_deref().and_then(Server::from_name)
        {
            observe(value)?;
        }
        for location in &fact.value.locations {
            if !matches!(location.target.as_ref(),Some(Identifier::Doi(target)) if target==doi) {
                continue;
            }
            let Ok(url) = reqwest::Url::parse(&location.url) else {
                continue;
            };
            let value = match url.host_str() {
                Some("www.biorxiv.org" | "biorxiv.org") => Server::Biorxiv,
                Some("www.medrxiv.org" | "medrxiv.org") => Server::Medrxiv,
                _ => continue,
            };
            if let Some(key) = url.path().strip_prefix("/content/")
                && let Some(entry) = crate::library::rxiv(Identifier::Biorxiv, key, None)
                && entry
                    .direct_identifiers
                    .contains(&Identifier::Doi(doi.to_owned()))
            {
                observe(value)?;
            }
        }
    }
    server
}
