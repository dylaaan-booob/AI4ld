//! https://help.openalex.org/api/autocomplete/
use super::{Coordinator, Problem, Request, Value, Wait, keyword};
use crate::provider::concept::{Lookup, Results, Target, Term, Vocabulary};

use crate::library::{OpenAlexLabel, OpenAlexSubject, TopicHierarchy};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Details {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_topic: Option<OpenAlexSubject>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topics: Option<Vec<OpenAlexSubject>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keywords: Option<Vec<OpenAlexSubject>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy_keywords: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub siblings: Option<Vec<OpenAlexLabel>>,
    #[serde(flatten)]
    pub hierarchy: TopicHierarchy,
}

fn native_name(vocabulary: Vocabulary) -> &'static str {
    match vocabulary {
        Vocabulary::Keyword => "keyword",
        Vocabulary::Topic => "topic",
        Vocabulary::Descriptor | Vocabulary::Subject => unreachable!("not an OpenAlex vocabulary"),
    }
}

fn native_id(vocabulary: Vocabulary, uri: &str) -> Option<String> {
    if !uri.starts_with("https://openalex.org/") && !uri.starts_with("http://openalex.org/") {
        return None;
    }
    identifier(vocabulary, uri)
}

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn named(row: &Value, vocabulary: Vocabulary) -> Option<OpenAlexLabel> {
    let id = row["id"].as_str()?;
    native_id(vocabulary, id)?;
    Some(OpenAlexLabel {
        id: id.into(),
        label: text(&row["display_name"])?,
    })
}

fn hierarchy(row: &Value) -> TopicHierarchy {
    let level = |name: &str| {
        let item = &row[name];
        if let Some(id) = item["id"].as_str()
            && let Some(n) = id.strip_prefix(&format!("https://openalex.org/{name}s/"))
            && !n.is_empty()
            && n.bytes().all(|d| d.is_ascii_digit())
            && let Some(label) = text(&item["display_name"])
        {
            return Some(OpenAlexLabel {
                id: id.into(),
                label,
            });
        }
        None
    };
    TopicHierarchy {
        domain: level("domain"),
        field: level("field"),
        subfield: level("subfield"),
    }
}

pub(super) fn related(row: &Value, vocabulary: Vocabulary) -> Option<OpenAlexSubject> {
    let name = named(row, vocabulary)?;
    let score = match &row["score"] {
        Value::Number(n) if n.as_f64().is_some_and(|x| (0.0..=1.0).contains(&x)) => Some(n.clone()),
        _ => None,
    };
    let hierarchy = if vocabulary == Vocabulary::Topic {
        hierarchy(row)
    } else {
        TopicHierarchy::default()
    };
    Some(OpenAlexSubject {
        name,
        score,
        hierarchy,
    })
}

// Preserve usable neighbors when an individual link has the wrong namespace.
fn links<T>(
    row: &Value,
    key: &str,
    issues: &mut Vec<String>,
    parse: impl Fn(&Value) -> Option<T>,
) -> Option<Vec<T>> {
    let Some(rows) = row[key].as_array() else {
        issues.push(key.into());
        return None;
    };
    let links: Vec<_> = rows.iter().filter_map(parse).collect();
    if links.len() != rows.len() {
        issues.push(key.into());
    }
    Some(links)
}

fn incomplete_topic(topic: &OpenAlexSubject) -> bool {
    topic.score.is_none()
        || topic.hierarchy.domain.is_none()
        || topic.hierarchy.field.is_none()
        || topic.hierarchy.subfield.is_none()
}

