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
    pub elsevier: Option<&'a str>,
    pub elsevier_pdf: bool,
    pub wiley: Option<&'a str>,
    pub wiley_tdm: bool,
    pub aps: Option<&'a str>,
    pub aps_authorized: bool,
    pub aps_oa: bool,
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
