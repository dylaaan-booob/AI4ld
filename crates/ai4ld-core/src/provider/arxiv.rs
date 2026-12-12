//! https://info.arxiv.org/help/api/user-manual.html §3.1 and §5.1
use super::{Coordinator, Failure, Request, Wait, pages::*};
use crate::library::*;
use roxmltree::{Document, Node};
use std::{collections::HashSet, time::SystemTime};

#[cfg(test)]
pub(crate) const EMPTY:&[u8]=br#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:os="http://a9.com/-/spec/opensearch/1.1/">
  <os:totalResults>0</os:totalResults><os:startIndex>0</os:startIndex><os:itemsPerPage>10</os:itemsPerPage></feed>"#;

mod keyword;
pub use keyword::Keyword;
pub(crate) use keyword::{KeywordPlan, category};

const ATOM: &str = "http://www.w3.org/2005/Atom";
const OS: &str = "http://a9.com/-/spec/opensearch/1.1/";

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(crate) struct Key {
    id: String,
    revision: Option<u32>,
}

impl Key {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let (id, revision) = arxiv_id(raw)?;
        let number = id.rsplit('/').next()?;
        if !id.starts_with(|c: char| c.is_ascii_alphanumeric())
            || !(1..=12).contains(&number.get(2..4)?.parse::<u8>().ok()?)
        {
            return None;
        }
        Some(Self {
            id: id.into(),
            revision,
        })
    }
    fn name(&self) -> String {
        match self.revision {
            Some(v) => format!("{}v{v}", self.id),
            None => self.id.clone(),
        }
    }
    pub(crate) fn identity(&self) -> Identifier {
        Identifier::Arxiv(self.id.clone())
    }
    pub(crate) fn purpose(&self) -> String {
        self.revision
            .map_or_else(|| "exact".into(), |v| format!("exact:v{v}"))
    }
    pub(crate) fn lookup(&self, status: LookupStatus) -> Lookup {
        Lookup {
            target: LookupTarget::Direct(self.identity()),
            purpose: self.purpose(),
            status,
        }
    }
}

pub(crate) struct Exact(Vec<Vec<Key>>);
impl Exact {
    pub(crate) fn new(ids: &[String]) -> Result<Self, Failure> {
        let mut groups = vec![];
        let mut group: Vec<Key> = vec![];
        let mut seen = HashSet::new();
        for raw in ids {
            let key = Key::parse(raw).ok_or(Failure::InvalidRequest)?;
            if !seen.insert(key.clone()) {
                continue;
            }
            // The API defaults to 10 results. Never mix revisions of one
            // record: the actual entry alone cannot tell which probe it answers.
            if group.len() == 10 || group.iter().any(|k| k.id == key.id) {
                groups.push(std::mem::take(&mut group));
            }
            group.push(key);
        }
        if group.is_empty() {
            return Err(Failure::InvalidRequest);
        }
        groups.push(group);
        Ok(Self(groups))
    }
    pub(crate) fn identities(&self) -> impl Iterator<Item = Identifier> + '_ {
        self.0.iter().flatten().map(Key::identity)
    }
    pub(crate) async fn fetch_progress(
        &self,
        client: &Coordinator,
        wait: Wait,
        mut emit: impl FnMut(&Page, &Group) -> crate::Result<()>,
    ) -> crate::Result<Vec<Group>> {
        let mut groups = vec![];
        for (group, keys) in self.0.iter().enumerate() {
            let targets = keys.iter().map(Key::name).collect::<Vec<_>>();
            let response = client
                .execute(Request::ArxivExact(targets.join(",")), wait.clone())
                .await;
            let observed_at = SystemTime::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_millis() as u64;
            let mut progress = Group {
                provider: "arxiv".into(),
                filter: None,
                limited: false,
                relevance_paging_risk: false,
                observed_at,
                total: None,
                retrieved: 0,
                problems: vec![],
                targets: targets
                    .iter()
                    .map(|t| Target {
                        key: TargetKey::Arxiv(t.clone()),
                        status: LookupStatus::Failed,
                        location_matches: vec![],
                    })
                    .collect(),
            };
            let result = response.map_err(Problem::Transport).and_then(|r| {
                if r.status != 200 {
                    return Err(Problem::Transport(Failure::Http(r.status)));
                }
                let text = std::str::from_utf8(&r.body).map_err(|_| Problem::InvalidResponse)?;
                let doc = Document::parse(text).map_err(|_| Problem::InvalidResponse)?;
                exact(doc.root_element(), keys, &mut progress)
            });
            match result {
                Ok(rows) => emit(
                    &Page {
                        group,
                        index: 0,
                        total: progress.total.unwrap(),
                        targets,
                        observed_at,
                        rows,
                    },
                    &progress,
                )?,
                Err(problem) => {
                    progress.problems.push(problem);
                    if problem == Problem::Transport(Failure::Cancelled) {
                        for t in &mut progress.targets {
                            t.status = LookupStatus::Cancelled
                        }
                    }
                }
            }
            groups.push(progress)
        }
        Ok(groups)
    }
}

