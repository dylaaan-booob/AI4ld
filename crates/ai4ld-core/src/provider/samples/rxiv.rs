use super::delayed_sample;
use crate::provider::rxiv;

pub fn rxiv_sample(app: &std::path::Path, session: uuid::Uuid, exact: bool) -> uuid::Uuid {
    use crate::library::search::Query;
    let server = rxiv::Server::Biorxiv;
    let doi = "10.1101/339747";
    let early = serde_json::json!({"server":"bioRxiv","doi":doi,"date":"2018-01-21","version":"1","category":"cell biology","authors":"Doe, Jane","title":"Early","published":"NA"});
    let (query, body) = if exact {
        (
            Query::RxivExact {
                server,
                doi: vec![doi.into()],
            },
            serde_json::json!({"messages":[{"status":"ok","category":"all"}],"collection":[early,{"server":"bioRxiv","doi":doi,"date":"2019-02-07","version":"2","category":"cell biology","title":"Revised","authors":"Doe, Jane","published":"10.1234/example"}]}),
        )
    } else {
        (
            Query::RxivInterval(rxiv::Interval {
                server,
                from: "2018-01-01".into(),
                to: "2018-01-21".into(),
                category: Some("cell_biology".into()),
                limit: None,
            }),
            serde_json::json!({"messages":[{"status":"ok","interval":"2018-01-01:2018-01-21","category":"cell biology","count":1,"total":"1","cursor":0}],"collection":[early]}),
        )
    };
    delayed_sample(app, session, query, body.to_string().as_bytes(), || {})
        .unwrap()
        .search_id
}
