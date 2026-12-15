//! Deterministic continuations of the current response. See Allfold
//! 336f47f2, pdf_responses.py and pdf-source-discovery.md F7.
use super::*;
use crate::{browser::transfer::Get, library::PdfPlatform};
use regex::Regex;
use reqwest::Url;
use scraper::{Html, Selector};
use std::sync::LazyLock;

pub(super) struct Next {
    pub get: Get,
    pub reader: bool,
}

pub(super) fn next(
    evidence: &BodyEvidence,
    response: &Response,
    file: &mut File,
) -> io::Result<Option<Next>> {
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
        Regex::new(r#"^\s*[0-9]+(?:\.[0-9]+)?\s*;\s*[Uu][Rr][Ll]\s*=\s*['"]?([^'"]+)['"]?\s*$"#)
            .unwrap()
    });
    let selectors = Selector::parse(
        "meta[http-equiv=refresh i], .PdfEmbed > object[data], script[type='application/json']",
    )
    .unwrap();
    Ok(html.select(&selectors).find_map(|node| {
        let (value, reader) = match node.value().name() {
            "meta" => (
                REFRESH.captures(node.attr("content")?)?[1]
                    .trim()
                    .to_owned(),
                false,
            ),
            "object" => (node.attr("data")?.to_owned(), true),
            _ => {
                use struson::{
                    json_path,
                    reader::{JsonReader, JsonStreamReader},
                };
                let text = node.text().collect::<String>();
                let mut json = JsonStreamReader::new(text.as_bytes());
                json.seek_to(&json_path!["article", "pdfDownload", "urlMetadata"])
                    .ok()?;
                (json.next_string().ok()?, false)
            }
        };
        let url = base.join(&value).ok()?;
        (evidence.accepts(url.as_str()) && url != base).then(|| Next {
            get: Get {
                url: url.into(),
                referer: Some(base.to_string()),
                ..Default::default()
            },
            reader,
        })
    }))
}