fn field(node: Node<'_, '_>, namespace: &str, name: &str) -> Option<String> {
    let mut nodes = node
        .children()
        .filter(|c| c.has_tag_name((namespace, name)));
    let value = nodes
        .next()?
        .text()?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!value.is_empty() && nodes.next().is_none()).then_some(value)
}

fn entry_id(node: Node<'_, '_>) -> Option<Key> {
    let id = field(node, ATOM, "id")?;
    if !id.starts_with("https://arxiv.org/abs/") && !id.starts_with("http://arxiv.org/abs/") {
        return None;
    }
    Key::parse(&id)
}

fn atom_page<'a>(
    root: Node<'a, 'a>,
    group: &mut Group,
) -> Result<(Vec<Node<'a, 'a>>, u64, u64, u64), Problem> {
    if !root.has_tag_name((ATOM, "feed")) {
        return Err(Problem::InvalidResponse);
    }
    let entries = root
        .children()
        .filter(|c| c.has_tag_name((ATOM, "entry")))
        .collect::<Vec<_>>();
    group.retrieved += entries.len() as u64;
    let number = |name| {
        field(root, OS, name)
            .filter(|v| v.bytes().all(|c| c.is_ascii_digit()))
            .and_then(|v| v.parse::<u64>().ok())
            .ok_or(Problem::InvalidResponse)
    };
    let total = number("totalResults")?;
    if entries
        .iter()
        .any(|e| field(*e, ATOM, "id").is_some_and(|id| id.contains("arxiv.org/api/errors")))
    {
        return Err(Problem::InvalidResponse);
    }
    Ok((
        entries,
        total,
        number("startIndex")?,
        number("itemsPerPage")?,
    ))
}

fn exact(root: Node<'_, '_>, keys: &[Key], group: &mut Group) -> Result<Vec<Row>, Problem> {
    let (entries, total, start, size) = atom_page(root, group)?;
    if start != 0 || size < total || total != group.retrieved || total > keys.len() as u64 {
        return Err(Problem::InvalidResponse);
    }
    group.total = Some(total);
    let ids = entries.iter().copied().map(entry_id).collect::<Vec<_>>();
    let mut rows = vec![];
    for (node, id) in entries.into_iter().zip(&ids) {
        let checked = || {
            let actual = id.as_ref().ok_or(Problem::InvalidResponse)?;
            let pos = keys
                .iter()
                .position(|k| k.id == actual.id)
                .ok_or(Problem::OutOfScope)?;
            if actual.revision.is_none() || (keys[pos].revision.is_some() && keys[pos] != *actual) {
                return Err(Problem::RevisionMismatch {
                    target: pos,
                    returned: actual.revision,
                });
            }
            if ids.iter().flatten().filter(|k| k.id == actual.id).count() != 1 {
                return Err(Problem::Duplicate);
            }
            let lookup = keys[pos].lookup(LookupStatus::Matched);
            Ok((pos, entry(node, actual, lookup, group.observed_at)?))
        };
        rows.push(match checked() {
            Ok((pos, evidence)) => {
                group.targets[pos].status = LookupStatus::Matched;
                Row {
                    doi: evidence.doi.clone(),
                    evidence: Some(evidence),
                    problem: None,
                    work_id: None,
                }
            }
            Err(problem) => {
                group.problems.push(problem);
                Row {
                    doi: None,
                    evidence: None,
                    problem: Some(problem),
                    work_id: None,
                }
            }
        })
    }
    if group.problems.is_empty() {
        for target in &mut group.targets {
            if target.status != LookupStatus::Matched {
                target.status = LookupStatus::Empty
            }
        }
    }
    Ok(rows)
}

const AX: &str = "http://arxiv.org/schemas/atom";

