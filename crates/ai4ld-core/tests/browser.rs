use ai4ld_core::browser::DesktopHost;
use std::{
    env, fs,
    os::unix::{
        fs::{MetadataExt, symlink},
        net::UnixListener,
    },
    path::Path,
    process::Command,
};

fn isolated(test: impl FnOnce()) {
    if env::var_os("AI4LD_BROWSER_SAMPLE").is_some() {
        test();
        return;
    }
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap()])
        .env_clear()
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("AI4LD_BROWSER_SAMPLE", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

const SOCKET: &str = ".ai4ld/browser.sock";

#[test]
fn host_reserves_only_its_instance_and_real_cache_and_preserves_replacements() {
    isolated(|| {
        let host = DesktopHost::claim().unwrap();
        let path = Path::new(SOCKET);
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            path.parent().unwrap().metadata().unwrap().mode() & 0o777,
            0o700
        );
        assert!(DesktopHost::claim().is_err());
        let data = ai4ld_core::app_dir().unwrap();
        fs::File::open(&data).unwrap().try_lock().unwrap();
        let cache = data.join("Chromium");
        let actual = data.join("actual");
        fs::rename(&cache, &actual).unwrap();
        symlink(&actual, &cache).unwrap();
        assert!(fs::File::open(&cache).unwrap().try_lock().is_err());
        fs::remove_file(path).unwrap();
        assert!(DesktopHost::claim().is_err());
        let live = UnixListener::bind(path).unwrap();
        let replacement = path.metadata().unwrap().ino();
        drop(host);
        assert!(DesktopHost::claim().is_err());
        assert_eq!(path.metadata().unwrap().ino(), replacement);
        drop(live);
        let host = DesktopHost::claim().unwrap();
        assert_eq!(host.root(), actual);
        fs::remove_file(path).unwrap();
        fs::write(path, "keep").unwrap();
        drop(host);
        assert!(DesktopHost::claim().is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "keep");
    })
}

#[test]
fn clients_see_only_a_ready_host_in_the_same_data_environment() {
    use ai4ld_core::browser::BrowserClient;
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };
    isolated(|| {
        let host = DesktopHost::claim().unwrap();
        let ready = Arc::new(AtomicBool::new(false));
        let flag = ready.clone();
        let service = host.service().unwrap();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let server = tokio::spawn(service.run(
                    move || std::future::ready(flag.load(Ordering::SeqCst)),
                    |_| async { unreachable!() },
                ));
                assert!(
                    tokio::time::timeout(Duration::from_millis(75), BrowserClient::existing())
                        .await
                        .is_err()
                );
                ready.store(true, Ordering::SeqCst);
                let client = BrowserClient::existing().await.unwrap();
                assert_eq!(client.pid(), std::process::id());
                assert_eq!(
                    client.instance(),
                    BrowserClient::existing().await.unwrap().instance()
                );
                let data = ai4ld_core::app_dir().unwrap();
                fs::rename(&data, data.with_extension("old")).unwrap();
                let error = client.reopen().await.unwrap_err();
                assert!(error.to_string().contains("数据"), "{error}");
                fs::create_dir(&data).unwrap();
                assert!(
                    BrowserClient::existing()
                        .await
                        .unwrap_err()
                        .to_string()
                        .contains("数据")
                );
                server.abort();
            });
    });
}

#[test]
fn lost_reopen_receipt_queries_the_original_host_without_replaying() {
    use ai4ld_core::browser::{BrowserClient, BrowserCommand, BrowserReply};
    use std::{
        io::{Read, Write},
        os::unix::{fs::PermissionsExt, net::UnixStream},
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };
    isolated(|| {
        let host = DesktopHost::claim().unwrap();
        let service = host.service().unwrap();
        let actions = Arc::new(AtomicUsize::new(0));
        let count = actions.clone();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let server = tokio::spawn(service.run(
                    || std::future::ready(true),
                    move |cmd| {
                        assert!(matches!(cmd, BrowserCommand::Reopen));
                        count.fetch_add(1, Ordering::SeqCst);
                        std::future::ready(Ok(BrowserReply::Reopened))
                    },
                ));
                let client = BrowserClient::existing().await.unwrap();
                // Forward a full request to the actual host, but discard its reply.
                fs::rename(SOCKET, "original.sock").unwrap();
                let proxy = UnixListener::bind(SOCKET).unwrap();
                fs::set_permissions(SOCKET, fs::Permissions::from_mode(0o600)).unwrap();
                let loss = tokio::task::spawn_blocking(move || {
                    let (mut caller, _) = proxy.accept().unwrap();
                    let mut desktop = UnixStream::connect("original.sock").unwrap();
                    fn relay(from: &mut UnixStream, to: &mut UnixStream, n: usize) {
                        let mut data = vec![0; n];
                        from.read_exact(&mut data).unwrap();
                        to.write_all(&data).unwrap();
                    }
                    fn frame(from: &mut UnixStream, to: &mut UnixStream) {
                        let mut len = [0; 4];
                        from.read_exact(&mut len).unwrap();
                        to.write_all(&len).unwrap();
                        relay(from, to, u32::from_be_bytes(len) as usize)
                    }
                    relay(&mut desktop, &mut caller, 1);
                    relay(&mut caller, &mut desktop, 1);
                    frame(&mut desktop, &mut caller);
                    frame(&mut caller, &mut desktop);
                    desktop.read_exact(&mut [0; 4]).unwrap();
                    fs::rename("original.sock", SOCKET).unwrap();
                });
                client.reopen().await.unwrap();
                loss.await.unwrap();
                assert_eq!(actions.load(Ordering::SeqCst), 1);
                server.abort();
            });
    });
}

#[test]
fn a_failed_cold_start_is_reported_once_and_does_not_remove_unrelated_files() {
    use ai4ld_core::browser::BrowserClient;
    use std::os::unix::fs::PermissionsExt;
    isolated(|| {
        let exe = Path::new("Applications/AI4ld.app/Contents/MacOS/ai4ld-desktop");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(exe, b"#!/bin/sh\necho \"$1\" >> attempts\nexit 73\n").unwrap();
        fs::set_permissions(exe, fs::Permissions::from_mode(0o700)).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let err = runtime.block_on(BrowserClient::connect()).unwrap_err();
        assert!(err.to_string().contains("73"), "{err}");
        fs::write(SOCKET, "unrelated").unwrap();
        assert!(runtime.block_on(BrowserClient::connect()).is_err());
        assert_eq!(fs::read_to_string("attempts").unwrap(), "--background\n");
        assert_eq!(fs::read_to_string(SOCKET).unwrap(), "unrelated");
    });
}

// Launched by desktop/tests/host.py in a disposable HOME with its own bundle.
#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn desktop_caller() {
    use ai4ld_core::browser::BrowserClient;
    let home = std::env::home_dir().unwrap();
    assert!(home.join("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::connect().await.unwrap();
    if let Ok(url) = env::var("AI4LD_COLD_GET") {
        use ai4ld_core::browser::GetOutcome;
        let get = client.start_get(url.clone(), 32).await.unwrap();
        let GetOutcome::Response(response) = get.wait().await.unwrap() else {
            panic!("cold GET failed")
        };
        assert_eq!(response.status, 200);
        assert_eq!(response.url, url);
        assert_eq!(
            response.body,
            &url.as_bytes()[url.find("/cold/").unwrap()..]
        );
    }
    if env::var_os("WAIT_FOR_RESTART").is_some() {
        let previous = client.begin_task().await.unwrap();
        let old_page = client.new_task_page(previous).await.unwrap();
        println!("host {} {}", client.pid(), client.instance());
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        assert!(
            client
                .reopen()
                .await
                .unwrap_err()
                .to_string()
                .contains("失效")
        );
        let replacement = BrowserClient::existing().await.unwrap();
        let task = replacement.begin_task().await.unwrap();
        let page = replacement.new_task_page(task).await.unwrap();
        assert_ne!(task, previous);
        assert!(replacement.cancel_task(previous).await.is_err());
        assert!(replacement.close_task_page(old_page).await.is_err());
        assert_eq!(replacement.task_pages(task).await.unwrap()[0].page, page);
        replacement.finish_task(task).await.unwrap();
        replacement.wait_task_end(task).await.unwrap();
    } else {
        println!("host {} {}", client.pid(), client.instance());
    }
}

#[test]
fn a_wrong_version_is_rejected_before_any_browser_command() {
    use ai4ld_core::browser::BrowserClient;
    use std::io::{Read, Write};
    isolated(|| {
        drop(DesktopHost::claim().unwrap());
        let listener = UnixListener::bind(SOCKET).unwrap();
        let peer = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.write_all(&[255]).unwrap();
            assert_eq!(socket.read(&mut [0]).unwrap(), 0);
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let error = runtime.block_on(BrowserClient::connect()).unwrap_err();
        assert!(error.to_string().contains("版本"), "{error}");
        peer.join().unwrap();
    });
}

// Launched by desktop/tests/task.py against the isolated desktop-test bundle.
#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn task_caller() {
    use ai4ld_core::browser::{BrowserClient, task::*};
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::existing().await.unwrap();
    let task = client.begin_task().await.unwrap();
    let first = client.new_task_page(task).await.unwrap();
    let helper = client.new_task_page(task).await.unwrap();
    assert_ne!(first.id, helper.id);
    println!("tasks {} {}", first.id, helper.id);
    let url = env::var("AI4LD_TEST_URL").unwrap();
    let start = client
        .start_page_action(first, TaskAction::Navigate(url.replace("/paper", "/start")))
        .await
        .unwrap();
    let result = client.wait_page_action(start).await.unwrap();
    assert_eq!(result.address, url.replace("/paper", "/target"));
    println!("loaded {result:?}");
    let use_document = |document: &str, js: &str| TaskAction::Evaluate {
        document: document.into(),
        expression: js.into(),
    };
    let action = client
        .start_page_action(
            first,
            use_document(&result.document, "window.sample = crypto.randomUUID()"),
        )
        .await
        .unwrap();
    let original = client.wait_page_action(action).await.unwrap().value;
    assert!(original.is_string());
    println!("hold {original}");
    let mut line = String::new();
    assert!(std::io::stdin().read_line(&mut line).unwrap() > 0);
    let read = client
        .start_page_action(first, use_document(&result.document, "window.sample"))
        .await
        .unwrap();
    assert_eq!(client.wait_page_action(read).await.unwrap().value, original);
    let repeat = client
        .start_page_action(first, TaskAction::Navigate(result.address.clone()))
        .await
        .unwrap();
    let current = client.wait_page_action(repeat).await.unwrap();
    println!("again {current:?}");
    assert_eq!(result.address, current.address);
    assert_ne!(result.document, current.document);
    assert!(
        client
            .start_page_action(
                first,
                use_document(&result.document, "window.sample = 'wrong'")
            )
            .await
            .is_err()
    );
    assert!(client.page_result(read).await.is_err());
    let other = client.begin_task().await.unwrap();
    let foreign = TaskPage {
        task: other,
        id: first.id,
    };
    assert!(
        client
            .start_page_action(
                foreign,
                use_document(&current.document, "window.sample = 'wrong'")
            )
            .await
            .is_err()
    );
    assert_eq!(
        client.finish_task(other).await.unwrap(),
        TaskStatus::Finished
    );
    let read = client
        .start_page_action(
            first,
            use_document(&current.document, "typeof window.sample"),
        )
        .await
        .unwrap();
    assert_eq!(
        client.wait_page_action(read).await.unwrap().value,
        "undefined"
    );
    let fail = client
        .start_page_action(
            helper,
            TaskAction::Navigate("http://127.0.0.1:1/blocked".into()),
        )
        .await
        .unwrap();
    let error = client.wait_page_action(fail).await.unwrap_err();
    assert!(error.to_string().contains("ERR_UNSAFE_PORT"), "{error}");
    println!("failed {error}");
    assert!(client.close_task_page(foreign).await.is_err());
    client.close_task_page(helper).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        while client.task_pages(task).await.unwrap().len() > 1 {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap();
    let remaining = client.task_pages(task).await.unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].page, first);
    assert_eq!(remaining[0].document.as_ref(), Some(&current.document));
    // The actual page can initiate a new navigation before an async result arrives.
    let replaced = client.start_page_action(first, use_document(&current.document,
        "new Promise(resolve => { location.reload(); setTimeout(() => resolve('stale'), 3000) })"
    )).await.unwrap();
    let error = client.wait_page_action(replaced).await.unwrap_err();
    println!("superseded {error}");
    assert!(
        client
            .start_page_action(
                first,
                use_document(&current.document, "window.sample = 'wrong'")
            )
            .await
            .is_err()
    );
    assert_eq!(
        client.finish_task(task).await.unwrap(),
        TaskStatus::Finishing
    );
    assert_eq!(
        client.wait_task_end(task).await.unwrap(),
        TaskStatus::Finished
    );
    assert!(client.new_task_page(task).await.is_err());
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn task_interrupt() {
    use ai4ld_core::browser::{BrowserClient, task::*};
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::existing().await.unwrap();
    let task = client.begin_task().await.unwrap();
    let page = client.new_task_page(task).await.unwrap();
    let url = env::var("AI4LD_TEST_URL")
        .unwrap()
        .replace("/paper", "/target");
    let nav = client
        .start_page_action(page, TaskAction::Navigate(url.clone()))
        .await
        .unwrap();
    let result = client.wait_page_action(nav).await.unwrap();
    let pending = client
        .start_page_action(
            page,
            TaskAction::Evaluate {
                document: result.document,
                expression: "fetch('/pending').then(() => 'late')".into(),
            },
        )
        .await
        .unwrap();
    assert!(
        client
            .start_page_action(page, TaskAction::Navigate(url))
            .await
            .is_err()
    );
    assert!(client.finish_task(task).await.is_err());
    let managed = env::var_os("MANAGED").is_some();
    let error = if managed {
        client.wait_managed_page_action(pending).await
    } else {
        client.wait_page_action(pending).await
    }
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
    if managed {
        assert_eq!(client.task_status(task).await.unwrap(), TaskStatus::Active);
        assert!(client.page_result(pending).await.unwrap().is_none());
        assert_eq!(
            client.cancel_task(task).await.unwrap(),
            TaskStatus::Cancelling
        );
    }
    assert_eq!(
        client.task_status(task).await.unwrap(),
        TaskStatus::Cancelling
    );
    println!("cancel {} {}", page.id, managed);
    assert!(client.page_result(pending).await.is_err());
    assert_eq!(
        client.wait_task_end(task).await.unwrap(),
        TaskStatus::Cancelled
    );
    assert!(client.page_result(pending).await.is_err());
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn immediate_task_navigation() {
    use ai4ld_core::browser::{BrowserClient, task::*};
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let url = env::var("AI4LD_TEST_URL")
        .unwrap()
        .replace("/paper", "/fast");
    let client = BrowserClient::existing().await.unwrap();
    for _ in 0..12 {
        let task = client.begin_task().await.unwrap();
        let page = client.new_task_page(task).await.unwrap();
        println!("fast {}", page.id);
        let operation = client
            .start_page_action(page, TaskAction::Navigate(url.clone()))
            .await
            .unwrap();
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            client.wait_page_action(operation),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result.address, url);
        client.finish_task(task).await.unwrap();
        client.wait_task_end(task).await.unwrap();
    }
}

