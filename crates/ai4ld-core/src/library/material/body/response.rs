//! Deterministic continuations of the current response. See Allfold
//! 336f47f2, pdf_responses.py and pdf-source-discovery.md F7.
use super::*;
use crate::{browser::transfer::Get, library::PdfPlatform};
use regex::Regex;
use reqwest::Url;
use scraper::{Html, Selector};
use std::sync::LazyLock;

pub(super) fn next(
    evidence: &BodyEvidence,
    response: &Response,
    file: &mut File,
) -> io::Result<Option<Get>> {
    if response.status != 200 || !evidence.accepts(&response.url) {
        return Ok(None);
    }
    let base = Url::parse(&response.url).unwrap();
    let Some(PdfPlatform::Pii(id)) = PdfPlatform::from_url(base.as_str()) else {
        return Ok(None);
    };
    if !matches!(
        base.path()
            .strip_prefix(&format!("/science/article/pii/{id}/")),
        Some("pdfft" | "pdf")
    ) {
        return Ok(None);
    }
    let mut bytes = vec![];
    file.read_to_end(&mut bytes)?;
    let html = Html::parse_document(&String::from_utf8_lossy(&bytes));
    static REFRESH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^\s*[0-9]+(?:\.[0-9]+)?\s*;\s*[Uu][Rr][Ll]\s*=\s*['"]?([^'"]+)['"]?\s*$"#).unwrap()
    });
    Ok(html
        .select(&Selector::parse("meta[http-equiv=refresh i]").unwrap())
        .find_map(|m| {
            let value = REFRESH.captures(m.attr("content")?)?;
            let url = base.join(value[1].trim()).ok()?;
            (evidence.accepts(url.as_str()) && url != base).then(|| Get {
                url: url.into(),
                referer: Some(base.to_string()),
                ..Default::default()
            })
        }))
}
