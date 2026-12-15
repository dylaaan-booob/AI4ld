use super::*;
use ai4ld_core::browser::{BrowserCommand, BrowserReply, task::*};
use run::process::Process;

#[test]
#[ignore = "started by automatic completion samples"]
fn worker() {
    assert!(std::path::Path::new("sample").exists());
    ai4ld_core::provider::serve_completion_sample(api_response).unwrap();
}

fn api_response(url: &str) -> (u16, Vec<u8>) {
    if url.starts_with("https://api.crossref.org/works?") {
        return (200,br#"{"status":"ok","message-type":"work-list","message":{"total-results":0,"items":[]}}"#.to_vec());
    }
    if !url.contains("arxiv.org/") {
        return (400, vec![]);
    }
    let version = fs::read_to_string("sample").unwrap();
    let abstract_tag = if version == "v1" {
        "<summary>First</summary>"
    } else {
        ""
    };
    (200, format!(r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:os="http://a9.com/-/spec/opensearch/1.1/">
        <os:startIndex>0</os:startIndex><os:itemsPerPage>10</os:itemsPerPage><os:totalResults>1</os:totalResults>
        <entry><id>http://arxiv.org/abs/1706.03762{version}</id><title>Paper {version}</title>{abstract_tag}
        <published>2017-06-12T17:57:34Z</published><updated>2017-06-13T17:57:34Z</updated>
        <author><name>Example</name></author></entry></feed>"#).into_bytes())
}

fn start(s: &RunSandbox, sample: &str) -> Process {
    fs::write(s.path("sample"), sample).unwrap();
    let worker = Process::spawn(
        s.command(std::env::current_exe().unwrap().to_str().unwrap(), ".")
            .args(["--ignored", "--exact", "automatic::worker"]),
    );
    run::until(|| s.path(".ai4ld/exec.sock").exists());
    worker
}

#[test]
fn covered_arxiv_selection_and_later_search_check_only_the_current_revision() {
    for first in ["v2", "v1"] {
        let s = RunSandbox::new();
        let session = s.json(".", &["search", "session", "create"]);
        let id = session["session_id"].as_str().unwrap();
        let worker = start(&s, first);
        let exact = || {
            s.json(
                ".",
                &[
                    "search",
                    "exact",
                    id,
                    "--provider",
                    "arxiv",
                    "--id",
                    "1706.03762",
                ],
            )
        };
        assert_eq!(exact()["confirmed"], 1);
        let list = s.json(".", &["search", "candidates", id]);
        let select = || {
            s.json(
                ".",
                &[
                    "search",
                    "select",
                    id,
                    list[0]["candidate_id"].as_str().unwrap(),
                ],
            )
        };
        let receipt = select();
        let paper = receipt[0]["paper_id"].as_str().unwrap();
        if first == "v1" {
            let old = s.json(".", &["library", "show", paper, "--abstract"]);
            assert_eq!(
                old["bibliography"]["abstract_text"]["value"], "First",
                "{old}"
            );
            assert!(receipt[0]["completion_id"].is_null());
            fs::write(s.path("sample"), "v2").unwrap();
            assert_eq!(exact()["confirmed"], 1);
        } else {
            assert_eq!(receipt[0]["delivery"], "accepted");
        }
        let history = s.json(".", &["completion", "history", paper]);
        assert_eq!(history.as_array().unwrap().len(), 1, "{history}");
        let done = s.json(
            ".",
            &[
                "completion",
                "wait",
                history[0]["completion_id"].as_str().unwrap(),
            ],
        );
        assert_eq!(done["attempts"], json!([]));
        assert_eq!(
            done["web"]["target"]["address"],
            "https://arxiv.org/abs/1706.03762v2"
        );
        assert_eq!(done["web"]["problem"], "host_unavailable");
        assert!(select()[0]["completion_id"].is_null());
        let output = worker.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
    }
}

#[test]
#[ignore = "isolated article endpoint"]
fn article() {
    assert!(std::path::Path::new("hold").exists());
    ai4ld_core::provider::serve_article_sample(reply_to_article_task).unwrap();
}

fn reply_to_article_task(cmd: BrowserCommand) -> Result<BrowserReply, String> {
    use std::{io::Write, path::Path};
    let BrowserCommand::Task(command) = cmd else {
        return Err("unexpected command".into());
    };
    let main_document = MainDocument {
        challenge: false,
        committed: true,
        loaded: true,
        status: Some(200),
        error: None,
    };
    let address = "https://journal.example/article".to_string();
    let document = "page".to_string();
    let reply = match command {
        TaskCommand::Begin => TaskReply::Started(TaskId::new_v4()),
        TaskCommand::NewPage(task) => TaskReply::Created(TaskPage { task, id: 1 }),
        TaskCommand::Ready(_) => TaskReply::Ready(true),
        TaskCommand::Start(page, action) => {
            let sequence = match action {
                TaskAction::RepeatableNavigation { address, .. } => {
                    writeln!(
                        fs::OpenOptions::new()
                            .append(true)
                            .create(true)
                            .open("visits")
                            .unwrap(),
                        "{address}"
                    )
                    .unwrap();
                    1
                }
                TaskAction::Evaluate { .. } => 2,
                _ => return Err("unexpected action".into()),
            };
            TaskReply::Accepted(PageOperation { page, sequence })
        }
        TaskCommand::Pages(task) => TaskReply::Pages(vec![TaskPageState {
            pdf_get: false,
            main_document,
            document: Some(document),
            address,
            popup: None,
            page: TaskPage { task, id: 1 },
            error: String::new(),
            closing: false,
        }]),
        TaskCommand::Poll(_) if Path::new("hold").exists() => TaskReply::Result(None),
        TaskCommand::Poll(op) => {
            let abstracts = if Path::new("abstract").exists() {
                vec!["Article abstract"]
            } else {
                vec![]
            };
            let value = if op.sequence == 1 {
                serde_json::Value::Null
            } else {
                let date = if abstracts.is_empty() {
                    ["citation_received_date", "2023/11/01"]
                } else {
                    ["citation_online_date", "2024/02/29"]
                };
                json!({"landing":"target","dois":[DOI],"abstracts":abstracts,"dates":[date],
                    "pdf":{"meta":["https://journal.example/body.pdf"],"links":[]}})
            };
            TaskReply::Result(Some(PageResult {
                main_document,
                document,
                address,
                value,
                popup: None,
            }))
        }
        TaskCommand::Finish(_) => TaskReply::Status(TaskStatus::Finishing),
        TaskCommand::Cancel(task) => {
            fs::write(format!("{task:?}"), "").unwrap();
            TaskReply::Status(TaskStatus::Cancelling)
        }
        TaskCommand::Status(task) => {
            TaskReply::Status(if Path::new(&format!("{task:?}")).exists() {
                TaskStatus::Cancelled
            } else {
                TaskStatus::Finished
            })
        }
        _ => return Err("unexpected task".into()),
    };
    Ok(BrowserReply::Task(reply))
}

fn desktop(s: &RunSandbox) -> Process {
    fs::write(s.path("hold"), "").unwrap();
    let worker = Process::spawn(
        s.command(std::env::current_exe().unwrap().to_str().unwrap(), ".")
            .args(["--ignored", "--exact", "automatic::article"]),
    );
    run::until(|| s.path(".ai4ld/browser.sock").exists());
    worker
}

fn candidate(s: &RunSandbox, numbers: &[&str]) -> (String, String) {
    use ai4ld_core::{library::search::Query, provider::delayed_sample};
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    let body = json!({"status":"ok","message-type":"work","message":{
        "DOI":DOI,"type":"journal-article","title":["Sample"],
        "container-title":["Nature"],"ISSN":numbers
    }});
    delayed_sample(
        &s.path(APP),
        id.parse().unwrap(),
        Query::CrossrefExact {
            doi: vec![DOI.into()],
        },
        body.to_string().as_bytes(),
        || {},
    )
    .unwrap();
    let list = s.json(".", &["search", "candidates", id]);
    (
        id.to_string(),
        list[0]["candidate_id"].as_str().unwrap().to_string(),
    )
}

fn select(s: &RunSandbox, (session, candidate): &(String, String)) -> String {
    let receipt = s.json(".", &["search", "select", session, candidate]);
    assert_eq!(receipt[0]["delivery"], "accepted", "{receipt}");
    receipt[0]["completion_id"].as_str().unwrap().into()
}

#[test]
fn overlapping_automatic_visits_share_one_page_and_a_new_issn_can_revisit() {
    let s = RunSandbox::with_browser_endpoint();
    let _host = desktop(&s);
    let first = candidate(&s, &[]);
    let second = candidate(&s, &["0028-0836"]);
    let third = candidate(&s, &["0028-0836", "1476-4687"]);
    providers::block_services(&s);
    let one = select(&s, &first);
    run::until(|| s.path("visits").exists());
    s.json(".", &["search", "session", "delete", &first.0]);
    let two = select(&s, &second);
    let status = || s.json(".", &["completion", "status", &two]);
    run::until(|| status()["web_state"] == "running");
    assert_eq!(status()["attempts"].as_array().unwrap().len(), 1);
    assert_eq!(
        status()["attempts"][0]["target"]["key"]["issn"],
        "0028-0836"
    );
    fs::remove_file(s.path("hold")).unwrap();
    let wait = |id: &str| s.json("Research/study/main", &["completion", "wait", id]);
    for result in [wait(&one), wait(&two)] {
        assert_eq!(result["web"]["abstract_result"], "missing", "{result}");
        assert_eq!(result["web"]["dates_result"], "collected");
        assert_eq!(result["api_state"], "failed");
        assert_eq!(result["web_state"], "partial");
        assert_eq!(result["state"], "partial");
    }
    let visits = || fs::read_to_string(s.path("visits")).unwrap();
    assert_eq!(visits(), format!("https://doi.org/{DOI}\n"));
    fs::write(s.path("abstract"), "").unwrap();
    let three = wait(&select(&s, &third));
    assert_eq!(three["web"]["abstract_result"], "collected", "{three}");
    assert_eq!(three["web"]["dates_result"], "collected");
    assert_eq!(three["web"]["pdf"]["coverage"], "found", "{three}");
    assert_eq!(
        three["web"]["pdf"]["source"]["observed_at"],
        three["web"]["observed_at"]
    );
    assert!(
        three["web"]["pdf"]["locations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|location| location["url"] == "https://journal.example/body.pdf")
    );
    assert_eq!(three["web_state"], "completed");
    assert_eq!(visits().lines().count(), 2);
    let paper = s.json(".", &["library", "show", DOI, "--abstract"]);
    let book = &paper["bibliography"];
    assert!(
        book["discovery"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["value"]["pdf"] == three["web"]["pdf"])
    );
    assert!(
        book["dates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["event"]["raw"] == "2024/02/29"),
        "{book}"
    );
    assert_eq!(
        paper["bibliography"]["abstract_text"]["value"],
        "Article abstract"
    );
}

#[test]
fn executor_lost_during_automatic_visit_finishes_only_the_outstanding_stage() {
    let s = RunSandbox::with_browser_endpoint();
    let _host = desktop(&s);
    let entry = candidate(&s, &[]);
    providers::block_services(&s);
    let mut executor = service(&s);
    let id = select(&s, &entry);
    run::until(|| s.path("visits").exists());
    let running = s.json(".", &["completion", "status", &id]);
    assert_eq!(running["web_state"], "running");
    executor.kill().unwrap();
    executor.wait().unwrap();
    let mut successor = service(&s);
    let done = s.json(".", &["completion", "wait", &id]);
    assert!(successor.wait().unwrap().success());
    assert_eq!(done["execution_problem"], "executor_lost");
    assert_eq!(done["web_state"], "failed");
    assert_eq!(done["attempts"], running["attempts"]);
    assert_eq!(done["api_state"], "failed");
    assert!(done["finished_at_ms"].is_null());
    assert_eq!(
        s.json(".", &["library", "show", DOI])["paper_id"],
        done["paper_id"]
    );
    assert_eq!(
        fs::read_to_string(s.path("visits"))
            .unwrap()
            .lines()
            .count(),
        1
    );
}

#[test]
fn cancelling_automatic_completion_stops_at_the_active_stage() {
    for web in [false, true] {
        let s = RunSandbox::with_browser_endpoint();
        let _host = desktop(&s);
        let entry = candidate(&s, &[]);
        if web {
            providers::block_services(&s)
        } else {
            hold_for_cancel(&s)
        }
        let id = select(&s, &entry);
        if web {
            run::until(|| s.path("visits").exists());
        }
        let running = s.json(".", &["completion", "status", &id]);
        assert_eq!(running["state"], "running");
        assert_eq!(
            running[if web { "web_state" } else { "api_state" }],
            "running"
        );
        let mut waiter = child(&s, &["completion", "wait", &id]);
        assert!(waiter.try_wait().unwrap().is_none());
        assert_eq!(
            s.json(".", &["completion", "cancel", &id])["accepted"],
            true
        );
        let output = waiter.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let done: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(done["state"], "cancelled", "{done}");
        if web {
            assert_eq!(done["web"]["problem"], "cancelled");
            assert_eq!(done["attempts"], running["attempts"]);
        } else {
            assert!(done.get("web").is_none());
            assert!(!s.path("visits").exists());
        }
        assert_eq!(
            s.json(".", &["library", "show", DOI])["paper_id"],
            done["paper_id"]
        );
    }
}

#[test]
fn partial_api_and_late_web_response_preserve_a_concurrent_abstract() {
    use ai4ld_core::library::Metadata;
    let s = RunSandbox::with_browser_endpoint();
    let _host = desktop(&s);
    let entry = candidate(&s, &[]);
    let worker = start(&s, "journal");
    let id = select(&s, &entry);
    run::until(|| s.path("visits").exists());
    let running = s.json(".", &["completion", "status", &id]);
    assert_eq!(running["api_state"], "partial", "{running}");
    assert_eq!(running["attempts"][0]["status"], "empty");
    Library::in_app_dir(&s.path(APP))
        .admit(Publication {
            doi: Some(DOI),
            title: Some("Sample"),
            metadata: Metadata {
                abstract_text: Some("Concurrent"),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    fs::write(s.path("abstract"), "").unwrap();
    fs::remove_file(s.path("hold")).unwrap();
    let done = s.json(".", &["completion", "wait", &id]);
    assert_eq!(done["web"]["abstract_result"], "already_present");
    assert_eq!(done["web"]["dates_result"], "collected");
    assert_eq!(done["attempts"], running["attempts"]);
    assert_eq!(done["state"], "partial");
    let paper = s.json(".", &["library", "show", DOI, "--abstract"]);
    assert_eq!(
        paper["bibliography"]["abstract_text"]["value"],
        "Concurrent"
    );
    let output = worker.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn cancelling_one_automatic_visit_preserves_the_other_demand() {
    for cancel_owner in [true, false] {
        let s = RunSandbox::with_browser_endpoint();
        let _host = desktop(&s);
        let first = candidate(&s, &[]);
        let second = candidate(&s, &["0028-0836"]);
        providers::block_services(&s);
        let one = select(&s, &first);
        run::until(|| s.path("visits").exists());
        let two = select(&s, &second);
        run::until(|| s.json(".", &["completion", "status", &two])["shared_web_with"] == one);
        let (cancel, keep) = if cancel_owner {
            (&one, &two)
        } else {
            (&two, &one)
        };
        assert_eq!(
            s.json(".", &["completion", "cancel", cancel])["accepted"],
            true
        );
        fs::write(s.path("abstract"), "").unwrap();
        fs::remove_file(s.path("hold")).unwrap();
        let wait = |id: &str| s.json(".", &["completion", "wait", id]);
        assert_eq!(wait(cancel)["state"], "cancelled");
        let remaining = wait(keep);
        assert_eq!(remaining["web_state"], "completed", "{remaining}");
        assert_eq!(remaining["web"]["abstract_result"], "collected");
        assert_eq!(
            fs::read_to_string(s.path("visits"))
                .unwrap()
                .lines()
                .count(),
            1
        );
    }
}

#[test]
fn coverage_arriving_before_acceptance_skips_only_the_api() {
    use ai4ld_core::library::{
        Lookup, LookupStatus, LookupTarget, Metadata, NativePreprint, Observation,
    };
    let s = RunSandbox::new();
    let app = s.path(APP);
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    ai4ld_core::provider::arxiv_sample(&app, id.parse().unwrap());
    let candidates = s.json(".", &["search", "candidates", id]);
    let candidate = candidates[0]["candidate_id"].as_str().unwrap();
    providers::block_services(&s);
    let mut runtime = service(&s);
    let mut pending = serde_json::Value::Null;
    let (client, incoming) = network::intercept(&s, &["search", "select", id, candidate], || {
        let lib = Library::in_app_dir(&app);
        let paper = lib.get("1706.03762").unwrap();
        let history = s.json(".", &["completion", "history", &paper.paper_id.to_string()]);
        pending = history[0].clone();
        assert_eq!(pending["delivery"], "recorded");
        assert_eq!(pending["current"]["purpose"], "exact");
        lib.admit(Publication {
            title: Some("Sample"),
            preprint: Some(NativePreprint::Arxiv("1706.03762v1")),
            source: Some(&Observation {
                provider: "arxiv".into(),
                record_id: "1706.03762v1".into(),
                observed_at: 1,
            }),
            metadata: Metadata {
                lookups: &[Lookup {
                    target: LookupTarget::Direct(paper.primary_identity),
                    purpose: "exact".into(),
                    status: LookupStatus::Matched,
                }],
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    });
    drop(incoming);
    let output = client.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let receipt: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt[0]["completion_id"], pending["completion_id"]);
    let done = s.json(
        ".",
        &[
            "completion",
            "wait",
            pending["completion_id"].as_str().unwrap(),
        ],
    );
    assert_eq!(done["attempts"], json!([]), "{done}");
    assert_eq!(done["api_state"], "completed");
    assert_eq!(
        done["web"]["target"]["address"],
        "https://arxiv.org/abs/1706.03762v1"
    );
    assert_eq!(done["web"]["problem"], "host_unavailable");
    assert!(runtime.wait().unwrap().success());
}
