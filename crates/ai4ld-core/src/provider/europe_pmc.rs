//! Europe PMC REST /search, resultType=core.
use super::{
    Coordinator, Failure, Request, Wait,
    pages::{Group, Page, Problem, Row, Target, TargetKey},
};
use crate::library::*;
use serde_json::Value;
use std::{collections::HashSet, time::SystemTime};

pub(crate) struct Exact(Vec<String>);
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
                keys.push(key)
            }
        }
        if keys.is_empty() {
            return Err(Failure::InvalidRequest);
        }
        Ok(Self(keys))
    }
    pub(crate) fn identities(&self) -> impl Iterator<Item = Identifier> + '_ {
        self.0.iter().cloned().map(Identifier::EuropePmc)
    }
    pub(crate) async fn fetch_progress(
        &self,
        client: &Coordinator,
        wait: Wait,
        mut emit: impl FnMut(&Page, &Group) -> crate::Result<()>,
    ) -> crate::Result<Vec<Group>> {
        let mut groups = vec![];
        for (group, key) in self.0.iter().enumerate() {
            let result = client
                .execute(Request::EuropePmcExact(key.clone()), wait.clone())
                .await;
            let observed_at = SystemTime::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_millis() as u64;
            let mut retrieved = 0;
            let mut total = None;
            let result = result.map_err(Problem::Transport).and_then(|r| {
                if r.status != 200 {
                    return Err(Problem::Transport(Failure::Http(r.status)));
                }
                let json: Value =
                    serde_json::from_slice(&r.body).map_err(|_| Problem::InvalidResponse)?;
                if ["error", "errors", "errorMessage"]
                    .iter()
                    .any(|k| !json[k].is_null())
                {
                    return Err(Problem::InvalidResponse);
                }
                let rows = json["resultList"]["result"]
                    .as_array()
                    .ok_or(Problem::InvalidResponse)?;
                retrieved = rows.len() as u64;
                total = json["hitCount"].as_u64();
                match (total, rows.as_slice()) {
                    (Some(0), []) => Ok(None),
                    (Some(1), [row]) => map(row, key, observed_at)
                        .map(Some)
                        .ok_or(Problem::InvalidResponse),
                    _ => Err(Problem::InvalidResponse),
                }
            });
            let status = match result {
                Ok(None) => LookupStatus::Empty,
                Ok(Some(_)) => LookupStatus::Matched,
                Err(Problem::Transport(Failure::Cancelled)) => LookupStatus::Cancelled,
                Err(_) => LookupStatus::Failed,
            };
            let progress = Group {
                provider: "europe_pmc".into(),
                problems: result.as_ref().err().copied().into_iter().collect(),
                limited: false,
                relevance_paging_risk: false,
                filter: None,
                observed_at,
                retrieved,
                total,
                targets: vec![Target {
                    key: TargetKey::EuropePmc(key.clone()),
                    status,
                    location_matches: vec![],
                }],
            };
            if let Ok(Some(evidence)) = result {
                emit(
                    &Page {
                        group,
                        index: 0,
                        total: total.unwrap_or_default(),
                        targets: vec![key.clone()],
                        observed_at,
                        rows: vec![Row {
                            work_id: None,
                            problem: progress.problems.first().copied(),
                            doi: evidence.doi.clone(),
                            evidence: Some(evidence),
                        }],
                    },
                    &progress,
                )?;
            }
            groups.push(progress);
        }
        Ok(groups)
    }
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
        kind: "PreprintOf".into(),
        namespace: namespace.into(),
        target: target.into(),
    })
}

fn map(row: &Value, key: &str, observed_at: u64) -> Option<Evidence> {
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
    for raw in [&journal["issn"], &journal["essn"], &row["journalIssn"]] {
        if let Some(issn) = raw.as_str().and_then(normalize_issn)
            && !issns.contains(&issn)
        {
            issns.push(issn)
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
            relations.extend(link.key.as_deref().and_then(medical_key));
            published_dois.extend(link.doi.clone());
        }
        if link.kind.eq_ignore_ascii_case("Preprint in") {
            if let Some(value) = &link.key {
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
    let mut dates = vec![];
    for v in items(&row["versionList"]["version"]) {
        let Some(peer) = record_key(v) else {
            discovery.gaps.push("versionList.version".into());
            continue;
        };
        let peer_doi = record_doi(v);
        let version = number(v);
        let peer_ppr = peer.starts_with("PPR:");
        let role = match (ppr, preprint, peer_ppr) {
            (true, _, true) => VersionRole::Revision,
            (_, false, true) => VersionRole::Preprint,
            (true, _, false) => VersionRole::Published,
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
                relations.extend(medical_key(&peer));
                published_dois.extend(peer_doi.clone());
            }
            VersionRole::Preprint => {
                has_preprints.push(format!("europe_pmc:{peer}"));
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
        (source_name.is_some() || !issns.is_empty() || !has_preprints.is_empty())
            .then_some(PublicationType::Journal)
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