fn date(node: Node<'_, '_>, label: &str, revision: Option<u32>) -> Option<PublicationEvent> {
    let raw = field(node, ATOM, label)?;
    let (day, _) = raw.split_once('T')?;
    let mut parts = day.split('-');
    let date = EventDate::Day(
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    if !date.valid() || parts.next().is_some() {
        return None;
    }
    let first = label == "published";
    Some(PublicationEvent {
        kind: match (first, revision) {
            (true, _) => EventKind::Posted,
            // An observed v1 has no preceding revision. Its updated time
            // cannot contradict a later correction of the same posting.
            (false, Some(1)) => EventKind::SourceDate,
            _ => EventKind::Revised,
        },
        date,
        raw,
        label: label.into(),
        native: true,
        revision,
        first_version: first,
    })
}

fn links(node: Node<'_, '_>, actual: &Key, version: &Option<String>) -> Vec<Location> {
    let mut links = vec![];
    for (index, link) in node
        .children()
        .filter(|c| c.has_tag_name((ATOM, "link")))
        .enumerate()
    {
        let Some(url) = link.attribute("href") else {
            continue;
        };
        let Some(path) = url
            .strip_prefix("https://arxiv.org/")
            .or_else(|| url.strip_prefix("http://arxiv.org/"))
        else {
            continue;
        };
        let kind = match (link.attribute("rel"), link.attribute("type")) {
            (Some("alternate"), Some("text/html")) if path == format!("abs/{}", actual.name()) => {
                LinkKind::Landing
            }
            (Some("related"), Some("application/pdf"))
                if path.trim_end_matches(".pdf") == format!("pdf/{}", actual.name()) =>
            {
                LinkKind::Pdf
            }
            _ => continue,
        };
        links.push(Location {
            target: Some(actual.identity()),
            field: "link".into(),
            index,
            kind,
            url: url.into(),
            version: version.clone(),
        });
    }
    if !links.iter().any(|l| l.kind == LinkKind::Landing) {
        links.push(Location {
            target: Some(actual.identity()),
            field: "id".into(),
            index: 0,
            kind: LinkKind::Landing,
            url: field(node, ATOM, "id").unwrap(),
            version: version.clone(),
        });
    }
    links
}

fn entry(
    node: Node<'_, '_>,
    actual: &Key,
    lookup: Lookup,
    observed_at: u64,
) -> Result<Evidence, Problem> {
    let version = actual.revision.map(|v| format!("v{v}"));
    let title = field(node, ATOM, "title");
    let abstract_text = field(node, ATOM, "summary");
    let authors = node
        .children()
        .filter(|c| c.has_tag_name((ATOM, "author")))
        .map(|c| field(c, ATOM, "name"))
        .collect::<Vec<_>>();
    let claims = [
        field(node, AX, "comment").map(ArxivClaim::Comment),
        field(node, AX, "journal_ref").map(ArxivClaim::JournalRef),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut doi = None;
    let mut published_dois = vec![];
    let raw = field(node, AX, "doi");
    if node.children().any(|c| c.has_tag_name((AX, "doi"))) {
        let Some(Identifier::Doi(value)) = raw.as_deref().and_then(normalize_doi) else {
            return Err(Problem::InvalidResponse);
        };
        if value.starts_with("10.48550/arxiv.") {
            if value != format!("10.48550/arxiv.{}", actual.id.to_ascii_lowercase()) {
                return Err(Problem::UnexpectedDoi);
            }
            doi = Some(value);
        } else {
            published_dois.push(value);
        }
    }
    let atom = ArxivEntry {
        doi: raw.clone(),
        primary_category: node
            .children()
            .find(|c| c.has_tag_name((AX, "primary_category")))
            .and_then(|c| c.attribute("term"))
            .map(str::to_owned),
        categories: node
            .children()
            .filter(|c| c.has_tag_name((ATOM, "category")))
            .filter_map(|c| c.attribute("term").map(str::to_owned))
            .collect(),
        claims,
        title: title.clone(),
        authors: authors.clone(),
    };
    let published = date(node, "published", None);
    let updated = date(node, "updated", actual.revision);
    let mut discovery = Discovery {
        locations: links(node, actual, &version),
        version,
        arxiv: Some(Box::new(atom)),
        ..Default::default()
    };
    if authors.is_empty() || authors.iter().any(Option::is_none) {
        discovery.partial_authors = authors.clone();
        discovery.gaps.push("authors".into());
    }
    for (field, missing) in [
        ("title", title.is_none()),
        ("abstract", abstract_text.is_none()),
        ("published", published.is_none()),
        ("updated", updated.is_none()),
    ] {
        if missing {
            discovery.gaps.push(field.into())
        }
    }
    if let (Some(raw), Some(key)) = (&raw, &doi) {
        discovery.observe_doi(raw, key)
    }
    Ok(Evidence {
        source: Observation {
            provider: "arxiv".into(),
            record_id: actual.name(),
            observed_at,
        },
        title,
        publication_type: Some(PublicationType::Preprint),
        doi,
        authors,
        abstract_text,
        source_name: Some("arXiv".into()),
        source_id: None,
        volume: None,
        issue: None,
        pages: None,
        article_number: None,
        citation_count: None,
        keywords: vec![],
        issns: vec![],
        discovery,
        dates: published.into_iter().chain(updated).collect(),
        relations: vec![],
        published_dois,
        has_preprints: vec![],
        linked_preprints: vec![],
        lookups: vec![lookup],
    })
}
