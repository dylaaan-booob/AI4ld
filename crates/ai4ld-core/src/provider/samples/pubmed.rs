use super::{delayed_sequence, search_sample};
use crate::provider::{opencitations, pubmed};

pub fn pubmed_sample(app: &std::path::Path, session: uuid::Uuid) {
    search_sample(
        app,
        session,
        crate::library::search::Query::PubmedExact {
            pmid: vec!["123".into()],
            doi: vec![],
        },
        include_bytes!("pubmed.xml"),
    );
}

pub fn pubmed_keyword_sample(app: &std::path::Path, session: uuid::Uuid) -> uuid::Uuid {
    use crate::library::search::Query;
    let ids = br#"{"esearchresult":{"count":"2","retstart":"0","retmax":"2","idlist":["999","123"],"webenv":"fixture","querykey":"1"}}"#;
    let query = Query::PubmedKeyword(Box::new(pubmed::Keyword {
        search: "markers[ti]".into(),
        issn: None,
        from: None,
        to: None,
        limit: None,
    }));
    delayed_sequence(
        app,
        session,
        query,
        &[ids],
        include_bytes!("pubmed.xml"),
        || {},
    )
    .unwrap()
    .search_id
}

pub fn pubmed_elink_sample(
    app: &std::path::Path,
    session: uuid::Uuid,
    before_fetch: impl FnOnce(),
) -> crate::Result<crate::library::search::Summary> {
    let query = crate::library::search::Query::PubmedCitation {
        pmid: "35361970".into(),
        direction: opencitations::Direction::References,
        limit: None,
    };
    let links = br#"<eLinkResult><LinkSet><DbFrom>pubmed</DbFrom><IdList><Id>35361970</Id></IdList>
        <LinkSetDb><DbTo>pubmed</DbTo><LinkName>pubmed_pubmed_refs</LinkName>
        <Link><Id>123</Id></Link><Link><Id>999</Id></Link><Link><Id>123</Id></Link>
        </LinkSetDb></LinkSet></eLinkResult>"#;
    delayed_sequence(
        app,
        session,
        query,
        &[links],
        include_bytes!("pubmed.xml"),
        before_fetch,
    )
}