fn parse(row: &Value, lookup: &Lookup) -> Result<Term, Problem> {
    let uri = row["id"].as_str().ok_or(Problem::InvalidResponse)?;
    let vocabulary = lookup.vocabulary;
    let id = native_id(vocabulary, uri).ok_or(Problem::UnexpectedTerm)?;
    if matches!(&lookup.target,Target::Id(expected) if *expected!=id)
        || row
            .get("entity_type")
            .is_some_and(|s| s != native_name(vocabulary))
        || row
            .get("short_id")
            .is_some_and(|s| *s != format!("{}s/{id}", native_name(vocabulary)))
        || row
            .get("filter_key")
            .is_some_and(|s| *s != format!("{}s.id", native_name(vocabulary)))
        || row["ids"].get("openalex").is_some_and(|v| {
            v.as_str().and_then(|s| native_id(vocabulary, s)).as_ref() != Some(&id)
        })
    {
        return Err(Problem::UnexpectedTerm);
    }
    let description = text(&row["description"]).or_else(|| text(&row["hint"]));
    let mut incomplete_fields = vec![];
    let mut details = Details::default();
    let mut aliases = vec![];
    if let Target::Id(_) = lookup.target {
        if description.is_none() {
            incomplete_fields.push("description".into())
        }
        if row.get("display_name_alternatives").is_some() || vocabulary == Vocabulary::Keyword {
            aliases = links(
                row,
                "display_name_alternatives",
                &mut incomplete_fields,
                text,
            )
            .unwrap_or_default();
        }
        match vocabulary {
            Vocabulary::Descriptor | Vocabulary::Subject => {
                unreachable!("not an OpenAlex vocabulary")
            }
            Vocabulary::Keyword => {
                details.topics = links(row, "topics", &mut incomplete_fields, |v| {
                    related(v, Vocabulary::Topic)
                });
                if details.topics.iter().flatten().any(incomplete_topic)
                    && !incomplete_fields.iter().any(|s| s == "topics")
                {
                    incomplete_fields.push("topics".into());
                }
                if row.get("primary_topic") != Some(&Value::Null) {
                    details.primary_topic = related(&row["primary_topic"], Vocabulary::Topic);
                    if details.primary_topic.as_ref().is_none_or(incomplete_topic) {
                        incomplete_fields.push("primary_topic".into());
                    }
                }
            }
            Vocabulary::Topic => {
                details.hierarchy = hierarchy(row);
                for (key, level) in [
                    ("domain", &details.hierarchy.domain),
                    ("field", &details.hierarchy.field),
                    ("subfield", &details.hierarchy.subfield),
                ] {
                    if level.is_none() {
                        incomplete_fields.push(key.into());
                    }
                }
                details.keywords = links(row, "keywords", &mut incomplete_fields, |v| {
                    related(v, Vocabulary::Keyword)
                });
                if details.keywords.iter().flatten().any(|k| k.score.is_none())
                    && !incomplete_fields.iter().any(|s| s == "keywords")
                {
                    incomplete_fields.push("keywords".into());
                }
                details.siblings = links(row, "siblings", &mut incomplete_fields, |v| {
                    named(v, Vocabulary::Topic)
                });
                details.legacy_keywords = text(&row["legacy_keywords"]);
            }
        }
    }
    Ok(Term {
        id,
        uri: uri.into(),
        label: text(&row["display_name"]).ok_or(Problem::InvalidResponse)?,
        vocabulary: lookup.vocabulary,
        description,
        aliases,
        incomplete_fields,
        details: crate::provider::concept::Details::OpenAlex(Box::new(details)),
    })
}

