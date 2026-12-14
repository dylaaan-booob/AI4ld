use ai4ld_core::{
    browser::{BrowserCommand, BrowserReply, DesktopHost, transfer::*},
    library::{completion::web::Article, material::*, *},
};
use std::{fs, os::unix::fs::MetadataExt};
use uuid::Uuid;

#[test]
fn downloaded_body_keeps_the_known_version_and_source_without_an_abstract() {
    super::isolated(|| download_response(200, None, true));
}

#[test]
fn strict_subranges_are_not_complete_bodies() {
    super::isolated(|| {
        download_response(206, Some("bytes 0-8/100"), false);
        download_response(206, Some("bytes 2-10/11"), false);
        download_response(206, Some("bytes 0-8/9"), true);
    });
}

fn download_response(status: i32, range: Option<&'static str>, accepted: bool) {
    let host = DesktopHost::claim().unwrap();
    let lib = Library::local().unwrap();
    let Admission::Created(paper) = lib
        .admit(Publication {
            title: Some("test"),
            doi: Some(&format!("10.1234/{}", Uuid::new_v4())),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let server = host.service().unwrap();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async move {
            let service = tokio::spawn(server.run(
                || std::future::ready(true),
                move |cmd| async move {
                    let BrowserCommand::Transfer(command) = cmd else {
                        panic!()
                    };
                    let mut reply = Snapshot::default();
                    if let Command::Start(TransferRequest { path, .. }) = command {
                        fs::write(&path, b"%PDF-data").unwrap();
                        let metadata = path.metadata().unwrap();
                        reply.bytes = 9;
                        reply.outcome = Some(Outcome {
                            status: Status::Completed,
                            file: Some((metadata.dev(), metadata.ino())),
                            writer_closed: true,
                            response: Some(Response {
                                url: "https://paper.example/doc?signature=secret".into(),
                                status,
                                headers: range
                                    .into_iter()
                                    .map(|r| ("Content-Range".into(), r.into()))
                                    .collect(),
                                cached: false,
                            }),
                        });
                    }
                    Ok(BrowserReply::Transfer(reply))
                },
            ));
            let paper_id = paper.paper_id;
            let id = Uuid::new_v4();
            let result = tokio::task::spawn_blocking(move || {
                lib.download_body(
                    id,
                    BodyDownload {
                        paper_id,
                        article: Article::current(&paper),
                        source: Source::Get(Get {
                            url: "https://paper.example/doc?signature=secret".into(),
                            ..Default::default()
                        }),
                        version: Some("published".into()),
                    },
                    |_| {},
                )
            })
            .await
            .unwrap();
            let lib = Library::local().unwrap();
            if !accepted {
                assert_eq!(result.unwrap_err().kind, ai4ld_core::ErrorKind::InvalidBody);
                let task = lib.acquisition_status(id).unwrap();
                assert!(
                    task.writer_closed && task.bytes == 9 && task.transfer == Transfer::Completed
                );
                assert!(lib.materials(paper_id).unwrap().items.is_empty());
                service.abort();
                return;
            }
            result.unwrap();
            let item = lib.materials(paper_id).unwrap().items.pop().unwrap();
            assert_eq!(item.acquisition, "download");
            assert_eq!(item.source.as_deref(), Some("https://paper.example"));
            assert_eq!(item.version.as_deref(), Some("published"));
            assert_eq!(fs::read(item.path.unwrap()).unwrap(), b"%PDF-data");
            assert!(
                !serde_json::to_string(&lib.acquisition_status(id).unwrap())
                    .unwrap()
                    .contains("secret")
            );
            service.abort();
        });
}

#[test]
#[ignore = "isolated desktop-test bundle"]
fn profile_get() {
    assert!(std::path::Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let origin = std::env::var("GET_ORIGIN").unwrap();
    assert!(origin.starts_with("http://127.0.0.1:"));
    let path = std::env::var("GET_PATH").unwrap();
    let doi = format!("10.1234/{path}");
    let lib = Library::local().unwrap();
    let Admission::Created(paper) = lib
        .admit(Publication {
            title: Some("Coral reefs"),
            doi: Some(&doi),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let id = Uuid::new_v4();
    ai4ld_core::run::submit_body(
        id,
        BodyDownload {
            paper_id: paper.paper_id,
            article: Article::current(&paper),
            source: Source::Get(Get {
                url: format!("{origin}/{path}"),
                referer: Some(format!("{origin}/articles/123#abstract")),
                headers: vec![
                    ("X-Article".into(), "sample".into()),
                    ("Accept".into(), "application/pdf".into()),
                ],
            }),
            version: Some("accepted manuscript".into()),
        },
    )
    .unwrap();
    println!("submitted {id} {}", paper.paper_id);
}

#[test]
fn later_revision_rejects_the_original_but_same_revision_and_notes_do_not() {
    super::isolated(|| {
        let host = DesktopHost::claim().unwrap();
        let lib = Library::local().unwrap();
        let draft = |version| Publication {
            title: Some("Reefs"),
            preprint: Some(NativePreprint::Arxiv(version)),
            ..Default::default()
        };
        let Admission::Created(paper) = lib.admit(draft("2401.10001v1")).unwrap() else {
            panic!()
        };
        let paper_id = paper.paper_id;
        let server = host.service().unwrap();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let service = tokio::spawn(server.run(
                    || std::future::ready(true),
                    move |cmd| async move {
                        let BrowserCommand::Transfer(command) = cmd else {
                            panic!()
                        };
                        let mut reply = Snapshot::default();
                        if let Command::Start(TransferRequest { path, .. }) = command {
                            let library = Library::local().unwrap();
                            let note = library.read_note(paper_id).unwrap();
                            library
                                .save_note(paper_id, &note, &format!("{}!", note.markdown))
                                .unwrap();
                            library
                                .complete(
                                    paper_id,
                                    Publication {
                                        metadata: Metadata {
                                            abstract_text: Some("New abstract"),
                                            ..Default::default()
                                        },
                                        ..draft("2401.10001v2")
                                    },
                                )
                                .unwrap();
                            fs::write(&path, b"%PDF-v").unwrap();
                            let meta = path.metadata().unwrap();
                            reply.bytes = 6;
                            reply.outcome = Some(Outcome {
                                status: Status::Completed,
                                file: Some((meta.dev(), meta.ino())),
                                writer_closed: true,
                                response: Some(Response {
                                    url: "https://arxiv.org/pdf/2401.10001".into(),
                                    status: 200,
                                    headers: vec![],
                                    cached: false,
                                }),
                            });
                        }
                        Ok(BrowserReply::Transfer(reply))
                    },
                ));
                tokio::task::spawn_blocking(move || {
                    let download = |paper: &Paper| {
                        lib.download_body(
                            Uuid::new_v4(),
                            BodyDownload {
                                paper_id,
                                article: Article::current(paper),
                                source: Source::Get(Get {
                                    url: "https://arxiv.org/pdf/2401.10001".into(),
                                    ..Default::default()
                                }),
                                version: None,
                            },
                            |_| {},
                        )
                    };
                    let stale = download(&paper);
                    let current = lib.get("2401.10001").unwrap();
                    assert_eq!(Article::current(&current).revision.unwrap().version, "v2");
                    assert_eq!(
                        stale.unwrap_err().kind,
                        ai4ld_core::ErrorKind::MaterialAssociationFailed
                    );
                    assert!(lib.materials(paper_id).unwrap().items.is_empty());
                    download(&current).unwrap();
                    assert_eq!(lib.read_note(paper_id).unwrap().markdown, "!!");
                })
                .await
                .unwrap();
                service.abort();
            });
    });
}
