use std::io;

#[tokio::main(flavor = "current_thread")]
pub async fn serve_gokb_sample() -> io::Result<()> {
    use crate::provider::{LOCAL, fixture};
    use std::fs;
    let root = crate::storage::home_dir()?;
    let (client, mut wire) = fixture::controlled(&crate::app_dir()?);
    assert!(LOCAL.set(client).is_ok());
    let service = crate::run::serve_inner();
    tokio::pin!(service);
    let mut index = 0;
    loop {
        let (request, reply) = tokio::select! {
            done = &mut service => return done,
            event = wire.recv() => event.unwrap(),
        };
        let url = request.url();
        assert_eq!(
            url.as_str().split_once('?').unwrap().0,
            "https://gokb.org/gokb/api/find"
        );
        assert_eq!(request.headers()["accept"], "application/json");
        assert!(!request.headers().contains_key("authorization"));
        let query = url
            .query_pairs()
            .collect::<std::collections::BTreeMap<_, _>>();
        fs::write(
            root.join(format!("query-{index}.json")),
            serde_json::to_vec(&query)?,
        )?;
        let body = fs::read(root.join(format!("response-{index}.json")))?;
        index += 1;
        let mut response = fixture::response(200, &body);
        let content_type = if root.join("wrong-type").exists() {
            "text/html"
        } else {
            "application/json;charset=utf-8"
        };
        response
            .headers
            .insert("content-type", content_type.parse().unwrap());
        let _ = reply.send(Ok(response));
    }
}
