//! Europe PMC REST /search, resultType=core.
mod relations;
pub use relations::Citation;
pub(crate) use relations::Relations;

use super::{
    Coordinator, Failure, Request, Wait,
    pages::{DoiSpellings, Group, Page, Problem, Row, Target, TargetKey},
};
use crate::library::*;
use serde_json::Value;
use std::{collections::HashSet, time::SystemTime};

mod keyword;
pub use keyword::Keyword;
pub(crate) use keyword::KeywordPlan;

pub(crate) struct Exact {
    targets: Vec<Identifier>,
    spellings: DoiSpellings,
}
pub(super) fn lookup(key: &str, status: LookupStatus) -> Lookup {
    Lookup {
        target: LookupTarget::Direct(Identifier::EuropePmc(key.into())),
        purpose: "core".into(),
        status,
    }
}
impl Exact {
    pub(crate) fn new(input: &[String]) -> Result<Self, Failure> {
        let mut keys = vec![];
        let mut seen = HashSet::new();
        for raw in input {
            let Some(Identifier::EuropePmc(key)) = normalize_europe_pmc(raw) else {
                return Err(Failure::InvalidRequest);
            };
            if !valid_key(&key) {
                return Err(Failure::InvalidRequest);
            }
            if seen.insert(key.clone()) {
                keys.push(Identifier::EuropePmc(key))
            }
        }
        if keys.is_empty() {
            return Err(Failure::InvalidRequest);
        }
        Ok(Self {
            targets: keys,
            spellings: DoiSpellings::default(),
        })
    }
    pub(crate) fn by_doi(input: &[String]) -> Result<Self, Failure> {
        let mut targets = vec![];
        let mut seen = HashSet::new();
        for raw in input {
            let doi = normalize_doi(raw).ok_or(Failure::InvalidRequest)?;
            if seen.insert(doi.clone()) {
                targets.push(doi);
            }
        }
        if targets.is_empty() {
            return Err(Failure::InvalidRequest);
        }
        Ok(Self {
            targets,
            spellings: DoiSpellings::new(input),
        })
    }
    pub(crate) fn identities(&self) -> impl Iterator<Item = Identifier> + '_ {
        self.targets.iter().cloned()
    }
    pub(crate) async fn fetch_progress(
        &self,
        client: &Coordinator,
        wait: Wait,
        mut emit: impl FnMut(&Page, &Group) -> crate::Result<()>,
    ) -> crate::Result<Vec<Group>> {
        let mut groups = vec![];
        for (group, target) in self.targets.iter().enumerate() {
            let (key, target_key, query) = match target {
                Identifier::EuropePmc(key) => {
                    (key, TargetKey::EuropePmc(key.clone()), key_query(key))
                }
                Identifier::Doi(doi) => {
                    let escaped = doi.replace('\\', "\\\\").replace('"', "\\\"");
                    (
                        doi,
                        TargetKey::Doi(doi.clone()),
                        format!("DOI:\"{escaped}\""),
                    )
                }
                _ => unreachable!(),
            };
            let mut progress = Group {
                provider: "europe_pmc".into(),
                problems: vec![],
                limited: false,
                relevance_paging_risk: false,
                filter: None,
                observed_at: 0,
                retrieved: 0,
                total: None,
                targets: vec![Target {
                    key: target_key,
                    status: LookupStatus::Failed,
                    location_matches: vec![],
                }],
            };
            let mut cursor = "*".to_owned();
            let mut cursors = HashSet::from([cursor.clone()]);
            let mut natives = HashSet::new();
            for index in 0.. {
                let result = client
                    .execute(
                        Request::EuropePmcExact {
                            query: query.clone(),
                            cursor,
                        },
                        wait.clone(),
                    )
                    .await;
                let observed_at = SystemTime::UNIX_EPOCH
                    .elapsed()
                    .unwrap_or_default()
                    .as_millis() as u64;
                progress.observed_at = observed_at;
                let json = match result.map_err(Problem::Transport).and_then(core_response) {
                    Ok(json) => json,
                    Err(problem) => {
                        if problem == Problem::Transport(Failure::Cancelled) {
                            progress.targets[0].status = LookupStatus::Cancelled
                        }
                        progress.problems.push(problem);
                        break;
                    }
                };
                let rows = json["resultList"]["result"].as_array().unwrap();
                let total = json["hitCount"].as_u64().unwrap();
                progress.retrieved += rows.len() as u64;
                if progress.total.is_some_and(|old| old != total) {
                    progress.total = None;
                    progress.problems.push(Problem::TotalChanged);
                    break;
                }
                progress.total = Some(total);
                if total == 0 && rows.is_empty() {
                    progress.targets[0].status = LookupStatus::Empty;
                    break;
                }
                if rows.is_empty() {
                    progress.problems.push(Problem::NoProgress);
                    break;
                }
                if progress.retrieved > total {
                    progress.problems.push(Problem::TotalExceeded);
                    break;
                }
                if matches!(target, Identifier::EuropePmc(_)) && total != 1 {
                    progress.problems.push(Problem::InvalidResponse);
                    break;
                }
                let mut page = Page {
                    group,
                    index,
                    total,
                    targets: vec![key.clone()],
                    observed_at,
                    rows: vec![],
                };
                for row in rows {
                    match exact_row(row, target, observed_at, total, &mut natives) {
                        Ok(row) => {
                            if let Some(problem) = row.problem
                                && problem != Problem::UnconfirmedDoi
                                && !progress.problems.contains(&problem)
                            {
                                progress.problems.push(problem);
                            }
                            page.rows.push(self.spellings.attach(row));
                        }
                        Err(problem) => progress.problems.push(problem),
                    }
                }
                if !page.rows.is_empty() {
                    progress.targets[0].status = if total == 1 && progress.problems.is_empty() {
                        LookupStatus::Matched
                    } else {
                        LookupStatus::Partial
                    };
                    emit(&page, &progress)?;
                }
                if progress.retrieved == total {
                    break;
                }
                let Some(next) =
                    text(&json, "nextCursorMark").filter(|s| cursors.insert(s.clone()))
                else {
                    progress.problems.push(Problem::NoProgress);
                    break;
                };
                cursor = next;
            }
            groups.push(progress);
        }
        Ok(groups)
    }
}

