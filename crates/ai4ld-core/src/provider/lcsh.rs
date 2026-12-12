//! Library of Congress Linked Data Service. https://id.loc.gov/views/pages/swagger-api-docs/
use super::{
    Coordinator, Wait,
    concept::{self, Lookup, Results, Target, Term, Vocabulary},
    pages::Problem,
};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

const SCHEME: &str = "http://id.loc.gov/authorities/subjects";
const COLLECTION: &str = "http://id.loc.gov/authorities/subjects/collection_LCSHAuthorizedHeadings";

#[derive(Debug, Clone)]
pub struct Request(pub(super) Url);

#[derive(Debug, Serialize, Deserialize)]
pub struct Details {
    pub attribution: String,
    #[serde(flatten)]
    pub subject: Option<Subject>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Subject {
    pub broader: Vec<String>,
    pub narrower: Vec<String>,
    pub related: Vec<String>,
    pub definitions: Vec<String>,
    pub scope_notes: Vec<String>,
}

fn resource(uri: &str) -> Option<&str> {
    uri.strip_prefix("http://id.loc.gov/authorities/subjects/")
        .or_else(|| uri.strip_prefix("https://id.loc.gov/authorities/subjects/"))
}

fn valid(id: &str) -> bool {
    id.strip_prefix("sh")
        .is_some_and(|n| matches!(n.len(), 8 | 10) && n.bytes().all(|d| d.is_ascii_digit()))
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn term(uri: &str, label: &str, subject: Option<Subject>) -> Result<Term, Problem> {
    let id = resource(uri)
        .filter(|s| valid(s))
        .ok_or(Problem::UnexpectedTerm)?;
    Ok(Term {
        id: id.to_owned(),
        uri: uri.to_owned(),
        label: label.to_owned(),
        vocabulary: Vocabulary::Subject,
        aliases: vec![],
        description: None,
        incomplete_fields: vec![],
        details: concept::Details::Lcsh(Box::new(Details {
            subject,
            attribution: "Library of Congress Subject Headings (LCSH), LC Linked Data Service"
                .into(),
        })),
    })
}

fn suggestion(row: &Value) -> Result<Term, Problem> {
    let mut item = term(
        text(&row["uri"]).ok_or(Problem::UnexpectedTerm)?,
        text(&row["aLabel"]).ok_or(Problem::InvalidResponse)?,
        None,
    )?;
    if row.get("token").is_some_and(|token| token != &item.id)
        || row["more"].get("collections").is_some_and(|v| {
            v.as_array()
                .is_none_or(|list| !list.iter().any(|entry| entry == COLLECTION))
        })
    {
        return Err(Problem::UnexpectedTerm);
    }
    let variants = [row["more"].get("variantLabels"), row.get("vLabel")]
        .into_iter()
        .flatten()
        .filter(|v| **v != "")
        .flat_map(|v| match v {
            Value::Array(labels) => labels.as_slice(),
            other => std::slice::from_ref(other),
        });
    item.aliases = collect(variants.map(text), "aliases", &mut item.incomplete_fields);
    Ok(item)
}

async fn prefix(
    client: &Coordinator,
    wait: Wait,
    label: &str,
    limit: u32,
    result: &mut Results,
) -> Result<(), Problem> {
    let mut url = Url::parse("https://id.loc.gov/authorities/subjects/suggest2/").unwrap();
    url.query_pairs_mut()
        .append_pair("q", label)
        .append_pair("searchtype", "leftanchored")
        .append_pair("count", &limit.to_string())
        .append_pair("memberOf", COLLECTION);
    let response = client
        .execute(super::Request::Lcsh(Request(url)), wait)
        .await
        .map_err(Problem::Transport)?;
    if response.status != 200 {
        return Err(Problem::InvalidResponse);
    }
    let body: Value =
        serde_json::from_slice(&response.body).map_err(|_| Problem::InvalidResponse)?;
    if body["q"] != label
        || body["memberOf"] != COLLECTION
        || body["directory"] != "/authorities/subjects/"
        || body["searchtype"] != "left-anchored"
        || body["start"] != 1
    {
        return Err(Problem::InvalidResponse);
    }
    let rows = body["hits"].as_array().ok_or(Problem::InvalidResponse)?;
    result.retrieved = rows.len() as u64;
    result.report.total = body["count"].as_u64();
    result.limited =
        rows.len() > limit as usize || result.report.total.is_some_and(|n| n > result.retrieved);
    match (result.report.total, body["pagesize"].as_u64()) {
        (Some(n), Some(size)) if size > 0 => {
            if result.retrieved < n.min(size) {
                result.report.problems.push(Problem::PossiblyTruncated);
            } else if result.retrieved > n.min(size) {
                result.report.problems.push(Problem::TotalExceeded);
            }
        }
        _ => result.report.problems.push(Problem::InvalidResponse),
    }
    for row in rows.iter().take(limit as usize) {
        match suggestion(row) {
            Ok(item) => {
                if !item.incomplete_fields.is_empty() {
                    result.report.problems.push(Problem::IncompleteTerm);
                }
                result.terms.push(item);
            }
            Err(problem) => result.report.problems.push(problem),
        }
    }
    Ok(())
}

pub(super) async fn fetch(lookup: &Lookup, client: &Coordinator, wait: Wait) -> Results {
    let mut result = Results::default();
    let parsed = match &lookup.target {
        Target::Prefix(label) => {
            prefix(client, wait, label, lookup.limit.unwrap_or(10), &mut result).await
        }
        Target::Id(id) => detail(client, wait, id, &mut result).await,
    };
    if let Err(problem) = parsed {
        result.report.problems.push(problem);
    }
    result
}

// https://www.loc.gov/marc/lccn_structure.html
pub(super) fn identifier(raw: &str) -> Option<String> {
    let id = resource(raw).unwrap_or(raw).to_ascii_lowercase();
    valid(&id).then_some(id)
}

const MADS: &str = "http://www.loc.gov/mads/rdf/v1#";
const SKOS: &str = "http://www.w3.org/2004/02/skos/core#";

// Missing optional predicates differ from broken links or malformed RDF literals.
fn values<'a>(
    node: &'a Value,
    namespace: &str,
    field: &str,
    key: &'static str,
) -> impl Iterator<Item = Option<&'a str>> {
    let entries = match node.get(format!("{namespace}{field}")) {
        Some(Value::Array(rows)) if !rows.is_empty() => rows.as_slice(),
        Some(_) => &[Value::Null],
        None => &[] as &[Value],
    };
    entries.iter().map(move |v| text(&v[key]))
}