pub(crate) async fn fetch(lookup: &Lookup, client: &Coordinator, wait: Wait) -> Results {
    let mut result = Results::default();
    let response = client
        .execute(Request::OpenAlexTerms(lookup.clone()), wait)
        .await;
    let parsed = response.map_err(Problem::Transport).and_then(|r| {
        let body: Value = serde_json::from_slice(&r.body).map_err(|_| Problem::InvalidResponse)?;
        if r.status == 404 {
            if let Target::Id(id) = &lookup.target
                && body["error"] == "Not Found"
                && body["message"].as_str().is_some_and(|message| {
                    message.eq_ignore_ascii_case(&format!(
                        "{} {id} not found",
                        native_name(lookup.vocabulary)
                    ))
                })
            {
                result.report.total = Some(0);
                return Ok(());
            }
            return Err(Problem::InvalidResponse);
        }
        let rows = match lookup.target {
            Target::Id(_) => std::slice::from_ref(&body),
            Target::Prefix(_) => {
                result.report.total = body["meta"]["count"].as_u64();
                body["results"]
                    .as_array()
                    .ok_or(Problem::InvalidResponse)?
                    .as_slice()
            }
        };
        result.retrieved = rows.len() as u64;
        if let Target::Prefix(_) = lookup.target {
            let meta = &body["meta"];
            let problems = &mut result.report.problems;
            if meta["timed_out"] == true {
                problems.push(Problem::TimedOut);
            }
            if meta["page"] != 1 || meta.get("timed_out").is_some_and(|v| !v.is_boolean()) {
                problems.push(Problem::InvalidResponse);
            }
            match (result.report.total, meta["per_page"].as_u64()) {
                (Some(total), Some(page_size)) if page_size > 0 => {
                    if result.retrieved < total.min(page_size) {
                        problems.push(Problem::PossiblyTruncated);
                    } else if result.retrieved > total.min(page_size) {
                        problems.push(Problem::TotalExceeded);
                    }
                }
                _ => problems.push(Problem::InvalidResponse),
            }
        }
        let mut seen = std::collections::HashSet::new();
        let limit = lookup.limit.map_or(rows.len(), |n| n as usize);
        for row in rows.iter().take(limit) {
            match parse(row, lookup) {
                Ok(term) if seen.insert(term.id.clone()) => {
                    if !term.incomplete_fields.is_empty() {
                        result.report.problems.push(Problem::IncompleteTerm)
                    }
                    result.terms.push(term);
                }
                Ok(_) => result.report.problems.push(Problem::Duplicate),
                Err(problem) => result.report.problems.push(problem),
            }
        }
        if matches!(lookup.target, Target::Id(_)) && !result.terms.is_empty() {
            result.report.total = Some(1);
        }
        result.limited =
            rows.len() > limit || result.report.total.is_some_and(|n| n > result.retrieved);
        Ok(())
    });
    if let Err(problem) = parsed {
        result.report.problems.push(problem);
    }
    result
}

pub(crate) fn identifier(vocabulary: Vocabulary, raw: &str) -> Option<String> {
    let path = raw
        .strip_prefix("http://openalex.org/")
        .or_else(|| raw.strip_prefix("https://openalex.org/"));
    match vocabulary {
        Vocabulary::Keyword => {
            let slug = if let Some(path) = path {
                path.strip_prefix("keywords/")?
            } else if let Some(slug) = raw.strip_prefix("keywords/") {
                slug
            } else {
                // An unqualified OpenAlex entity ID is not a keyword slug.
                if let Some((first, number)) = raw.split_at_checked(1)
                    && first.as_bytes()[0].is_ascii_alphabetic()
                    && !number.is_empty()
                    && number.bytes().all(|n| n.is_ascii_digit())
                {
                    return None;
                }
                raw
            };
            keyword::keyword_slug(slug).map(|id| id.to_ascii_lowercase())
        }
        Vocabulary::Topic => keyword::topic_number(path.unwrap_or(raw)),
        Vocabulary::Descriptor | Vocabulary::Subject => None,
    }
}

pub(crate) fn url(lookup: &Lookup) -> reqwest::Url {
    let entity = match lookup.vocabulary {
        Vocabulary::Keyword => "keywords",
        Vocabulary::Topic => "topics",
        Vocabulary::Descriptor | Vocabulary::Subject => unreachable!("not an OpenAlex vocabulary"),
    };
    let mut url = reqwest::Url::parse("https://api.openalex.org").unwrap();
    match &lookup.target {
        Target::Prefix(prefix) => {
            url.path_segments_mut()
                .unwrap()
                .extend(["autocomplete", entity]);
            url.query_pairs_mut().append_pair("q", prefix);
        }
        Target::Id(id) => {
            url.path_segments_mut().unwrap().extend([entity, id]);
        }
    }
    url
}