// Launched by desktop/tests/get.py with a loopback origin in an isolated HOME.
#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn native_get() {
    use ai4ld_core::browser::{BrowserClient, GetCancellation, GetOutcome};
    let home = std::env::home_dir().unwrap();
    assert!(home.join("AI4LD_DESKTOP_SAMPLE").is_file());
    let base = env::var("GET_ORIGIN").unwrap();
    assert!(base.starts_with("http://127.0.0.1:"));
    let client = BrowserClient::connect().await.unwrap();
    println!("host {} {}", client.pid(), client.instance());
    let get = async |path: &str| {
        client
            .start_get(format!("{base}/{path}"), 3)
            .await
            .unwrap()
            .wait()
            .await
            .unwrap()
    };
    if env::var_os("GET_PROFILE").is_some() {
        assert!(matches!(get("seed").await, GetOutcome::Response(_)));
        println!("seeded");
        std::io::stdin().read_line(&mut String::new()).unwrap();
        let GetOutcome::Response(asset) = get("asset").await else {
            panic!("asset")
        };
        assert_eq!(asset.body, b"abc");
        assert!(matches!(get("verify").await, GetOutcome::Response(_)));
        return;
    }
    let GetOutcome::Response(reply) = get("first").await else {
        panic!("expected HTTP response")
    };
    assert_eq!(reply.status, 200);
    assert_eq!(reply.url, format!("{base}/first"));
    assert_eq!(reply.body, [0, 1, 255]);
    let response = get("redirect").await;
    let GetOutcome::Redirect { status, location } = response else {
        panic!("redirect: {response:?}")
    };
    assert_eq!(status, 302);
    assert_eq!(location, format!("{base}/destination"));
    let GetOutcome::Response(error) = get("busy").await else {
        panic!("missing 503")
    };
    assert_eq!(error.status, 503);
    assert_eq!(error.body, [0, 1, 255]);
    let missing = get("missing").await;
    assert!(
        matches!(missing, GetOutcome::Response(ref response) if response.status == 302),
        "{missing:?}"
    );
    assert!(matches!(get("large").await, GetOutcome::TooLarge));
    let partial = get("partial").await;
    assert!(
        matches!(&partial, GetOutcome::Failed(error) if error.contains("CONTENT_LENGTH_MISMATCH")),
        "{partial:?}"
    );
    let full = client
        .start_get(format!("{base}/full"), 512 * 1024)
        .await
        .unwrap();
    let GetOutcome::Response(full) = full.wait().await.unwrap() else {
        panic!("expected the exact upper bound")
    };
    assert_eq!(full.body.len(), 512 * 1024);
    assert!(full.body.iter().all(|b| *b == 255));
    assert!(
        client
            .start_get(format!("{base}/invalid"), 512 * 1024 + 1)
            .await
            .is_err()
    );
    let elapsed = std::time::Instant::now();
    let slow = client.start_get(format!("{base}/slow"), 3).await.unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(150), slow.wait())
            .await
            .is_err()
    );
    assert!(matches!(
        slow.wait().await.unwrap(),
        GetOutcome::Response(_)
    ));
    println!("slow GET completed after {:?}", elapsed.elapsed());
    assert!(elapsed.elapsed().as_secs() >= 5);
    let pending = client.start_get(format!("{base}/cancel"), 5).await.unwrap();
    std::io::stdin().read_line(&mut String::new()).unwrap();
    assert_eq!(pending.cancel().await.unwrap(), GetCancellation::Accepted);
    let ended = pending.wait().await.unwrap();
    assert!(matches!(ended, GetOutcome::Cancelled), "{ended:?}");
    assert_eq!(
        pending.cancel().await.unwrap(),
        GetCancellation::AlreadyFinished
    );
    println!("redirect {status} {location}, truncated {partial:?}, cancelled {ended:?}");
    std::io::stdin().read_line(&mut String::new()).unwrap();
    let crash = client.start_get(format!("{base}/crash"), 3).await.unwrap();
    println!("pending");
    let unknown = crash.wait().await.unwrap_err();
    println!("host lost: {unknown}");
    assert!(unknown.to_string().contains("无法确认"));
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn main_document() {
    use ai4ld_core::browser::{BrowserClient, task::*};
    use std::time::Duration;
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let base = env::var("AI4LD_TEST_URL").unwrap();
    assert!(base.starts_with("http://127.0.0.1:"));
    let client = BrowserClient::existing().await.unwrap();
    let task = client.begin_task().await.unwrap();
    let page = client.new_task_page(task).await.unwrap();
    let run = async |page, action| {
        let op = client.start_page_action(page, action).await.unwrap();
        tokio::time::timeout(Duration::from_secs(3), client.wait_page_action(op))
            .await
            .unwrap()
            .unwrap()
    };
    let wait = async |page, path: &str, previous: Option<&String>| {
        for _ in 0..100 {
            let pages = client.task_pages(task).await.unwrap();
            let state = pages.into_iter().find(|p| p.page == page).unwrap();
            if state.address.ends_with(path)
                && state.document.as_ref() != previous
                && state.main_document.committed
                && state.main_document.loaded
            {
                assert_eq!(state.main_document.error, None);
                return state;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!(
            "unconfirmed load {path}: {:?}",
            client.task_pages(task).await.unwrap()
        );
    };
    let original = run(page, TaskAction::Navigate(format!("{base}/study"))).await;
    assert_eq!(original.main_document.status, Some(201));
    assert!(!original.main_document.challenge);
    let popup = async |expression: &str| {
        run(
            page,
            TaskAction::OpenPopup {
                document: original.document.clone(),
                expression: expression.into(),
            },
        )
        .await
        .popup
        .unwrap()
    };
    let direct = popup("window.open('/article')").await;
    let article = wait(direct, "/article", None).await;
    assert_eq!(article.main_document.status, Some(202), "{article:?}");
    assert!(article.main_document.challenge);
    let blank = popup("window.pending = window.open('about:blank')").await;
    let empty = client
        .task_pages(task)
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.page == blank)
        .unwrap();
    assert_eq!(empty.main_document.status, None);
    run(
        page,
        TaskAction::Evaluate {
            document: original.document.clone(),
            expression: "window.pending.location.replace(location.origin + '/first-hop')".into(),
        },
    )
    .await;
    let redirected = wait(blank, "/destination", None).await;
    assert_eq!(redirected.main_document.status, Some(403), "{redirected:?}");
    let moved = run(
        page,
        TaskAction::Evaluate {
            document: original.document.clone(),
            expression: "history.pushState(null, '', '/updated'); location.href".into(),
        },
    )
    .await;
    assert_eq!(moved.document, original.document);
    assert_eq!(moved.main_document, original.main_document);
    assert_eq!(moved.address, format!("{base}/updated"));
    run(
        page,
        TaskAction::Evaluate {
            document: moved.document,
            expression: "setTimeout(() => location.reload(), 150)".into(),
        },
    )
    .await;
    let changed = wait(page, "/updated", Some(&original.document)).await;
    assert_ne!(changed.document.as_ref(), Some(&original.document));
    assert_eq!(changed.main_document.status, Some(404));
    assert!(!changed.main_document.challenge);
    // The fixture suppresses the original response and delivers it late,
    // after the next navigation has loaded but before its commit is observed.
    let missing = run(page, TaskAction::Navigate(format!("{base}/unobserved"))).await;
    assert!(missing.main_document.loaded && missing.main_document.committed);
    assert_eq!(missing.main_document.status, None);
    let late = run(page, TaskAction::Navigate(format!("{base}/reordered"))).await;
    assert_ne!(late.document, missing.document);
    assert!(late.main_document.loaded && late.main_document.committed);
    assert_eq!(late.main_document.status, Some(200));
    assert!(!late.main_document.challenge);
    client.finish_task(task).await.unwrap();
    client.wait_task_end(task).await.unwrap();
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn navigation_recovery() {
    use ai4ld_core::browser::{BrowserClient, task::*};
    use std::time::{Duration, SystemTime};
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let base = env::var("AI4LD_TEST_URL").unwrap();
    assert!(base.starts_with("http://127.0.0.1:"));
    let client = BrowserClient::existing().await.unwrap();
    let task = client.begin_task().await.unwrap();
    let page = client.new_task_page(task).await.unwrap();
    let safe = |path: &str| TaskAction::RepeatableNavigation {
        address: format!("{base}/{path}"),
        from_document: None,
        deadline: SystemTime::now() + Duration::from_secs(5),
    };
    let operation = client
        .start_page_action(page, safe("recover"))
        .await
        .unwrap();
    let result = client.wait_page_action(operation).await.unwrap();
    assert_eq!(result.address, format!("{base}/recover"));
    println!("recovered {} {result:?}", page.id);
    std::io::stdin().read_line(&mut String::new()).unwrap();
    let run = async |action| {
        let op = client.start_page_action(page, action).await?;
        client.wait_page_action(op).await
    };
    let recovered = run(safe("empty")).await.unwrap();
    assert_eq!(recovered.main_document.status, Some(200));
    let callback = run(safe("one-use?code=sample")).await.unwrap_err();
    assert!(callback.to_string().contains("ERR_EMPTY_RESPONSE"));
    // Leave the visible error document in place past Chromium's first
    // automatic reload. The server must not receive another callback.
    tokio::time::sleep(Duration::from_millis(1250)).await;
    let invalid = run(safe("invalid")).await.unwrap_err();
    assert!(
        invalid.to_string().contains("ERR_INVALID_REDIRECT"),
        "{invalid}"
    );
    let throttled = run(safe("limited")).await.unwrap();
    assert_eq!(throttled.main_document.status, Some(429));
    let blocked = run(TaskAction::Navigate(format!("{base}/limited-once")))
        .await
        .unwrap_err();
    assert!(blocked.to_string().contains("冷却"));
    let other = run(TaskAction::Navigate(format!(
        "{}/other-site",
        base.replace("127.0.0.1", "localhost")
    )))
    .await
    .unwrap();
    assert_eq!(other.main_document.status, Some(200));
    let second = client.new_task_page(task).await.unwrap();
    let cancelled = client.begin_task().await.unwrap();
    let pending = client.new_task_page(cancelled).await.unwrap();
    let queued = client
        .start_page_action(pending, safe("cancel-cooldown"))
        .await
        .unwrap();
    client.cancel_task(cancelled).await.unwrap();
    assert_eq!(
        client.wait_task_end(cancelled).await.unwrap(),
        TaskStatus::Cancelled
    );
    assert!(client.page_result(queued).await.is_err());
    let operation = client
        .start_page_action(second, safe("busy"))
        .await
        .unwrap();
    let busy = client.wait_page_action(operation).await.unwrap();
    assert_eq!(busy.main_document.status, Some(503));
    let limited_by_site = run(TaskAction::RepeatableNavigation {
        address: format!("{base}/too-late"),
        deadline: SystemTime::now() + Duration::from_millis(150),
        from_document: None,
    })
    .await
    .unwrap_err();
    assert!(
        limited_by_site.to_string().contains("冷却"),
        "{limited_by_site}"
    );
    let failure = run(safe("exhausted")).await.unwrap_err();
    println!("exhausted {failure}");
    assert!(failure.to_string().contains("ERR_CONNECTION_RESET"));
    assert!(failure.to_string().contains("2 次"));
    let limited = |path: &str, deadline| TaskAction::RepeatableNavigation {
        address: format!("{base}/{path}"),
        from_document: None,
        deadline,
    };
    let timeout = run(limited("expired", SystemTime::UNIX_EPOCH))
        .await
        .unwrap_err();
    assert!(timeout.to_string().contains("时限"));
    let short = || SystemTime::now() + Duration::from_millis(300);
    let failure = run(limited("deadline", short())).await.unwrap_err();
    println!("deadline {failure}");
    assert!(failure.to_string().contains("ERR_CONNECTION_RESET"));
    assert!(failure.to_string().contains("时限"));
    let timeout = run(limited("slow", short())).await.unwrap_err();
    println!("slow {timeout}");
    assert!(timeout.to_string().contains("时限"));

    let visit = |path: &str| TaskAction::Navigate(format!("{base}/{path}"));
    let entry = run(visit("entry")).await.unwrap();
    let clicked = run(TaskAction::Evaluate {
        document: entry.document.clone(),
        expression: "document.querySelector('button').click(); window.access".into(),
    })
    .await
    .unwrap();
    assert_eq!(clicked.value, "/next");
    let follow = |document| TaskAction::RepeatableNavigation {
        address: format!("{base}/next"),
        from_document: Some(document),
        deadline: SystemTime::now() + Duration::from_secs(5),
    };
    assert!(
        run(follow(result.document))
            .await
            .unwrap_err()
            .to_string()
            .contains("文档")
    );
    let next = run(follow(entry.document)).await.unwrap();
    assert_eq!(next.address, format!("{base}/next"));
    println!("next {next:?}");

    for (path, action) in [
        ("redirect", safe("redirect")),
        ("callback", visit("callback")),
        ("unknown", visit("unknown")),
    ] {
        let error = run(action).await.unwrap_err();
        println!("{path} {error}");
        assert!(error.to_string().contains("ERR_CONNECTION_RESET"));
    }
    let error = run(visit("callback-once")).await.unwrap_err();
    println!("callback-once {error}");
    assert!(
        error
            .to_string()
            .contains("ERR_RESPONSE_HEADERS_MULTIPLE_CONTENT_LENGTH")
    );
    for (form, reason) in [
        ("form", "ERR_CONNECTION_RESET"),
        ("form-once", "ERR_RESPONSE_HEADERS_MULTIPLE_CONTENT_LENGTH"),
    ] {
        let form = run(visit(form)).await.unwrap();
        let sent = run(TaskAction::Evaluate {
            document: form.document,
            expression: "document.forms[0].requestSubmit()".into(),
        })
        .await;
        println!("submitted {sent:?}");
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let pages = client.task_pages(task).await.unwrap();
                if pages[0].error.contains(reason)
                    && pages[0]
                        .main_document
                        .error
                        .as_ref()
                        .is_some_and(|error| error.contains(reason))
                {
                    assert_eq!(pages[0].main_document.status, None);
                    println!("post {}", pages[0].error);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(700)).await;
    }

    let pending = async |path| {
        let original = client.task_pages(task).await.unwrap()[0].document.clone();
        let op = client.start_page_action(page, safe(path)).await.unwrap();
        loop {
            let state = client.task_pages(task).await.unwrap().remove(0);
            assert!(client.page_result(op).await.unwrap().is_none());
            if state.error.contains("ERR_CONNECTION_RESET")
                && let Some(current) = state.document
                && Some(&current) != original.as_ref()
            {
                return (op, current);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    // A second page can extend the origin cooldown during the first
    // page's backoff. The old failed reply is redelivered during the wait.
    let (cooling, _) = pending("backoff").await;
    let limit = client
        .start_page_action(second, safe("backoff-limit"))
        .await
        .unwrap();
    let status = client
        .wait_page_action(limit)
        .await
        .unwrap()
        .main_document
        .status;
    assert_eq!(status, Some(429));
    let recovered = client.wait_page_action(cooling).await.unwrap();
    assert_eq!(recovered.main_document.status, Some(200));
    for path in ["replace-failed", "replace"] {
        let (old, document) = pending(path).await;
        println!("swap {} {path}", page.id);
        let failure = client.wait_page_action(old).await.unwrap_err();
        println!("replaced {failure}");
        assert!(failure.to_string().contains("替换"));
        tokio::time::sleep(Duration::from_millis(100)).await;
        let current = client.task_pages(task).await.unwrap().remove(0);
        assert_ne!(current.document.as_ref(), Some(&document));
        if path == "replace" {
            let op = client
                .start_page_action(
                    page,
                    TaskAction::Evaluate {
                        document: current.document.unwrap(),
                        expression: "document.title".into(),
                    },
                )
                .await
                .unwrap();
            let value = client.wait_page_action(op).await.unwrap();
            assert_eq!(value.value, "Field observations");
            tokio::time::sleep(Duration::from_millis(800)).await;
            assert_eq!(
                client.page_result(op).await.unwrap().unwrap().document,
                value.document
            );
        }
    }
    let (old, _) = pending("cancel").await;
    assert_eq!(
        client.cancel_task(task).await.unwrap(),
        TaskStatus::Cancelling
    );
    assert_eq!(
        client.wait_task_end(task).await.unwrap(),
        TaskStatus::Cancelled
    );
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(client.page_result(old).await.is_err());
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn native_popup() {
    use ai4ld_core::browser::{BrowserClient, task::*};
    use std::time::Duration;
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::existing().await.unwrap();
    let task = client.begin_task().await.unwrap();
    let opener = client.new_task_page(task).await.unwrap();
    let url = env::var("AI4LD_TEST_URL").unwrap();
    let load = client
        .start_page_action(
            opener,
            TaskAction::Navigate(url.replace("/paper", "/entry")),
        )
        .await
        .unwrap();
    let entry = client.wait_page_action(load).await.unwrap();
    let probe = client
        .start_page_action(
            opener,
            TaskAction::Evaluate {
                document: entry.document.clone(),
                expression: "navigator.userActivation.isActive".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(client.wait_page_action(probe).await.unwrap().value, false);
    let gesture = |js: &str| TaskAction::OpenPopup {
        document: entry.document.clone(),
        expression: js.into(),
    };
    println!("choose {}", opener.id);
    std::io::stdin().read_line(&mut String::new()).unwrap();
    let chooser = client
        .start_page_action(opener, gesture("document.querySelector('input').click()"))
        .await
        .unwrap();
    assert!(
        client
            .wait_page_action(chooser)
            .await
            .unwrap_err()
            .to_string()
            .contains("未发起弹窗")
    );
    let abort = client
        .start_page_action(opener, gesture("!!window.open('/abort')"))
        .await
        .unwrap();
    let failure = client.wait_page_action(abort).await.unwrap_err();
    assert!(failure.to_string().contains("弹窗创建中止"));
    assert_eq!(client.task_pages(task).await.unwrap().len(), 1);
    std::io::stdin().read_line(&mut String::new()).unwrap();
    let mut ids = vec![opener.id];
    for (path, expression, check) in [
        (
            "/target",
            "window.popup=window.open('/target')",
            "opener.popup === window",
        ),
        (
            "/link",
            "document.querySelector('a').click()",
            "opener === null",
        ),
        (
            "/blank",
            "window.popup=window.open(''); popup.name='original'; setTimeout(()=>popup.location='/blank',150)",
            "opener.popup === window && name === 'original'",
        ),
        (
            "/result",
            "frames[0].document.forms[0].requestSubmit()",
            "opener === opener.top.frames[0]",
        ),
    ] {
        let open = client
            .start_page_action(opener, gesture(expression))
            .await
            .unwrap();
        let opened = client.wait_page_action(open).await.unwrap();
        let popup = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let Some(popup) = client
                    .task_pages(task)
                    .await
                    .unwrap()
                    .into_iter()
                    .find(|p| p.address.ends_with(path) && p.document.is_some())
                {
                    break popup;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(opened.popup, Some(popup.page));
        assert!(!ids.contains(&popup.page.id));
        ids.push(popup.page.id);
        let origin = popup.popup.unwrap();
        println!("origin {} {origin:?}", popup.page.id);
        assert_eq!(origin.opener, open.page);
        assert_eq!(origin.source, PopupSource::Action(open.sequence));
        assert_eq!(origin.document, entry.document);
        assert_eq!(origin.main_frame, path != "/result");
        assert!(!origin.frame_id.is_empty());
        let verify = client
            .start_page_action(
                popup.page,
                TaskAction::Evaluate {
                    document: popup.document.unwrap(),
                    expression: check.into(),
                },
            )
            .await
            .unwrap();
        assert_eq!(
            client.wait_page_action(verify).await.unwrap().value,
            true,
            "{path}"
        );
    }
    println!(
        "popup {}",
        ids.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" ")
    );
    std::io::stdin().read_line(&mut String::new()).unwrap();
    let target = client
        .task_pages(task)
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.address.ends_with("/blank"))
        .unwrap();
    client.close_task_page(opener).await.unwrap();
    while client
        .task_pages(task)
        .await
        .unwrap()
        .iter()
        .any(|p| p.page == opener)
    {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        client
            .start_page_action(opener, gesture("window.open('/orphan')"))
            .await
            .is_err()
    );
    let verify = client
        .start_page_action(
            target.page,
            TaskAction::Evaluate {
                document: target.document.unwrap(),
                expression: "name === 'original' && (!opener || opener.closed)".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(client.wait_page_action(verify).await.unwrap().value, true);
    client.finish_task(task).await.unwrap();
    assert_eq!(
        client.wait_task_end(task).await.unwrap(),
        TaskStatus::Finished
    );
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn cancel_during_popup_creation() {
    use ai4ld_core::browser::{BrowserClient, task::*};
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::existing().await.unwrap();
    let task = client.begin_task().await.unwrap();
    let opener = client.new_task_page(task).await.unwrap();
    let url = env::var("AI4LD_TEST_URL").unwrap();
    let navigate = client
        .start_page_action(opener, TaskAction::Navigate(url))
        .await
        .unwrap();
    let entry = client.wait_page_action(navigate).await.unwrap();
    let open = client
        .start_page_action(
            opener,
            TaskAction::OpenPopup {
                document: entry.document.clone(),
                expression: "!!window.open('/late','cancelDuringCreation')".into(),
            },
        )
        .await
        .unwrap();
    assert!(client.wait_page_action(open).await.is_err());
    assert_eq!(
        client.task_status(task).await.unwrap(),
        TaskStatus::Cancelling
    );
    assert!(
        client
            .task_pages(task)
            .await
            .unwrap()
            .iter()
            .all(|p| p.closing)
    );
    println!("cancelling {}", opener.id);
    assert_eq!(
        client.wait_task_end(task).await.unwrap(),
        TaskStatus::Cancelled
    );
    assert!(client.task_pages(task).await.unwrap().is_empty());
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn intervention() {
    use ai4ld_core::browser::{BrowserClient, task::*};
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::existing().await.unwrap();
    let task = client.begin_task().await.unwrap();
    let page = client.new_task_page(task).await.unwrap();
    let url = env::var("AI4LD_TEST_URL").unwrap();
    let op = client
        .start_page_action(page, TaskAction::Navigate(url.replace("/paper", "/entry")))
        .await
        .unwrap();
    let entry = client.wait_page_action(op).await.unwrap();
    let observer = BrowserClient::existing().await.unwrap();
    let (request, noticed) = tokio::join!(
        client.request_intervention(page, &entry.document, "查阅档案", "确认访问"),
        observer.wait_for_intervention(task)
    );
    let request = request.unwrap();
    let noticed = noticed.unwrap();
    assert_eq!(request, noticed);
    assert_eq!((&*noticed.step, &*noticed.reason), ("查阅档案", "确认访问"));
    assert!(!noticed.presented);
    assert_eq!(client.task_status(task).await.unwrap(), TaskStatus::Active);
    let probe = |js: &str| TaskAction::Evaluate {
        document: entry.document.clone(),
        expression: js.into(),
    };
    let token_op = client
        .start_page_action(page, probe("token"))
        .await
        .unwrap();
    let token = client.wait_page_action(token_op).await.unwrap().value;
    let other = client.begin_task().await.unwrap();
    let opener = client.new_task_page(other).await.unwrap();
    let open = client
        .start_page_action(
            opener,
            TaskAction::Navigate(url.replace("/paper", "/source")),
        )
        .await
        .unwrap();
    let source = client.wait_page_action(open).await.unwrap();
    let open = client
        .start_page_action(
            opener,
            TaskAction::OpenPopup {
                document: source.document,
                expression: "window.access=window.open('/popup')".into(),
            },
        )
        .await
        .unwrap();
    let popup = client.wait_page_action(open).await.unwrap().popup.unwrap();
    let wait_document = async |path: &'static str| {
        loop {
            if let Some(p) = client
                .task_pages(other)
                .await
                .unwrap()
                .into_iter()
                .find(|p| p.document.is_some() && p.address.ends_with(path))
            {
                break (p.page, p.document.unwrap());
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    };
    let (_, document) = wait_document("/popup").await;
    let original = client
        .start_page_action(
            popup,
            TaskAction::Evaluate {
                document: document.clone(),
                expression: "opener.access===window && token".into(),
            },
        )
        .await
        .unwrap();
    let original = client.wait_page_action(original).await.unwrap().value;
    assert!(original.is_string());
    let second = client
        .request_intervention(popup, &document, "补充材料", "在弹窗中选择资料")
        .await
        .unwrap();
    println!("pending {} {} {}", page.id, opener.id, popup.id);
    std::io::stdin().read_line(&mut String::new()).unwrap();
    let observed = observer.interventions(task).await.unwrap().remove(0);
    assert!(observed.presented && observed.review_requested);
    let ready = client
        .start_page_action(page, probe("!!window.done"))
        .await
        .unwrap();
    assert_eq!(client.wait_page_action(ready).await.unwrap().value, false);
    client.resolve_intervention(&observed, false).await.unwrap();
    assert!(client.resolve_intervention(&observed, true).await.is_err());
    println!("denied {:?}", observed.id);
    std::io::stdin().read_line(&mut String::new()).unwrap();
    let next = observer.interventions(task).await.unwrap().remove(0);
    assert!(!next.review_requested);
    let confirmed = client
        .start_page_action(page, probe("done && token"))
        .await
        .unwrap();
    assert_eq!(
        client.wait_page_action(confirmed).await.unwrap().value,
        token
    );
    client.resolve_intervention(&next, true).await.unwrap();
    assert!(observer.interventions(task).await.unwrap().is_empty());
    assert!(observer.present_intervention(next.id).await.is_err());
    println!("resumed {:?}", next.id);
    std::io::stdin().read_line(&mut String::new()).unwrap();
    let resume = client
        .start_page_action(page, probe("token"))
        .await
        .unwrap();
    assert_eq!(client.wait_page_action(resume).await.unwrap().value, token);
    assert_eq!(
        observer.interventions(other).await.unwrap(),
        vec![second.clone()]
    );
    observer.present_intervention(second.id).await.unwrap();
    let (child, child_doc) = wait_document("/manual").await;
    println!("manual {}", child.id);
    std::io::stdin().read_line(&mut String::new()).unwrap();
    let check = client
        .start_page_action(
            child,
            TaskAction::Evaluate {
                document: child_doc,
                expression: "done && opener.token".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        client.wait_page_action(check).await.unwrap().value,
        original
    );
    let second = client.interventions(other).await.unwrap().remove(0);
    client.resolve_intervention(&second, true).await.unwrap();
    println!("restored {}", child.id);
    std::io::stdin().read_line(&mut String::new()).unwrap();
    let closing = client
        .request_intervention(popup, &document, "查阅附录", "核对内容")
        .await
        .unwrap();
    client.present_intervention(closing.id).await.unwrap();
    let _ = client
        .start_page_action(
            popup,
            TaskAction::Evaluate {
                document,
                expression: "window.close()".into(),
            },
        )
        .await
        .unwrap();
    while client
        .task_pages(other)
        .await
        .unwrap()
        .iter()
        .any(|p| p.page == popup)
    {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let closed = client.interventions(other).await.unwrap().remove(0);
    assert!(!closed.presented && closed.feedback.contains("关闭"));
    assert!(client.review_intervention(closing.id).await.is_err());
    assert!(client.resolve_intervention(&closing, true).await.is_err());
    client.withdraw_intervention(closing.id).await.unwrap();
    client.finish_task(other).await.unwrap();
    assert_eq!(
        client.wait_task_end(other).await.unwrap(),
        TaskStatus::Finished
    );
    client.finish_task(task).await.unwrap();
    assert_eq!(
        client.wait_task_end(task).await.unwrap(),
        TaskStatus::Finished
    );
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn intervention_races() {
    use ai4ld_core::browser::{BrowserClient, task::*};
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::existing().await.unwrap();
    let task = client.begin_task().await.unwrap();
    let page = client.new_task_page(task).await.unwrap();
    let url = env::var("AI4LD_TEST_URL").unwrap();
    let op = client
        .start_page_action(page, TaskAction::Navigate(url.replace("/paper", "/reload")))
        .await
        .unwrap();
    let entry = client.wait_page_action(op).await.unwrap();
    let current = async |previous: &str| {
        loop {
            if let Some(doc) = client.task_pages(task).await.unwrap()[0].document.clone()
                && doc != previous
            {
                return doc;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    };
    let stale = client
        .request_intervention(page, &entry.document, "确认版本", "核查记录")
        .await
        .unwrap();
    println!("replace {}", page.id);
    let doc = current(&entry.document).await;
    assert!(
        client
            .page_result(op)
            .await
            .unwrap_err()
            .to_string()
            .contains("文档已失效")
    );
    let err = client
        .present_intervention(stale.id)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("确认版本") && err.contains("文档已失效"),
        "{err}"
    );
    println!("failed {err}");
    assert!(
        client.interventions(task).await.unwrap()[0]
            .feedback
            .contains("文档已失效")
    );
    client.withdraw_intervention(stale.id).await.unwrap();
    let pending = client
        .request_intervention(page, &doc, "登录", "完成跳转")
        .await
        .unwrap();
    assert!(client.present_intervention(stale.id).await.is_err());
    assert!(client.close_task_page(page).await.is_err());
    assert!(
        client
            .retain_service_page(uuid::Uuid::new_v4(), None, page, &doc)
            .await
            .is_err()
    );
    assert!(client.finish_task(task).await.is_err());
    assert!(
        client
            .start_page_action(page, TaskAction::Navigate(url))
            .await
            .is_err()
    );
    client.present_intervention(pending.id).await.unwrap();
    client.review_intervention(pending.id).await.unwrap();
    let before_navigation = client.interventions(task).await.unwrap().remove(0);
    println!("navigate {}", page.id);
    let doc = current(&doc).await;
    assert!(
        client
            .resolve_intervention(&before_navigation, true)
            .await
            .is_err()
    );
    let after_navigation = client.interventions(task).await.unwrap().remove(0);
    assert_eq!(after_navigation.document, doc);
    assert!(after_navigation.presented);
    client.withdraw_intervention(pending.id).await.unwrap();
    assert!(client.present_intervention(pending.id).await.is_err());
    assert!(
        client
            .resolve_intervention(&after_navigation, true)
            .await
            .is_err()
    );
    println!("expired {}", page.id);
    std::io::stdin().read_line(&mut String::new()).unwrap();
    let last = client
        .request_intervention(page, &doc, "确认版本", "核查记录")
        .await
        .unwrap();
    client.present_intervention(last.id).await.unwrap();
    client.review_intervention(last.id).await.unwrap();
    let reviewing = client.interventions(task).await.unwrap().remove(0);
    println!("reviewing {}", page.id);
    while client.task_status(task).await.unwrap() == TaskStatus::Active {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(client.resolve_intervention(&reviewing, true).await.is_err());
    assert!(client.present_intervention(reviewing.id).await.is_err());
    assert_eq!(
        client.wait_task_end(task).await.unwrap(),
        TaskStatus::Cancelled
    );
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn service_page() {
    use ai4ld_core::browser::{BrowserClient, task::*};
    use uuid::Uuid;
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::existing().await.unwrap();
    let service = Uuid::new_v4();
    let task = client.begin_task().await.unwrap();
    let target = client.new_task_page(task).await.unwrap();
    let url = env::var("AI4LD_TEST_URL").unwrap();
    let load = client
        .start_page_action(target, TaskAction::Navigate(url))
        .await
        .unwrap();
    let doc = client.wait_page_action(load).await.unwrap().document;
    let retained = client
        .retain_service_page(service, None, target, &doc)
        .await
        .unwrap();
    client.finish_task(task).await.unwrap();
    assert_eq!(
        client.wait_task_end(task).await.unwrap(),
        TaskStatus::Finished
    );
    let state = client.service_page(service).await.unwrap().unwrap();
    assert_eq!(state.page, retained);
    assert!(state.main_document.committed && state.main_document.loaded);
    assert_eq!(state.main_document.status, Some(200));
    assert_eq!(state.main_document.error, None);
    assert_eq!(state.document, Some(doc.clone()));
    assert!(!state.occupied);
    assert!(client.page_result(load).await.is_err());
    let next = client.begin_task().await.unwrap();
    let held = client.acquire_service_page(next, retained).await.unwrap();
    assert_eq!(held.id, target.id);
    let op = client
        .start_page_action(
            held,
            TaskAction::Evaluate {
                document: doc,
                expression: "document.title".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(client.wait_page_action(op).await.unwrap().value, "Reading");
    client.finish_task(next).await.unwrap();
    client.release_service_page(retained).await.unwrap();
    println!("released {}", target.id);
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn service_popup() {
    use ai4ld_core::browser::{BrowserClient, task::*};
    use std::time::Duration;
    use uuid::Uuid;
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::existing().await.unwrap();
    let service = Uuid::new_v4();
    let url = env::var("AI4LD_TEST_URL").unwrap();
    let navigate = async |task, path: &str| {
        let page = client.new_task_page(task).await.unwrap();
        let op = client
            .start_page_action(page, TaskAction::Navigate(url.replace("/paper", path)))
            .await
            .unwrap();
        (page, client.wait_page_action(op).await.unwrap().document)
    };
    let task = client.begin_task().await.unwrap();
    let (opener, doc) = navigate(task, "/entry").await;
    let (helper, _) = navigate(task, "/helper").await;
    let open = client
        .start_page_action(
            opener,
            TaskAction::OpenPopup {
                document: doc,
                expression: "window.open('/target')".into(),
            },
        )
        .await
        .unwrap();
    let target = client.wait_page_action(open).await.unwrap().popup.unwrap();
    let doc = loop {
        if let Some(doc) = client
            .task_pages(task)
            .await
            .unwrap()
            .into_iter()
            .find(|p| p.page == target && p.address.ends_with("/target"))
            .and_then(|p| p.document)
        {
            break doc;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    };
    let evaluate = async |page, expression: &str| {
        let op = client
            .start_page_action(
                page,
                TaskAction::Evaluate {
                    document: doc.clone(),
                    expression: expression.into(),
                },
            )
            .await
            .unwrap();
        client.wait_page_action(op).await.unwrap().value
    };
    let marker = evaluate(target, "window.marker = crypto.randomUUID()").await;
    assert!(marker.is_string());
    let first = client
        .retain_service_page(service, None, target, &doc)
        .await
        .unwrap();
    client.finish_task(task).await.unwrap();
    assert_eq!(
        client.wait_task_end(task).await.unwrap(),
        TaskStatus::Finished
    );
    assert!(client.task_pages(task).await.unwrap().is_empty());
    println!("popup {} {} {}", opener.id, helper.id, target.id);
    let user = client.begin_task().await.unwrap();
    let held = client.acquire_service_page(user, first).await.unwrap();
    assert_eq!(held.id, target.id);
    assert_eq!(
        evaluate(held, "(!opener || opener.closed) && window.marker").await,
        marker
    );
    let other = client.begin_task().await.unwrap();
    let (unrelated, original) = navigate(other, "/other").await;
    let second = client
        .retain_service_page(Uuid::new_v4(), None, unrelated, &original)
        .await
        .unwrap();
    let (next, verified) = navigate(other, "/next").await;
    let replace = async || {
        client
            .retain_service_page(service, Some(first), next, &verified)
            .await
    };
    assert!(client.acquire_service_page(other, first).await.is_err());
    assert!(client.release_service_page(first).await.is_err());
    assert!(replace().await.is_err());
    assert_eq!(evaluate(held, "window.marker").await, marker);
    client.finish_task(user).await.unwrap();
    assert_eq!(
        client.service_page(service).await.unwrap().unwrap().page,
        first
    );
    let current = replace().await.unwrap();
    assert_ne!(current, first);
    assert!(client.release_service_page(first).await.is_err());
    assert!(client.acquire_service_page(other, first).await.is_err());
    let (late, stale) = navigate(other, "/late").await;
    assert!(
        client
            .retain_service_page(service, Some(first), late, &stale)
            .await
            .is_err()
    );
    assert!(
        client
            .retain_service_page(service, None, late, &stale)
            .await
            .is_err()
    );
    client.finish_task(other).await.unwrap();
    client.wait_task_end(other).await.unwrap();
    assert_eq!(
        client.service_page(service).await.unwrap().unwrap().page,
        current
    );
    assert_eq!(
        client
            .service_page(second.service)
            .await
            .unwrap()
            .unwrap()
            .page,
        second
    );
    client.release_service_page(second).await.unwrap();
    client.release_service_page(current).await.unwrap();
    println!("closed {} {} {}", late.id, next.id, unrelated.id);
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn service_control() {
    use ai4ld_core::browser::{BrowserClient, task::*};
    use uuid::Uuid;
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::existing().await.unwrap();
    let service = Uuid::new_v4();
    let task = client.begin_task().await.unwrap();
    let target = client.new_task_page(task).await.unwrap();
    let url = env::var("AI4LD_TEST_URL")
        .unwrap()
        .replace("/paper", "/control");
    let load = client
        .start_page_action(target, TaskAction::Navigate(url))
        .await
        .unwrap();
    let doc = client.wait_page_action(load).await.unwrap().document;
    let retained = client
        .retain_service_page(service, None, target, &doc)
        .await
        .unwrap();
    client.finish_task(task).await.unwrap();
    let stop = |phase| {
        println!("{} {}", phase, target.id);
        std::io::stdin().read_line(&mut String::new()).unwrap();
    };
    stop("idle");
    let next = client.begin_task().await.unwrap();
    let held = client.acquire_service_page(next, retained).await.unwrap();
    assert!(client.close_task_page(held).await.is_err());
    stop("held");
    let action = client
        .start_page_action(
            held,
            TaskAction::Evaluate {
                document: doc.clone(),
                expression: "window.clicks".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(client.wait_page_action(action).await.unwrap().value, 1);
    client.cancel_task(next).await.unwrap();
    assert_eq!(
        client.wait_task_end(next).await.unwrap(),
        TaskStatus::Cancelled
    );
    stop("idle");
    let refreshed = client.service_page(service).await.unwrap().unwrap();
    assert_eq!(refreshed.page, retained);
    assert_ne!(refreshed.document, Some(doc));
    assert_eq!(refreshed.last_operation, Some(Ok(())));
    stop("refreshed");
    assert!(client.service_page(service).await.unwrap().is_none());
    assert!(client.release_service_page(retained).await.is_err());
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn service_restart() {
    use ai4ld_core::browser::{BrowserClient, task::*};
    use uuid::Uuid;
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::existing().await.unwrap();
    let service = Uuid::new_v4();
    let url = env::var("AI4LD_TEST_URL")
        .unwrap()
        .replace("/paper", "/saved");
    let load = async |browser: &BrowserClient| {
        let task = browser.begin_task().await.unwrap();
        let page = browser.new_task_page(task).await.unwrap();
        let op = browser
            .start_page_action(page, TaskAction::Navigate(url.clone()))
            .await
            .unwrap();
        let doc = browser.wait_page_action(op).await.unwrap().document;
        let reference = browser
            .retain_service_page(service, None, page, &doc)
            .await
            .unwrap();
        (reference, page, doc)
    };
    let (old, page, doc) = load(&client).await;
    let op = client
        .start_page_action(
            page,
            TaskAction::Evaluate {
                document: doc,
                expression: "Promise.reject('rejected')".into(),
            },
        )
        .await
        .unwrap();
    let reason = client.wait_page_action(op).await.unwrap_err().to_string();
    assert!(reason.contains("页面脚本执行失败"));
    client.finish_task(page.task).await.unwrap();
    let state = client.service_page(service).await.unwrap().unwrap();
    assert_eq!(state.last_operation, Some(Err(reason.clone())));
    println!("failed {}", page.id);
    std::io::stdin().read_line(&mut String::new()).unwrap();
    let refreshed = client.service_page(service).await.unwrap().unwrap();
    assert_ne!(refreshed.document, state.document);
    assert!(refreshed.document.is_some());
    assert_eq!(refreshed.last_operation, Some(Err(reason)));
    assert!(state.error.is_empty());
    println!("restart {}", page.id);
    std::io::stdin().read_line(&mut String::new()).unwrap();
    let restarted = BrowserClient::existing().await.unwrap();
    assert_ne!(client.instance(), restarted.instance());
    assert!(client.service_page(service).await.is_err());
    assert!(restarted.service_page(service).await.unwrap().is_none());
    let (new, current, _) = load(&restarted).await;
    restarted.finish_task(current.task).await.unwrap();
    assert_ne!(old, new);
    assert!(restarted.release_service_page(old).await.is_err());
    let current = restarted.service_page(service).await.unwrap().unwrap();
    assert_eq!(current.last_operation, Some(Ok(())));
    assert_eq!(current.page, new);
    restarted.release_service_page(new).await.unwrap();
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn service_cancel() {
    use ai4ld_core::browser::{BrowserClient, task::*};
    use uuid::Uuid;
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let client = BrowserClient::existing().await.unwrap();
    let service = Uuid::new_v4();
    let task = client.begin_task().await.unwrap();
    let page = client.new_task_page(task).await.unwrap();
    let url = env::var("AI4LD_TEST_URL")
        .unwrap()
        .replace("/paper", "/cancel");
    let load = async || {
        let op = client
            .start_page_action(page, TaskAction::Navigate(url.clone()))
            .await
            .unwrap();
        client.wait_page_action(op).await.unwrap().document
    };
    let stale = load().await;
    let doc = load().await;
    assert_ne!(doc, stale);
    assert!(
        client
            .retain_service_page(service, None, page, &stale)
            .await
            .is_err()
    );
    let retained = client
        .retain_service_page(service, None, page, &doc)
        .await
        .unwrap();
    client.finish_task(task).await.unwrap();
    let next = client.begin_task().await.unwrap();
    let held = client.acquire_service_page(next, retained).await.unwrap();
    let pending = client
        .start_page_action(
            held,
            TaskAction::Evaluate {
                document: doc,
                expression: "fetch('/wait').then(() => 'late')".into(),
            },
        )
        .await
        .unwrap();
    println!("waiting {}", held.id);
    std::io::stdin().read_line(&mut String::new()).unwrap();
    assert!(client.finish_task(next).await.is_err());
    assert_eq!(
        client.cancel_task(next).await.unwrap(),
        TaskStatus::Cancelling
    );
    println!("cancelling {}", held.id);
    let closing = client.service_page(service).await.unwrap().unwrap();
    assert!(closing.occupied && closing.closing);
    assert!(client.release_service_page(retained).await.is_err());
    assert_eq!(
        client.wait_task_end(next).await.unwrap(),
        TaskStatus::Cancelled
    );
    assert!(client.page_result(pending).await.is_err());
    assert!(client.service_page(service).await.unwrap().is_none());
    println!("cancelled {}", held.id);
}

#[path = "browser/capacity.rs"]
mod capacity;

#[cfg(feature = "test-support")]
#[test]
#[ignore = "isolated Apple Silicon desktop fixture"]
fn session_research() {
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let session = env::var("AI4LD_SAMPLE_SESSION").unwrap().parse().unwrap();
    let app = ai4ld_core::app_dir().unwrap();
    if let Ok(batch) = env::var("AI4LD_SAMPLE_OBSERVATIONS") {
        for (session, query, record) in serde_json::from_str::<
            Vec<(uuid::Uuid, ai4ld_core::library::search::Query, String)>,
        >(&batch)
        .unwrap()
        {
            let result = ai4ld_core::provider::delayed_sample(
                &app,
                session,
                query,
                record.as_bytes(),
                || {},
            )
            .unwrap();
            assert!(result.valid > 0, "{result:?}");
        }
        return;
    }
    if let Ok(rows) = env::var("AI4LD_SAMPLE_CROSSREF") {
        use ai4ld_core::{library::search::Query, provider::delayed_sample};
        for record in serde_json::from_str::<Vec<serde_json::Value>>(&rows).unwrap() {
            let query = Query::CrossrefExact {
                doi: vec![record["DOI"].as_str().unwrap().into()],
            };
            let body = serde_json::json!({"message":record, "message-type":"work","status":"ok"});
            let result =
                delayed_sample(&app, session, query, body.to_string().as_bytes(), || {}).unwrap();
            assert_eq!(result.valid, 1);
        }
        return;
    }
    if env::var_os("AI4LD_SAMPLE_PMLR").is_some() {
        use ai4ld_core::{library::search::Query, provider::delayed_sample};
        let body = include_str!("../src/provider/samples/article.html")
            .replace("Testing &amp; estimation", "");
        let publisher = body.replace(
            "https://raw.githubusercontent.com/mlresearch/v300/main/assets/",
            "https://proceedings.mlr.press/v300/",
        );
        for record in [body, publisher] {
            let query = Query::PmlrExact {
                article: vec!["pmlr-v300-hirose26a".into()],
            };
            let result = delayed_sample(&app, session, query, record.as_bytes(), || {}).unwrap();
            assert_eq!(result.valid, 1);
        }
        return;
    }
    ai4ld_core::provider::crossref_sample(&app, session);
    if env::var_os("AI4LD_SAMPLE_SHARED_JOURNAL").is_some() {
        use ai4ld_core::library::{
            Library, Metadata, Observation, Publication, PublicationType,
            sources::{SourceLookup, SourceTarget},
        };
        let library = Library::in_app_dir(&app);
        let lookup = library.create_session(None).unwrap().session_id;
        for id in ["S7407053284", "S7407061930"] {
            ai4ld_core::provider::source_sample(
                &app, lookup, SourceLookup {target:SourceTarget::Id(id.into()),limit:25},
                serde_json::json!({"id":id,"display_name":"ZGD","type":"journal","issn":["2698-6752"]}).to_string().as_bytes(), ||{}
            ).unwrap();
        }
        library
            .admit(Publication {
                doi: Some("10.1234/shared"),
                title: Some("Shared journal"),
                source: Some(&Observation {
                    provider: "crossref".into(),
                    record_id: "10.1234/shared".into(),
                    observed_at: 1,
                }),
                metadata: Metadata {
                    publication_type: Some(PublicationType::Journal),
                    issns: &["2698-6752"],
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap();
    }
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn use_prepared_service() {
    use ai4ld_core::{
        access,
        browser::{BrowserClient, task::TaskStatus},
    };
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let service = access::settings().unwrap().services[0].id;
    let client = BrowserClient::existing().await.unwrap();
    let target = client.service_page(service).await.unwrap().unwrap();
    let task = client.begin_task().await.unwrap();
    let held = client
        .acquire_service_page(task, target.page)
        .await
        .unwrap();
    println!("held {}", held.id);
    let mut signal = String::new();
    std::io::stdin().read_line(&mut signal).unwrap();
    client.finish_task(task).await.unwrap();
    assert_eq!(
        client.wait_task_end(task).await.unwrap(),
        TaskStatus::Finished
    );
}

#[test]
fn managed_preparation_settles_only_after_native_closure() {
    use ai4ld_core::{
        access::{self, prepare::*},
        browser::{BrowserCommand, BrowserReply, task::*},
    };
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use std::time::{Duration, SystemTime};
    use tokio::time::timeout;
    isolated(|| {
        let settings = access::change(access::Change::Add {
            entry: access::Entry::Direct {
                url: "https://journal.example/".into(),
            },
            institution_revision: None,
        })
        .unwrap();
        let id = settings.services[0].id;
        let article = admit_recovery_record();
        let revision = access::change(access::Change::Map {
            target: access::MappingTarget::Journal {
                issn: "0028-0836".into(),
                source_id: None,
            },
            service_id: id,
            revision: None,
        })
        .unwrap()
        .mappings[0]
            .revision;
        let host = DesktopHost::claim().unwrap();
        let server = host.service().unwrap();
        let client = server.client();
        let session = Session::default();
        let reader = client.clone();
        let owner = session.clone();
        let detached = Arc::new(AtomicBool::new(false));
        let missing = detached.clone();
        let released = Arc::new(AtomicBool::new(false));
        let closed = released.clone();
        let created = Arc::new(tokio::sync::Notify::new());
        let native = created.clone();
        let retain = Arc::new(AtomicBool::new(false));
        let retaining = retain.clone();
        let receipt = Arc::new(tokio::sync::Notify::new());
        let retained = receipt.clone();
        let dispatch = Arc::new(tokio::sync::Notify::new());
        let sent = dispatch.clone();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                // Model the CEF boundary with a page waiting for its observer and a
                // delayed OnBeforeClose. Use real IPC for every preparation request.
                let server = tokio::spawn(server.run(
                    || std::future::ready(true),
                    move |command| {
                        let client = client.clone();
                        let session = session.clone();
                        let closed = closed.clone();
                        let native = native.clone();
                        let missing = missing.clone();
                        let retaining = retaining.clone();
                        let retained = retained.clone();
                        let sent = sent.clone();
                        async move {
                            match command {
                                BrowserCommand::Prepare(request) => Ok(BrowserReply::Prepared(
                                    Box::new(session.handle(client, request).await),
                                )),
                                BrowserCommand::ChangeAccess(change) => {
                                    Ok(BrowserReply::AccessChanged(Box::new(
                                        session
                                            .change(change, |_| false)
                                            .map(|(settings, _)| settings),
                                    )))
                                }
                                BrowserCommand::Task(command) => {
                                    Ok(BrowserReply::Task(match command {
                                        TaskCommand::Service(_) => TaskReply::Service(None),
                                        TaskCommand::Begin => TaskReply::Started(TaskId::new_v4()),
                                        TaskCommand::NewServicePage(task, None) => {
                                            TaskReply::Created(TaskPage { task, id: 2 })
                                        }
                                        TaskCommand::Ready(_)
                                            if retaining.load(Ordering::SeqCst) =>
                                        {
                                            TaskReply::Ready(true)
                                        }
                                        TaskCommand::Start(page, _) => {
                                            TaskReply::Accepted(PageOperation { page, sequence: 1 })
                                        }
                                        TaskCommand::Poll(_) => {
                                            TaskReply::Result(Some(PageResult {
                                                main_document: MainDocument {
                                                    challenge: false,
                                                    committed: true,
                                                    status: Some(200),
                                                    loaded: true,
                                                    error: None,
                                                },
                                                address: "https://journal.example/".into(),
                                                document: "landing".into(),
                                                popup: None,
                                                value: "target".into(),
                                            }))
                                        }
                                        TaskCommand::Retain { service, .. } => {
                                            sent.notify_one();
                                            retained.notified().await;
                                            TaskReply::Retained(ServicePage {
                                                service,
                                                generation: ServiceGeneration::new_v4(),
                                            })
                                        }
                                        TaskCommand::Finish(_) | TaskCommand::Status(_)
                                            if retaining.load(Ordering::SeqCst) =>
                                        {
                                            TaskReply::Status(TaskStatus::Finished)
                                        }
                                        TaskCommand::Ready(_) => {
                                            native.notify_one();
                                            TaskReply::Ready(false)
                                        }
                                        TaskCommand::Interventions(_) => {
                                            TaskReply::Interventions(vec![])
                                        }
                                        TaskCommand::Cancel(_) => {
                                            TaskReply::Status(TaskStatus::Cancelling)
                                        }
                                        TaskCommand::Status(_)
                                            if missing.load(Ordering::SeqCst) =>
                                        {
                                            return Err("任务引用已失效".into());
                                        }
                                        TaskCommand::Status(_) => {
                                            TaskReply::Status(if closed.load(Ordering::SeqCst) {
                                                TaskStatus::Cancelled
                                            } else {
                                                TaskStatus::Cancelling
                                            })
                                        }
                                        _ => return Err("不支持的页面操作".into()),
                                    }))
                                }
                                _ => Err("不支持的宿主操作".into()),
                            }
                        }
                    },
                ));
                let request = |id, action| Request::new(id, action).unwrap().run(|_| {});
                let call = request(id, Action::Submit).await.unwrap().latest.unwrap();
                assert!(!call.settled);
                timeout(Duration::from_secs(3), created.notified())
                    .await
                    .unwrap();
                let mut task =
                    RecordRecovery::new(&reader, article.paper_id, &article.primary_identity);
                let stop = ai4ld_core::provider::CancellationToken::new();
                let mut joined = None;
                let _ = timeout(
                    Duration::from_secs(3),
                    task.observe(
                        AccessEvidence::AuthenticationRequired,
                        None,
                        stop.clone(),
                        |state| {
                            let attempt = state.latest.as_ref().unwrap();
                            assert_eq!(state.service_id, id);
                            joined = Some(attempt.id);
                            stop.cancel();
                        },
                    ),
                )
                .await
                .unwrap()
                .unwrap();
                let joined = joined.expect("the target journal must join active preparation");
                assert_ne!(joined, call.id);
                assert_eq!(
                    request(joined, Action::Progress)
                        .await
                        .unwrap()
                        .latest
                        .unwrap()
                        .result,
                    Outcome::Cancelled
                );
                assert!(matches!(
                    task.observe(
                        AccessEvidence::AuthenticationRequired,
                        None,
                        stop,
                        |_| panic!()
                    )
                    .await
                    .unwrap(),
                    Recovery::Stopped
                ));
                access::change_async(access::Change::Unmap { revision })
                    .await
                    .unwrap();
                let mut shorter = Request::new(id, Action::Submit).unwrap();
                shorter.deadline = Some(SystemTime::now() + Duration::from_millis(180));
                let other = shorter.run(|_| {}).await.unwrap().latest.unwrap();
                assert_ne!(call.id, other.id);
                let expired = timeout(Duration::from_secs(2), request(other.id, Action::Wait))
                    .await
                    .unwrap()
                    .unwrap()
                    .latest
                    .unwrap();
                assert_eq!(expired.result, Outcome::TimedOut);
                assert!(
                    !request(call.id, Action::Progress)
                        .await
                        .unwrap()
                        .latest
                        .unwrap()
                        .settled
                );
                let cancel = request(call.id, Action::Cancel)
                    .await
                    .unwrap()
                    .latest
                    .unwrap();
                assert_eq!(cancel.result, Outcome::Cancelling);
                assert!(!cancel.settled);
                let revision = access::settings().unwrap().services[0].revision;
                let remove = || {
                    access::change_async(access::Change::Remove {
                        id,
                        revision,
                        unlink: vec![],
                    })
                };
                let blocked = remove().await.unwrap_err();
                assert_eq!(blocked.kind, ai4ld_core::ErrorKind::AccessConflict);
                assert!(blocked.message.contains(&call.id.to_string()));
                assert!(
                    timeout(Duration::from_millis(150), request(call.id, Action::Wait))
                        .await
                        .is_err()
                );
                released.store(true, Ordering::SeqCst);
                let result = timeout(Duration::from_secs(3), request(call.id, Action::Wait))
                    .await
                    .unwrap()
                    .unwrap()
                    .latest
                    .unwrap();
                assert!(result.settled);
                assert_eq!(result.result, Outcome::Cancelled);
                assert!(owner.begin_clear(&owner.impact()));
                assert!(owner.clear());
                assert!(request(id, Action::Status).await.unwrap().latest.is_none());
                assert!(
                    request(call.id, Action::Progress)
                        .await
                        .unwrap()
                        .latest
                        .unwrap()
                        .settled
                );
                detached.store(true, Ordering::SeqCst);
                let lost = request(id, Action::Submit)
                    .await
                    .unwrap()
                    .latest
                    .unwrap()
                    .id;
                request(lost, Action::Cancel).await.unwrap();
                let old = lost;
                let lost = timeout(Duration::from_secs(2), request(lost, Action::Wait))
                    .await
                    .unwrap()
                    .unwrap_err();
                assert!(lost.message.contains("无法确认"));
                assert_eq!(
                    remove().await.unwrap_err().kind,
                    ai4ld_core::ErrorKind::AccessConflict
                );
                assert!(owner.begin_clear(&owner.impact()));
                assert!(owner.clear());
                detached.store(false, Ordering::SeqCst);
                let current = request(id, Action::Submit)
                    .await
                    .unwrap()
                    .latest
                    .unwrap()
                    .id;
                assert!(request(old, Action::Cancel).await.is_err());
                assert!(
                    !request(current, Action::Progress)
                        .await
                        .unwrap()
                        .latest
                        .unwrap()
                        .settled
                );
                request(current, Action::Cancel).await.unwrap();
                assert!(
                    request(current, Action::Wait)
                        .await
                        .unwrap()
                        .latest
                        .unwrap()
                        .settled
                );
                // A late subscriber joins until the native retention receipt
                // has been collected, even after navigation has succeeded.
                retain.store(true, Ordering::SeqCst);
                let first = request(id, Action::Submit)
                    .await
                    .unwrap()
                    .latest
                    .unwrap()
                    .id;
                timeout(Duration::from_secs(2), dispatch.notified())
                    .await
                    .unwrap();
                let last = request(id, Action::Submit)
                    .await
                    .unwrap()
                    .latest
                    .unwrap()
                    .id;
                let withdrawn = request(id, Action::Submit)
                    .await
                    .unwrap()
                    .latest
                    .unwrap()
                    .id;
                assert_eq!(
                    request(withdrawn, Action::Cancel)
                        .await
                        .unwrap()
                        .latest
                        .unwrap()
                        .result,
                    Outcome::Cancelled
                );
                receipt.notify_one();
                for call in [first, last] {
                    assert_eq!(
                        timeout(Duration::from_secs(2), request(call, Action::Wait))
                            .await
                            .unwrap()
                            .unwrap()
                            .latest
                            .unwrap()
                            .result,
                        Outcome::Opened {
                            target_opened: true,
                            target_page_id: 2
                        }
                    );
                }
                assert!(remove().await.unwrap().services.is_empty());
                server.abort();
            });
    });
}

#[test]
fn recovery_requires_a_definite_barrier_and_target_record() {
    use ai4ld_core::{
        access::{
            self, Change, Entry, MappingTarget,
            prepare::{AccessEvidence::*, RecordRecovery, Recovery},
        },
        library::Identifier,
        provider::CancellationToken,
    };
    isolated(|| {
        let paper = admit_recovery_record();
        let host = DesktopHost::claim().unwrap();
        let server = host.service().unwrap();
        let client = server.client();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut task = RecordRecovery::new(&client, paper.paper_id, &paper.primary_identity);
            for fact in [Accessible, HttpForbidden, OptionalSignIn, Unknown] {
                assert!(matches!(
                    task.observe(fact, None, CancellationToken::new(), |_| panic!()).await.unwrap(),
                    Recovery::NotRequired
                ));
            }
            assert!(matches!(
                task.observe(AuthenticationRequired, None, CancellationToken::new(), |_| panic!()).await.unwrap(),
                Recovery::NoDefault(ids) if ids.is_empty()
            ));
            let mut expected = Vec::new();
            for (name, issn) in [("first", "0028-0836"), ("second", "0036-8075")] {
                let settings = access::change_async(Change::Add {
                    entry: Entry::Direct { url: format!("https://{name}.example/") },
                    institution_revision: None,
                }).await.unwrap();
                let id = settings.services.last().unwrap().id;
                expected.push(id);
                access::change_async(Change::Map {
                    service_id: id,
                    target: MappingTarget::Journal { issn: issn.into(), source_id: None },
                    revision: None,
                }).await.unwrap();
            }
            let ambiguous = tokio::time::timeout(std::time::Duration::from_secs(1),
                task.observe(AuthenticationRequired, None, CancellationToken::new(), |_| panic!())
            ).await.unwrap().unwrap();
            assert!(matches!(ambiguous, Recovery::NoDefault(ids) if ids == expected));
            let other = Identifier::Doi("10.1234/other".into());
            let mut wrong = RecordRecovery::new(&client, paper.paper_id, &other);
            assert!(wrong.observe(AuthenticationRequired, None, CancellationToken::new(), |_| panic!()).await.is_err());
            let mut expired = RecordRecovery::new(&client, paper.paper_id, &paper.primary_identity);
            for fact in [SharedSessionExpired, AuthenticationRequired] {
                assert!(matches!(
                    expired.observe(fact, None, CancellationToken::new(), |_| panic!()).await.unwrap(),
                    Recovery::Stopped
                ));
            }
        });
    });
}

fn admit_recovery_record() -> ai4ld_core::library::Paper {
    use ai4ld_core::library::{Library, Metadata, Observation, Publication, PublicationType};
    let library = Library::local().unwrap();
    let doi = "10.1234/recovery";
    library
        .admit(Publication {
            title: Some("Journal article"),
            doi: Some(doi),
            source: Some(&Observation {
                provider: "crossref".into(),
                record_id: doi.into(),
                observed_at: 1781000000000,
            }),
            metadata: Metadata {
                // Two untyped observations do not establish a print/electronic pair.
                issns: &["0028-0836", "0036-8075"],
                publication_type: Some(PublicationType::Journal),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    library.get(doi).unwrap()
}

#[tokio::test]
#[ignore = "isolated Apple Silicon desktop fixture"]
async fn concurrent_record_recovery() {
    use ai4ld_core::{
        access::prepare::{AccessEvidence::AuthenticationRequired, RecordRecovery, Recovery},
        browser::BrowserClient,
        provider::CancellationToken,
    };
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let article = admit_recovery_record();
    let client = BrowserClient::existing().await.unwrap();
    let recover = async || {
        let mut task = RecordRecovery::new(&client, article.paper_id, &article.primary_identity);
        let mut call = None;
        let result = task
            .observe(
                AuthenticationRequired,
                None,
                CancellationToken::new(),
                |state| {
                    let id = state.latest.as_ref().unwrap().id;
                    if call.replace(id).is_none() {
                        println!("joined {id}");
                    }
                },
            )
            .await
            .unwrap();
        let Recovery::Resume(page) = result else {
            panic!("{result:?}")
        };
        assert!(matches!(
            task.observe(
                AuthenticationRequired,
                None,
                CancellationToken::new(),
                |_| panic!()
            )
            .await
            .unwrap(),
            Recovery::Stopped
        ));
        (call.unwrap(), page)
    };
    let (left, right) = tokio::join!(recover(), recover());
    assert_ne!(left.0, right.0);
    assert_eq!(left.1, right.1);
    let current = client.service_page(left.1.service).await.unwrap().unwrap();
    assert_eq!(left.1, current.page);
    println!(
        "resumed {}",
        serde_json::to_string(&left.1.generation).unwrap()
    );
}

#[test]
fn unconfirmed_service_does_not_prevent_batch_cancellation_or_hide_other_results() {
    isolated(|| {
        use ai4ld_core::{
            access::{
                self,
                prepare::{batch::Command, *},
            },
            browser::{BrowserCommand, BrowserReply, task::*},
        };
        use std::{sync::Arc, time::Duration};

        let add = |url: &str| {
            access::change(access::Change::Add {
                entry: access::Entry::Direct { url: url.into() },
                institution_revision: None,
            })
            .unwrap()
        };
        add("https://first.example/");
        let settings = add("https://second.example/");
        let ids = settings.services.iter().map(|s| s.id).collect();
        let host = DesktopHost::claim().unwrap();
        let server = host.service().unwrap();
        let client = server.client();
        let owner = Session::default();
        let session = owner.clone();
        let first = Arc::new(std::sync::OnceLock::new());
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let _server = tokio::spawn(server.run(
                    || std::future::ready(true),
                    move |cmd| {
                        let first = first.clone();
                        let client = client.clone();
                        let session = session.clone();
                        async move {
                            match cmd {
                                BrowserCommand::Batch(req) => Ok(BrowserReply::Batch(Box::new(
                                    session.batch(client, req).await,
                                ))),
                                BrowserCommand::Task(c) => Ok(BrowserReply::Task(match c {
                                    TaskCommand::Service(_) => TaskReply::Service(None),
                                    TaskCommand::Interventions(_) => {
                                        TaskReply::Interventions(vec![])
                                    }
                                    TaskCommand::Begin => TaskReply::Started(TaskId::new_v4()),
                                    TaskCommand::NewServicePage(task, None) => {
                                        if first.set(task).is_ok() {
                                            return Err("first page could not be confirmed".into());
                                        }
                                        TaskReply::Created(TaskPage { task, id: 2 })
                                    }
                                    TaskCommand::Ready(_) => TaskReply::Ready(false),
                                    TaskCommand::Status(task) if first.get() == Some(&task) => {
                                        return Err("任务引用已失效".into());
                                    }
                                    TaskCommand::Status(_) => {
                                        TaskReply::Status(TaskStatus::Cancelled)
                                    }
                                    TaskCommand::Cancel(_) => {
                                        TaskReply::Status(TaskStatus::Cancelling)
                                    }
                                    _ => return Err("Unexpected task".into()),
                                })),
                                _ => Err("Unexpected command".into()),
                            }
                        }
                    },
                ));
                let req = Command::submit(ids, None)
                    .unwrap()
                    .run(false, |_, _| {})
                    .await
                    .unwrap();
                let id = req.batch_id.unwrap();
                let waiting = tokio::time::timeout(Duration::from_secs(5), async {
                    loop {
                        let state = Command::Progress { id }
                            .run(false, |_, _| {})
                            .await
                            .unwrap();
                        if state.items[0].latest.as_ref().unwrap().result == Outcome::Unconfirmed {
                            break state;
                        }
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
                .await
                .unwrap();
                assert_eq!(
                    waiting.items[1].latest.as_ref().unwrap().result,
                    Outcome::Queued
                );
                let cancelled = Command::Cancel { id }.run(false, |_, _| {}).await.unwrap();
                assert!(!cancelled.settled);
                let report = tokio::time::timeout(
                    Duration::from_secs(3),
                    Command::Progress { id }.run(true, |_, _| {}),
                )
                .await
                .unwrap()
                .unwrap();
                assert!(!report.settled);
                let first = report.items[0].latest.as_ref().unwrap();
                assert_eq!(first.result, Outcome::Unconfirmed);
                assert!(!first.settled);
                let second = report.items[1].latest.as_ref().unwrap();
                assert_eq!(second.result, Outcome::Cancelled);
                assert!(second.settled);
            });
    });
}

#[test]
#[ignore = "isolated desktop article"]
fn web_completion_article() {
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    admit_recovery_record();
}

mod web_completion {
    use super::*;
    use ai4ld_core::{
        browser::{BrowserCommand, BrowserReply, task::*},
        library::{
            completion::{Mode, Summary, web::Failure},
            *,
        },
        provider::{Coordinator, Wait},
    };

    // The simulated desktop can hold a verified page while another writer updates the library.
    fn during_visit(
        paper: &Paper,
        url: &'static str,
        change: impl Fn(&Library, uuid::Uuid) + Send + Copy + 'static,
    ) -> Summary {
        let host = DesktopHost::claim().unwrap();
        let server = host.service().unwrap();
        let id = paper.paper_id;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let handler = move |cmd| async move {
                let BrowserCommand::Task(command) = cmd else { return Err("unexpected service".into()) };
                let main_document = MainDocument { challenge:false, committed:true, loaded:true, status:Some(200), error:None };
                let address = url.to_owned();
                let document = "article".to_string();
                let reply = match command {
                    TaskCommand::Begin => TaskReply::Started(TaskId::new_v4()),
                    TaskCommand::NewPage(task) => TaskReply::Created(TaskPage{task,id:1}),
                    TaskCommand::Ready(_) => TaskReply::Ready(true),
                    TaskCommand::Start(page, action) => {
                        let sequence=if matches!(action,TaskAction::Evaluate {..}) {2} else {1};
                        TaskReply::Accepted(PageOperation{page,sequence})
                    }
                    TaskCommand::Pages(task) => TaskReply::Pages(vec![TaskPageState{
                        pdf_get: false,
                        main_document, document:Some(document), address, popup:None, page:TaskPage{task,id:1},error:String::new(),closing:false,
                    }]),
                    TaskCommand::Poll(op) => {
                        let value = if op.sequence == 1 {serde_json::Value::Null} else {
                            let dois=if url.contains("arxiv.org") {vec![]} else {vec!["10.1234/recovery"]};
                            let meta=if url==PMC {
                                vec!["https://pmc.ncbi.nlm.nih.gov/articles/PMC123/pdf/article.pdf",
                                     "https://pmc.ncbi.nlm.nih.gov/articles/PMC456/pdf/other.pdf"]
                            } else if url==ARXIV {
                                vec!["https://arxiv.org/pdf/2401.10001v1","https://arxiv.org/pdf/2401.10001v2","https://arxiv.org/pdf/2401.10002v2"]
                            } else if url==PII {
                                vec!["https://www.sciencedirect.com/science/article/pii/S1234567812345679/pdf",
                                     "https://www.sciencedirect.com/science/article/pii/S1234567812345678/pdfft?md5=temporary"]
                            } else {
                                vec!["https://journal.example/body.pdf","https://journal.example/x.pdf?sig=temporary"]
                            };
                            let mut fields=serde_json::json!({"landing":"target","dois":dois,
                                "pdf":{"meta":meta,"links":[]},
                                "abstracts":["page"],"dates":[["citation_online_date","2024/02/29"]]});
                            if url==MEDRXIV {
                                fields["dois"]=serde_json::json!(["10.1101/2020.09.09.20191205"]);
                                fields["dates"]=serde_json::json!([["dc.date","2020-09-10"],
                                    ["citation_publication_date","2020/01/01"],["citation_date","2020-09-10"]]);
                            }
                            if let Some(field)=url.strip_prefix("https://journal.example/failed-") {
                                fields[field]=serde_json::Value::Null;
                            }
                            fields
                        };
                        TaskReply::Result(Some(PageResult{main_document,document,address,value,popup:None}))
                    }
                    TaskCommand::Finish(_) => {
                        change(&Library::local().unwrap(),id);
                        TaskReply::Status(TaskStatus::Finishing)
                    }
                    TaskCommand::Status(_) => TaskReply::Status(TaskStatus::Finished),
                    _ => return Err("unexpected task".into())
                };
                Ok(BrowserReply::Task(reply))
            };
            let service = tokio::spawn(server.run(||async{true}, handler));
            let result = Library::local().unwrap().execute_completion(id,Mode::Web,&Coordinator::local().unwrap(),Wait::default()).await.unwrap();
            service.abort();
            result
        })
    }

    #[test]
    fn oxford_article_resources_require_a_confirmed_article_path() {
        isolated(|| {
            let paper = admit_recovery_record();
            for (url, expected) in [
                (
                    "https://academic.oup.com/bioinformatics/article/35/23/4872/5481109",
                    serde_json::json!({"resource":"5481109"}),
                ),
                (
                    "https://academic.oup.com/bioinformatics/advance-article/doi/10.1234/recovery/5481109",
                    serde_json::json!({"resource":"5481109"}),
                ),
                (
                    "https://academic.oup.com/search?q=5481109",
                    serde_json::Value::Null,
                ),
            ] {
                let web = during_visit(&paper, url, |_, _| {}).web.unwrap();
                let pdf = web.pdf.unwrap();
                assert_eq!(serde_json::to_value(&pdf).unwrap()["platform"], expected);
                assert!(pdf.locations.iter().any(|l| l.url == url));
            }
        })
    }

    const PII: &str = "https://www.sciencedirect.com/science/article/pii/S1234567812345678";
    #[test]
    fn platform_identity_and_refresh_survive_without_signed_or_other_article_links() {
        isolated(|| {
            let paper = admit_recovery_record();
            let report = during_visit(&paper, PII, |_, _| {}).web.unwrap();
            let pdf = report.pdf.unwrap();
            assert_eq!(pdf.locations.len(), 1);
            assert_eq!(pdf.locations[0].url, PII);
            assert_eq!(pdf.source.record_id, "https://doi.org/10.1234/recovery");
            assert_eq!(
                serde_json::to_value(&pdf).unwrap()["platform"]["pii"],
                "S1234567812345678"
            );
        })
    }

    const JOURNAL: &str = "https://journal.example/article";
    const ARXIV: &str = "https://arxiv.org/abs/2401.10001v2";
    const MEDRXIV: &str = "https://www.medrxiv.org/content/10.1101/2020.09.09.20191205v1";

    #[test]
    fn conflicting_posting_dates_do_not_backdate_first_publication() {
        isolated(|| {
            let lib = Library::local().unwrap();
            let published = EventDate::Day(2020, 9, 10);
            let confirmed = PublicationEvent {
                kind: EventKind::Posted,
                date: published,
                raw: "2020-09-10".into(),
                label: "date".into(),
                native: true,
                revision: Some(1),
                first_version: true,
            };
            let source = Observation {
                provider: "medrxiv".into(),
                record_id: "10.1101/2020.09.09.20191205".into(),
                observed_at: 1,
            };
            for known in [false, true] {
                let Admission::Created(paper) = lib
                    .admit(Publication {
                        doi: Some("10.1101/2020.09.09.20191205"),
                        title: Some("Sample"),
                        source: known.then_some(&source),
                        metadata: Metadata {
                            dates: if known {
                                std::slice::from_ref(&confirmed)
                            } else {
                                &[]
                            },
                            ..Default::default()
                        },
                        preprint: Some(NativePreprint::Medrxiv { version: Some("1") }),
                        ..Default::default()
                    })
                    .unwrap()
                else {
                    panic!()
                };
                let web = during_visit(&paper, MEDRXIV, |_, _| {}).web.unwrap();
                assert!(web.problem.is_none());
                assert_eq!(web.dates.len(), 3);
                let current = lib.get(&paper.paper_id.to_string()).unwrap();
                assert!(current.bibliography.abstract_text.is_some());
                let raw: Vec<_> = current
                    .bibliography
                    .dates
                    .iter()
                    .filter(|d| d.source.provider == "web")
                    .map(|d| (d.event.label.as_str(), d.event.raw.as_str()))
                    .collect();
                assert_eq!(
                    raw,
                    [
                        ("dc.date", "2020-09-10"),
                        ("citation_publication_date", "2020/01/01"),
                        ("citation_date", "2020-09-10")
                    ]
                );
                assert_eq!(current.timeline().first_public, known.then_some(published));
                assert!(matches!(
                    web.dates_result,
                    Some(completion::web::Field::Ambiguous)
                ));
                lib.delete(
                    paper.paper_id,
                    lib.delete_preview(paper.paper_id).unwrap().revision,
                )
                .unwrap();
            }
        });
    }

    fn draft(lib: &Library) -> Paper {
        let Admission::Created(paper) = lib
            .admit(Publication {
                title: Some("Draft"),
                preprint: Some(NativePreprint::Arxiv("2401.10001v2")),
                published_dois: &["10.1234/final"],
                ..Default::default()
            })
            .unwrap()
        else {
            panic!()
        };
        paper
    }

    #[test]
    fn preserves_concurrent_abstract_note_and_saves_dates() {
        isolated(|| {
            let paper = admit_recovery_record();
            let lib = Library::local().unwrap();
            let id = paper.paper_id;
            let result = during_visit(&paper, JOURNAL, |db, id| {
                db.save_note(id, &db.read_note(id).unwrap(), "independent")
                    .unwrap();
                db.admit(Publication {
                    doi: Some("10.1234/recovery"),
                    title: Some("Journal article"),
                    metadata: Metadata {
                        abstract_text: Some("concurrent"),
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .unwrap();
            });
            let saved = lib.get(&id.to_string()).unwrap();
            let pdf = saved
                .bibliography
                .discovery
                .last()
                .unwrap()
                .pdf_discovery()
                .unwrap();
            assert_eq!(pdf.target, paper.primary_identity);
            assert_eq!(pdf.coverage, PdfCoverage::Partial);
            assert_eq!(
                pdf.locations.last().unwrap().url,
                "https://journal.example/body.pdf"
            );
            assert!(!serde_json::to_string(&saved).unwrap().contains("temporary"));
            assert_eq!(
                lib.read_note(id).unwrap().markdown,
                "independent",
                "{result:?}"
            );
            assert_eq!(
                saved.bibliography.abstract_text.unwrap().value,
                "concurrent"
            );
            assert_eq!(
                saved.bibliography.dates[0].event.date,
                EventDate::Day(2024, 2, 29)
            );
        });
    }

    #[test]
    fn failed_article_fields_leave_other_facts_intact() {
        isolated(|| {
            for url in [
                "https://journal.example/failed-abstracts",
                "https://journal.example/failed-dates",
                "https://journal.example/failed-pdf",
            ] {
                let paper = admit_recovery_record();
                let report = during_visit(&paper, url, |_, _| {}).web.unwrap();
                let book = Library::local()
                    .unwrap()
                    .get("10.1234/recovery")
                    .unwrap()
                    .bibliography;
                assert!(report.problem.is_none(), "{report:?}");
                let facts = book.discovery.last().unwrap().pdf_discovery().unwrap();
                assert_eq!(facts.coverage == PdfCoverage::Failed, url.ends_with("pdf"));
                assert_eq!(book.abstract_text.is_none(), url.ends_with("abstracts"));
                assert_eq!(book.dates.is_empty(), url.ends_with("dates"));
                let db = Library::local().unwrap();
                db.delete(
                    paper.paper_id,
                    db.delete_preview(paper.paper_id).unwrap().revision,
                )
                .unwrap();
            }
        });
    }

    const PMC: &str = "https://pmc.ncbi.nlm.nih.gov/articles/PMC123/";

    #[test]
    fn pmc_discovery_keeps_only_the_current_article_pdf() {
        isolated(|| {
            let lib = Library::local().unwrap();
            let Admission::Created(paper) = lib
                .admit(Publication {
                    pmcid: Some("PMC123"),
                    title: Some("Article"),
                    ..Default::default()
                })
                .unwrap()
            else {
                panic!()
            };
            let report = during_visit(&paper, PMC, |_, _| {}).web.unwrap();
            let pdf = report.pdf.unwrap();
            let links: Vec<_> = pdf
                .locations
                .iter()
                .filter(|l| l.kind == LinkKind::Pdf)
                .map(|l| l.url.as_str())
                .collect();
            assert_eq!(
                links,
                ["https://pmc.ncbi.nlm.nih.gov/articles/PMC123/pdf/article.pdf"]
            );
            assert_eq!(pdf.coverage, PdfCoverage::Partial);
        });
    }

    #[test]
    fn pdf_discovery_is_bound_to_the_native_revision() {
        isolated(|| {
            let lib = Library::local().unwrap();
            let paper = draft(&lib);
            let report = during_visit(&paper, ARXIV, |_, _| {}).web.unwrap();
            let pdf = report.pdf.unwrap();
            assert_eq!(pdf.revision.unwrap().version, "v2");
            let links: Vec<_> = pdf
                .locations
                .iter()
                .filter(|l| l.kind == LinkKind::Pdf)
                .map(|l| l.url.as_str())
                .collect();
            assert_eq!(links, ["https://arxiv.org/pdf/2401.10001v2"]);
        });
    }

    #[test]
    fn deletion_and_readmission_do_not_inherit_web_evidence() {
        isolated(|| {
            let paper = admit_recovery_record();
            let summary = during_visit(&paper, JOURNAL, |db, id| {
                db.delete(id, db.delete_preview(id).unwrap().revision)
                    .unwrap();
                admit_recovery_record();
            });
            let new = Library::local().unwrap().get("10.1234/recovery").unwrap();
            assert_ne!(new.paper_id, paper.paper_id);
            assert!(new.bibliography.abstract_text.is_none() && new.bibliography.dates.is_empty());
            assert!(matches!(
                summary.web.unwrap().problem,
                Some(Failure::TargetChanged)
            ));
        });
    }

    #[test]
    fn promotion_rejects_late_web_evidence() {
        isolated(|| {
            let lib = Library::local().unwrap();
            let paper = draft(&lib);
            let summary = during_visit(&paper, ARXIV, |db, id| {
                assert!(matches!(
                    db.complete(
                        id,
                        Publication {
                            title: Some("Published"),
                            doi: Some("10.1234/final"),
                            metadata: Metadata {
                                publication_type: Some(PublicationType::Journal),
                                ..Default::default()
                            },
                            ..Default::default()
                        }
                    )
                    .unwrap(),
                    Admission::Promoted { .. }
                ));
            });
            let saved = lib.get(&paper.paper_id.to_string()).unwrap();
            assert_eq!(saved.title, "Published");
            assert!(
                saved.bibliography.abstract_text.is_none() && saved.bibliography.dates.is_empty()
            );
            assert!(matches!(
                summary.web.unwrap().problem,
                Some(Failure::TargetChanged)
            ));
        });
    }

    #[test]
    fn new_revision_rejects_late_web_evidence() {
        isolated(|| {
            let lib = Library::local().unwrap();
            let paper = draft(&lib);
            let summary = during_visit(&paper, ARXIV, |db, id| {
                db.complete(
                    id,
                    Publication {
                        title: Some("Revised"),
                        preprint: Some(NativePreprint::Arxiv("2401.10001v3")),
                        ..Default::default()
                    },
                )
                .unwrap();
            });
            let saved = lib.get(&paper.paper_id.to_string()).unwrap();
            assert_eq!(saved.title, "Revised");
            assert!(
                saved.bibliography.abstract_text.is_none() && saved.bibliography.dates.is_empty()
            );
            assert!(matches!(
                summary.web.unwrap().problem,
                Some(Failure::TargetChanged)
            ));
        });
    }
}

#[tokio::test]
#[ignore = "isolated desktop article"]
async fn article_pdf_only() {
    use ai4ld_core::{
        browser::{BrowserClient, task::*},
        library::{Library, LinkKind, PdfCoverage, completion::web::Article},
    };
    assert!(Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let lib = Library::local().unwrap();
    let paper = lib.get("10.1234/recovery").unwrap();
    let article = Article::current(&paper);
    let client = BrowserClient::existing().await.unwrap();
    let task = client.begin_task().await.unwrap();
    let page = client.new_task_page(task).await.unwrap();
    let op = client
        .start_page_action(page, TaskAction::Navigate(article.address.clone().unwrap()))
        .await
        .unwrap();
    let doc = client.wait_page_action(op).await.unwrap();
    let facts = article
        .collect_pdf(&client, page, &doc.document)
        .await
        .unwrap();
    assert_eq!(facts.coverage, PdfCoverage::Partial);
    assert_eq!(
        facts
            .locations
            .iter()
            .filter(|l| l.kind == LinkKind::Pdf)
            .map(|l| l.url.as_str())
            .collect::<Vec<_>>(),
        ["https://journal.example/usable.pdf"]
    );
    assert!(facts.limitations.iter().any(|s| s == "refresh_document"));
    assert!(!serde_json::to_string(&facts).unwrap().contains("temporary"));
    assert_eq!(lib.get("10.1234/recovery").unwrap(), paper);
    client.finish_task(task).await.unwrap();
    client.wait_task_end(task).await.unwrap();
}

#[path = "browser/body.rs"]
mod body;

#[path = "browser/body_native.rs"]
mod body_native;