fn collect<'a>(
    values: impl Iterator<Item = Option<&'a str>>,
    field: &str,
    incomplete: &mut Vec<String>,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut items = vec![];
    let mut broken = false;
    for value in values {
        match value {
            Some(s) if seen.insert(s) => items.push(s.to_owned()),
            Some(_) => (),
            None => broken = true,
        }
    }
    if broken {
        incomplete.push(field.into());
    }
    items
}

fn has_type(node: &Value, kind: &str) -> bool {
    node.get("@type").is_none_or(|v| {
        v.as_array()
            .is_some_and(|types| types.iter().any(|t| t == kind))
    })
}

fn variants<'a>(node: &'a Value, graph: &'a [Value]) -> Vec<Option<&'a str>> {
    let mut nodes = HashMap::new();
    for n in graph {
        if let Some(id) = n["@id"].as_str() {
            nodes.entry(id).and_modify(|v| *v = None).or_insert(Some(n));
        }
    }
    let mut aliases = vec![];
    for key in values(node, MADS, "hasVariant", "@id") {
        let Some(alias) = key
            .and_then(|id| nodes.get(id).copied().flatten())
            .filter(|n| has_type(n, "http://www.loc.gov/mads/rdf/v1#Variant"))
        else {
            aliases.push(None);
            continue;
        };
        let mut labels = values(alias, MADS, "variantLabel", "@value");
        aliases.push(labels.next().flatten());
        aliases.extend(labels);
    }
    aliases.extend(values(node, SKOS, "altLabel", "@value"));
    aliases
}

