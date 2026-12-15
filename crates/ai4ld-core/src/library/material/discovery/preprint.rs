//! Native identities are scoped to the current preprint, even after multiple
//! records have identified the same formal publication.
use super::*;
use reqwest::Url;

pub(super) fn candidates(paper: &Paper, article: &Article) -> Vec<Candidate> {
    let Some(target) = &article.identity else {
        return vec![];
    };
    let (provider, current) = match target {
        Identifier::Arxiv(id) => ("arxiv", format!("https://arxiv.org/pdf/{id}")),
        Identifier::Biorxiv(id) => (
            "biorxiv",
            format!("https://www.biorxiv.org/content/{id}.full.pdf"),
        ),
        Identifier::Medrxiv(id) => (
            "medrxiv",
            format!("https://www.medrxiv.org/content/{id}.full.pdf"),
        ),
        _ => return vec![],
    };
    let candidate = |url, observed_at, provider: &str, field: &str, index| Candidate {
        source: Source::Get(Get {
            url,
            ..Default::default()
        }),
        version: None,
        evidence: Some(BodyEvidence {
            rule: "PREPRINT".into(),
            target: target.clone(),
            provider: provider.into(),
            observed_at,
            field: field.into(),
            index,
            version_of_record: false,
        }),
    };
    let mut links = Vec::new();
    let mut seen = std::collections::HashSet::from([current.clone()]);
    let mut observed = None;
    for fact in &paper.bibliography.discovery {
        let Some(source) = &fact.source else { continue };
        let locations = if source.provider == provider {
            observed = Some(source);
            &fact.value.locations
        } else if let Some(pdf) = &fact.value.pdf
            && pdf.target == article.version
        {
            &pdf.locations
        } else {
            continue;
        };
        for location in locations {
            if location.target.as_ref() != Some(target) {
                continue;
            }
            let mut url = location.url.clone();
            if location.kind == LinkKind::Landing
                && !matches!(target, Identifier::Arxiv(_))
                && article_matches(target, &url)
                && let Ok(mut landing) = Url::parse(&url)
            {
                landing.set_path(&format!(
                    "{}.full.pdf",
                    landing.path().trim_end_matches(".full")
                ));
                landing.set_query(None);
                url = landing.to_string();
            }
            if let Some(version) = endpoint(target, &url)
                && seen.insert(url.clone())
            {
                links.push((
                    version,
                    candidate(
                        url,
                        source.observed_at,
                        &source.provider,
                        &location.field,
                        location.index,
                    ),
                ));
            }
        }
    }
    // Current first. Compare the digit count before the text so v10 precedes v9.
    links.sort_by_key(|(v, _)| v.as_ref().map(|n| std::cmp::Reverse((n.len(), n.clone()))));
    let source = observed.or(paper.bibliography.title_source.as_ref());
    std::iter::once(candidate(
        current,
        source.map_or(0, |s| s.observed_at),
        source.map_or(provider, |s| &s.provider),
        "native_id",
        0,
    ))
    .chain(links.into_iter().map(|(_, c)| c))
    .collect()
}

/// The outer option checks the native endpoint. An unnumbered PDF supplies
/// no revision, regardless of the entry URL or the current bibliography.
pub(in crate::library::material) fn endpoint(
    target: &Identifier,
    raw: &str,
) -> Option<Option<String>> {
    route(target, raw, true)
}

pub(in crate::library::material) fn article_matches(target: &Identifier, raw: &str) -> bool {
    route(target, raw, false).is_some()
}

fn route(target: &Identifier, raw: &str, pdf: bool) -> Option<Option<String>> {
    let url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "https" | "http")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let path = url.path();
    let (id, name) = match (target, url.host_str()?) {
        (Identifier::Arxiv(key), "arxiv.org" | "www.arxiv.org" | "export.arxiv.org") => {
            let name = if pdf {
                let path = path.strip_prefix("/pdf/")?;
                path.strip_suffix(".pdf").unwrap_or(path)
            } else {
                path.strip_prefix("/abs/")?
            };
            (key, name.to_owned())
        }
        (Identifier::Biorxiv(key), "biorxiv.org" | "www.biorxiv.org")
        | (Identifier::Medrxiv(key), "medrxiv.org" | "www.medrxiv.org") => {
            let name = path.strip_prefix("/content/")?;
            let name = if pdf {
                name.strip_suffix(".full.pdf")?
            } else {
                name.strip_suffix(".full").unwrap_or(name)
            };
            (key, name.to_ascii_lowercase())
        }
        _ => return None,
    };
    let suffix = name.strip_prefix(id)?;
    if suffix.is_empty() {
        return Some(None);
    }
    let number = suffix.strip_prefix('v')?;
    (!number.is_empty() && !number.starts_with('0') && number.bytes().all(|d| d.is_ascii_digit()))
        .then(|| Some(suffix.into()))
}

pub(in crate::library::material) fn refresh(
    article: &Article,
    body: &Material,
) -> Option<crate::library::completion::Refresh> {
    let old = article.revision.as_ref()?;
    let new = body.version.as_ref()?;
    let target = &body.version_evidence.as_ref()?.target;
    // Canonical native revisions have no leading zeroes. Keep the order used
    // by Preprint::newer, and do not infer an order for an unnumbered release.
    if &old.record != target
        || old.version.is_empty()
        || (new.len(), new) <= (old.version.len(), &old.version)
    {
        return None;
    }
    let mut refresh = crate::library::completion::Refresh::default();
    match target {
        Identifier::Arxiv(id) => refresh.arxiv.push(id.clone()),
        Identifier::Biorxiv(doi) => refresh.rxiv.biorxiv.push(doi.clone()),
        Identifier::Medrxiv(doi) => refresh.rxiv.medrxiv.push(doi.clone()),
        _ => return None,
    }
    Some(refresh)
}
