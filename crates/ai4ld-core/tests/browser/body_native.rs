use ai4ld_core::{
    browser::{BrowserClient, task::*, transfer::*},
    library::{completion::web::Article, material::*},
    run,
};
use std::{
    env,
    io::Read,
    path::Path,
    process::{Child, Command, Stdio},
};

// The test binary is not the CLI. Start the real runtime only after the
// document is ready so a slow renderer cannot exhaust its idle interval.
fn runtime() -> Child {
    let mut child = Command::new(env::var_os("AI4LD_TEST_CLI").unwrap())
        .arg("--execution-runtime")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdout.take().unwrap().read_exact(&mut [0]).unwrap();
    child
}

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
            selector: format!("form[method=post][target=\"{target}\"] button"),
            url: format!("{origin}/deliver/fulltext/micro/issue/body.pdf"),
            method: "POST".into(),
            target: target.into(),
        }),
    };
    let id = Uuid::new_v4();
    let body = request("body");
    let mut service = runtime();
    let result = tokio::task::spawn_blocking(move || {
        run::submit_body(id, body).unwrap();
        run::wait_material(id).unwrap()
    })
    .await
    .unwrap();
    assert_eq!(result.state, State::Succeeded, "{result:?}");
    assert!(result.writer_closed && result.settled);
    println!("associated {id}");
    assert!(service.wait().unwrap().success());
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
    let mut conflict = request("other");
    conflict.paper_id = record.paper_id;
    conflict.article = Article::current(&record);
    tokio::task::spawn_blocking(move || {
        let lib = ai4ld_core::library::Library::local().unwrap();
        assert!(
            lib.download_body(Uuid::new_v4(), conflict, |_| panic!())
                .is_err()
        );
    })
    .await
    .unwrap();
    let candidate = |case: &str, doc: &str| BodyDownload {
        article: Article::current(&record),
        paper_id: record.paper_id,
        version: None,
        source: Source::Native(Native {
            page,
            document: doc.into(),
            selector: format!("#{case}"),
            url: format!("{origin}/{case}"),
            method: "GET".into(),
            target: "body".into(),
        }),
    };
    tokio::task::spawn_blocking(move || {
        let mut seen = None;
        let result = lib.download_body(Uuid::new_v4(), popup, |response| {
            let mut body = String::new();
            response.file.read_to_string(&mut body).unwrap();
            assert_eq!(
                response
                    .redirects
                    .iter()
                    .map(|r| r.status)
                    .collect::<Vec<_>>(),
                [303]
            );
            assert!(
                response
                    .response
                    .url
                    .ends_with("/docserver/fulltext/micro/issue/body.pdf")
            );
            seen = Some((response.response.status, body));
        });
        assert!(result.is_err());
        assert_eq!(seen, Some((200, r#"{"next":"article"}"#.into())));
    })
    .await
    .unwrap();
    let transfer = |name| {
        let mut body = candidate(name, &doc.document);
        body.source = Source::Get(Get {
            url: format!("{origin}/{name}"),
            ..Default::default()
        });
        body
    };
    let requests = [
        transfer("rate"),
        candidate("limited", &doc.document),
        transfer("after"),
    ];
    tokio::task::spawn_blocking(move || {
        let lib = ai4ld_core::library::Library::local().unwrap();
        for request in requests {
            assert!(lib.download_body(Uuid::new_v4(), request, |_| {}).is_err());
        }
    })
    .await
    .unwrap();
    let request = candidate("duplicate", &doc.document);
    tokio::task::spawn_blocking(move || {
        let lib = ai4ld_core::library::Library::local().unwrap();
        let id = Uuid::new_v4();
        let paper = request.paper_id;
        let result = lib.download_body(id, request, |_| panic!());
        assert!(result.is_err(), "ambiguous native output accepted");
        assert!(lib.materials(paper).unwrap().items.is_empty());
    })
    .await
    .unwrap();
    let op = client
        .start_page_action(page, TaskAction::Navigate(format!("{origin}/article")))
        .await
        .unwrap();
    let fresh = client.wait_page_action(op).await.unwrap();
    assert_ne!(fresh.document, doc.document);
    let stale = candidate("inline", &doc.document);
    tokio::task::spawn_blocking(move || {
        let lib = ai4ld_core::library::Library::local().unwrap();
        assert!(
            lib.download_body(Uuid::new_v4(), stale, |_| panic!())
                .is_err()
        );
    })
    .await
    .unwrap();
    // GET replaces both layout-specific action queries with the same successful controls.
    let mut collision = candidate("collision?id=1", &fresh.document);
    let Source::Native(ref mut native) = collision.source else {
        unreachable!()
    };
    native.selector = ".collision".into();
    tokio::task::spawn_blocking(move || {
        let lib = ai4ld_core::library::Library::local().unwrap();
        let result = lib.download_body(Uuid::new_v4(), collision, |_| panic!());
        assert_eq!(
            result.unwrap_err().kind,
            ai4ld_core::ErrorKind::MaterialCopyFailed
        );
    })
    .await
    .unwrap();
    let mut request = candidate("inline", &fresh.document);
    let Source::Native(ref mut native) = request.source else {
        unreachable!()
    };
    native.target = "new-body".into();
    tokio::task::spawn_blocking(move || {
        let lib = ai4ld_core::library::Library::local().unwrap();
        let item = lib
            .download_body(Uuid::new_v4(), request, |_| panic!())
            .unwrap()
            .value;
        assert_eq!(std::fs::read(item.path.unwrap()).unwrap(), b"%PDF-inline");
    })
    .await
    .unwrap();
    assert_eq!(client.task_pages(task).await.unwrap().len(), 2);
    client.finish_task(task).await.unwrap();
    client.wait_task_end(task).await.unwrap();
}

#[tokio::test]
#[ignore = "isolated desktop material acquisition"]
async fn in_progress() {
    use ai4ld_core::library::{Admission, Library, Publication};
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let lib = Library::local().unwrap();
    let case = env::var("NATIVE_STOP").unwrap();
    let Admission::Created(paper) = lib
        .admit(Publication {
            title: Some("Long transfer"),
            doi: Some(&format!("10.1234/{case}")),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let client = BrowserClient::existing().await.unwrap();
    let task = client.begin_task().await.unwrap();
    let page = client.new_task_page(task).await.unwrap();
    let origin = env::var("AI4LD_TEST_URL").unwrap();
    let op = client
        .start_page_action(page, TaskAction::Navigate(format!("{origin}/long")))
        .await
        .unwrap();
    let doc = client.wait_page_action(op).await.unwrap();
    let id = Uuid::new_v4();
    let request = BodyDownload {
        article: Article::current(&paper),
        paper_id: paper.paper_id,
        version: None,
        source: Source::Native(Native {
            page,
            document: doc.document,
            selector: "#download".into(),
            url: format!("{origin}/slow"),
            method: "POST".into(),
            target: "_self".into(),
        }),
    };
    let mut service = runtime();
    tokio::task::spawn_blocking(move || run::submit_body(id, request).unwrap())
        .await
        .unwrap();
    loop {
        let status = lib.acquisition_status(id).unwrap();
        assert!(!status.settled, "{status:?}");
        if status.bytes > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
    assert!(client.finish_task(task).await.is_err());
    assert!(client.close_task_page(page).await.is_err());
    println!("in_progress {id} {}", service.id());
    let result = tokio::task::spawn_blocking(move || run::wait_material(id).unwrap())
        .await
        .unwrap();
    assert_eq!(service.wait().unwrap().success(), case != "lost");
    assert!(result.settled);
    if matches!(case.as_str(), "late" | "short" | "partial") {
        let expected = match case.as_str() {
            "late" => State::Succeeded,
            _ => State::Failed,
        };
        assert_eq!(result.state, expected, "{result:?}");
        assert_eq!(
            result.transfer,
            if case == "short" {
                Transfer::Failed
            } else {
                Transfer::Completed
            }
        );
        assert!(result.writer_closed);
        client.finish_task(task).await.unwrap();
        client.wait_task_end(task).await.unwrap();
        return;
    }
    assert!(result.material.is_none());
    if matches!(case.as_str(), "lost" | "crash") {
        assert_eq!(result.transfer, Transfer::Unconfirmed);
        assert_eq!(result.state, State::Unconfirmed);
        return;
    }
    assert_eq!(result.state, State::Cancelled, "{result:?}");
    assert_eq!(result.transfer, Transfer::Cancelled);
    assert!(result.writer_closed);
    if case == "cancel" {
        client.finish_task(task).await.unwrap();
        client.wait_task_end(task).await.unwrap();
    }
}

#[tokio::test]
#[ignore = "isolated desktop material recovery"]
async fn body_access() {
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let paper = super::admit_recovery_record();
    let origin = env::var("AI4LD_TEST_URL").unwrap();
    assert!(origin.starts_with("http://127.0.0.1:"));
    let client = BrowserClient::existing().await.unwrap();
    let mut owner = None;
    let source = if env::var_os("NATIVE_FORM").is_some() {
        let task = client.begin_task().await.unwrap();
        owner = Some(task);
        let page = client.new_task_page(task).await.unwrap();
        let nav = client
            .start_page_action(page, TaskAction::Navigate(format!("{origin}/article")))
            .await
            .unwrap();
        let doc = client.wait_page_action(nav).await.unwrap();
        Source::Native(Native {
            page,
            document: doc.document,
            selector: "#pdf".into(),
            url: format!("{origin}/form"),
            method: "POST".into(),
            target: "_self".into(),
        })
    } else {
        Source::Get(Get {
            url: format!("{origin}/pdf"),
            ..Default::default()
        })
    };
    let id = Uuid::new_v4();
    let request = BodyDownload {
        article: Article::current(&paper),
        paper_id: paper.paper_id,
        version: None,
        source,
    };
    let mut service = runtime();
    tokio::task::spawn_blocking(move || run::submit_body(id, request).unwrap())
        .await
        .unwrap();
    println!("submitted {id} {}", paper.paper_id);
    assert!(service.wait().unwrap().success());
    if let Some(owner) = owner {
        assert!(client.interventions(owner).await.unwrap().is_empty());
        client.finish_task(owner).await.unwrap();
        client.wait_task_end(owner).await.unwrap();
    }
}