fn subject(graph: &[Value], id: &str) -> Result<Term, Problem> {
    let mut matches = graph
        .iter()
        .filter(|n| n["@id"].as_str().and_then(resource) == Some(id));
    let node = matches.next().ok_or(Problem::UnexpectedTerm)?;
    let uri = node["@id"].as_str().unwrap();
    if matches.next().is_some() || !has_type(node, "http://www.loc.gov/mads/rdf/v1#Authority") {
        return Err(Problem::UnexpectedTerm);
    }
    for (namespace, field, expected) in [
        (MADS, "isMemberOfMADSCollection", COLLECTION),
        (MADS, "isMemberOfMADSScheme", SCHEME),
        (SKOS, "inScheme", SCHEME),
    ] {
        if node.get(format!("{namespace}{field}")).is_some()
            && !values(node, namespace, field, "@id").any(|v| v == Some(expected))
        {
            return Err(Problem::UnexpectedTerm);
        }
    }
    if let Some(codes) = node.get("http://id.loc.gov/vocabulary/identifiers/lccn") {
        let codes = codes.as_array().ok_or(Problem::UnexpectedTerm)?;
        if codes.is_empty()
            || codes
                .iter()
                .any(|c| text(&c["@value"]).is_none_or(|code| code.replace(' ', "") != id))
        {
            return Err(Problem::UnexpectedTerm);
        }
    }
    let label = values(node, MADS, "authoritativeLabel", "@value")
        .next()
        .flatten()
        .ok_or(Problem::UnexpectedTerm)?;
    if values(node, MADS, "authoritativeLabel", "@value")
        .chain(values(node, SKOS, "prefLabel", "@value"))
        .any(|v| v != Some(label))
    {
        return Err(Problem::UnexpectedTerm);
    }
    let mut incomplete = vec![];
    let mut data = Subject::default();
    for (fields, key, into) in [
        (&["hasBroaderAuthority"][..], "broader", &mut data.broader),
        (
            &["hasNarrowerAuthority"][..],
            "narrower",
            &mut data.narrower,
        ),
        (
            &["hasRelatedAuthority", "hasReciprocalAuthority"][..],
            "related",
            &mut data.related,
        ),
    ] {
        let links = fields
            .iter()
            .flat_map(|field| values(node, MADS, field, "@id"))
            .chain(values(node, SKOS, key, "@id"));
        *into = collect(
            links.map(|v| v.filter(|uri| resource(uri).is_some_and(valid))),
            key,
            &mut incomplete,
        );
    }
    data.definitions = collect(
        values(node, SKOS, "definition", "@value"),
        "definitions",
        &mut incomplete,
    );
    data.scope_notes = collect(
        values(node, SKOS, "scopeNote", "@value"),
        "scope_notes",
        &mut incomplete,
    );
    let mut item = term(uri, label, Some(data))?;
    item.aliases = collect(
        variants(node, graph).into_iter(),
        "aliases",
        &mut incomplete,
    );
    item.incomplete_fields = incomplete;
    Ok(item)
}

async fn detail(
    client: &Coordinator,
    wait: Wait,
    id: &str,
    result: &mut Results,
) -> Result<(), Problem> {
    let url = Url::parse(&format!(
        "https://id.loc.gov/authorities/subjects/{id}.jsonld"
    ))
    .unwrap();
    let response = client
        .execute(super::Request::Lcsh(Request(url)), wait)
        .await
        .map_err(Problem::Transport)?;
    // The Linked Data Service returns XHTML even for a missing .jsonld resource.
    if response.status == 404 {
        use scraper::{Html, Selector};
        let html = Html::parse_document(
            std::str::from_utf8(&response.body).map_err(|_| Problem::InvalidResponse)?,
        );
        let title = Selector::parse("head title").unwrap();
        let meta = Selector::parse("head meta[name='dc.identifier']").unwrap();
        let mut keys = html.select(&meta);
        if html
            .select(&title)
            .any(|e| e.inner_html().starts_with("404 - LC Linked Data Service"))
            && keys
                .next()
                .and_then(|e| e.attr("content"))
                .and_then(resource)
                == Some(id)
            && keys.next().is_none()
        {
            result.report.total = Some(0);
            return Ok(());
        }
        return Err(Problem::InvalidResponse);
    }
    let graph: Vec<Value> =
        serde_json::from_slice(&response.body).map_err(|_| Problem::InvalidResponse)?;
    result.retrieved = 1;
    let item = subject(&graph, id)?;
    result.report.total = Some(1);
    if !item.incomplete_fields.is_empty() {
        result.report.problems.push(Problem::IncompleteTerm);
    }
    result.terms.push(item);
    Ok(())
}
