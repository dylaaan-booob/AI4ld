//! Conditional publisher services (Allfold 336f47f2 pdf_http.py and
//! body-stream.cjs). API grants do not follow from an institutional session.
use crate::{browser::transfer::Get, library::PdfPlatform};
use reqwest::Url;
use std::fmt::Write;

// Preserve valid escaped octets and DOI spelling, including multi-level paths.
pub(crate) fn encode(value: &str, component: bool) -> String {
    let bytes = value.as_bytes();
    let mut out = String::new();
    for (i, &byte) in bytes.iter().enumerate() {
        if byte.is_ascii_alphanumeric()
            || b"~()*!.'-_".contains(&byte)
            || (!component && b"/:$&+,;=@".contains(&byte))
            || (byte == b'%'
                && bytes
                    .get(i + 1..i + 3)
                    .is_some_and(|p| p.iter().all(u8::is_ascii_hexdigit)))
        {
            out.push(byte as char);
        } else {
            write!(out, "%{byte:02X}").unwrap();
        }
    }
    out
}

/// Runtime-only capabilities, scoped to the current publication. No default
/// API credentials or entitlement are implied by the existence of a DOI.
#[derive(Default)]
pub struct Access<'a> {
    pub ieee: Option<&'a str>,
    pub ieee_doi_metadata: bool,
    pub springer: Option<&'a str>,
    pub elsevier: Option<&'a str>,
    pub elsevier_pdf: bool,
    pub wiley: Option<&'a str>,
    pub wiley_tdm: bool,
    pub aps: Option<&'a str>,
    pub aps_authorized: bool,
    pub aps_oa: bool,
    pub springer_in_press: bool,
    pub iop_doi_article: bool,
    pub aps_journal: Option<&'a str>,
    pub clinicalkey_access: bool,
    pub clinicalkey_ready: bool,
}

const ELSEVIER: &str = "X-ELS-APIKey";
const WILEY: &str = "Wiley-TDM-Client-Token";
const APS: &str = "X-API-Key";

pub(crate) fn header_allowed(name: &str, url: &Url) -> bool {
    let (host, prefix) = if name.eq_ignore_ascii_case(ELSEVIER) {
        ("api.elsevier.com", "/content/article/")
    } else if name.eq_ignore_ascii_case(WILEY) {
        ("api.wiley.com", "/onlinelibrary/tdm/v1/articles/")
    } else if name.eq_ignore_ascii_case(APS) {
        ("harvest.aps.org", "/v2/journals/articles/")
    } else {
        return true;
    };
    url.scheme() == "https"
        && url.port().is_none()
        && url.host_str() == Some(host)
        && url.path().starts_with(prefix)
}

impl Access<'_> {
    pub fn file(
        &self,
        host: &str,
        doi: Option<&str>,
        id: Option<&PdfPlatform>,
    ) -> Option<(&'static str, Get)> {
        let doi = doi.and_then(crate::library::doi_spelling);
        let (rule, url, auth) = match host {
            "www.sciencedirect.com" | "sciencedirect.com" | "www.cell.com" if self.elsevier_pdf => {
                let locator = if let Some(doi) = doi {
                    format!("doi/{}", encode(doi, true))
                } else {
                    let pii = match id? {
                        PdfPlatform::Pii(v)
                            if host != "www.cell.com" && PdfPlatform::pii(v).is_some() =>
                        {
                            v
                        }
                        PdfPlatform::Cell(v) if host == "www.cell.com" => v,
                        _ => return None,
                    };
                    format!("pii/{}", encode(pii, true))
                };
                (
                    "API06",
                    format!("https://api.elsevier.com/content/article/{locator}"),
                    Some((ELSEVIER, self.elsevier?)),
                )
            }
            "onlinelibrary.wiley.com" if self.wiley_tdm => (
                "API07",
                format!(
                    "https://api.wiley.com/onlinelibrary/tdm/v1/articles/{}",
                    encode(doi?, true)
                ),
                Some((WILEY, self.wiley?)),
            ),
            "journals.aps.org" if self.aps_oa || self.aps_authorized => (
                "API08",
                format!(
                    "https://harvest.aps.org/v2/journals/articles/{}",
                    encode(doi?, false)
                ),
                if self.aps_oa {
                    None
                } else {
                    Some((APS, self.aps?))
                },
            ),
            "link.springer.com" if self.springer_in_press => (
                "R019",
                format!(
                    "https://link.springer.com/content/pdf/{}_reference.pdf",
                    encode(doi?, false)
                ),
                None,
            ),
            "iopscience.iop.org" if self.iop_doi_article => (
                "R029",
                format!(
                    "https://iopscience.iop.org/article/{}/pdf",
                    encode(doi?, false)
                ),
                None,
            ),
            "journals.aps.org" => {
                let journal = self.aps_journal?;
                if !journal.starts_with(|c: char| c.is_ascii_lowercase())
                    || !journal
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                {
                    return None;
                }
                (
                    "R030",
                    format!(
                        "https://journals.aps.org/{journal}/pdf/{}",
                        encode(doi?, false)
                    ),
                    None,
                )
            }
            "www.clinicalkey.com" if self.clinicalkey_ready && self.clinicalkey_access => {
                let PdfPlatform::Pii(pii) = id? else {
                    return None;
                };
                PdfPlatform::pii(pii)?;
                (
                    "R026",
                    format!(
                        "https://www.clinicalkey.com/service/content/pdf/watermarked/1-s2.0-{pii}.pdf"
                    ),
                    None,
                )
            }
            _ => return None,
        };
        let mut headers = vec![("Accept".into(), "application/pdf".into())];
        if let Some((key, value)) = auth {
            if value.is_empty()
                || !header_allowed(key, &Url::parse(&url).ok()?)
                || reqwest::header::HeaderValue::from_str(value).is_err()
            {
                return None;
            }
            headers.push((key.into(), value.into()));
        }
        Some((
            rule,
            Get {
                url,
                headers,
                referer: None,
            },
        ))
    }
}

