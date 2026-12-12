use super::{delayed_sample, search_sample};
use crate::provider::arxiv;

pub fn arxiv_keyword_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    before_response: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    let query = crate::library::search::Query::ArxivKeyword(Box::new(arxiv::Keyword {
        category: Some("cs.LG".into()),
        limit: Some(1),
        ..Default::default()
    }));
    delayed_sample(app,session,query,br#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:os="http://a9.com/-/spec/opensearch/1.1/">
    <os:startIndex>0</os:startIndex><os:itemsPerPage>1</os:itemsPerPage><os:totalResults>2</os:totalResults>
    <entry><id>http://arxiv.org/abs/1706.03762v7</id><title>Updated sample</title>
    <published>2017-06-12T17:57:34Z</published><updated>2023-08-02T00:41:18Z</updated>
    <category term="cs.LG"/><author><name>Example</name></author></entry></feed>"#, before_response)
}

pub fn arxiv_sample(app: &std::path::Path, session: uuid::Uuid) {
    let query = crate::library::search::Query::ArxivExact {
        id: vec!["1706.03762v1".into()],
    };
    search_sample(app,session,query,br#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:os="http://a9.com/-/spec/opensearch/1.1/">
    <os:startIndex>0</os:startIndex><os:itemsPerPage>10</os:itemsPerPage><os:totalResults>1</os:totalResults>
    <entry><id>http://arxiv.org/abs/1706.03762v1</id><title>Sample</title>
    <published>2017-06-12T17:57:34Z</published><updated>2017-06-12T17:57:34Z</updated>
    <author><name>Example</name></author></entry></feed>"#);
}
