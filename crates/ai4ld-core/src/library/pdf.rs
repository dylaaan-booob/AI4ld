use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfCoverage {
    Found,
    Missing,
    Partial,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfPlatform {
    Pii(String),
    Ieee(String),
    Resource(String),
    Cell(String),
    Jstor(String),
}

impl PdfPlatform {
    pub(crate) fn pii(id: &str) -> Option<Self> {
        static PII: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^[SB][0-9]{7}[0-9X][0-9]{7}[0-9X]$").unwrap());
        PII.is_match(id).then(|| Self::Pii(id.to_owned()))
    }

    pub(crate) fn from_url(raw: &str) -> Option<Self> {
        let url = reqwest::Url::parse(raw).ok()?;
        let decoded = percent_encoding::percent_decode_str(url.path())
            .decode_utf8()
            .ok()?;
        let path = decoded.as_ref();
        let field = |name: &str| {
            let mut values = url.query_pairs().filter(|(k, _)| k == name);
            let value = values.next()?.1.into_owned();
            values.next().is_none().then_some(value)
        };
        match url.host_str()? {
            "www.sciencedirect.com" | "sciencedirect.com" => {
                Self::pii(path.split_once("/pii/")?.1.split('/').next()?)
            }
            "pdf.sciencedirectassets.com" => {
                Self::pii(path.split_once("/1-s2.0-")?.1.strip_suffix("/main.pdf")?)
            }
            "linkinghub.elsevier.com" if url.scheme() == "https" && url.port().is_none() => {
                Self::pii(path.strip_prefix("/retrieve/pii/")?.trim_end_matches('/'))
            }
            "www.cell.com" => {
                static CELL: LazyLock<Regex> = LazyLock::new(|| {
                    Regex::new(r"^[SB][0-9]{4}-[0-9]{4}\([0-9]{2}\)[0-9]{5}-[0-9X]$").unwrap()
                });
                let id = if path == "/action/showPdf" {
                    field("pii")?
                } else {
                    let (_, article) = path.strip_prefix('/')?.split_once('/')?;
                    article
                        .strip_prefix("fulltext/")
                        .or_else(|| article.strip_prefix("pdfExtended/"))?
                        .trim_end_matches('/')
                        .to_owned()
                };
                CELL.is_match(&id).then_some(Self::Cell(id))
            }
            "www.jstor.org" => {
                static STABLE: LazyLock<Regex> =
                    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._()/-]*$").unwrap());
                let path = path.strip_prefix("/stable/")?.trim_end_matches('/');
                let id = if let Some(file) = path
                    .strip_prefix("pdfplus/")
                    .or_else(|| path.strip_prefix("pdf/"))
                {
                    file.strip_suffix(".pdf")?
                } else {
                    path
                };
                (STABLE.is_match(id)
                    && !id.split('/').any(|p| matches!(p, "" | "." | ".."))
                    && uuid::Uuid::parse_str(id).is_err())
                .then(|| Self::Jstor(id.to_owned()))
            }
            "academic.oup.com" | "pubs.acs.org" => {
                if path.trim_end_matches('/') == "/Citation/Download" {
                    let values = |name: &str| {
                        url.query_pairs()
                            .filter(|(k, _)| k == name)
                            .map(|(_, v)| v.into_owned())
                            .collect::<Vec<_>>()
                    };
                    let ids = values("resourceId");
                    let [id] = ids.as_slice() else { return None };
                    return (values("resourceType") == ["3"]
                        && (1..=16).contains(&id.len())
                        && id.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| Self::Resource(id.clone()));
                }
                if url.host_str() != Some("academic.oup.com") {
                    return None;
                }
                static ARTICLE: LazyLock<Regex> = LazyLock::new(|| {
                    Regex::new(
                    r"^/[^/]+/(?:article(?:-abstract)?/[^/]+/[^/]+/[^/]+|advance-article(?:-abstract)?/doi/10\.\d{4,9}/.+)/([0-9]{1,16})/?$"
                ).unwrap()
                });
                Some(Self::Resource(ARTICLE.captures(path)?[1].into()))
            }
            "ieeexplore.ieee.org" => {
                let id = if matches!(
                    path,
                    "/xpl/documentDetails.jsp" | "/stamp/stamp.jsp" | "/stampPDF/getPDF.jsp"
                ) {
                    field("arnumber")?
                } else {
                    let id = path.strip_prefix("/document/")?.trim_end_matches('/');
                    if url.query_pairs().any(|(k, v)| k == "arnumber" && v != id) {
                        return None;
                    }
                    id.to_owned()
                };
                ((1..=16).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()))
                    .then_some(Self::Ieee(id))
            }
            _ => None,
        }
    }
}

