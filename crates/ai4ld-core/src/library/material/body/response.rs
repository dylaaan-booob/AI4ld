//! Deterministic continuations of the current response. See Allfold
//! 336f47f2, pdf_responses.py and pdf-source-discovery.md F7.
use super::*;
use crate::{
    browser::transfer::Get,
    library::{Identifier, PdfPlatform, normalize_doi},
};
use regex::Regex;
use reqwest::Url;
use scraper::{ElementRef, Html, Selector};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, sync::LazyLock};

#[derive(Default)]
pub(super) struct History {
    observed: HashSet<[u8; 32]>,
    // Tokens and HTML may vary on every challenge. Only a different
    // request or a change in actual access can justify another visit.
    pub(super) challenges: HashSet<(String, Option<String>, i32, Option<u64>)>,
    pub access_context: Option<u64>,
    verified_origin: Option<String>,
    identifiers: HashSet<Identifier>,
    platform: Option<PdfPlatform>,
    uri: Option<String>,
}

fn optica(url: &Url) -> bool {
    matches!(
        url.host_str(),
        Some("opg.optica.org" | "osapublishing.org" | "www.osapublishing.org")
    )
}
fn field(url: &Url, name: &str) -> Option<String> {
    let mut pairs = url.query_pairs().filter(|(key, _)| key == name);
    let value = pairs.next()?.1.into_owned();
    (!value.is_empty() && pairs.next().is_none()).then_some(value)
}

impl History {
    pub(super) fn alternative(&self) -> Self {
        Self {
            verified_origin: self.verified_origin.clone(),
            identifiers: self.identifiers.clone(),
            platform: self.platform.clone(),
            uri: self.uri.clone(),
            ..Default::default()
        }
    }

    fn agrees(&self, id: &Identifier) -> bool {
        !self
            .identifiers
            .iter()
            .any(|old| crate::library::incompatible(old, id))
    }

    pub fn record(&mut self, raw: &str) -> bool {
        if let Some(id) = PdfPlatform::from_url(raw) {
            return self.platform.get_or_insert(id.clone()) == &id;
        }
        let Ok(url) = Url::parse(raw) else {
            return false;
        };
        if let Some(id) = discovery::biomedical_id(&url) {
            if !self.agrees(&id) {
                return false;
            }
            self.identifiers.insert(id);
        }
        if optica(&url)
            && let Some(uri) = field(&url, "uri")
        {
            return self.uri.get_or_insert(uri.clone()) == &uri;
        }
        if url.host_str() == Some("ieeexplore.ieee.org") {
            // A known endpoint with malformed or conflicting numbers cannot
            // be treated as an opaque download.
            if matches!(url.path(), "/stamp/stamp.jsp" | "/stampPDF/getPDF.jsp") {
                return false;
            }
            if let Some(PdfPlatform::Ieee(id)) = &self.platform {
                return !url.query_pairs().any(|(k, v)| k == "arnumber" && v != *id);
            }
        }
        true
    }

    fn allows(&self, url: &Url) -> bool {
        if discovery::biomedical_id(url).is_some_and(|id| !self.agrees(&id)) {
            return false;
        }
        if let Some(first) = &self.platform
            && let Some(id) = PdfPlatform::from_url(url.as_str())
        {
            return *first == id;
        }
        if let Some(uri) = &self.uri
            && optica(url)
            && url.query_pairs().any(|(key, _)| key == "uri")
        {
            return field(url, "uri").as_ref() == Some(uri);
        }
        true
    }

    // Identical responses at the same address are a loop. A changed reader
    // document or new access grant may legitimately send us back there.
    fn observe(&mut self, response: &Response, bytes: &[u8]) -> bool {
        let mut digest = Sha256::new();
        digest.update(response.url.as_bytes());
        digest.update(self.access_context.unwrap_or_default().to_ne_bytes());
        digest.update([0]);
        for (name, value) in &response.headers {
            if name.eq_ignore_ascii_case("content-type") {
                digest.update(value.as_bytes());
                digest.update([0]);
            }
        }
        digest.update(bytes);
        self.observed.insert(digest.finalize().into())
    }
}

pub(super) struct Next {
    pub get: Get,
    pub kind: Link,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Link {
    NewFile,
    Publisher,
    Reader,
}

// Decode the actual response once. Do not let a verification frame become
// a PDF candidate. Only the live page can establish that access has changed.
pub(super) struct Content<'a> {
    response: &'a Response,
    bytes: Vec<u8>,
    html: Option<Html>,
}

