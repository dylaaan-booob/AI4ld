use super::search_sample;

pub fn crossref_sample(app: &std::path::Path, session: uuid::Uuid) {
    search_sample(app,session,crate::library::search::Query::CrossrefExact{doi:vec!["10.1234/example".into()]},br#"{"status":"ok","message-type":"work","message":{"DOI":"10.1234/Example","type":"journal-article","title":["Example"]}}"#);
}
