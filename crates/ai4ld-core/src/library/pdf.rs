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
}

impl PdfPlatform {
    pub(crate) fn pii(id: &str) -> Option<Self> {
        static PII: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^[SB][0-9]{7}[0-9X][0-9]{7}[0-9X]$").unwrap());
        PII.is_match(id).then(|| Self::Pii(id.to_owned()))
    }

    pub(super) fn from_url(raw: &str) -> Option<Self> {
        let url = reqwest::Url::parse(raw).ok()?;
        let path = url.path();
        match url.host_str()? {
            "www.sciencedirect.com" | "sciencedirect.com" => {
                let id = path
                    .strip_prefix("/science/article/pii/")?
                    .split('/')
                    .next()?;
                Self::pii(id)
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
                let id = path
                    .strip_prefix("/document/")
                    .map(|id| id.trim_end_matches('/').to_string())
                    .or_else(|| {
                        url.query_pairs()
                            .find(|(k, _)| k == "arnumber")
                            .map(|(_, v)| v.into_owned())
                    })?;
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
            "web" => return self.value.pdf.as_deref().cloned(),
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

pub(super) fn eligible(target: &Identifier, raw: &str, draft: bool) -> bool {
    static DOI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"10\.\d{4,9}/[^?#&]+").unwrap());
    static EXTRA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(suppl|appendix|supporting|additional[-_ ]?file|[._/-](esm|mmc|moesm)\d*)")
            .unwrap()
    });
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    };
    let host = url.host_str().unwrap_or_default();
    if let Identifier::Pmcid(id) = target {
        let prefix = format!("/articles/{id}/");
        if host != "pmc.ncbi.nlm.nih.gov" || !url.path().starts_with(&prefix) {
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
    let decoded = percent_encoding::percent_decode_str(raw)
        .decode_utf8_lossy()
        .to_ascii_lowercase();
    if EXTRA.is_match(&decoded) {
        return false;
    }
    DOI.find_iter(&decoded).all(|m| {
        let mut id = m.as_str().trim_end_matches('/');
        if host == "academic.oup.com"
            && url.path().contains("/advance-article")
            && let Some(PdfPlatform::Resource(resource)) = PdfPlatform::from_url(raw)
        {
            id = id.strip_suffix(&format!("/{resource}")).unwrap_or(id);
        }
        [id, id.strip_suffix(".pdf").unwrap_or(id)]
            .iter()
            .any(|id| normalize_doi(id).as_ref() == Some(target))
    })
}