/// The provider and native record_id identify where to repeat the observation.
/// For the web this is the article entry, never the current browser context.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PdfDiscoveryFacts {
    pub platform: Option<PdfPlatform>,
    pub source: Observation,
    pub target: Identifier,
    pub revision: Option<Revision>,
    pub locations: Vec<Location>,
    pub limitations: Vec<String>,
    pub coverage: PdfCoverage,
}

impl Fact<Discovery> {
    pub fn pdf_discovery(&self) -> Option<PdfDiscoveryFacts> {
        let source = self.source.as_ref()?;
        let target = match source.provider.as_str() {
            "web" | "API03" | "API04" | "API09" => return self.value.pdf.as_deref().cloned(),
            "pmlr" => Identifier::Pmlr(source.record_id.clone()),
            "handle" | "crossref" => normalize_doi(&source.record_id)?,
            "openalex" => {
                let work = self.value.openalex.as_ref()?;
                let position = work.positions.get(work.selected?)?;
                if !position.conflicting_dois.is_empty() {
                    return None;
                }
                Identifier::Doi(position.doi.clone()?)
            }
            _ => return None,
        };
        let mut limitations: Vec<_> = self
            .value
            .gaps
            .iter()
            .filter(|s| {
                matches!(
                    s.as_str(),
                    "locations"
                        | "location_doi"
                        | "landing_page_url"
                        | "pdf_url"
                        | "alternative-id"
                        | "refresh_crossref"
                        | "link"
                        | "resource.primary.URL"
                        | "URL"
                        | "citation_pdf_url"
                )
            })
            .cloned()
            .collect();
        let platform = self
            .value
            .locations
            .iter()
            .filter(|l| {
                l.target.as_ref() == Some(&target)
                    && l.kind == LinkKind::Landing
                    && suitable(&target, &l.url, false)
            })
            .find_map(|l| PdfPlatform::from_url(&l.url))
            .or_else(|| self.value.alternative_ids.first().map(|(_, id)| id.clone()));
        let draft = matches!(
            self.value.raw_type.as_deref(),
            Some("preprint" | "posted-content")
        ) || self.value.version.as_deref() == Some("submittedVersion");
        let locations: Vec<_> = self
            .value
            .locations
            .iter()
            .filter(|l| l.target.as_ref() == Some(&target) && l.kind != LinkKind::Other)
            .filter(|l| {
                let version = match l.version.as_deref() {
                    Some("vor" | "publishedVersion" | "am" | "acceptedVersion") => !draft,
                    Some("submittedVersion" | "sm") => draft,
                    None | Some("unspecified" | "unknown") => true,
                    _ => false,
                };
                if version
                    && suitable(&target, &l.url, draft)
                    && PdfPlatform::from_url(&l.url)
                        .is_none_or(|id| platform.as_ref().is_none_or(|p| *p == id))
                {
                    return true;
                }
                if !limitations.iter().any(|s| s == "excluded_location") {
                    limitations.push("excluded_location".into());
                }
                false
            })
            .cloned()
            .collect();
        let coverage = if !limitations.is_empty() {
            PdfCoverage::Partial
        } else if locations.iter().any(|l| l.kind == LinkKind::Pdf) {
            PdfCoverage::Found
        } else {
            PdfCoverage::Missing
        };
        Some(PdfDiscoveryFacts {
            platform,
            source: source.clone(),
            target,
            revision: None,
            locations,
            limitations,
            coverage,
        })
    }
}

pub(super) fn suitable(target: &Identifier, raw: &str, draft: bool) -> bool {
    crate::provider::stable_url(raw).is_some() && eligible(target, raw, draft)
}

pub(crate) fn eligible(target: &Identifier, raw: &str, draft: bool) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    if let Identifier::Pmcid(id) = target
        && (url.host_str() != Some("pmc.ncbi.nlm.nih.gov")
            || !url.path().starts_with(&format!("/articles/{id}/")))
    {
        return false;
    }
    eligible_copy(target, &url, draft)
}