fn key_query(key: &str) -> String {
    let (source, id) = key.split_once(':').unwrap();
    format!("(SRC:{source} AND EXT_ID:{id})")
}

fn exact_row(
    row: &Value,
    target: &Identifier,
    observed_at: u64,
    total: u64,
    natives: &mut HashSet<String>,
) -> Result<Row, Problem> {
    let native = record_key(row).ok_or(Problem::InvalidResponse)?;
    let requested_doi = match target {
        Identifier::EuropePmc(key) if *key == native => None,
        Identifier::Doi(doi) => {
            let reported = record_doi(row).ok_or(Problem::MissingDoi)?;
            if reported != *doi {
                return Err(Problem::UnexpectedDoi);
            }
            Some(doi)
        }
        _ => return Err(Problem::InvalidResponse),
    };
    let mut evidence =
        map(row, &native, observed_at, requested_doi).ok_or(Problem::InvalidResponse)?;
    let mut problem = None;
    if let Some(doi) = requested_doi {
        if total == 1 && evidence.doi.as_ref() == Some(doi) {
            evidence.lookups.push(Lookup {
                target: LookupTarget::Direct(target.clone()),
                purpose: "exact".into(),
                status: LookupStatus::Matched,
            });
        } else {
            // A later page can still supply a competing publication. Keep the
            // native core and raw statements without linking to the DOI owner.
            evidence.doi = None;
            evidence.published_dois.retain(|d| d != doi);
            evidence.has_preprints.retain(|d| d != doi);
            problem = Some(if !natives.insert(native) {
                Problem::Duplicate
            } else if natives.len() > 1 || total == 1 {
                Problem::AmbiguousDoi
            } else {
                Problem::UnconfirmedDoi
            });
        }
    }
    Ok(Row {
        work_id: None,
        problem,
        doi: evidence.doi.clone(),
        evidence: Some(evidence),
    })
}

