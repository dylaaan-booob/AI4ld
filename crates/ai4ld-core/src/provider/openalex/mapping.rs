use crate::library::*;
use serde_json::Value;

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn array(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn abstract_text(value: &Value) -> Option<String> {
    let mut words = Vec::new();
    for (word, positions) in value.as_object()? {
        for pos in positions.as_array()? {
            words.push((pos.as_u64()?, word.as_str()));
        }
    }
    words.sort_unstable_by_key(|w| w.0);
    if words.is_empty()
        || words
            .iter()
            .enumerate()
            .any(|(i, (pos, word))| *pos != i as u64 || word.trim().is_empty())
    {
        return None;
    }
    Some(
        words
            .into_iter()
            .map(|(_, word)| word)
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn date(item: &Value) -> Option<PublicationEvent> {
    let raw = item["publication_date"].as_str()?;
    let mut parts = raw.split('-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !EventDate::Day(year, month, day).valid() {
        return None;
    }
    let date = match item["publication_date_precision"].as_str()? {
        "day" => EventDate::Day(year, month, day),
        "month" => EventDate::Month(year, month),
        "year" => EventDate::Year(year),
        _ => return None,
    };
    Some(PublicationEvent {
        kind: EventKind::SourceDate,
        date,
        label: "publication_date".into(),
        raw: raw.into(),
        native: false,
        revision: None,
        first_version: false,
    })
}

pub(super) fn doi_claims(value: &Value) -> Vec<String> {
    let mut claims = vec![];
    for d in [
        value["doi"].as_str().and_then(super::doi),
        value["id"]
            .as_str()
            .and_then(|id| id.strip_prefix("doi:"))
            .and_then(super::doi),
        value["landing_page_url"].as_str().and_then(super::doi),
    ]
    .into_iter()
    .flatten()
    {
        if !claims.contains(&d) {
            claims.push(d)
        }
    }
    claims
}

pub(super) fn position(value: &Value) -> PublicationPosition {
    let mut claims = doi_claims(value);
    let doi = if claims.len() == 1 {
        claims.pop()
    } else {
        None
    };
    let source = &value["source"];
    let mut issns = vec![];
    for s in array(&source["issn"]) {
        if let Some(issn) = s.as_str().and_then(normalize_issn)
            && !issns.contains(&issn)
        {
            issns.push(issn)
        }
    }
    PublicationPosition {
        raw_type: text(&value["raw_type"]),
        invalid_doi: !value["doi"].is_null()
            && value["doi"].as_str().and_then(super::doi).is_none(),
        preprint_repository: source["is_preprint_repository"] == true,
        refresh_pdf: value["pdf_url"].as_str().is_some_and(|raw| {
            crate::provider::stable_url(raw).is_none() && crate::access::url::sensitive(raw)
        }),
        id: text(&value["id"]),
        doi,
        conflicting_dois: claims,
        version: text(&value["version"]),
        source_id: source["id"].as_str().and_then(crate::source_id),
        source_name: text(&source["display_name"]),
        source_type: text(&source["type"]),
        issns,
    }
}

fn issn_roles(location: &Value) -> Vec<SourceNumber> {
    let source = &location["source"];
    let mut roles = vec![];
    for raw in array(&source["issn"]).filter_map(Value::as_str) {
        SourceNumber::add(&mut roles, raw, IssnRole::Unspecified);
    }
    if let Some(raw) = source["issn_l"].as_str() {
        SourceNumber::add(&mut roles, raw, IssnRole::Linking);
    }
    roles
}

fn locations(item: &Value, positions: &[PublicationPosition], discovery: &mut Discovery) {
    for (index, (value, pos)) in array(&item["locations"]).zip(positions).enumerate() {
        if !pos.conflicting_dois.is_empty()
            || (!value["doi"].is_null() && value["doi"].as_str().and_then(super::doi).is_none())
        {
            discovery.gaps.push("location_doi".into());
        }
        for (field, kind) in [
            ("landing_page_url", LinkKind::Landing),
            ("pdf_url", LinkKind::Pdf),
        ] {
            if value[field].is_null() {
                continue;
            }
            let Some(url) = value[field].as_str().and_then(crate::provider::stable_url) else {
                discovery.gaps.push(field.into());
                continue;
            };
            let target = match url.host_str() {
                Some("doi.org" | "dx.doi.org") => super::doi(url.path().trim_start_matches('/')),
                _ if pos.version.as_deref() == Some("submittedVersion")
                    && pos.doi == item["doi"].as_str().and_then(super::doi)
                    && item["type"] != "preprint" =>
                {
                    None
                }
                _ => pos.doi.clone(),
            };
            discovery.locations.push(Location {
                target: target.map(Identifier::Doi),
                field: field.into(),
                index,
                kind,
                url: url.into(),
                version: pos.version.clone(),
            });
        }
    }
}

pub(crate) fn work(item: &Value, id: &str, observed_at: u64, selection: Option<usize>) -> Evidence {
    let mut discovery = Discovery {
        raw_type: text(&item["type"]),
        ..Default::default()
    };
    let top_doi = item["doi"].as_str().and_then(super::doi);
    let positions: Vec<_> = array(&item["locations"]).map(position).collect();
    let primary_value = &item["primary_location"];
    let primary = array(&item["locations"]).position(|l| {
        l == primary_value || (l["id"].is_string() && l["id"] == primary_value["id"])
    });
    let selected = selection.or(primary);
    let fallback = position(primary_value);
    let pos = selected.and_then(|i| positions.get(i)).unwrap_or(&fallback);
    let publication_type = match pos.source_type.as_deref() {
        _ if pos
            .doi
            .as_deref()
            .is_some_and(|s| s.starts_with("10.48550/arxiv."))
            || item["type"] == "preprint" =>
        {
            Some(PublicationType::Preprint)
        }
        Some("journal") => Some(PublicationType::Journal),
        Some("conference") => Some(PublicationType::Conference),
        _ => None,
    };
    // A different location may own the Work's preferred DOI. It cannot
    // identify a DOI-less proceedings entry or another selected version.
    let doi = if selected.is_none() && !primary_value.is_object() {
        top_doi.clone()
    } else {
        pos.doi.clone()
    };
    let owner = selected == primary && doi == top_doi;
    if let Some(key) = &doi {
        let location = selected
            .map(|i| &item["locations"][i])
            .unwrap_or(primary_value);
        for raw in [
            &item["doi"],
            &location["doi"],
            &location["id"],
            &location["landing_page_url"],
        ]
        .into_iter()
        .filter_map(Value::as_str)
        {
            discovery.observe_doi(raw, key);
        }
    }
    if !item["doi"].is_null() && top_doi.is_none() {
        discovery.gaps.push("doi".into())
    }
    if !owner {
        discovery.gaps.push("work_association".into());
    }
    let ids = &item["ids"];
    let raw = selected
        .map(|i| &item["locations"][i])
        .unwrap_or(primary_value);
    let venue = if publication_type == Some(PublicationType::Preprint) {
        preprint_platform(raw, pos)
    } else {
        pos.version.as_deref() != Some("submittedVersion")
            && match pos.source_type.as_deref() {
                Some("conference") => true,
                Some("journal" | "book series" | "other") => selected == primary,
                _ => false,
            }
    };
    // A shared location identifier does not resolve contradictory copies
    // of its source. Preserve both observations without attaching the Work's
    // imprint to either of them.
    let conflict = venue
        && selected == primary
        && matches!((&fallback.source_id,&pos.source_id), (Some(a),Some(b)) if a != b);
    if conflict {
        discovery.gaps.push("primary_location_source".into());
        for (location, position, index) in [(primary_value, &fallback, None), (raw, pos, selected)]
        {
            discovery.competing_locations.push(PublicationSource {
                kind: match position.source_type.as_deref() {
                    Some("journal") => SourceKind::Journal,
                    Some("conference") => SourceKind::Conference,
                    Some("repository") if publication_type == Some(PublicationType::Preprint) => {
                        SourceKind::PreprintPlatform
                    }
                    _ => SourceKind::Other,
                },
                name: position.source_name.clone(),
                source_id: position.source_id.clone(),
                issns: issn_roles(location),
                version: position.version.clone(),
                volume: None,
                issue: None,
                pages: None,
                article_number: None,
                location: Some(SourceLocation {
                    index,
                    primary: true,
                    id: position.id.clone(),
                    source_type: position.source_type.clone(),
                    landing_page_url: location["landing_page_url"]
                        .as_str()
                        .and_then(crate::provider::stable_url)
                        .map(Into::into),
                }),
            });
        }
    }
    let venue = venue && !conflict;
    let b = if owner && venue {
        &item["biblio"]
    } else {
        &Value::Null
    };
    discovery.version = pos.version.clone();
    if venue {
        discovery.issn_roles = issn_roles(raw);
    }
    locations(item, &positions, &mut discovery);
    let (source_id, source_name, issns) = if venue {
        (
            pos.source_id.clone(),
            pos.source_name.clone(),
            pos.issns.clone(),
        )
    } else {
        (None, None, vec![])
    };
    use super::vocabulary::related;
    use crate::provider::concept::Vocabulary;
    discovery.openalex = Some(WorkAssociation {
        keywords: array(&item["keywords"])
            .filter_map(|k| related(k, Vocabulary::Keyword))
            .collect(),
        topics: array(&item["topics"])
            .filter_map(|t| related(t, Vocabulary::Topic))
            .collect(),
        primary_topic: related(&item["primary_topic"], Vocabulary::Topic).map(Box::new),
        top_doi,
        pmid: match ids["pmid"].as_str().and_then(normalize_pmid) {
            Some(Identifier::Pmid(id)) => Some(id),
            _ => None,
        },
        pmcid: match ids["pmcid"].as_str().and_then(normalize_pmcid) {
            Some(Identifier::Pmcid(id)) => Some(id),
            _ => None,
        },
        primary,
        unindexed_primary: (primary.is_none() && primary_value.is_object()).then(|| {
            Box::new(SourceLocation {
                index: None,
                primary: true,
                id: fallback.id,
                source_type: fallback.source_type,
                landing_page_url: primary_value["landing_page_url"]
                    .as_str()
                    .and_then(crate::provider::stable_url)
                    .map(Into::into),
            })
        }),
        selected,
        partial_pdf: item
            .get("best_oa_location")
            .is_none_or(|v| !v.is_null() && !v.is_object())
            || !item["locations"].is_array()
            || item
                .get("locations_count")
                .is_some_and(|n| n.as_u64() != Some(positions.len() as u64))
            || std::iter::once(&item["best_oa_location"])
                .chain(array(&item["locations"]))
                .any(|v| {
                    !v.is_null()
                        && (!v.is_object() || !v["pdf_url"].is_null() && !v["pdf_url"].is_string())
                }),
        best_oa_location: item["best_oa_location"].as_object().map(|_| {
            let best = &item["best_oa_location"];
            let stable = |field: &str| {
                best[field]
                    .as_str()
                    .and_then(crate::provider::stable_url)
                    .map(Into::into)
            };
            Box::new(BestLocation {
                position: position(best),
                landing_page_url: stable("landing_page_url"),
                pdf_url: stable("pdf_url"),
            })
        }),
        positions,
        locations_count: item["locations_count"].as_u64(),
    });
    let authors: Vec<_> = array(&item["authorships"])
        .map(|v| text(&v["author"]["display_name"]).or_else(|| text(&v["raw_author_name"])))
        .collect();
    if !item["authorships"].is_array()
        || item["is_authors_truncated"] == true
        || item["authors_count"]
            .as_u64()
            .is_some_and(|n| n != authors.len() as u64)
        || authors.iter().any(Option::is_none)
    {
        discovery.gaps.push("authorships".into());
        discovery.partial_authors = authors.clone();
    }
    if !primary_value.is_object() || primary.is_none() {
        discovery.gaps.push("primary_location".into());
    }
    if !item["locations"].is_array()
        || array(&item["locations"]).any(|l| !l.is_object())
        || item["locations_count"].as_u64() != item["locations"].as_array().map(|l| l.len() as u64)
    {
        discovery.gaps.push("locations".into());
    }
    if text(&item["title"]).is_none() {
        discovery.gaps.push("title".into())
    }
    let abstract_text = abstract_text(&item["abstract_inverted_index"]);
    if abstract_text.is_none() && !item["abstract_inverted_index"].is_null() {
        discovery.gaps.push("abstract_inverted_index".into())
    }
    let date = owner.then(|| date(item)).flatten();
    if owner && date.is_none() && !item["publication_date"].is_null() {
        discovery.gaps.push("publication_date_precision".into())
    }
    let complete = discovery.gaps.is_empty() && owner;
    let pages = text(&b["first_page"]).map(|first| match text(&b["last_page"]) {
        Some(last) if first != last => format!("{first}-{last}"),
        _ => first,
    });
    let mut record = Evidence {
        linked_preprints: vec![],
        source: Observation {
            provider: "openalex".into(),
            record_id: id.into(),
            observed_at,
        },
        title: text(&item["title"]),
        doi,
        publication_type,
        authors,
        abstract_text,
        source_name,
        source_id,
        issns,
        keywords: array(&item["keywords"])
            .filter_map(|k| text(&k["display_name"]))
            .collect(),
        volume: text(&b["volume"]),
        issue: text(&b["issue"]),
        pages,
        article_number: None,
        discovery,
        dates: date.into_iter().collect(),
        relations: vec![],
        published_dois: vec![],
        has_preprints: vec![],
        citation_count: item["cited_by_count"].as_u64(),
        lookups: complete
            .then(|| Lookup {
                target: LookupTarget::OpenAlex(id.into()),
                purpose: "exact".into(),
                status: LookupStatus::Matched,
            })
            .into_iter()
            .collect(),
    };
    if owner && !conflict {
        link_preprints(item, &mut record);
    }
    record
}

fn preprint_platform(raw: &Value, pos: &PublicationPosition) -> bool {
    known_preprint_platform(pos)
        || (pos.source_type.as_deref() == Some("repository")
            && raw["source"]["is_preprint_repository"] == true)
}

pub(crate) fn known_preprint_platform(pos: &PublicationPosition) -> bool {
    pos.source_type.as_deref() == Some("repository")
        && (matches!(
            pos.source_id.as_deref(),
            Some("S4306400194" | "S6309402219")
        ) || matches!(
            pos.source_name.as_deref(),
            Some("bioRxiv" | "medRxiv" | "Preprints.org" | "arXiv")
        ))
}

fn is_preprint(raw: &Value, pos: &PublicationPosition, doi: &str) -> bool {
    if pos.version.as_deref() != Some("submittedVersion") {
        return false;
    }
    let kind = raw["raw_type"].as_str();
    if matches!(
        kind,
        Some("dataset" | "book" | "journal-article" | "proceedings-article")
    ) {
        return false;
    }
    // A general repository flag describes the host, not the relationship.
    doi.starts_with("10.48550/arxiv.") || kind == Some("preprint") || known_preprint_platform(pos)
}

// Work-level authors, dates and title describe the published record. Only
// carry evidence from the identified submission's own position into its record.
fn link_preprints(item: &Value, article: &mut Evidence) {
    let Some(formal) = article.doi.as_ref() else {
        return;
    };
    let Some(work) = article.discovery.openalex.as_ref() else {
        return;
    };
    let Some(primary) = work.primary else {
        return;
    };
    if !matches!(
        item["type"].as_str(),
        Some("article" | "review" | "proceedings-article")
    ) || !matches!(
        article.publication_type,
        Some(PublicationType::Journal | PublicationType::Conference)
    ) || article.discovery.version.as_deref() != Some("publishedVersion")
        || [&item["primary_location"], &item["locations"][primary]]
            .iter()
            .any(|p| {
                matches!(
                    p["raw_type"].as_str(),
                    Some("dataset" | "preprint" | "posted-content" | "book")
                )
            })
    {
        return;
    }
    for (index, pos) in work.positions.iter().enumerate() {
        let Some(doi) = pos.doi.as_ref() else {
            continue;
        };
        let raw = &item["locations"][index];
        if doi == formal
            || !is_preprint(raw, pos, doi)
            || work.positions.iter().enumerate().any(|(i, p)| {
                p.doi.as_ref() == Some(doi)
                    && matches!(
                        item["locations"][i]["raw_type"].as_str(),
                        Some("dataset" | "journal-article" | "proceedings-article" | "book")
                    )
            })
        {
            continue;
        }
        let platform = preprint_platform(raw, pos).then_some(pos);
        let mut discovery = Discovery {
            version: pos.version.clone(),
            issn_roles: platform.map(|_| issn_roles(raw)).unwrap_or_default(),
            raw_type: text(&raw["raw_type"]),
            locations: article
                .discovery
                .locations
                .iter()
                .filter(|l| l.index == index)
                .cloned()
                .collect(),
            openalex: Some(WorkAssociation {
                selected: Some(index),
                pmid: None,
                pmcid: None,
                ..work.clone()
            }),
            ..Default::default()
        };
        for value in [&raw["doi"], &raw["id"], &raw["landing_page_url"]]
            .into_iter()
            .filter_map(Value::as_str)
        {
            discovery.observe_doi(value, doi);
        }
        if !article.has_preprints.contains(doi) {
            article.has_preprints.push(doi.clone());
        }
        article.linked_preprints.push(Evidence {
            source: article.source.clone(),
            doi: Some(doi.clone()),
            title: None,
            publication_type: Some(PublicationType::Preprint),
            source_id: platform.and_then(|p| p.source_id.clone()),
            source_name: platform.and_then(|p| p.source_name.clone()),
            issns: platform.map(|p| p.issns.clone()).unwrap_or_default(),
            published_dois: vec![formal.clone()],
            discovery,
            authors: vec![],
            abstract_text: None,
            keywords: vec![],
            volume: None,
            issue: None,
            pages: None,
            article_number: None,
            citation_count: None,
            dates: vec![],
            relations: vec![],
            lookups: vec![],
            has_preprints: vec![],
            linked_preprints: vec![],
        });
    }
}