impl<'a> Content<'a> {
    pub(super) fn read(response: &'a Response, file: &mut File) -> io::Result<Self> {
        use std::io::{BufRead, Seek};
        let mut input = std::io::BufReader::new(file);
        let mut bytes = vec![];
        loop {
            let available = input.fill_buf()?;
            let skip = available.len() - available.trim_ascii_start().len();
            if skip == 0 {
                if matches!(available.first(), Some(b'<' | b'{' | 0xef))
                    || response
                        .url
                        .starts_with("https://academic.oup.com/Citation/Download")
                {
                    input.read_to_end(&mut bytes)?;
                }
                break;
            }
            input.consume(skip);
        }
        input.rewind()?;
        let text = String::from_utf8_lossy(&bytes);
        let html = text
            .trim_start_matches('\u{feff}')
            .trim_start()
            .starts_with('<')
            .then(|| Html::parse_document(&text));
        Ok(Self {
            response,
            bytes,
            html,
        })
    }

    pub(super) fn access(&self, login: bool) -> Option<AccessReason> {
        use AccessReason::*;
        let status = self.response.status;
        if let Some(html) = &self.html {
            // Allfold 336f47f http_access.py. A background script or an
            // optional sign-in form does not block the article.
            let visible = |el: ElementRef<'_>| {
                std::iter::once(el)
                    .chain(el.ancestors().filter_map(ElementRef::wrap))
                    .all(|a| {
                        !hidden(a)
                            && !matches!(
                                a.value().name(),
                                "template" | "noscript" | "aside" | "nav" | "footer"
                            )
                    })
            };
            let any = |selector| {
                html.select(&Selector::parse(selector).unwrap())
                    .any(visible)
            };
            let headings = html
                .select(&Selector::parse("title,h1,h2").unwrap())
                .filter(|el| visible(*el))
                .map(label)
                .collect::<Vec<_>>();
            let named = |names: &[&str]| {
                headings
                    .iter()
                    .any(|h| names.iter().any(|name| h.starts_with(name)))
            };
            let controls = any("iframe[src],.h-captcha,.g-recaptcha,#challenge-form");
            let verify = named(&[
                "verify you are human",
                "verify that you are human",
                "are you a robot",
                "human verification",
                "security check",
                "checking your browser",
                "人机验证",
                "安全验证",
            ]);
            let fixed_reader = matches!(
                PdfPlatform::from_url(&self.response.url),
                Some(PdfPlatform::Ieee(_))
            );
            if !fixed_reader
                && ((verify && (controls || status >= 400))
                    || (named(&["just a moment", "attention required"])
                        && (status >= 400
                            || any("#challenge-form,script[src*='orchestrate/chl_page/']"))))
            {
                return Some(ChallengePage);
            }
            if login && any("form input[type=password i]")
                || (status == 401 && named(&["authentication required"]))
            {
                return Some(Login);
            }
        } else if login {
            return Some(Login);
        }
        if status == 401
            && self.response.headers.iter().any(|(name, value)| {
                name.eq_ignore_ascii_case("www-authenticate") && !value.trim().is_empty()
            })
        {
            return Some(Login);
        }
        None
    }
}