fn core_response(response: super::Response) -> Result<Value, Problem> {
    if response.status != 200 {
        return Err(Problem::Transport(Failure::Http(response.status)));
    }
    let json: Value =
        serde_json::from_slice(&response.body).map_err(|_| Problem::InvalidResponse)?;
    if ["error", "errors", "errorMessage"]
        .iter()
        .any(|k| !json[k].is_null())
        || !json["resultList"]["result"].is_array()
        || !json["hitCount"].is_u64()
    {
        return Err(Problem::InvalidResponse);
    }
    Ok(json)
}

fn text(row: &Value, key: &str) -> Option<String> {
    Some(row[key].as_str()?.trim())
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}
pub(crate) fn valid_key(key: &str) -> bool {
    match key.split_once(':') {
        Some(("MED", id)) => normalize_pmid(id).is_some(),
        Some(("PMC", id)) => normalize_pmcid(id) == Some(Identifier::Pmcid(id.into())),
        Some(("PPR", id)) => id
            .strip_prefix("PPR")
            .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())),
        Some(_) => true,
        None => false,
    }
}
fn inferred(item: &Value) -> bool {
    let note = text(item, "note").unwrap_or_default().to_ascii_lowercase();
    note.contains("match")
        || note.contains("similar")
        || note.contains("inferred")
        || note.contains("based on a title")
}

fn medical_key(key: &str) -> Option<Relation> {
    let (source, target) = key.split_once(':')?;
    let namespace = match source {
        "MED" => "pmid",
        "PMC" => "pmcid",
        _ => return None,
    };
    Some(Relation {
        asserted_by: None,
        kind: "PreprintOf".into(),
        namespace: namespace.into(),
        target: target.into(),
    })
}

// Statements can overlap, for example two comments naming the same DOI
// with a PMID and a PMCID respectively. Only a shared identifier connects them.
fn publication_group(
    groups: &mut Vec<Vec<Identifier>>,
    link: Option<&Relation>,
    doi: Option<&String>,
) {
    let mut group = vec![];
    if let Some(link) = link {
        group.push(if link.namespace == "pmid" {
            Identifier::Pmid(link.target.clone())
        } else {
            Identifier::Pmcid(link.target.clone())
        });
    }
    if let Some(doi) = doi {
        group.push(Identifier::Doi(doi.clone()));
    }
    if group.is_empty() {
        return;
    }
    groups.retain(|other| {
        if !other.iter().any(|key| group.contains(key)) {
            return true;
        }
        for key in other {
            if !group.contains(key) {
                group.push(key.clone());
            }
        }
        false
    });
    groups.push(group);
}