// A repository copy with independent record evidence need not be hosted by PMC.
pub(super) fn eligible_copy(target: &Identifier, url: &reqwest::Url, draft: bool) -> bool {
    static DOI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"10\.[0-9]{4,9}/").unwrap());
    static EXTRA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(suppl|appendix|supporting|additional[-_ ]?file|/issue/(complete|full)[._/-]|[._/-](esm|mmc|moesm)\d*)")
            .unwrap()
    });
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    };
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    if !draft && matches!(host, "europepmc.org" | "www.europepmc.org") {
        // Europe PMC serves preprints both under /article/PPR/... and
        // /articles/PPR123?pdf=render, including publisher redirects.
        let path = percent_encoding::percent_decode_str(url.path())
            .decode_utf8_lossy()
            .to_ascii_uppercase();
        let mut parts = path.trim_start_matches('/').split('/');
        if matches!(parts.next(), Some("ARTICLE" | "ARTICLES"))
            && parts.next().is_some_and(|id| id.starts_with("PPR"))
        {
            return false;
        }
    }
    if host == "arxiv.org" || host.ends_with(".arxiv.org") {
        let path = url.path();
        let Some(key) = path
            .strip_prefix("/pdf/")
            .or_else(|| path.strip_prefix("/abs/"))
        else {
            return false;
        };
        let key = key.strip_suffix(".pdf").unwrap_or(key);
        return draft
            && arxiv_id(key).is_some()
            && normalize_doi(&format!("10.48550/arxiv.{key}")).as_ref() == Some(target);
    }
    if !draft
        && ["biorxiv.org", "medrxiv.org"]
            .iter()
            .any(|h| host == *h || host.ends_with(&format!(".{h}")))
    {
        return false;
    }
    let decoded = percent_encoding::percent_decode_str(url.path()).collect::<Vec<_>>();
    let lower = String::from_utf8_lossy(&decoded).to_ascii_lowercase();
    if EXTRA.is_match(&lower) {
        return false;
    }
    // Query context (for example ref=other-doi) cannot name the article.
    // Compare one decoded layer without ever rebuilding the request URL.
    let matches_id = |id: &[u8]| {
        let Identifier::Doi(target) = target else {
            return false;
        };
        let expected = percent_encoding::percent_decode_str(target).collect::<Vec<_>>();
        match (std::str::from_utf8(id), std::str::from_utf8(&expected)) {
            (Ok(a), Ok(b)) => {
                caseless::default_case_fold_str(a) == caseless::default_case_fold_str(b)
            }
            _ => id.eq_ignore_ascii_case(&expected),
        }
    };
    for (key, value) in url.query_pairs() {
        let key = key.to_ascii_lowercase();
        if matches!(key.as_str(), "doi" | "id" | "urlid")
            && DOI.is_match(&value)
            && !matches_id(value.as_bytes())
        {
            return false;
        }
        if matches!(
            key.as_str(),
            "type" | "file" | "filename" | "attachment" | "role"
        ) && (EXTRA.is_match(&value.to_ascii_lowercase())
            || (matches!(key.as_str(), "type" | "role") && value.eq_ignore_ascii_case("dataset"))
            || (host == "journals.plos.org" && value == "manuscript"))
        {
            return false;
        }
    }
    let Some(start) = DOI.find(&lower) else {
        return true;
    };
    let Some(id) = decoded.get(start.start()..) else {
        return false;
    };
    if matches_id(id) {
        return true;
    }
    let id = id.strip_suffix(b"/").unwrap_or(id);
    if matches_id(id) || id.strip_suffix(b".pdf").is_some_and(matches_id) {
        return true;
    }
    match host {
        "academic.oup.com" if url.path().contains("/advance-article") => {
            let Some(PdfPlatform::Resource(resource)) = PdfPlatform::from_url(url.as_str()) else {
                return false;
            };
            id.strip_suffix(format!("/{resource}").as_bytes())
                .is_some_and(matches_id)
        }
        "www.frontiersin.org" | "iopscience.iop.org" => id
            .strip_suffix(b"/pdf")
            .or_else(|| id.strip_suffix(b"/meta"))
            .is_some_and(matches_id),
        "link.springer.com" => id.strip_suffix(b"_reference.pdf").is_some_and(matches_id),
        _ => false,
    }
}
