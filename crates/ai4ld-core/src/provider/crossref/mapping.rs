use crate::library::*;
use quick_xml::{Reader, escape::resolve_html5_entity, events::Event};
use serde_json::Value;

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn array(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn author(value: &Value) -> Option<String> {
    let name = ["given", "family", "suffix"]
        .into_iter()
        .filter_map(|k| text(&value[k]))
        .collect::<Vec<_>>()
        .join(" ");
    if name.is_empty() {
        text(&value["name"]).map(str::to_owned)
    } else {
        Some(name)
    }
}

fn block(tag: &str) -> bool {
    matches!(tag, "abstract" | "title" | "sec" | "p" | "br" | "list-item")
}

fn abstract_text(input: &str) -> Option<String> {
    let mut reader = Reader::from_str(input);
    let mut output = String::new();
    let mut depth = 0;
    reader.config_mut().expand_empty_elements = true;
    loop {
        match reader.read_event().ok()? {
            Event::Eof if depth == 0 => break,
            Event::Eof => return None,
            Event::Text(t) => output.push_str(&t),
            Event::CData(t) => output.push_str(&t),
            Event::GeneralRef(r) => {
                if let Some(c) = r.resolve_char_ref().ok()? {
                    output.push(c)
                } else {
                    output.push_str(resolve_html5_entity(&r)?)
                }
            }
            Event::Start(tag) => {
                depth += 1;
                if block(tag.local_name().as_ref()) {
                    output.push('\n');
                }
            }
            Event::End(tag) => {
                depth -= 1;
                if block(tag.local_name().as_ref()) {
                    output.push('\n');
                }
            }
            _ => (),
        }
    }
    let normalized = output
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    (!normalized.is_empty()).then_some(normalized)
}

pub(super) fn work(item: &Value, source: Observation) -> Evidence {
    let mut issns = vec![];
    for value in array(&item["ISSN"]).chain(array(&item["issn-type"]).map(|v| &v["value"])) {
        if let Some(id) = text(value).and_then(normalize_issn)
            && !issns.contains(&id)
        {
            issns.push(id);
        }
    }
    let doi = source.record_id.clone();
    let publication_type = match text(&item["type"]) {
        Some("journal-article") => Some(PublicationType::Journal),
        Some("proceedings-article") => Some(PublicationType::Conference),
        Some("posted-content") if text(&item["subtype"]) == Some("preprint") => {
            Some(PublicationType::Preprint)
        }
        _ => None,
    };
    let relations = relations(item);
    let claims = |name: &str| {
        relations
            .iter()
            .filter(|r| {
                publication_type.is_some()
                    && r.kind == name
                    && r.namespace == "doi"
                    && r.target != doi
            })
            .map(|r| r.target.clone())
            .collect()
    };
    let authors: Vec<_> = array(&item["author"]).map(author).collect();
    let abstract_text = text(&item["abstract"]).and_then(abstract_text);
    let mut discovery = discovery(item, &doi);
    for number in array(&item["issn-type"]) {
        let role = match text(&number["type"]) {
            Some("print") => IssnRole::Print,
            Some("electronic") => IssnRole::Electronic,
            _ => continue,
        };
        if let Some(raw) = text(&number["value"]) {
            SourceNumber::add(&mut discovery.issn_roles, raw, role);
        }
    }
    if let Some(raw) = text(&item["DOI"]) {
        discovery.observe_doi(raw, &doi);
    }
    if authors.iter().any(Option::is_none) || item.get("author").is_some_and(|a| !a.is_array()) {
        discovery.gaps.push("author".into());
        discovery.partial_authors = authors.clone();
    }
    if abstract_text.is_none() && item.get("abstract").is_some() {
        discovery.gaps.push("abstract".into());
    }
    Evidence {
        linked_preprints: vec![],
        discovery,
        source_id: None,
        keywords: vec![],
        published_dois: claims("is-preprint-of"),
        has_preprints: claims("has-preprint"),
        relations,
        dates: dates(item),
        source,
        lookups: vec![Lookup {
            target: LookupTarget::Direct(Identifier::Doi(doi.clone())),
            purpose: "exact".into(),
            status: LookupStatus::Matched,
        }],
        doi: Some(doi),
        title: array(&item["title"]).find_map(text).map(str::to_owned),
        authors,
        publication_type,
        abstract_text,
        source_name: array(&item["container-title"])
            .find_map(text)
            .map(str::to_owned),
        issns,
        volume: text(&item["volume"]).map(str::to_owned),
        issue: text(&item["issue"]).map(str::to_owned),
        pages: text(&item["page"]).map(str::to_owned),
        article_number: text(&item["article-number"]).map(str::to_owned),
        citation_count: item["is-referenced-by-count"].as_u64(),
    }
}

fn relations(item: &Value) -> Vec<Relation> {
    let mut relations = vec![];
    if let Some(kinds) = item["relation"].as_object() {
        for (name, entries) in kinds {
            for edge in array(entries) {
                if let (Some(namespace), Some(id)) = (text(&edge["id-type"]), text(&edge["id"])) {
                    let target = if namespace == "doi" {
                        let Some(key) = super::doi(id) else { continue };
                        key
                    } else {
                        id.to_owned()
                    };
                    relations.push(Relation {
                        asserted_by: text(&edge["asserted-by"]).map(str::to_owned),
                        kind: name.clone(),
                        namespace: namespace.to_owned(),
                        target,
                    });
                }
            }
        }
    }
    for entry in array(&item["reference"]) {
        if let Some(target) = text(&entry["DOI"]).and_then(super::doi) {
            relations.push(Relation {
                asserted_by: None,
                kind: "reference".into(),
                namespace: "doi".into(),
                target,
            });
        }
    }
    relations
}

fn event_date(raw: &Value) -> Option<EventDate> {
    let parts = raw.as_array()?;
    let year = u16::try_from(parts.first()?.as_u64()?).ok()?;
    let date = match parts.as_slice() {
        [_] => EventDate::Year(year),
        [_, month] => EventDate::Month(year, u8::try_from(month.as_u64()?).ok()?),
        [_, month, day] => EventDate::Day(
            year,
            u8::try_from(month.as_u64()?).ok()?,
            u8::try_from(day.as_u64()?).ok()?,
        ),
        _ => return None,
    };
    date.valid().then_some(date)
}

fn dates(item: &Value) -> Vec<PublicationEvent> {
    use EventKind::*;
    let mut dates = vec![];
    let revision = text(&item["version"])
        .and_then(|s| s.strip_prefix('v').unwrap_or(s).parse::<u32>().ok())
        .or_else(|| item["version"].as_u64()?.try_into().ok())
        .filter(|n| *n > 0);
    for (label, kind) in [
        ("published", Published),
        ("published-print", Published),
        ("published-online", PublishedOnline),
        ("issued", Published),
        ("accepted", Accepted),
        ("received", Received),
        ("posted", Posted),
        ("revised", Revised),
        ("event.start", Conference),
        ("event.end", Conference),
    ] {
        let field = if let Some(name) = label.strip_prefix("event.") {
            &item["event"][name]
        } else {
            &item[label]
        };
        // Posted content may describe a later revision. Only the explicit
        // posting event with version evidence can attest first publication.
        let kind =
            if item["type"] == "posted-content" && matches!(kind, Published | PublishedOnline) {
                SourceDate
            } else {
                kind
            };
        for parts in array(&field["date-parts"]) {
            if let Some(date) = event_date(parts) {
                dates.push(PublicationEvent {
                    kind,
                    date,
                    raw: parts.to_string(),
                    label: label.into(),
                    native: true,
                    revision: if matches!(kind, Posted | Revised) {
                        revision
                    } else {
                        None
                    },
                    first_version: kind == Posted && revision == Some(1),
                });
            }
        }
    }
    dates
}

fn discovery(item: &Value, doi: &str) -> Discovery {
    let mut facts = pdf_observation(item, doi, &mut vec![]);
    facts.references = array(&item["reference"])
        .map(|reference| Reference {
            pmid: None,
            doi: text(&reference["DOI"]).and_then(super::doi),
            text: text(&reference["unstructured"]).map(str::to_owned),
        })
        .collect();
    facts
}

pub(super) fn pdf_observation(item: &Value, doi: &str, temporary: &mut Vec<Location>) -> Discovery {
    let mut result = Discovery {
        raw_type: text(&item["type"]).map(str::to_owned),
        subtype: text(&item["subtype"]).map(str::to_owned),
        version: text(&item["version"])
            .map(str::to_owned)
            .or_else(|| item["version"].as_u64().map(|v| v.to_string())),
        ..Default::default()
    };
    result.alternative_ids = array(&item["alternative-id"])
        .enumerate()
        .filter_map(|(index, value)| Some((index, PdfPlatform::pii(text(value)?)?)))
        .collect();
    if item.get("alternative-id").is_some_and(|v| !v.is_array()) {
        result.gaps.push("alternative-id".into());
    }
    if item.get("link").is_some_and(|v| !v.is_array()) {
        result.gaps.push("link".into());
    }
    let mut save = |field: &str, index, kind, url: &Value, version: Option<&str>| {
        if let Some(url) = text(url).and_then(crate::provider::stable_url) {
            let target = match url.host_str() {
                Some("doi.org" | "dx.doi.org") => {
                    super::doi(url.path().trim_start_matches('/')).map(Identifier::Doi)
                }
                _ => Some(Identifier::Doi(doi.into())),
            };
            result.locations.push(Location {
                field: field.into(),
                index,
                kind,
                url: url.into(),
                version: version.map(str::to_owned),
                target,
            });
        } else {
            if !result.gaps.iter().any(|v| v == field) {
                result.gaps.push(field.into());
            }
            if kind == LinkKind::Pdf
                && let Some(url) = text(url)
                && crate::library::pdf::eligible(&Identifier::Doi(doi.into()), url, false)
                && matches!(
                    version,
                    None | Some(
                        "am" | "vor"
                            | "unspecified"
                            | "unknown"
                            | "publishedVersion"
                            | "acceptedVersion"
                    )
                )
            {
                if temporary.is_empty() {
                    result.gaps.push("refresh_crossref".into());
                }
                temporary.push(Location {
                    target: Some(Identifier::Doi(doi.into())),
                    field: field.into(),
                    index,
                    kind,
                    url: url.into(),
                    version: version.map(str::to_string),
                });
            }
        }
    };
    for (index, entry) in array(&item["link"]).enumerate() {
        // A dedicated text-mining or similarity-checking endpoint is not
        // a reader link, even if its negotiated representation is a PDF.
        let general = entry
            .get("intended-application")
            .is_none_or(|v| text(v).is_some_and(|v| v.eq_ignore_ascii_case("unspecified")));
        let kind = match text(&entry["content-type"])
            .and_then(|s| s.split(';').next())
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("application/pdf") if general => LinkKind::Pdf,
            Some("text/html") if general => LinkKind::Landing,
            _ => LinkKind::Other,
        };
        save(
            "link",
            index,
            kind,
            &entry["URL"],
            text(&entry["content-version"]),
        );
    }
    if let Some(resource) = item.get("resource") {
        save(
            "resource.primary.URL",
            0,
            LinkKind::Landing,
            &resource["primary"]["URL"],
            None,
        );
    }
    if let Some(url) = item.get("URL") {
        save("URL", 0, LinkKind::Landing, url, None);
    }
    result
}
