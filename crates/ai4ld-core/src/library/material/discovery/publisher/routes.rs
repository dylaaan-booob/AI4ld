//! Allfold 336f47f2 pdf_rules.py R001–R036 and R039. Host is a content
//! host observed for this publication, never a publisher name or DOI prefix.
use reqwest::Url;
use std::fmt::Write;

pub(super) type Route = (&'static str, String);

// Preserve valid escaped octets and DOI spelling, including multi-level paths.
pub(super) fn encode(value: &str, component: bool) -> String {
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

pub(super) fn template(article: &Url, doi: &str, journal: bool) -> Option<Route> {
    let host = article.host_str()?;
    let path = encode(doi, false);
    let component = encode(doi, true);
    let (rule, route) = match host {
        "link.springer.com" => ("R001", format!("/content/pdf/{component}.pdf")),
        "onlinelibrary.wiley.com" => ("R002", format!("/doi/pdfdirect/{path}?download=true")),
        "www.tandfonline.com" if journal => ("R003", format!("/doi/pdf/{path}")),
        "www.nejm.org" => ("R004", format!("/doi/pdf/{path}")),
        "journals.sagepub.com" => ("R005", format!("/doi/pdf/{path}")),
        "www.annualreviews.org" => ("R006", format!("/doi/pdf/{path}")),
        "www.frontiersin.org" => ("R007", format!("/articles/{path}/pdf")),
        "dl.acm.org" => ("R008", format!("/doi/pdf/{path}?download=true")),
        "projecteuclid.org" if journal => (
            "R009",
            format!("/journalArticle/Download?urlId={component}"),
        ),
        "arc.aiaa.org" => ("R010", format!("/doi/pdf/{path}")),
        "www.ajronline.org" => ("R011", format!("/doi/pdf/{path}?download=true")),
        "www.spiedigitallibrary.org" if journal => (
            "R012",
            format!("/journalArticle/Download?urlId={component}"),
        ),
        "www.spiedigitallibrary.org" => {
            ("R013", format!("/Proceedings/Download?urlId={component}"))
        }
        "www.science.org" => ("R014", format!("/doi/pdf/{path}")),
        "www.pnas.org" => ("R015", format!("/doi/pdf/{path}")),
        "pubs.rsna.org" => ("R016", format!("/doi/pdf/{path}?download=true")),
        "www.worldscientific.com" => ("R017", format!("/doi/pdf/{path}?download=true")),
        "journals.plos.org" if journal => {
            let slug = article.path_segments()?.next()?;
            if !matches!(
                slug,
                "plosone"
                    | "plosbiology"
                    | "plosmedicine"
                    | "ploscompbiol"
                    | "plosgenetics"
                    | "plospathogens"
                    | "plosntds"
                    | "plosclimate"
                    | "ploswater"
                    | "plosglobpublichealth"
                    | "plosdigitalhealth"
                    | "ploscomplexsystems"
                    | "plosmentalhealth"
            ) {
                return None;
            }
            (
                "R018",
                format!("/{slug}/article/file?id={component}&type=printable"),
            )
        }
        "epubs.siam.org" | "www.liebertpub.com" | "pubs.aiaa.org" if journal => {
            ("R039", format!("/doi/pdf/{path}"))
        }
        _ => return None,
    };
    Some((rule, format!("https://{host}{route}")))
}

use crate::library::PdfPlatform;
use regex::Regex;
use std::sync::LazyLock;

pub(super) fn identified(article: &Url, id: &PdfPlatform) -> Vec<Route> {
    let host = article.host_str().unwrap_or_default();
    match (host, id) {
        (
            "www.sciencedirect.com" | "sciencedirect.com" | "linkinghub.elsevier.com",
            PdfPlatform::Pii(pii),
        ) => {
            let origin = if host == "linkinghub.elsevier.com" {
                if PdfPlatform::from_url(article.as_str()).as_ref() != Some(id) {
                    return vec![];
                }
                "https://www.sciencedirect.com".into()
            } else {
                article.origin().ascii_serialization()
            };
            let base = format!("{origin}/science/article/pii/{pii}/pdfft");
            vec![("R024", format!("{base}?download=true")), ("R024", base)]
        }
        ("www.cell.com", PdfPlatform::Cell(pii)) => {
            vec![("R023", format!("https://{host}/action/showPdf?pii={pii}"))]
        }
        ("ieeexplore.ieee.org", PdfPlatform::Ieee(number)) => vec![
            (
                "R025",
                format!("https://{host}/stampPDF/getPDF.jsp?tp=&arnumber={number}&ref="),
            ),
            (
                "R025",
                format!("https://{host}/stamp/stamp.jsp?tp=&arnumber={number}"),
            ),
        ],
        ("academic.oup.com", PdfPlatform::Resource(id)) => vec![(
            "R020",
            format!(
                "https://{host}/Citation/Download?resourceId={id}&resourceType=3&citationFormat=2"
            ),
        )],
        ("www.jstor.org", PdfPlatform::Jstor(id)) => {
            vec![("R022", format!("https://{host}/stable/pdfplus/{id}.pdf"))]
        }
        _ => vec![],
    }
}

pub(super) fn transform(article: &Url) -> Option<Route> {
    static OLD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(/[^/]+/journal/(?:[^/]+/)+)(?:full|abs)/([^/]+)\.html$").unwrap()
    });
    static IOP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^/(?:article/10\.[0-9]{4,9}/.+|[0-9]{4}-[0-9]{3}[0-9X]/[0-9]+/[0-9]+/[^/]+)$")
            .unwrap()
    });
    static APS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^/([a-z][a-z0-9-]*)/abstract/(10\.[0-9]{4,9}/.+)$").unwrap());
    static JMLR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^/papers/v([0-9]+)/([A-Za-z0-9_-]+)\.html$").unwrap());
    static PMLR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^/v([0-9]+)/([A-Za-z0-9_-]+)\.html$").unwrap());
    let path = article.path();
    let article_doi = |prefix: &str, dest: &str| {
        let doi = path.strip_prefix(prefix)?;
        crate::library::normalize_doi(doi)?;
        Some(format!("{dest}{doi}"))
    };
    let (rule, path) = match article.host_str()? {
        "www.nature.com" | "www.palgrave-journals.com" => {
            let m = OLD.captures(path)?;
            ("R028", format!("{}pdf/{}.pdf", &m[1], &m[2]))
        }
        "iopscience.iop.org" => {
            let path = path.trim_end_matches('/');
            let base = path
                .strip_suffix("/meta")
                .or_else(|| path.strip_suffix("/pdf"))
                .unwrap_or(path);
            if !IOP.is_match(base) {
                return None;
            }
            ("R029", format!("{base}/pdf"))
        }
        "journals.aps.org" => {
            let m = APS.captures(path)?;
            ("R030", format!("/{}/pdf/{}", &m[1], &m[2]))
        }
        "ascopubs.org" => ("R031", article_doi("/doi/full/", "/doi/pdfdirect/")?),
        "www.ahajournals.org" | "ahajournals.org" => {
            ("R032", article_doi("/doi/reader/", "/doi/pdf/")?)
        }
        "journals.healio.com" => ("R033", article_doi("/doi/epdf/", "/doi/pdf/")?),
        "journals.uchicago.edu" => ("R034", article_doi("/doi/full/", "/doi/pdf/")?),
        "jmlr.org" | "www.jmlr.org" => {
            let m = JMLR.captures(path)?;
            (
                "R035",
                format!("/papers/volume{1}/{0}/{0}.pdf", &m[2], &m[1]),
            )
        }
        "proceedings.mlr.press" => {
            let m = PMLR.captures(path)?;
            ("R036", format!("/v{1}/{0}/{0}.pdf", &m[2], &m[1]))
        }
        _ => return None,
    };
    let mut url = article.clone();
    url.set_path(&path);
    url.set_fragment(None);
    Some((rule, url.into()))
}
