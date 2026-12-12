use super::search_sample;

pub fn pmlr_sample(app: &std::path::Path, session: uuid::Uuid) {
    let query = crate::library::search::Query::PmlrExact {
        article: vec!["pmlr-v300-example26a".into()],
    };
    search_sample(app,session,query,br#"<html><head>
    <meta name="citation_publisher" content="PMLR">
    <meta name="citation_title" content="Example">
    <meta name="citation_author" content="Alice Green">
    <meta name="citation_conference_title" content="Example Conference">
    <meta name="citation_abstract_html_url" content="https://proceedings.mlr.press/v300/example26a.html">
    <meta name="citation_doi" content="10.1234/example">
    </head><body><code id="bibtex">@InProceedings{pmlr-v300-example26a,
       title={Example}, author={Green, Alice}, booktitle={Example Conference},
       volume={300}, publisher={PMLR}, url={https://proceedings.mlr.press/v300/example26a.html}
    }</code></body></html>"#);
}
