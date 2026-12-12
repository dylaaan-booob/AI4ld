//! NLM MeSH RDF and Lookup. https://id.nlm.nih.gov/mesh/swagger/swagger.json
use super::{
    Coordinator, Wait,
    concept::{self, Lookup, Results, Target, Term, Vocabulary},
    pages::Problem,
};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct Request(pub(super) Url);

#[derive(Debug, Serialize, Deserialize)]
pub struct Details {
    pub attribution: String,
    #[serde(flatten)]
    pub descriptor: Option<Descriptor>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Descriptor {
    pub preferred_term: Option<String>,
    pub preferred_concept: Option<String>,
    pub scope_note: Option<String>,
    pub tree_numbers: Vec<String>,
    pub broader: Vec<String>,
    pub narrower: Vec<String>,
    pub terms: Vec<Link>,
    pub qualifiers: Vec<Link>,
    pub related: Vec<Link>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Link {
    pub uri: String,
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred: Option<bool>,
}

fn resource(uri: &str) -> Option<&str> {
    uri.strip_prefix("http://id.nlm.nih.gov/mesh/")
        .or_else(|| uri.strip_prefix("https://id.nlm.nih.gov/mesh/"))
}

fn valid_id(id: &str, kind: char) -> bool {
    id.strip_prefix(kind).is_some_and(|n| {
        (n.len() == 9 || n.len() == if kind == 'M' { 7 } else { 6 })
            && n.bytes().all(|x| x.is_ascii_digit())
    })
}

fn term(uri: &str, label: &str, descriptor: Option<Descriptor>) -> Result<Term, Problem> {
    let id = resource(uri)
        .filter(|s| valid_id(s, 'D'))
        .ok_or(Problem::UnexpectedTerm)?;
    if label.trim().is_empty() {
        return Err(Problem::InvalidResponse);
    }
    const ATTRIBUTION: &str = "U.S. National Library of Medicine (NLM) MeSH. 历史数据可能已过时。NLM 未对本应用作出认可。";
    Ok(Term {
        id: id.into(),
        uri: uri.into(),
        label: label.into(),
        vocabulary: Vocabulary::Descriptor,
        description: None,
        aliases: vec![],
        incomplete_fields: vec![],
        details: concept::Details::Mesh(Box::new(Details {
            descriptor,
            attribution: ATTRIBUTION.into(),
        })),
    })
}

async fn get(client: &Coordinator, wait: Wait, url: Url) -> Result<Value, Problem> {
    let response = client
        .execute(super::Request::Mesh(Request(url)), wait)
        .await
        .map_err(Problem::Transport)?;
    if response.status != 200 {
        return Err(Problem::InvalidResponse);
    }
    serde_json::from_slice(&response.body).map_err(|_| Problem::InvalidResponse)
}

async fn prefix(
    client: &Coordinator,
    wait: Wait,
    label: &str,
    limit: u32,
    result: &mut Results,
) -> Result<(), Problem> {
    let mut url = Url::parse("https://id.nlm.nih.gov/mesh/lookup/descriptor").unwrap();
    url.query_pairs_mut()
        .append_pair("label", label)
        .append_pair("match", "startswith")
        .append_pair("limit", &limit.to_string());
    let response = get(client, wait, url).await?;
    let rows = response.as_array().ok_or(Problem::InvalidResponse)?;
    result.retrieved = rows.len() as u64;
    result.limited = rows.len() >= limit as usize;
    for row in rows.iter().take(limit as usize) {
        match term(
            row["resource"].as_str().unwrap_or_default(),
            row["label"].as_str().unwrap_or_default(),
            None,
        ) {
            Ok(item) => result.terms.push(item),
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

pub(super) fn identifier(raw: &str) -> Option<String> {
    let id = resource(raw).unwrap_or(raw);
    valid_id(id, 'D').then(|| id.into())
}

fn literal(value: &Value) -> Option<&str> {
    value["@value"]
        .as_str()
        .or_else(|| value.as_str())
        .filter(|s| !s.trim().is_empty())
}

fn uris(value: &Value, kind: char, field: &str, missing: &mut Vec<String>) -> Vec<String> {
    let rows = match value {
        Value::Array(v) => v.as_slice(),
        Value::Null => return vec![],
        _ => std::slice::from_ref(value),
    };
    let valid = |id: &str| {
        if kind == '#' {
            // A MeSH tree number begins with a category such as C08.
            let mut parts = id.split('.');
            let first = parts.next().unwrap().as_bytes();
            first.len() == 3
                && first[0].is_ascii_uppercase()
                && first[1..].iter().all(u8::is_ascii_digit)
                && parts.all(|part| part.len() == 3 && part.bytes().all(|b| b.is_ascii_digit()))
        } else {
            valid_id(id, kind)
        }
    };
    let out: Vec<_> = rows
        .iter()
        .filter_map(Value::as_str)
        .filter(|uri| resource(uri).is_some_and(valid))
        .map(String::from)
        .collect();
    if out.len() != rows.len() {
        missing.push(field.into());
    }
    out
}

// Each linked label belongs to a typed resource. Keep any independently
// returned RDF references even when Lookup omits them or returns a bad label.
fn links(
    value: &Value,
    kind: char,
    field: &str,
    references: Vec<String>,
    missing: &mut Vec<String>,
) -> Vec<Link> {
    let rows = value.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut out: Vec<_> = rows
        .iter()
        .filter_map(|row| {
            let uri = row["resource"].as_str()?;
            if !valid_id(resource(uri)?, kind) {
                return None;
            }
            Some(Link {
                uri: uri.into(),
                label: Some(literal(&row["label"])?.into()),
                preferred: if kind == 'T' {
                    Some(row["preferred"].as_bool()?)
                } else {
                    None
                },
            })
        })
        .collect();
    let invalid = !value.is_array() || out.len() != rows.len();
    for uri in references {
        if !out.iter().any(|item| resource(&item.uri) == resource(&uri)) {
            out.push(Link {
                uri,
                label: None,
                preferred: None,
            });
        }
    }
    if (invalid || out.len() != rows.len()) && !missing.iter().any(|s| s == field) {
        missing.push(field.into());
    }
    out
}

fn rdf(id: &str) -> Url {
    Url::parse(&format!("https://id.nlm.nih.gov/mesh/{id}.json")).unwrap()
}

// Descriptor RDF describes each child-to-parent edge on the child.
fn narrower(id: &str) -> Url {
    let query = format!(
        "SELECT ?descriptor ?narrower WHERE {{ VALUES ?descriptor {{ <http://id.nlm.nih.gov/mesh/{id}> }} ?narrower <http://id.nlm.nih.gov/mesh/vocab#broaderDescriptor> ?descriptor }}"
    );
    let mut url = Url::parse("https://id.nlm.nih.gov/mesh/sparql").unwrap();
    url.query_pairs_mut()
        .append_pair("query", &query)
        .append_pair("format", "JSON");
    url
}

fn verify_rdf<'a>(row: &'a Value, id: &str) -> Result<&'a str, Problem> {
    let uri = row["@id"].as_str().ok_or(Problem::InvalidResponse)?;
    if resource(uri) != Some(id)
        || row.get("identifier").is_some_and(|v| v != id)
        || row.get("@type").is_some_and(|ty| {
            let class = ty
                .as_str()
                .and_then(resource)
                .and_then(|s| s.strip_prefix("vocab#"));
            if id.starts_with('D') {
                !matches!(
                    class,
                    Some(
                        "TopicalDescriptor"
                            | "GeographicalDescriptor"
                            | "PublicationType"
                            | "CheckTag"
                            | "Descriptor"
                    )
                )
            } else {
                class != Some("Concept")
            }
        })
    {
        return Err(Problem::UnexpectedTerm);
    }
    Ok(uri)
}

async fn scope(
    client: &Coordinator,
    wait: Wait,
    preferred: Option<&str>,
) -> Result<String, Problem> {
    let id = preferred
        .and_then(resource)
        .filter(|s| valid_id(s, 'M'))
        .ok_or(Problem::UnexpectedTerm)?;
    let associated = get(client, wait, rdf(id)).await?;
    verify_rdf(&associated, id)?;
    literal(&associated["scopeNote"])
        .map(String::from)
        .ok_or(Problem::IncompleteTerm)
}

async fn children(
    client: &Coordinator,
    wait: Wait,
    id: &str,
    output: &mut Vec<String>,
) -> Result<(), Problem> {
    let rows = get(client, wait, narrower(id)).await?;
    let variables = rows["head"]["vars"]
        .as_array()
        .ok_or(Problem::InvalidResponse)?;
    if !["descriptor", "narrower"]
        .iter()
        .all(|name| variables.iter().any(|v| v == name))
    {
        return Err(Problem::InvalidResponse);
    }
    let rows = rows["results"]["bindings"]
        .as_array()
        .ok_or(Problem::InvalidResponse)?;
    for row in rows {
        let parent = &row["descriptor"];
        let child = &row["narrower"];
        if parent["type"] == "uri"
            && child["type"] == "uri"
            && parent["value"].as_str().and_then(resource) == Some(id)
            && let Some(uri) = child["value"].as_str()
            && resource(uri).is_some_and(|v| v != id && valid_id(v, 'D'))
        {
            output.push(uri.into());
        }
    }
    if rows.len() != output.len() {
        return Err(Problem::UnexpectedTerm);
    }
    if rows.len() >= 1000 {
        return Err(Problem::PossiblyTruncated);
    }
    Ok(())
}

async fn detail(
    client: &Coordinator,
    wait: Wait,
    id: &str,
    result: &mut Results,
) -> Result<(), Problem> {
    let row = get(client, wait.clone(), rdf(id)).await?;
    result.retrieved = 1;
    let uri = verify_rdf(&row, id)?;
    let label = literal(&row["label"]).ok_or(Problem::InvalidResponse)?;
    let mut missing = vec![];
    let mut details = Descriptor {
        preferred_term: row["preferredTerm"]
            .as_str()
            .filter(|s| resource(s).is_some_and(|id| valid_id(id, 'T')))
            .map(String::from),
        preferred_concept: row["preferredConcept"]
            .as_str()
            .filter(|s| resource(s).is_some_and(|id| valid_id(id, 'M')))
            .map(String::from),
        tree_numbers: uris(&row["treeNumber"], '#', "tree_numbers", &mut missing),
        broader: uris(&row["broaderDescriptor"], 'D', "broader", &mut missing),
        narrower: uris(&row["narrowerDescriptor"], 'D', "narrower", &mut missing),
        ..Default::default()
    };
    let mut url = Url::parse("https://id.nlm.nih.gov/mesh/lookup/details").unwrap();
    url.query_pairs_mut().append_pair("descriptor", id);
    let problems = &mut result.report.problems;
    let extra = match get(client, wait.clone(), url).await.and_then(|extra| {
        if extra["descriptor"].as_str().and_then(resource) == Some(id) {
            Ok(extra)
        } else {
            Err(Problem::UnexpectedTerm)
        }
    }) {
        Ok(extra) => extra,
        Err(error) => {
            problems.push(error);
            Value::Null
        }
    };
    let allowable = uris(&row["allowableQualifier"], 'Q', "qualifiers", &mut missing);
    let see_also = uris(&row["seeAlso"], 'D', "related", &mut missing);
    details.terms = links(&extra["terms"], 'T', "terms", vec![], &mut missing);
    details.qualifiers = links(
        &extra["qualifiers"],
        'Q',
        "qualifiers",
        allowable,
        &mut missing,
    );
    details.related = links(&extra["seealso"], 'D', "related", see_also, &mut missing);
    if let Some(preferred) = details.preferred_term.as_deref() {
        let count = details.terms.len();
        details
            .terms
            .retain(|term| term.preferred == Some(resource(&term.uri) == resource(preferred)));
        if (details.terms.len() != count
            || !details
                .terms
                .iter()
                .any(|term| term.preferred == Some(true)))
            && !missing.iter().any(|field| field == "terms")
        {
            missing.push("terms".into());
        }
    } else {
        missing.push("preferred_term".into());
    }
    if details.preferred_concept.is_none() {
        missing.push("preferred_concept".into());
    }
    if !missing.is_empty() && problems.is_empty() {
        problems.push(Problem::IncompleteTerm);
    }
    let aliases = details
        .terms
        .iter()
        .filter(|t| t.preferred == Some(false))
        .filter_map(|t| t.label.clone())
        .collect();
    match scope(client, wait.clone(), details.preferred_concept.as_deref()).await {
        Ok(note) => details.scope_note = Some(note),
        Err(error) => {
            missing.push("scope_note".into());
            problems.push(error);
        }
    }
    if row["narrowerDescriptor"].is_null()
        && let Err(error) = children(client, wait, id, &mut details.narrower).await
    {
        missing.push("narrower".into());
        problems.push(error);
    }
    // A single cancellation or service cooldown can prevent several lookups.
    // Each gap is still reported on the term itself.
    problems.dedup();
    let mut item = term(uri, label, Some(details))?;
    item.aliases = aliases;
    item.incomplete_fields = missing;
    result.terms.push(item);
    result.report.total = Some(1);
    Ok(())
}