pub(super) fn next(
    record: &BodyRecord,
    evidence: &BodyEvidence,
    content: Content<'_>,
    history: &mut History,
    excluded: &mut HashSet<String>,
    article: Option<&str>,
) -> io::Result<Vec<Next>> {
    let Content {
        response,
        bytes,
        html,
    } = content;
    let mut links = vec![];
    if response.status != 200 || bytes.is_empty() || !history.observe(response, &bytes) {
        return Ok(links);
    }
    let Ok(base) = Url::parse(&response.url) else {
        return Ok(links);
    };
    let citation =
        base.host_str() == Some("academic.oup.com") && base.path() == "/Citation/Download";
    let text = String::from_utf8_lossy(&bytes);
    let mut add = |raw: &str, kind: Link| {
        if raw.trim().is_empty() {
            return;
        }
        let Ok(mut url) = base.join(raw.trim()) else {
            return;
        };
        url.set_fragment(None);
        if url.path() == "/_Incapsula_Resource" && url.origin() == base.origin() {
            return;
        }
        if !history.allows(&url)
            || !record.accepts(Some(evidence), url.as_str())
            || !discovery::allowed(&url, "")
            || links.iter().any(|item| item.get.url == url.as_str())
        {
            return;
        }
        let get = Get {
            url: url.into(),
            referer: Some(base.to_string()),
            ..Default::default()
        };
        links.push(Next { get, kind });
    };
    if citation {
        if matches!(
            PdfPlatform::from_url(base.as_str()),
            Some(PdfPlatform::Resource(_))
        ) && let Some(url) = eprint(&text, &evidence.target, &base)
        {
            add(&url, Link::Publisher);
        }
        return Ok(links);
    }
    let sd = match &history.platform {
        Some(PdfPlatform::Pii(id))
            if matches!(
                base.host_str(),
                Some("www.sciencedirect.com" | "sciencedirect.com")
            ) =>
        {
            matches!(
                base.path()
                    .strip_prefix(&format!("/science/article/pii/{id}/")),
                Some("pdfft" | "pdf")
            )
        }
        _ => false,
    };
    let ieee = matches!(
        PdfPlatform::from_url(base.as_str()),
        Some(PdfPlatform::Ieee(_))
    ) && matches!(base.path(), "/stamp/stamp.jsp" | "/stampPDF/getPDF.jsp");
    static VIEW: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^/(?:[a-zA-Z0-9_-]+/)?viewmedia\.cfm$").unwrap());
    let osa = optica(&base) && VIEW.is_match(base.path()) && field(&base, "uri").is_some();
    if text.starts_with('{') {
        if evidence.rule == "API06" {
            for url in
                crate::provider::publisher::elsevier_pdf_links(&evidence.target, &base, &bytes)
            {
                add(&url, Link::Publisher);
            }
        }
        if sd && let Some(url) = download_json(&text) {
            add(&url, Link::Publisher);
        }
        return Ok(links);
    }
    let Some(html) = html else { return Ok(links) };
    let select = |selector| Selector::parse(selector).unwrap();
    for title in html.select(&select("title,h1")) {
        let label = title.text().collect::<String>().to_ascii_lowercase();
        if [
            "verify you are human",
            "verify that you are human",
            "just a moment",
            "access denied",
            "are you a robot",
        ]
        .iter()
        .any(|p| label.contains(p))
        {
            return Ok(links);
        }
    }
    let origin = base.origin().ascii_serialization();
    let mut own = history.verified_origin.as_ref() == Some(&origin)
        || article == Some(base.as_str())
        || doi_path(&base, &evidence.target).is_some()
        || discovery::preprint::article_matches(&evidence.target, base.as_str());
    let mut meta = [vec![], vec![]];
    for node in html.select(&select("head meta[content]")) {
        let name = node
            .attr("name")
            .or_else(|| node.attr("property"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        let value = node.attr("content").unwrap().trim();
        match name.as_str() {
            "citation_doi"
            | "bepress_citation_doi"
            | "prism.doi"
            | "dc.identifier"
            | "dc.identifier.doi"
            | "dcterms.identifier" => {
                if let Some(doi) = normalize_doi(value) {
                    if !matches_doi(&evidence.target, &doi) {
                        excluded.insert(base.to_string());
                        return Ok(links);
                    }
                    own = true;
                }
            }
            "citation_type" | "dc.type" => {
                let lower = normalized(value);
                let role = lower
                    .strip_prefix("info:eu-repo/semantics/")
                    .unwrap_or(&lower);
                if negative(&lower)
                    || (!matches!(
                        evidence.target,
                        Identifier::Arxiv(_) | Identifier::Biorxiv(_) | Identifier::Medrxiv(_)
                    ) && matches!(
                        role,
                        "preprint"
                            | "pre-print"
                            | "pre print"
                            | "posted-content"
                            | "posted content"
                            | "postedcontent"
                    ))
                {
                    excluded.insert(base.to_string());
                    return Ok(links);
                }
            }
            "citation_pdf_url" => meta[0].push(value),
            "fulltext_pdf_url" => meta[1].push(value),
            _ => {}
        }
    }
    if !(own || sd || ieee || osa) {
        return Ok(links);
    }
    for node in html.select(&select("article a[href], main a[href]")) {
        if permitted(node, &evidence.target, true)
            && (negative(&label(node))
                || std::iter::once(node)
                    .chain(node.ancestors().filter_map(ElementRef::wrap))
                    .any(|a| {
                        [a.attr("class"), a.attr("id")]
                            .into_iter()
                            .flatten()
                            .any(|value| negative(&normalized(value)))
                    }))
            && let Ok(mut url) = base.join(node.attr("href").unwrap())
        {
            url.set_fragment(None);
            excluded.insert(url.into());
        }
    }
    if sd || ieee || osa {
        static REFRESH: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"^\s*[0-9]+(?:\.[0-9]+)?\s*;\s*[Uu][Rr][Ll]\s*=\s*['"]?([^'"]+)['"]?\s*$"#)
                .unwrap()
        });
        let selector = select(
            "meta[http-equiv=refresh i], #redirect-message a[href], .PdfEmbed > object[data], script[type='application/json'], frame[src], iframe[src]",
        );
        for node in html.select(&selector) {
            if !permitted(node, &evidence.target, false) {
                continue;
            }
            match node.value().name() {
                "meta" if sd || ieee => {
                    if let Some(value) = node.attr("content").and_then(|v| REFRESH.captures(v)) {
                        add(&value[1], Link::Publisher);
                    }
                }
                "a" if sd => add(node.attr("href").unwrap(), Link::Publisher),
                "object" if sd => add(node.attr("data").unwrap(), Link::Reader),
                "script" if sd => {
                    if let Some(value) = download_json(&node.text().collect::<String>()) {
                        add(&value, Link::Publisher);
                    }
                }
                "frame" | "iframe" if ieee => add(node.attr("src").unwrap(), Link::Reader),
                "frame"
                    if osa
                        && node
                            .prev_siblings()
                            .filter_map(ElementRef::wrap)
                            .any(|n| n.value().name() == "frame") =>
                {
                    add(node.attr("src").unwrap(), Link::Reader)
                }
                _ => {}
            }
        }
        if osa && let Some(value) = field(&base, "gotourl") {
            add(&value, Link::Publisher);
        }
    } else {
        for url in meta.into_iter().flatten() {
            add(url, Link::NewFile);
        }
        article_links(&html, &base, &evidence.target, &mut add);
    }
    // An article can hand off to a same-origin download page without
    // repeating its DOI. New document evidence is still checked above.
    history.verified_origin = own.then_some(origin);
    links.retain(|link| !excluded.contains(&link.get.url));
    Ok(links)
}

fn matches_doi(target: &Identifier, id: &Identifier) -> bool {
    match (target, id) {
        (Identifier::Biorxiv(a) | Identifier::Medrxiv(a), Identifier::Doi(b)) => a == b,
        (Identifier::Arxiv(a), Identifier::Doi(b)) => b == &format!("10.48550/arxiv.{a}"),
        _ => target == id,
    }
}

fn negative(text: &str) -> bool {
    [
        "supplement",
        "supporting information",
        "supporting-information",
        "supporting data",
        "supporting material",
        "supporting pdf",
        "appendix",
        "whole issue",
        "entire issue",
        "issue pdf",
        "other article",
    ]
    .iter()
    .any(|s| text.contains(s))
}

fn hidden(node: ElementRef<'_>) -> bool {
    static STYLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i-u)(?:^|;)\s*(?:display\s*:\s*none|visibility\s*:\s*(hidden|collapse)|opacity\s*:\s*0(?:[;\s]|$))\b")
            .unwrap()
    });
    node.attr("hidden").is_some()
        || node
            .attr("aria-hidden")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
        || node
            .attr("style")
            .is_some_and(|style| STYLE.is_match(style))
}

