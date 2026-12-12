use super::{delayed_sample, delayed_sequence, search_sample};
use crate::provider::{europe_pmc, openalex, opencitations, pages};

pub fn europe_pmc_sample(app: &std::path::Path, session: uuid::Uuid) {
    let query = crate::library::search::Query::EuropePmcExact {
        key: vec!["MED:12".into()],
    };
    search_sample(app,session,query,br#"{"hitCount":1,"resultList":{"result":[{"source":"MED","id":"12","pmid":"12","doi":"10.1234/Example","title":"Example","journalTitle":"Journal"}]}}"#)
}

pub fn europe_pmc_disputed_sample(app: &std::path::Path, session: uuid::Uuid) {
    let query = crate::library::search::Query::EuropePmcDoiExact {
        doi: vec!["10.1234/X".into()],
    };
    let body=br#"{"hitCount":2,"resultList":{"result":[
        {"source":"PPR","id":"PPR9","title":"Draft","doi":"10.1234/X"},
        {"source":"MED","id":"12","pmid":"12","title":"Article","doi":"10.1234/x","journalTitle":"Journal"}
    ]}}"#;
    let done = delayed_sample(app, session, query, body, || {}).unwrap();
    assert_eq!(done.valid, 2);
}

pub fn europe_pmc_citation_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    before_core: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    let query = crate::library::search::Query::EuropePmcCitation {
        seed: pages::TargetKey::Pmid("1".into()),
        direction: opencitations::Direction::References,
        limit: Some(2),
    };
    let facts = br#"{"request":{"source":"MED","id":"1","offSet":1,"pageSize":2},"hitCount":2,
        "referenceList":{"reference":[{"title":"Missing"},{"match":"N","doi":"10.1234/X"}]}}"#;
    let core = br#"{"hitCount":2,"resultList":{"result":[
        {"source":"PPR","id":"PPR9","title":"Draft","doi":"10.1234/X"},
        {"source":"MED","id":"12","title":"Paper","doi":"10.1234/x"}
    ]}}"#;
    delayed_sequence(app, session, query, &[facts], core, before_core)
}

pub fn europe_pmc_keyword_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    refresh: bool,
    before_response: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    use crate::library::search::Query;
    let query = Query::EuropePmcKeyword(Box::new(europe_pmc::Keyword {
        scope: openalex::Scope::Journal {
            source_id: None,
            issn: refresh.then(|| vec!["00368075".into()]),
        },
        search: Some("TITLE:Brain".into()),
        from: None,
        to: None,
        limit: Some(1),
    }));
    let mut article = serde_json::json!({"source":"MED","id":"12","pmid":"12","title":"Brain","journalInfo":{"journal":{"title":"Science","issn":"0036-8075","essn":"1095-9203"}}});
    if refresh {
        article["abstractText"] = "New abstract".into();
    }
    let body = serde_json::json!({"hitCount":1,"resultList":{"result":[article]}});
    delayed_sample(
        app,
        session,
        query,
        body.to_string().as_bytes(),
        before_response,
    )
}

pub fn medical_declarations_sample(app: &std::path::Path, session: uuid::Uuid) {
    let query = crate::library::search::Query::EuropePmcExact {
        key: vec!["PPR:PPR3".into()],
    };
    let body = br#"{"hitCount":1,"resultList":{"result":[{
        "source":"PPR","id":"PPR3","title":"Draft","pmid":"77",
        "commentCorrectionList":{"commentCorrection":[
            {"type":"Preprint of","source":"MED","id":"123","doi":"10.1234/Example"},
            {"type":"Preprint of","source":"PMC","id":"PMC456","doi":"10.1234/Example"}
        ]}
    }]}}"#;
    search_sample(app, session, query, body);
}