fn map(row: &Value, key: &str, observed_at: u64, queried_doi: Option<&String>) -> Option<Evidence> {
    let (src, id) = key.split_once(':')?;
    if row["source"] != src || row["id"] != id {
        return None;
    }
    let mut discovery = Discovery::default();
    if src != "PPR" {
        if !row["pmid"].is_null() {
            let Identifier::Pmid(v) = normalize_pmid(row["pmid"].as_str()?)? else {
                return None;
            };
            discovery.pmid = Some(v);
        }
        if !row["pmcid"].is_null() {
            let Identifier::Pmcid(v) = normalize_pmcid(row["pmcid"].as_str()?)? else {
                return None;
            };
            discovery.pmcid = Some(v);
        }
        let alias = match src {
            "MED" => Some(&mut discovery.pmid),
            "PMC" => Some(&mut discovery.pmcid),
            _ => None,
        };
        if let Some(alias) = alias
            && alias.get_or_insert_with(|| id.to_owned()) != id
        {
            return None;
        }
    }
    let source = Observation {
        provider: "europe_pmc".into(),
        record_id: key.into(),
        observed_at,
    };

    let mut doi = record_doi(row);
    if let (Some(raw), Some(doi)) = (row["doi"].as_str(), &doi) {
        discovery.observe_doi(raw, doi)
    }
    let journal_info = &row["journalInfo"];
    let journal = &journal_info["journal"];
    let source_name = text(journal, "title").or_else(|| text(row, "journalTitle"));
    let mut issns = vec![];
    for (raw, role) in [
        (&journal["issn"], IssnRole::Print),
        (&journal["essn"], IssnRole::Electronic),
        (&row["journalIssn"], IssnRole::Unspecified),
    ] {
        if let Some(issn) = raw.as_str().and_then(normalize_issn) {
            if role != IssnRole::Unspecified {
                discovery.issn_roles.push(SourceNumber {
                    value: issn.clone(),
                    role,
                });
            }
            if !issns.contains(&issn) {
                issns.push(issn)
            }
        }
    }
    let authors: Vec<_> = items(&row["authorList"]["author"])
        .map(|a| text(a, "fullName").or_else(|| text(a, "collectiveName")))
        .collect();
    if authors.iter().any(Option::is_none) {
        discovery.partial_authors = authors.clone()
    }
    let keywords = items(&row["keywordList"]["keyword"])
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    discovery.mesh = items(&row["meshHeadingList"]["meshHeading"])
        .filter_map(|v| {
            Some(MeshHeading {
                descriptor: mesh(v, "descriptor")?,
                qualifiers: items(&v["meshQualifierList"]["meshQualifier"])
                    .filter_map(|q| mesh(q, "qualifier"))
                    .collect(),
            })
        })
        .collect();
    let publication_types: Vec<_> = items(&row["pubTypeList"]["pubType"])
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    let ppr = src == "PPR";
    let preprint = ppr
        || publication_types
            .iter()
            .any(|v| v.eq_ignore_ascii_case("preprint"))
        || items(&row["commentCorrectionList"]["commentCorrection"]).any(|v| {
            !inferred(v)
                && v["type"]
                    .as_str()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case("Preprint of"))
        });
    let mut native = EuropePmcEntry {
        number: number(row),
        raw_doi: text(row, "doi"),
        publisher: text(&row["bookOrReportDetails"], "publisher"),
        publication_types,
        ..Default::default()
    };
    if ppr {
        native.related_pmid = text(row, "pmid");
        native.related_pmcid = text(row, "pmcid");
    }
    let mut groups = vec![];
    let mut published_dois = vec![];
    let mut relations = vec![];
    let mut has_preprints = vec![];
    for item in items(&row["commentCorrectionList"]["commentCorrection"]) {
        let Some(kind) = text(item, "type") else {
            continue;
        };
        let link = EuropePmcLink {
            key: record_key(item),
            doi: record_doi(item),
            kind,
            note: text(item, "note"),
        };
        if inferred(item) {
            native.comments.push(link);
            continue;
        }
        if preprint
            && link.kind.eq_ignore_ascii_case("Preprint of")
            && !link
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("PPR:"))
        {
            // A key in the same declaration as a disputed DOI cannot
            // independently establish a link, in either direction.
            if queried_doi.is_none() || link.doi.as_ref() != queried_doi {
                let key = link.key.as_deref().and_then(medical_key);
                publication_group(&mut groups, key.as_ref(), link.doi.as_ref());
                relations.extend(key);
            }
            published_dois.extend(link.doi.clone());
        }
        if link.kind.eq_ignore_ascii_case("Preprint in") {
            if let Some(value) = &link.key
                && (queried_doi.is_none() || link.doi.as_ref() != queried_doi)
            {
                if let Some(target) = medical_key(value) {
                    has_preprints.push(format!("{}:{}", target.namespace, target.target))
                } else {
                    has_preprints.push(format!("europe_pmc:{value}"))
                }
            }
            if let Some(value) = &link.doi {
                if doi.as_ref() == Some(value) {
                    doi = None
                }
                has_preprints.push(value.clone())
            }
        }
        native.comments.push(link);
    }
    // A PPR peer cannot by itself turn this MED/PMC record into a journal article.
    let formal = !preprint
        && (source_name.is_some()
            || !issns.is_empty()
            || !has_preprints.is_empty()
            || native
                .publication_types
                .iter()
                .any(|kind| kind.eq_ignore_ascii_case("journal article")));
    let mut dates = vec![];
    for v in items(&row["versionList"]["version"]) {
        let Some(peer) = record_key(v) else {
            discovery.gaps.push("versionList.version".into());
            continue;
        };
        let peer_doi = record_doi(v);
        let version = number(v);
        let peer_ppr = peer.starts_with("PPR:");
        let role = match (ppr, peer_ppr) {
            (true, true) => VersionRole::Revision,
            (false, true) if formal => VersionRole::Preprint,
            // MED and PMC also index preprints. A version-list entry only
            // supplements an explicit Preprint of declaration for that key.
            (true, false) if medical_key(&peer).is_some_and(|key| relations.contains(&key)) => {
                VersionRole::Published
            }
            _ => VersionRole::Related,
        };
        let event = date(
            v,
            "firstPublishDate",
            if peer_ppr {
                EventKind::Posted
            } else {
                EventKind::Published
            },
            version,
        );
        match role {
            VersionRole::Revision => {
                if let Some(n) = version
                    && native
                        .versions
                        .iter()
                        .any(|v| v.key == peer && v.number.is_some_and(|m| m != n))
                {
                    return None;
                }
                if peer == key
                    && let Some(n) = version
                    && *native.number.get_or_insert(n) != n
                {
                    return None;
                }
                dates.extend(event.clone());
            }
            VersionRole::Published => {
                if queried_doi.is_none() || peer_doi.as_ref() != queried_doi {
                    publication_group(&mut groups, medical_key(&peer).as_ref(), peer_doi.as_ref());
                }
                published_dois.extend(peer_doi.clone());
            }
            VersionRole::Preprint => {
                if queried_doi.is_none() || peer_doi.as_ref() != queried_doi {
                    has_preprints.push(format!("europe_pmc:{peer}"));
                }
                has_preprints.extend(peer_doi.clone());
            }
            VersionRole::Related => (),
        }
        native.versions.push(EuropePmcVersion {
            key: peer,
            number: version,
            date: event,
            doi: peer_doi,
            role,
        });
    }
    if doi
        .as_ref()
        .is_some_and(|d| published_dois.contains(d) || has_preprints.contains(d))
    {
        doi = None
    }
    // Contradictory values in the same namespace are still a conflict.
    if groups.len() > 1 && !inconsistent(&groups.concat()) {
        native.separate_targets = groups;
        published_dois.clear();
        relations.clear();
    }
    if preprint {
        dates.extend(date(
            row,
            "firstPublicationDate",
            EventKind::Posted,
            native.number,
        ));
    } else {
        dates.extend(date(
            row,
            "firstPublicationDate",
            EventKind::Published,
            None,
        ));
        dates.extend(date(
            row,
            "electronicPublicationDate",
            EventKind::PublishedOnline,
            None,
        ));
    }
    discovery.version = native.number.map(|n| format!("v{n}"));
    let source_name = if ppr {
        native.publisher.clone().or(source_name)
    } else {
        source_name
    };
    discovery.europe_pmc = Some(Box::new(native));
    let target = Some(Identifier::EuropePmc(key.into()));
    discovery.locations.push(Location {
        target: target.clone(),
        field: "source:id".into(),
        index: 0,
        kind: LinkKind::Landing,
        url: format!("https://europepmc.org/article/{src}/{id}"),
        version: discovery.version.clone(),
    });
    for (index, link) in items(&row["fullTextUrlList"]["fullTextUrl"]).enumerate() {
        if let Some(url) = link["url"].as_str().and_then(super::stable_url)
            && !discovery.locations.iter().any(|l| l.url == url.as_str())
        {
            discovery.locations.push(Location {
                target: target.clone(),
                field: "fullTextUrlList".into(),
                index,
                kind: match link["documentStyle"].as_str() {
                    Some("pdf") => LinkKind::Pdf,
                    Some("html") => LinkKind::Landing,
                    _ => LinkKind::Other,
                },
                url: url.into(),
                version: discovery.version.clone(),
            })
        }
    }
    let publication_type = if preprint {
        Some(PublicationType::Preprint)
    } else {
        formal.then_some(PublicationType::Journal)
    };
    let mut lookups = vec![lookup(key, LookupStatus::Matched)];
    if src == "MED"
        && !preprint
        && (!has_preprints.is_empty()
            || row["commentCorrectionList"]["commentCorrection"]
                .as_array()
                .is_some_and(Vec::is_empty))
    {
        lookups.push(Lookup {
            target: LookupTarget::Direct(Identifier::Pmid(id.into())),
            purpose: "reverse".into(),
            status: if has_preprints.is_empty() {
                LookupStatus::Empty
            } else {
                LookupStatus::Matched
            },
        });
    }
    Some(Evidence {
        source,
        discovery,
        title: text(row, "title"),
        doi,
        publication_type,
        source_id: None,
        source_name,
        authors,
        keywords,
        abstract_text: text(row, "abstractText"),
        issns,
        volume: text(journal_info, "volume"),
        issue: text(journal_info, "issue"),
        pages: text(row, "pageInfo"),
        article_number: None,
        citation_count: row["citedByCount"].as_u64(),
        dates,
        relations,
        published_dois,
        has_preprints,
        linked_preprints: vec![],
        lookups,
    })
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}
fn mesh(row: &Value, prefix: &str) -> Option<MeshTerm> {
    Some(MeshTerm {
        name: text(row, &format!("{prefix}Name"))?,
        ui: text(row, &format!("{prefix}UI")).or_else(|| text(row, &format!("{prefix}Ui"))),
        major: match row["majorTopic_YN"].as_str() {
            Some("Y") => Some(true),
            Some("N") => Some(false),
            _ => None,
        },
    })
}
fn record_doi(row: &Value) -> Option<String> {
    let Identifier::Doi(doi) = normalize_doi(row["doi"].as_str()?)? else {
        return None;
    };
    Some(doi)
}
fn record_key(row: &Value) -> Option<String> {
    let key = format!("{}:{}", row["source"].as_str()?, row["id"].as_str()?);
    let Identifier::EuropePmc(value) = normalize_europe_pmc(&key)? else {
        return None;
    };
    (value == key && valid_key(&key)).then_some(key)
}
fn date(
    row: &Value,
    label: &str,
    kind: EventKind,
    revision: Option<u32>,
) -> Option<PublicationEvent> {
    let raw = text(row, label)?;
    let parts: Vec<_> = raw.split('-').collect();
    let date = match parts.as_slice() {
        [y] if y.len() == 4 => EventDate::Year(y.parse().ok()?),
        [y, m] if y.len() == 4 && m.len() == 2 => {
            EventDate::Month(y.parse().ok()?, m.parse().ok()?)
        }
        [y, m, d] if super::valid_date(&raw) => {
            EventDate::Day(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)
        }
        _ => return None,
    };
    date.valid().then_some(PublicationEvent {
        kind,
        raw,
        label: label.into(),
        native: kind == EventKind::Posted,
        date,
        revision,
        first_version: revision == Some(1),
    })
}

fn number(row: &Value) -> Option<u32> {
    let value = &row["versionNumber"];
    match value {
        Value::String(s) => s.parse().ok(),
        _ => value.as_u64()?.try_into().ok(),
    }
    .filter(|n| *n > 0)
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn revision_sample(app: &std::path::Path, session: uuid::Uuid, later: bool) -> uuid::Uuid {
    let item = super::crossref::revisions::ppr(later);
    let query = crate::library::search::Query::EuropePmcExact {
        key: vec![format!("PPR:{}", item["id"].as_str().unwrap())],
    };
    let body = serde_json::json!({"hitCount":1,"resultList":{"result":[item]}});
    let summary =
        super::delayed_sample(app, session, query, body.to_string().as_bytes(), || {}).unwrap();
    assert_eq!(summary.confirmed, 1);
    summary.search_id
}
