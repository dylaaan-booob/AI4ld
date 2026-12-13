//! Public article pages, e.g. https://proceedings.mlr.press/v300/hirose26a.html.
use super::{Coordinator, Failure, Request, Wait, pages::*};
use crate::library::{self, *};
use scraper::{Html, Selector};
use std::{
    collections::{HashMap, HashSet},
    time::SystemTime,
};

pub(crate) struct Exact(Vec<String>);

pub(super) fn url(key: &str) -> Option<String> {
    let volume = library::pmlr::volume(key)?;
    let slug = key.splitn(3, '-').nth(2)?;
    Some(format!(
        "https://proceedings.mlr.press/v{volume}/{slug}.html"
    ))
}

impl Exact {
    pub(crate) fn new(input: &[String]) -> Result<Self, Failure> {
        let mut seen = HashSet::new();
        let mut keys = vec![];
        for raw in input {
            let Some(Identifier::Pmlr(key)) = library::pmlr::lookup(raw.trim()) else {
                return Err(Failure::InvalidRequest);
            };
            if seen.insert(key.clone()) {
                keys.push(key);
            }
        }
        if keys.is_empty() {
            return Err(Failure::InvalidRequest);
        }
        Ok(Self(keys))
    }

    pub(crate) fn identities(&self) -> impl Iterator<Item = Identifier> + '_ {
        self.0.iter().cloned().map(Identifier::Pmlr)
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
                .execute(Request::PmlrArticle(key.clone()), wait.clone())
                .await;
            let observed_at = SystemTime::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_millis() as u64;
            let mut retrieved = 0;
            let result = result.map_err(Problem::Transport).and_then(|response| {
                if response.status != 200 {
                    return Err(Problem::Transport(Failure::Http(response.status)));
                }
                let body =
                    std::str::from_utf8(&response.body).map_err(|_| Problem::InvalidResponse)?;
                let html = Html::parse_document(body);
                if html
                    .select(&Selector::parse("code#bibtex").unwrap())
                    .next()
                    .is_none()
                {
                    return Err(Problem::InvalidResponse);
                }
                retrieved = 1;
                article(&html, key, observed_at).ok_or(Problem::InvalidResponse)
            });
            let status = match result {
                Ok(_) => LookupStatus::Matched,
                Err(Problem::Transport(Failure::Cancelled)) => LookupStatus::Cancelled,
                Err(_) => LookupStatus::Failed,
            };
            let progress = Group {
                provider: "pmlr".into(),
                problems: result.as_ref().err().copied().into_iter().collect(),
                limited: false,
                relevance_paging_risk: false,
                filter: None,
                observed_at,
                retrieved,
                total: None,
                targets: vec![Target {
                    key: TargetKey::Pmlr(key.clone()),
                    status,
                    location_matches: vec![],
                }],
            };
            if retrieved == 1 {
                let evidence = result.ok();
                emit(
                    &Page {
                        group,
                        index: 0,
                        total: 1,
                        targets: vec![key.clone()],
                        observed_at,
                        rows: vec![Row {
                            work_id: None,
                            problem: progress.problems.first().copied(),
                            doi: evidence.as_ref().and_then(|e| e.doi.clone()),
                            evidence,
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

fn published(raw: &str) -> Option<PublicationEvent> {
    let mut parts = raw.split(['/', '-']);
    let y = parts.next()?.parse().ok()?;
    let date = match (parts.next(), parts.next(), parts.next()) {
        (None, None, None) => EventDate::Year(y),
        (Some(m), None, None) => EventDate::Month(y, m.parse().ok()?),
        (Some(m), Some(d), None) => EventDate::Day(y, m.parse().ok()?, d.parse().ok()?),
        _ => return None,
    };
    date.valid().then(|| PublicationEvent {
        date,
        raw: raw.into(),
        label: "citation_publication_date".into(),
        kind: EventKind::Published,
        native: true,
        revision: None,
        first_version: false,
    })
}

#[derive(serde::Deserialize)]
struct Citation {
    entry_type: String,
    entry_key: String,
    fields: Vec<(String, String)>,
}

fn bibtex(html: &Html, key: &str) -> Option<HashMap<String, String>> {
    let selector = Selector::parse("code#bibtex").unwrap();
    let mut sections = html.select(&selector);
    let text = sections.next()?.text().collect::<String>();
    let mut records =
        serde_bibtex::de::Deserializer::from_str(&text).into_iter_regular_entry::<Citation>();
    let citation = records.next()?.ok()?;
    if sections.next().is_some()
        || records.next().is_some()
        || citation.entry_key != key
        || !citation.entry_type.eq_ignore_ascii_case("inproceedings")
    {
        return None;
    }
    let mut fields = HashMap::new();
    for (name, value) in citation.fields {
        if fields
            .insert(name.to_ascii_lowercase(), value.trim().to_owned())
            .is_some()
        {
            return None;
        }
    }
    Some(fields)
}

fn article(html: &Html, key: &str, observed_at: u64) -> Option<Evidence> {
    let mut meta: HashMap<&str, Vec<&str>> = HashMap::new();
    for tag in html.select(&Selector::parse("head meta").unwrap()) {
        if let Some(name) = tag.attr("name").or_else(|| tag.attr("property"))
            && let Some(value) = tag.attr("content")
        {
            meta.entry(name).or_default().push(value.trim());
        }
    }
    let one = |name: &str| {
        let values = meta.get(name)?;
        let value = *values.first()?;
        (!value.is_empty() && values.iter().all(|s| *s == value)).then_some(value)
    };
    use library::pmlr::normalized;
    let bib = bibtex(html, key)?;
    let canonical = url(key)?;
    let title = one("citation_title")?;
    let conference = one("citation_conference_title")?;
    let volume = library::pmlr::volume(key)?;
    let authors = meta.get("citation_author")?;
    let byline = bib.get("author")?.split(" and ").map(|author| {
        if let Some((family, given)) = author.split_once(',') {
            normalized(&format!("{given} {family}"))
        } else {
            normalized(author)
        }
    });
    let book = normalized(bib.get("booktitle")?);
    let venue = normalized(conference);
    if one("citation_abstract_html_url")? != canonical
        || bib.get("url")? != &canonical
        || one("citation_publisher")? != "PMLR"
        || bib.get("publisher")? != "PMLR"
        || bib.get("volume")? != volume
        || normalized(title).is_empty()
        || normalized(title) != normalized(&bib.get("title")?.replace(['{', '}'], ""))
        || !authors.iter().all(|a| !normalized(a).is_empty())
        || !byline.eq(authors.iter().map(|a| normalized(a)))
        || venue.is_empty()
        || !(book == venue || book.ends_with(&format!(" {venue}")))
        || [
            ("og:url", canonical.as_str()),
            ("citation_volume", volume),
            ("citation_inbook_title", conference),
        ]
        .iter()
        .any(|(name, value)| meta.contains_key(name) && one(name) != Some(value))
        || html
            .select(&Selector::parse("head link[rel=canonical]").unwrap())
            .any(|link| link.attr("href") != Some(canonical.as_str()))
    {
        return None;
    }
    let mut discovery = Discovery {
        version: Some("publishedVersion".into()),
        pmlr_bibtex_year: bib.get("year").and_then(|year| year.parse().ok()),
        ..Default::default()
    };
    let mut doi = None;
    for raw in meta
        .get("citation_doi")
        .into_iter()
        .flatten()
        .copied()
        .chain(bib.get("doi").map(String::as_str))
    {
        let Identifier::Doi(value) = normalize_doi(raw)? else {
            return None;
        };
        if doi.as_ref().is_some_and(|d| *d != value) {
            return None;
        }
        discovery.observe_doi(raw, &value);
        doi = Some(value);
    }
    let target = Identifier::Pmlr(key.to_owned());
    for (field, kind) in [
        ("citation_abstract_html_url", LinkKind::Landing),
        ("citation_pdf_url", LinkKind::Pdf),
    ] {
        if let Some(url) = one(field) {
            if kind == LinkKind::Pdf && !pdf_matches(key, url) {
                discovery.gaps.push(field.into());
                continue;
            }

            discovery.locations.push(Location {
                target: Some(target.clone()),
                field: field.into(),
                kind,
                index: 0,
                url: url.into(),
                version: discovery.version.clone(),
            });
        }
    }
    for (index, anchor) in html
        .select(&Selector::parse("#extras a[href]").unwrap())
        .enumerate()
    {
        if let Some(url) = anchor.attr("href")
            && url.starts_with("http")
            && super::arxiv::Key::parse(url).is_some()
        {
            discovery.locations.push(Location {
                kind: LinkKind::Other,
                field: "extras".into(),
                url: url.into(),
                index,
                target: None,
                version: None,
            });
        }
    }
    let pages = one("citation_firstpage").map(|first| match one("citation_lastpage") {
        Some(last) if last != first => format!("{first}-{last}"),
        _ => first.into(),
    });
    let abstract_text = html
        .select(&Selector::parse("div#abstract").unwrap())
        .next()
        .map(|v| v.text().collect::<String>().trim().to_owned())
        .filter(|v| !v.is_empty());
    Some(Evidence {
        source: Observation {
            provider: "pmlr".into(),
            record_id: key.into(),
            observed_at,
        },
        title: Some(title.into()),
        source_id: None,
        keywords: vec![],
        doi,
        authors: authors.iter().map(|a| Some((*a).to_owned())).collect(),
        publication_type: Some(PublicationType::Conference),
        abstract_text,
        source_name: Some(conference.into()),
        issns: vec![],
        volume: Some(volume.into()),
        issue: None,
        pages,
        article_number: None,
        citation_count: None,
        discovery,
        dates: one("citation_publication_date")
            .and_then(published)
            .into_iter()
            .collect(),
        relations: vec![],
        published_dois: vec![],
        has_preprints: vec![],
        linked_preprints: vec![],
        lookups: vec![Lookup {
            target: LookupTarget::Direct(target),
            purpose: "exact".into(),
            status: LookupStatus::Matched,
        }],
    })
}

pub(crate) fn clue(e: &Evidence) -> Option<String> {
    if e.publication_type != Some(PublicationType::Conference)
        || e.title.is_none()
        || e.source_name.is_none()
    {
        return None;
    }
    let work = e.discovery.openalex.as_ref()?;
    let index = work.selected?;
    let pos = work.positions.get(index)?;
    if pos.source_type.as_deref() != Some("conference")
        || pos.version.as_deref() == Some("submittedVersion")
        || pos.doi.is_some()
        || !pos.conflicting_dois.is_empty()
    {
        return None;
    }
    let location = e
        .discovery
        .locations
        .iter()
        .find(|l| l.kind == LinkKind::Landing && l.index == index)?;
    let Identifier::Pmlr(key) = library::pmlr::lookup(&location.url)? else {
        return None;
    };
    if let Some(path) = pos
        .id
        .as_deref()
        .and_then(|id| id.strip_prefix("pmh:oai:proceedings.mlr.press:"))
        && url(&key)? != format!("https://proceedings.mlr.press/{path}.html")
    {
        return None;
    }
    Some(key)
}

pub(crate) fn confirms(original: &Evidence, article: &Evidence) -> bool {
    use library::pmlr::normalized;
    let same = |a: &Option<String>, b: &Option<String>| {
        a.as_deref().map(normalized) == b.as_deref().map(normalized)
    };
    same(&original.title, &article.title)
        && same(&original.source_name, &article.source_name)
        && (original.authors.is_empty()
            || !original.discovery.partial_authors.is_empty()
            || (original.authors.len() == article.authors.len()
                && original
                    .authors
                    .iter()
                    .zip(&article.authors)
                    .all(|(a, b)| same(a, b))))
}

pub(super) fn volume_url(key: &str) -> Option<String> {
    Some(format!(
        "https://proceedings.mlr.press/v{}/",
        library::pmlr::volume(key)?
    ))
}

pub(crate) async fn check_volume(
    client: &Coordinator,
    wait: Wait,
    article: &library::pmlr::Citation,
    draft: &library::pmlr::Citation,
) -> Result<ConferenceMatch, Problem> {
    let Identifier::Pmlr(key) = &article.key else {
        return Err(Problem::InvalidResponse);
    };
    let response = client
        .execute(Request::PmlrVolume(key.clone()), wait)
        .await
        .map_err(Problem::Transport)?;
    if response.status != 200 {
        return Err(Problem::Transport(Failure::Http(response.status)));
    }
    let body = std::str::from_utf8(&response.body).map_err(|_| Problem::InvalidResponse)?;
    proceedings(body, article, draft).ok_or(Problem::InvalidResponse)
}

fn proceedings(
    body: &str,
    article: &library::pmlr::Citation,
    draft: &library::pmlr::Citation,
) -> Option<ConferenceMatch> {
    let Identifier::Pmlr(key) = &article.key else {
        return None;
    };
    let Identifier::Arxiv(arxiv) = &draft.key else {
        return None;
    };
    let canonical = volume_url(key)?;
    let volume = library::pmlr::volume(key)?;
    let conference = article.conference.as_deref()?;
    if !body.trim_end().ends_with("</html>") {
        return None;
    }
    let doc = Html::parse_document(body);
    let single = |parent: scraper::ElementRef<'_>, selector: &Selector| {
        let mut fields = parent.select(selector);
        let value = fields.next()?.text().collect::<String>();
        (fields.next().is_none() && !value.trim().is_empty()).then_some(value)
    };
    let selector = |s| Selector::parse(s).unwrap();
    // html5ever silently closes truncated paper containers at end of input.
    if doc.select(&selector("div")).count() != body.matches("</div>").count()
        || !doc
            .select(&selector("link[rel=canonical]"))
            .map(|l| l.attr("href"))
            .eq([Some(canonical.as_str())])
    {
        return None;
    }
    let heading = single(doc.root_element(), &selector("h2"))?;
    let (name, date) = heading.split_once(',')?;
    if library::pmlr::normalized(name)
        != library::pmlr::normalized(&format!("Volume {volume}: {conference}"))
    {
        return None;
    }
    let mut years = date
        .split(|c: char| !c.is_alphanumeric())
        .filter_map(|v| v.parse::<u16>().ok())
        .filter(|y| (1900..=2099).contains(y));
    let year = years.next()?;
    if years.any(|y| y != year) {
        return None;
    }
    let title = selector("p.title");
    let authors = selector("span.authors");
    let links = selector("p.links a[href]");
    let mut keys = HashSet::new();
    let mut rows = vec![];
    for paper in doc.select(&selector("div.paper")) {
        let mut urls = paper
            .select(&links)
            .filter_map(|l| l.attr("href"))
            .filter(|u| library::pmlr::lookup(u).is_some());
        let url = urls.next()?;
        if !url.starts_with(&canonical) || urls.next().is_some() || !keys.insert(url) {
            return None;
        }
        rows.push((single(paper, &title)?, single(paper, &authors)?, url));
    }
    let names: Vec<Vec<_>> = rows
        .iter()
        .map(|(_, names, _)| names.split(',').map(str::trim).collect())
        .collect();
    let entries = rows
        .iter()
        .zip(&names)
        .map(|((title, _, url), authors)| ProceedingsEntry {
            title,
            authors,
            url,
        })
        .collect::<Vec<_>>();
    PmlrProceedings {
        arxiv,
        canonical_url: &canonical,
        conference,
        year,
        entries: &entries,
    }
    .confirm(article, draft)
}

pub(crate) fn pdf_matches(key: &str, url: &str) -> bool {
    let Some(volume) = library::pmlr::volume(key) else {
        return false;
    };
    let slug = key.splitn(3, '-').nth(2).unwrap();
    let pdf = format!("proceedings.mlr.press/v{volume}/{slug}/{slug}.pdf");
    url == format!(
        "https://raw.githubusercontent.com/mlresearch/v{volume}/main/assets/{slug}/{slug}.pdf"
    ) || url == format!("https://{pdf}")
        || url == format!("http://{pdf}")
}
