use ai4ld_core::{
    browser::{BrowserClient, task::*, transfer::*},
    library::{completion::web::Article, material::*},
    run,
};
use std::{env, path::Path};

#[tokio::test]
#[ignore = "isolated desktop material acquisition"]
async fn original_action() {
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let paper = super::admit_recovery_record();
    assert!(paper.bibliography.abstract_text.is_none());
    let client = BrowserClient::existing().await.unwrap();
    let task = client.begin_task().await.unwrap();
    let page = client.new_task_page(task).await.unwrap();
    let origin = env::var("AI4LD_TEST_URL").unwrap();
    let action = client
        .start_page_action(page, TaskAction::Navigate(format!("{origin}/article")))
        .await
        .unwrap();
    let doc = client.wait_page_action(action).await.unwrap();
    let request = |target: &str| BodyDownload {
        article: Article::current(&paper),
        paper_id: paper.paper_id,
        version: Some("published".into()),
        source: Source::Native(Native {
            page,
            document: doc.document.clone(),
            selector: format!("form[target=\"{target}\"] button"),
            url: format!("{origin}/deliver/fulltext/micro/issue/body.pdf"),
            method: "POST".into(),
            target: target.into(),
        }),
    };
    let id = Uuid::new_v4();
    let body = request("body");
    let result = tokio::task::spawn_blocking(move || {
        run::submit_body(id, body).unwrap();
        run::wait_material(id).unwrap()
    })
    .await
    .unwrap();
    assert_eq!(result.state, State::Succeeded, "{result:?}");
    assert!(result.writer_closed && result.settled);
    println!("associated {id}");
    let mut popup = request("_blank");
    let lib = ai4ld_core::library::Library::local().unwrap();
    let ai4ld_core::library::Admission::Created(record) = lib
        .admit(ai4ld_core::library::Publication {
            title: Some("Another article"),
            doi: Some("10.1234/popup"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    popup.paper_id = record.paper_id;
    popup.article = Article::current(&record);
    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let mut seen = None;
        let result = lib.download_body(Uuid::new_v4(), popup, |response| {
            let mut body = String::new();
            response.file.read_to_string(&mut body).unwrap();
            seen = Some((response.response.status, body));
        });
        assert!(result.is_err());
        assert_eq!(seen, Some((200, r#"{"next":"article"}"#.into())));
    })
    .await
    .unwrap();
    client.finish_task(task).await.unwrap();
    client.wait_task_end(task).await.unwrap();
}