fn normalized(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn label(node: ElementRef<'_>) -> String {
    let mut visible = String::new();
    for child in node.descendants() {
        if let Some(text) = child.value().as_text()
            && !child.ancestors().filter_map(ElementRef::wrap).any(|a| {
                matches!(
                    a.value().name(),
                    "script" | "style" | "template" | "noscript"
                ) || hidden(a)
            })
        {
            visible.push_str(text);
        }
    }
    normalized(&format!(
        "{} {} {}",
        visible,
        node.attr("title").unwrap_or_default(),
        node.attr("aria-label").unwrap_or_default()
    ))
}

fn permitted(node: ElementRef<'_>, target: &Identifier, role: bool) -> bool {
    if !role && node.value().name() == "a" && negative(&label(node)) {
        return false;
    }
    std::iter::once(node)
        .chain(node.ancestors().filter_map(ElementRef::wrap))
        .all(|a| {
            let hints = format!(
                "{} {} {}",
                a.attr("class").unwrap_or_default(),
                a.attr("id").unwrap_or_default(),
                a.attr("title").unwrap_or_default()
            )
            .to_ascii_lowercase();
            !matches!(
                a.value().name(),
                "nav" | "aside" | "footer" | "template" | "noscript"
            ) && !matches!(a.attr("role"), Some("doc-bibliography" | "doc-endnotes"))
                && !hidden(a)
                && a.attr("data-related").is_none()
                && !["references", "related", "recommend"]
                    .iter()
                    .any(|s| hints.contains(s))
                && (role || !negative(&hints))
                && a.attr("data-doi")
                    .is_none_or(|raw| normalize_doi(raw).is_some_and(|id| matches_doi(target, &id)))
        })
}

fn download_json(text: &str) -> Option<String> {
    use struson::{
        json_path,
        reader::{JsonReader, JsonStreamReader},
    };
    let mut json = JsonStreamReader::new(text.as_bytes());
    json.seek_to(&json_path!["article", "pdfDownload", "urlMetadata"])
        .ok()?;
    json.next_string().ok()
}

fn eprint(text: &str, target: &Identifier, base: &Url) -> Option<String> {
    #[derive(Deserialize)]
    struct Citation {
        fields: Vec<(String, String)>,
    }
    let mut entries =
        serde_bibtex::de::Deserializer::from_str(text).into_iter_regular_entry::<Citation>();
    let fields = entries.next()?.ok()?.fields;
    if entries.next().is_some() {
        return None;
    }
    let mut result = None;
    for (name, value) in fields {
        if name.eq_ignore_ascii_case("doi") && normalize_doi(&value).as_ref() != Some(target) {
            return None;
        }
        if name.eq_ignore_ascii_case("eprint") {
            let path = base.join(&value).ok()?.path().to_ascii_lowercase();
            if result.is_some()
                || !(path.ends_with(".pdf")
                    || path.contains("/article-pdf/")
                    || path.contains("/doi/pdf/")
                    || path.contains("/doi/epdf/"))
            {
                return None;
            }
            result = Some(value);
        }
    }
    result
}

fn doi_path<'a>(url: &'a Url, target: &Identifier) -> Option<&'a str> {
    let (route, doi) = url.path().strip_prefix("/doi/")?.split_once('/')?;
    let decoded = percent_encoding::percent_decode_str(doi)
        .decode_utf8()
        .ok()?;
    (normalize_doi(&decoded).as_ref() == Some(target)).then_some(route)
}

