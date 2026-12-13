use ai4ld_core::browser::{BrowserClient, task::*};
use std::{env, io, path::Path, time::Duration};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

fn pause(stage: &str) {
    println!("sample {stage}");
    assert_ne!(io::stdin().read_line(&mut String::new()).unwrap(), 0);
}

async fn navigate(client: &BrowserClient, path: &str) -> (TaskPage, String) {
    let task = client.begin_task().await.unwrap();
    let page = client.new_task_page(task).await.unwrap();
    let url = env::var("AI4LD_TEST_URL").unwrap().replace("/paper", path);
    let op = client
        .start_page_action(page, TaskAction::Navigate(url))
        .await
        .unwrap();
    (page, client.wait_page_action(op).await.unwrap().document)
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn mixed_pages() {
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::existing().await.unwrap();
    let mut services = Vec::new();
    for i in 0..5 {
        let path = if i == 0 {
            "/entry".to_owned()
        } else {
            format!("/service{i}")
        };
        let (page, doc) = navigate(&client, &path).await;
        if i == 0 {
            pause("entry");
            let popup = async |expression: &str| {
                let op = client
                    .start_page_action(
                        page,
                        TaskAction::OpenPopup {
                            document: doc.clone(),
                            expression: expression.into(),
                        },
                    )
                    .await
                    .unwrap();
                client.wait_page_action(op).await.unwrap_err().to_string()
            };
            assert!(
                popup("document.querySelector('input').click()")
                    .await
                    .contains("未发起弹窗")
            );
            pause("chooser");
            assert!(
                popup("window.open('/abort')")
                    .await
                    .contains("弹窗创建中止")
            );
            pause("aborted");
        }
        let service = client
            .retain_service_page(Uuid::new_v4(), None, page, &doc)
            .await
            .unwrap();
        client.finish_task(page.task).await.unwrap();
        services.push((service, doc));
    }
    pause("retained");
    let mut pending = Vec::new();
    for i in 0..2 {
        let (page, doc) = navigate(&client, if i == 0 { "/popup" } else { "/pending" }).await;
        pending.push(
            client
                .request_intervention(page, &doc, &format!("访问 {}", i + 1), "等待确认")
                .await
                .unwrap(),
        );
    }
    let (active, active_doc) = navigate(&client, "/active").await;
    let (new, new_doc) = navigate(&client, "/new").await;
    let rejected = client
        .retain_service_page(Uuid::new_v4(), None, new, &new_doc)
        .await
        .unwrap_err();
    assert!(
        rejected.to_string().contains("用户页和服务页"),
        "{rejected}"
    );
    pause("ordinary");
    let waiting = client.begin_task().await.unwrap();
    let unavailable = client.new_task_page(waiting).await.unwrap_err();
    assert_eq!(
        unavailable.kind(),
        io::ErrorKind::WouldBlock,
        "{unavailable}"
    );
    assert!(client.task_pages(waiting).await.unwrap().is_empty());
    let open = |doc: &str, path: &str| TaskAction::OpenPopup {
        document: doc.into(),
        expression: format!("window.open('/{path}')"),
    };
    let (a, b) = tokio::join!(
        client.start_page_action(active, open(&active_doc, "a")),
        client.start_page_action(new, open(&new_doc, "b"))
    );
    for (op, suffix) in [(a.unwrap(), "/a"), (b.unwrap(), "/b")] {
        let popup = client.wait_page_action(op).await.unwrap().popup.unwrap();
        timeout(Duration::from_secs(3), async {
            loop {
                if client
                    .task_pages(popup.task)
                    .await
                    .unwrap()
                    .iter()
                    .any(|p| p.page == popup && p.address.ends_with(suffix) && p.document.is_some())
                {
                    break;
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    }
    pause(&format!("full {}", pending[0].page.id));
    let report = client.interventions(pending[0].page.task).await.unwrap();
    assert!(report[0].feedback.contains("弹窗容量不足"));
    let lost = client
        .start_page_action(
            new,
            TaskAction::Evaluate {
                document: new_doc,
                expression: "'capacity-renderer-lost'".into(),
            },
        )
        .await
        .unwrap();
    assert!(
        client
            .wait_page_action(lost)
            .await
            .unwrap_err()
            .to_string()
            .contains("渲染进程")
    );
    let error = client
        .start_page_action(active, open(&active_doc, "overflow"))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("弹窗容量不足"), "{error}");
    // Withdrawing the observer must not enqueue any future creation.
    let detached = client.begin_task().await.unwrap();
    let short = Duration::from_millis(150);
    assert!(
        timeout(short, client.wait_for_page_capacity(detached))
            .await
            .is_err()
    );
    let cancelled = client.begin_task().await.unwrap();
    let wait = client.wait_for_page_capacity(cancelled);
    tokio::pin!(wait);
    assert!(timeout(short, &mut wait).await.is_err());
    assert_eq!(
        client.cancel_task(cancelled).await.unwrap(),
        TaskStatus::Cancelled
    );
    assert!(timeout(short, wait).await.unwrap().is_err());

    let wait = client.wait_for_page_capacity(waiting);
    tokio::pin!(wait);
    assert!(timeout(short, &mut wait).await.is_err());
    client
        .request_intervention(active, &active_doc, "访问", "需要研究者")
        .await
        .unwrap();
    let blocked = timeout(Duration::from_secs(1), wait)
        .await
        .unwrap()
        .unwrap_err();
    assert!(blocked.to_string().contains("人工介入"), "{blocked}");
    assert_ne!(blocked.kind(), io::ErrorKind::WouldBlock);
    // The task closes both its pages, leaving ten in use. The next
    // cancellation makes one ordinary slot available, only after closure.
    client.finish_task(new.task).await.unwrap();
    client.wait_task_end(new.task).await.unwrap();
    let closing = &pending[0];
    let late = client
        .start_page_action(
            closing.page,
            TaskAction::Evaluate {
                document: closing.document.clone(),
                expression: "fetch('/wait').then(()=> 'late')".into(),
            },
        )
        .await
        .unwrap();
    pause("waiting");
    assert!(client.page_result(late).await.unwrap().is_none());
    assert_eq!(
        client.cancel_task(closing.page.task).await.unwrap(),
        TaskStatus::Cancelling
    );
    assert!(client.task_pages(closing.page.task).await.unwrap()[0].closing);
    assert!(
        timeout(short, client.wait_for_page_capacity(waiting))
            .await
            .is_err()
    );
    pause("closing");
    client.wait_for_page_capacity(waiting).await.unwrap();
    assert_eq!(
        client.task_status(closing.page.task).await.unwrap(),
        TaskStatus::Cancelled
    );
    assert_eq!(
        client.cancel_task(waiting).await.unwrap(),
        TaskStatus::Cancelled
    );
    assert!(client.new_task_page(waiting).await.is_err());
    assert!(client.task_pages(detached).await.unwrap().is_empty());
    client.new_task_page(detached).await.unwrap();
    assert_eq!(client.task_pages(detached).await.unwrap().len(), 1);
    assert!(client.new_task_page(detached).await.is_err());
    for request in pending.into_iter().skip(1) {
        assert_eq!(
            client.interventions(request.page.task).await.unwrap(),
            [request]
        );
    }
    for (service, doc) in services {
        assert_eq!(
            client
                .service_page(service.service)
                .await
                .unwrap()
                .unwrap()
                .document,
            Some(doc)
        );
    }
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn clear_session() {
    use ai4ld_core::browser::GetOutcome;
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::existing().await.unwrap();
    let url = env::var("AI4LD_TEST_URL").unwrap();
    let (page, doc) = navigate(&client, "/service").await;
    let service = client
        .retain_service_page(Uuid::new_v4(), None, page, &doc)
        .await
        .unwrap();
    client.finish_task(page.task).await.unwrap();
    let (pending, doc) = navigate(&client, "/pending-user").await;
    let request = client
        .request_intervention(pending, &doc, "访问文献", "请确认访问条件")
        .await
        .unwrap();
    let (active, doc) = navigate(&client, "/active").await;
    let mut ids = vec![page.id, pending.id, active.id];
    for _ in 0..5 {
        ids.push(client.new_task_page(active.task).await.unwrap().id);
    }
    let late = client
        .start_page_action(
            active,
            TaskAction::Evaluate {
                document: doc,
                expression: "fetch('/pending').then(()=> 'late')".into(),
            },
        )
        .await
        .unwrap();
    let waiting = client.begin_task().await.unwrap();
    assert_eq!(
        client.new_task_page(waiting).await.unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    let wait = client.wait_for_page_capacity(waiting);
    tokio::pin!(wait);
    let short = Duration::from_millis(100);
    assert!(timeout(short, &mut wait).await.is_err());
    let get = client
        .start_get(url.replace("/paper", "/slow"), 20)
        .await
        .unwrap();
    println!(
        "tasks {}",
        serde_json::json!([pending.task, active.task, waiting])
    );
    pause(&format!(
        "occupied {}",
        ids.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" ")
    ));
    assert_eq!(client.interventions(pending.task).await.unwrap(), [request]);
    assert_eq!(
        client
            .service_page(service.service)
            .await
            .unwrap()
            .unwrap()
            .page,
        service
    );
    assert!(client.page_result(late).await.unwrap().is_none());
    assert!(timeout(short, get.wait()).await.is_err());
    assert!(timeout(short, &mut wait).await.is_err());
    client.finish_task(waiting).await.unwrap();
    let replacement = client.begin_task().await.unwrap();
    let next = client.wait_for_page_capacity(replacement);
    tokio::pin!(next);
    assert!(timeout(short, &mut next).await.is_err());
    pause(&format!("changed {}", serde_json::json!(replacement)));
    assert_eq!(
        client.task_status(replacement).await.unwrap(),
        TaskStatus::Active
    );
    pause("confirm");
    assert!(
        timeout(Duration::from_secs(4), next)
            .await
            .unwrap()
            .is_err()
    );
    assert_eq!(
        client.task_status(replacement).await.unwrap(),
        TaskStatus::Cancelled
    );
    assert_eq!(
        client.task_status(active.task).await.unwrap(),
        TaskStatus::Cancelling
    );
    assert!(
        client
            .begin_task()
            .await
            .unwrap_err()
            .to_string()
            .contains("会话")
    );
    assert!(client.start_get(url.clone(), 50).await.is_err());
    assert!(matches!(get.wait().await.unwrap(), GetOutcome::Cancelled));
    assert!(client.page_result(late).await.is_err());
    println!("draining {}", active.id);
    for id in [pending.task, active.task] {
        assert_eq!(
            client.wait_task_end(id).await.unwrap(),
            TaskStatus::Cancelled
        );
    }
    assert!(
        client
            .service_page(service.service)
            .await
            .unwrap()
            .is_none()
    );
    let task = client.begin_task().await.unwrap();
    client.finish_task(task).await.unwrap();
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn session_restart() {
    use ai4ld_core::browser::GetOutcome;
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let service = Uuid::new_v4();
    let url = env::var("AI4LD_TEST_URL")
        .unwrap()
        .replace("/paper", "/slow");
    for phase in ["quit", "crash"] {
        let client = BrowserClient::existing().await.unwrap();
        let (page, doc) = navigate(&client, "/service").await;
        let held = client
            .retain_service_page(service, None, page, &doc)
            .await
            .unwrap();
        let get = client.start_get(url.clone(), 20).await.unwrap();
        pause(&format!("{} {}", phase, page.id));
        if phase == "quit" {
            assert!(matches!(get.wait().await.unwrap(), GetOutcome::Cancelled));
            assert_eq!(
                client.task_status(page.task).await.unwrap(),
                TaskStatus::Cancelling
            );
            pause("cancelled");
        } else {
            assert!(
                get.wait()
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains("无法确认")
            );
        }
        let restarted = BrowserClient::existing().await.unwrap();
        assert_ne!(client.instance(), restarted.instance());
        assert!(client.task_status(page.task).await.is_err());
        assert!(restarted.service_page(service).await.unwrap().is_none());
        assert!(restarted.release_service_page(held).await.is_err());
    }
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn reset_profile() {
    use ai4ld_core::browser::GetOutcome;
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    pause("start");
    let client = BrowserClient::existing().await.unwrap();
    let (entry, document) = navigate(&client, "/entry").await;
    let open = client
        .start_page_action(
            entry,
            TaskAction::OpenPopup {
                document,
                expression: "window.open('/popup')".into(),
            },
        )
        .await
        .unwrap();
    let popup = client.wait_page_action(open).await.unwrap().popup.unwrap();
    let (page, doc) = navigate(&client, "/service").await;
    let held = client
        .retain_service_page(Uuid::new_v4(), None, page, &doc)
        .await
        .unwrap();
    let url = env::var("AI4LD_TEST_URL").unwrap();
    let get = client
        .start_get(url.replace("/paper", "/slow"), 20)
        .await
        .unwrap();
    pause(&format!("occupied {} {} {}", entry.id, popup.id, page.id));
    assert_eq!(
        client.task_status(entry.task).await.unwrap(),
        TaskStatus::Active
    );
    assert_eq!(client.task_pages(entry.task).await.unwrap().len(), 2);
    assert!(
        timeout(Duration::from_millis(100), get.wait())
            .await
            .is_err()
    );
    pause("confirm");
    assert!(matches!(get.wait().await.unwrap(), GetOutcome::Cancelled));
    assert!(client.begin_task().await.is_err());
    assert!(client.start_get(url, 20).await.is_err());
    for task in [entry.task, page.task] {
        assert_eq!(
            client.task_status(task).await.unwrap(),
            TaskStatus::Cancelling
        );
    }
    pause("cancelled");
    let restarted = BrowserClient::existing().await.unwrap();
    assert_ne!(client.instance(), restarted.instance());
    assert!(client.task_status(entry.task).await.is_err());
    assert!(
        restarted
            .service_page(held.service)
            .await
            .unwrap()
            .is_none()
    );
    assert!(restarted.release_service_page(held).await.is_err());
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn batch_competition() {
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::existing().await.unwrap();
    let service = Uuid::parse_str(&env::var("AI4LD_TEST_HELD").unwrap()).unwrap();
    let target = client.service_page(service).await.unwrap().unwrap();
    let (opener, document) = navigate(&client, "/opener").await;
    let task = opener.task;
    client
        .acquire_service_page(task, target.page)
        .await
        .unwrap();
    for _ in 0..3 {
        client.new_task_page(task).await.unwrap();
    }
    let action = client
        .start_page_action(
            opener,
            TaskAction::OpenPopup {
                document,
                expression: "window.open('/popup')".into(),
            },
        )
        .await
        .unwrap();
    let popup = client
        .wait_page_action(action)
        .await
        .unwrap()
        .popup
        .unwrap();
    assert!(
        client
            .task_pages(task)
            .await
            .unwrap()
            .iter()
            .any(|p| p.page == popup)
    );
    pause("occupied");
    client.finish_task(task).await.unwrap();
    assert_eq!(
        client.wait_task_end(task).await.unwrap(),
        TaskStatus::Finished
    );
}