#[derive(Clone)]
pub struct Lookup {
    rule: &'static str,
    doi: String,
    url: Url,
}

impl std::fmt::Debug for Lookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.rule)
    }
}

impl Access<'_> {
    pub fn metadata(&self, host: &str, doi: &str) -> Option<Lookup> {
        let doi = crate::library::doi_spelling(doi)?;
        let (rule, mut url, name, key) = match host {
            "ieeexplore.ieee.org" if self.ieee_doi_metadata => {
                let mut url =
                    Url::parse("https://ieeexploreapi.ieee.org/api/v1/articles/doi").ok()?;
                url.path_segments_mut().ok()?.push(doi);
                ("API04", url, "apikey", self.ieee?)
            }
            "ieeexplore.ieee.org" => {
                let mut url =
                    Url::parse("https://ieeexploreapi.ieee.org/api/v1/search/articles").ok()?;
                url.query_pairs_mut().append_pair("doi", doi);
                ("API03", url, "apikey", self.ieee?)
            }
            "link.springer.com" => {
                let mut url = Url::parse("https://api.springernature.com/meta/v2/json").ok()?;
                url.query_pairs_mut()
                    .append_pair("q", &format!("doi:{doi}"));
                ("API09", url, "api_key", self.springer?)
            }
            _ => return None,
        };
        if key.trim().is_empty() {
            return None;
        }
        url.query_pairs_mut().append_pair(name, key);
        Some(Lookup {
            rule,
            url,
            doi: doi.to_owned(),
        })
    }
}

impl Lookup {
    pub(super) fn service(&self) -> &'static str {
        if self.rule == "API09" {
            "springer-metadata"
        } else {
            "ieee-metadata"
        }
    }
    pub(super) fn url(&self) -> Url {
        self.url.clone()
    }

    pub fn observation(&self, reply: super::Response) -> Option<crate::library::PdfDiscoveryFacts> {
        use crate::library::{
            LinkKind, Location, Observation, PdfCoverage, PdfDiscoveryFacts, normalize_doi, pdf,
        };
        if reply.status != 200 {
            return None;
        }
        let payload = serde_json::from_slice::<serde_json::Value>(&reply.body).ok()?;
        let target = normalize_doi(&self.doi)?;
        let springer = self.rule == "API09";
        let rows = payload[if springer { "records" } else { "articles" }].as_array()?;
        let mut facts = PdfDiscoveryFacts {
            source: Observation {
                provider: self.rule.into(),
                record_id: self.doi.clone(),
                observed_at: std::time::SystemTime::UNIX_EPOCH
                    .elapsed()
                    .ok()?
                    .as_millis() as u64,
            },
            target: target.clone(),
            platform: None,
            revision: None,
            locations: vec![],
            limitations: vec![],
            coverage: PdfCoverage::Missing,
        };
        let mut matched = false;
        for (row_index, row) in rows.iter().enumerate() {
            if row["doi"].as_str().and_then(normalize_doi).as_ref() != Some(&target) {
                continue;
            }
            matched = true;
            let mut add = |field: &str, index, url: Option<&str>| {
                if let Some(raw) = url
                    && pdf::eligible(&target, raw, false)
                {
                    facts.locations.push(Location {
                        target: Some(target.clone()),
                        kind: LinkKind::Pdf,
                        field: field.into(),
                        index,
                        url: raw.into(),
                        version: None,
                    });
                }
            };
            if springer {
                for (index, entry) in row["url"].as_array().into_iter().flatten().enumerate() {
                    if entry["format"]
                        .as_str()
                        .is_some_and(|f| f.eq_ignore_ascii_case("pdf"))
                    {
                        add("url.pdf", index, entry["value"].as_str());
                    }
                }
            } else {
                let number = &row["article_number"];
                if let Some(id) = number
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| number.as_u64().map(|n| n.to_string()))
                    && (1..=16).contains(&id.len())
                    && id.bytes().all(|b| b.is_ascii_digit())
                {
                    facts.platform.get_or_insert(PdfPlatform::Ieee(id));
                }
                add("pdf_url", row_index, row["pdf_url"].as_str());
            }
        }
        facts.locations.retain(|l| {
            PdfPlatform::from_url(&l.url)
                .is_none_or(|id| facts.platform.as_ref().is_none_or(|p| *p == id))
        });
        if !facts.locations.is_empty() {
            facts.coverage = PdfCoverage::Found
        }
        matched.then_some(facts)
    }
}

/// An authorised API06 request can return a JSON envelope instead of
/// the file. Its links carry no authority to reuse the API grant.
pub fn elsevier_pdf_links(
    target: &crate::library::Identifier,
    endpoint: &Url,
    bytes: &[u8],
) -> Vec<String> {
    use crate::library::{normalize_doi, pdf};
    if !header_allowed(ELSEVIER, endpoint) {
        return vec![];
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return vec![];
    };
    let core = &value["full-text-retrieval-response"]["coredata"];
    if core["prism:doi"].as_str().and_then(normalize_doi).as_ref() != Some(target) {
        return vec![];
    }
    core["link"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["@rel"] == "scidir-pdf")
        .filter_map(|entry| endpoint.join(entry["@href"].as_str()?).ok())
        .filter(|url| pdf::eligible(target, url.as_str(), false))
        .map(String::from)
        .collect()
}
