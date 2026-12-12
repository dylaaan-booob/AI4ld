use serde_json::{Value, json};
pub(crate) const EARLY: &str = "10.26434/chemrxiv.5901226.v1";
pub(crate) const LATE: &str = "10.26434/chemrxiv.5901226.v3";

// Reduced Crossref works responses. No native version or first-posting assertion.
pub(crate) fn early() -> Value {
    json!({"DOI":EARLY, "type":"posted-content", "subtype":"preprint", "title":["Early"],
        "abstract":"Early results", "posted":{"date-parts":[[2018,2,19]]}, "relation":{},
        "URL":format!("https://doi.org/{EARLY}")})
}

pub(crate) fn late() -> Value {
    json!({"DOI":LATE, "type":"posted-content", "subtype":"preprint", "title":["Later"],
        "posted":{"date-parts":[[2019,3,28]]}, "URL":format!("https://doi.org/{LATE}"),
        "relation":{"has-version":[{"id-type":"doi","id":EARLY,"asserted-by":"object"}],
        "is-preprint-of":[{"id-type":"doi","id":"10.1021/acsinfecdis.9b00099","asserted-by":"subject"}]}})
}

// Europe PMC core PPR members have individual keys, with a DOI only on the current record.
pub(crate) fn ppr(later: bool) -> Value {
    let (id, number, doi, posted) = if later {
        ("PPR97325", 3, LATE, "2019-03-28")
    } else {
        ("PPR36064", 1, EARLY, "2018-02-19")
    };
    json!({"source":"PPR","id":id,"versionNumber":number,"doi":doi,"title":id,
    "firstPublicationDate":posted,
    "versionList":{"version":[
        {"id":"PPR36064","source":"PPR","versionNumber":1,"firstPublishDate":"2018-02-19"},
        {"id":"PPR97290","source":"PPR","versionNumber":2,"firstPublishDate":"2019-03-11"},
        {"id":"PPR97325","source":"PPR","versionNumber":3,"firstPublishDate":"2019-03-28"}
    ]}})
}