fn article_links(html: &Html, base: &Url, target: &Identifier, add: &mut impl FnMut(&str, Link)) {
    let host = base.host_str().unwrap_or_default();
    let subdomain = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    let silver = matches!(
        host,
        "pubs.acs.org"
            | "pubs.aip.org"
            | "jamanetwork.com"
            | "pubs.geoscienceworld.org"
            | "academic.oup.com"
    ) || ["rupress.org", "ashpublications.org", "arvojournals.org"]
        .into_iter()
        .any(subdomain);
    let mut generic = HashSet::new();
    for node in html.select(&Selector::parse("a").unwrap()) {
        if !permitted(node, target, false) {
            continue;
        }
        let id = node.attr("id");
        if host == "jamanetwork.com"
            && id == Some("pdf-link")
            && let Some(url) = node.attr("data-article-url")
        {
            add(url, Link::Publisher);
        }
        let Some(href) = node.attr("href") else {
            continue;
        };
        let class = |name| {
            node.attr("class")
                .unwrap_or_default()
                .split_ascii_whitespace()
                .any(|c| c == name)
        };
        if discovery::atypon(base)
            && let Ok(url) = base.join(href)
            && url.host_str() == Some(host)
            && matches!(doi_path(&url, target), Some("pdf" | "epdf" | "pdfplus"))
        {
            add(href, Link::Publisher);
        }
        if silver && class("article-pdfLink")
            || subdomain("nature.com") && node.attr("data-track-action") == Some("download pdf")
            || matches!(host, "degruyterbrill.com" | "www.degruyterbrill.com")
                && class("downloadPdf")
            || matches!(host, "emerald.com" | "www.emerald.com") && class("intent_pdf_link")
            || optica(base) && id == Some("link-pdf")
            || subdomain("elifesciences.org")
                && label(node).contains("pdf")
                && node.ancestors().filter_map(ElementRef::wrap).any(|a| {
                    a.attr("class")
                        .unwrap_or_default()
                        .split_ascii_whitespace()
                        .any(|c| c == "article-download-list")
                })
        {
            add(href, Link::Publisher);
        }
        if node
            .ancestors()
            .filter_map(ElementRef::wrap)
            .any(|a| matches!(a.value().name(), "main" | "article"))
            && (node.attr("type") == Some("application/pdf")
                || matches!(
                    label(node).as_str(),
                    "pdf"
                        | "download pdf"
                        | "article pdf"
                        | "full text pdf"
                        | "download full text pdf"
                ))
        {
            generic.insert(href);
        }
    }
    if generic.len() == 1 {
        add(generic.into_iter().next().unwrap(), Link::NewFile);
    }
}
