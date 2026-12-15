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
