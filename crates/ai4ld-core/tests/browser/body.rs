use ai4ld_core::{
    ErrorKind,
    browser::{BrowserCommand, BrowserReply, DesktopHost, transfer::*},
    library::{completion::web::Article, material::*, *},
};
use std::{fs, os::unix::fs::MetadataExt};
use uuid::Uuid;

#[test]
fn downloaded_body_keeps_the_known_version_and_source_without_an_abstract() {
    super::isolated(|| download_response(b"%PDF-data", 200, None, true));
}

#[test]
fn direct_download_checks_the_response_against_the_publication_record() {
    super::isolated(|| {
        let paper = Publication {
            title: Some("Article"),
            doi: Some("10.1234/formal"),
            pmcid: Some("PMC567"),
            pmid: Some("123"),
            ..Default::default()
        };
        let entry = "https://paper.example/start";
        for url in [
            "https://europepmc.org/articles/PPR123?pdf=render",
            "https://proceedings.mlr.press/v10/other/other.pdf",
            "https://journal.test/doi/pdf/10.1234/wrong",
            "https://pmc.ncbi.nlm.nih.gov/articles/PMC888/pdf/file.pdf",
            "https://europepmc.org/article/MED/999",
        ] {
            download_record(
                paper,
                entry,
                url,
                b"%PDF-data",
                200,
                None,
                Some(ErrorKind::InvalidBody),
            );
        }
        let pmc = "https://pmc.ncbi.nlm.nih.gov/articles/PMC567/pdf/file.pdf";
        let item = download_record(paper, entry, pmc, b"%PDF-data", 200, None, None).unwrap();
        assert_eq!(item.source.as_deref(), Some("https://pmc.ncbi.nlm.nih.gov"));
        assert_eq!(item.version.as_deref(), Some("published"));
    });
}

#[test]
fn europe_pmc_aliases_identify_the_same_record_on_both_sites() {
    super::isolated(|| {
        for (alias, wrong, matching) in [
            (
                "MED:123",
                [
                    "https://europepmc.org/article/MED/999",
                    "https://pubmed.ncbi.nlm.nih.gov/999/",
                ],
                "https://pubmed.ncbi.nlm.nih.gov/123/",
            ),
            (
                "PMC:PMC456",
                [
                    "https://europepmc.org/article/PMC/PMC999",
                    "https://pmc.ncbi.nlm.nih.gov/articles/999/pdf/file.pdf",
                ],
                "https://pmc.ncbi.nlm.nih.gov/articles/456/pdf/file.pdf",
            ),
        ] {
            let paper = Publication {
                title: Some("Article"),
                europe_pmc: Some(alias),
                ..Default::default()
            };
            let entry = "https://paper.example/start";
            for url in wrong {
                download_record(
                    paper,
                    entry,
                    url,
                    b"%PDF-data",
                    200,
                    None,
                    Some(ErrorKind::InvalidBody),
                );
            }
            download_record(paper, entry, matching, b"%PDF-data", 200, None, None).unwrap();
        }
    });
}

#[test]
fn download_checks_ids_learned_while_the_file_is_in_flight() {
    super::isolated(|| {
        let entry = "https://paper.example/start";
        let url = "https://pmc.ncbi.nlm.nih.gov/articles/PMC567/pdf/file.pdf";
        for (doi, pmcid, error) in [
            ("10.1234/different", "PMC888", Some(ErrorKind::InvalidBody)),
            ("10.1234/same", "PMC567", None),
        ] {
            let paper = Publication {
                title: Some("Article"),
                doi: Some(doi),
                ..Default::default()
            };
            download_during(
                paper,
                (entry, url),
                b"%PDF-data",
                200,
                None,
                error,
                move |id| {
                    let lib = Library::local().unwrap();
                    lib.complete(
                        id,
                        Publication {
                            pmcid: Some(pmcid),
                            ..paper
                        },
                    )
                    .unwrap();
                    assert!(
                        lib.get(doi)
                            .unwrap()
                            .direct_identifiers
                            .contains(&Identifier::Pmcid(pmcid.into()))
                    );
                },
            );
        }
    });
}

#[test]
fn a_redirect_cannot_change_the_article_identified_on_the_way() {
    super::isolated(|| {
        let paper = Publication {
            title: Some("Article"),
            doi: Some("10.1234/formal"),
            ..Default::default()
        };
        download_record(
            paper,
            "https://europepmc.org/articles/PMC567?pdf=render",
            "https://pmc.ncbi.nlm.nih.gov/articles/PMC888/pdf/file.pdf",
            b"%PDF-data",
            200,
            None,
            Some(ErrorKind::InvalidBody),
        );
    });
}

#[test]
fn direct_download_keeps_the_native_revision_of_the_final_file() {
    super::isolated(|| {
        let paper = Publication {
            title: Some("Preprint"),
            preprint: Some(NativePreprint::Arxiv("2401.10001v2")),
            ..Default::default()
        };
        let entry = "https://arxiv.org/pdf/2401.10001";
        let latest = "https://arxiv.org/pdf/2401.10001v3";
        let item = download_record(paper, entry, latest, b"%PDF-data", 200, None, None).unwrap();
        assert_eq!(item.source.as_deref(), Some("https://arxiv.org"));
        assert_eq!(item.version.as_deref(), Some("v3"));
    });
}

#[test]
fn strict_subranges_are_not_complete_bodies() {
    super::isolated(|| {
        download_response(b"%PDF-data", 206, Some("bytes 0-8/100"), false);
        download_response(b"%PDF-data", 206, Some("bytes 2-10/11"), false);
        download_response(b"%PDF-data", 206, Some("bytes 0-8/9"), true);
        download_response(b"%PDF-data", 206, Some("bytes 0-8/*"), true);
        download_response(b"%PDF-data", 206, Some("bytes 2-10/*"), false);
    });
}

#[test]
fn expired_signed_request_returns_the_response_to_discovery_without_preparation() {
    super::isolated(|| {
        download_response(
            b"<title>Sign in</title><form><input type=password></form><p>Signature expired</p>",
            403,
            None,
            false,
        )
    });
}

#[test]
fn only_blocking_login_requires_a_body_access_service() {
    super::isolated(|| {
        use ErrorKind::{AccessConflict, InvalidBody};
        let check = |status, data, error| {
            download_from("https://paper.example/doc", data, status, None, Some(error))
        };
        check(
            200,
            b"<main><h1>Sign in</h1><form><input type=password></form></main>
              <main><article></article><p>Article text</p></main>",
            InvalidBody,
        );
        check(200, b"<title>Sign in</title><main><img src='logo.png'><form><label>Password <input type=password></label></form></main>", AccessConflict);
        check(200, b"<main><h1>Sign <b>in</b></h1><p>Please use your institution</p><form><input type=password></form></main>", AccessConflict);
        check(
            200,
            b"<title>Sign&#32;in</title><form><input type=password></form>",
            AccessConflict,
        );
        check(
            200,
            br#"{"status":401,"error":{"message":"Authentication required","code":401}}"#,
            AccessConflict,
        );
        check(
            401,
            b"<title>Authentication required</title>",
            AccessConflict,
        );
        check(
            200,
            br#"<title>Verify you are human</title><iframe style="opacity:0;" src="/challenge"></iframe>"#,
            InvalidBody,
        );
        check(
            403,
            br#"<title>Sign in</title><form style="opacity: 0;"><input type=password></form>"#,
            InvalidBody,
        );
        check(
            403,
            br#"<title>Sign in</title><form style="opacity:0.5;"><input type=password></form>"#,
            AccessConflict,
        );
        check(401, b"Unavailable", InvalidBody);
        check(
            403,
            b"<title>Sign in</title><form hidden><input type=password></form>",
            InvalidBody,
        );
        check(
            403,
            br#"{"status":403,"error":{"message":"Forbidden"}}"#,
            InvalidBody,
        );
        check(
            200,
            br#"<title>Sign in to access this file</title><div><form action="/login">
                <input type=password><button>Sign in</button></form></div>"#,
            AccessConflict,
        );
        check(
            200,
            b"<main><div><p>Sign in to access this file</p><form><input type=password>
                <button>Sign in</button></form></div></main>",
            AccessConflict,
        );
        check(
            403,
            b"<title>Sign in</title><main><form><input type=password></form></main>",
            AccessConflict,
        );
        check(
            403,
            b"<title>Sign in</title><main><form><input type=password>
                <button>Sign in</button></form></main>",
            AccessConflict,
        );
        check(
            403,
            b"<title>Sign in</title><main>Article text<form><input type=password>
                <button>Sign in</button></form></main>",
            InvalidBody,
        );
    });
}

fn download_response(
    data: &'static [u8],
    status: i32,
    range: Option<&'static str>,
    accepted: bool,
) {
    download_from(
        "https://paper.example/doc?signature=secret",
        data,
        status,
        range,
        (!accepted).then_some(ErrorKind::InvalidBody),
    )
}

const CHALLENGED_API: &str = "https://api.wiley.com/onlinelibrary/tdm/v1/articles/10.1234%2FAbC";

#[test]
fn publisher_challenge_cannot_open_an_authenticated_api_in_a_page() {
    super::isolated(|| {
        download_record(
            Publication {
                title: Some("Article"),
                doi: Some("10.1234/AbC"),
                ..Default::default()
            },
            CHALLENGED_API,
            CHALLENGED_API,
            b"<title>Verify you are human</title>",
            403,
            None,
            Some(ErrorKind::AccessConflict),
        );
    });
}

fn download_from(
    url: &'static str,
    data: &'static [u8],
    status: i32,
    range: Option<&'static str>,
    expected_error: Option<ErrorKind>,
) {
    if let Some(item) = download_record(
        Publication {
            title: Some("test"),
            doi: Some(&format!("10.1234/{}", Uuid::new_v4())),
            ..Default::default()
        },
        url,
        url,
        data,
        status,
        range,
        expected_error,
    ) {
        assert_eq!(item.source.as_deref(), Some("https://paper.example"));
        assert_eq!(item.version.as_deref(), Some("published"));
    }
}

fn download_record(
    record: Publication<'_>,
    entry: &'static str,
    url: &'static str,
    data: &'static [u8],
    status: i32,
    range: Option<&'static str>,
    expected_error: Option<ErrorKind>,
) -> Option<Material> {
    download_during(
        record,
        (entry, url),
        data,
        status,
        range,
        expected_error,
        |_| {},
    )
}

fn download_during(
    record: Publication<'_>,
    (entry, url): (&'static str, &'static str),
    data: &'static [u8],
    status: i32,
    range: Option<&'static str>,
    expected_error: Option<ErrorKind>,
    on_start: impl Fn(Uuid) + Copy + Send + 'static,
) -> Option<Material> {
    let host = DesktopHost::claim().unwrap();
    let lib = Library::local().unwrap();
    let paper = match lib.admit(record).unwrap() {
        Admission::Created(paper) | Admission::Reused(paper) => paper,
        other => panic!("{other:?}"),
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
                        return Err("Only an ordinary transfer is available".into());
                    };
                    let mut reply = Snapshot::default();
                    if let Command::Start(TransferRequest { path, .. }) = command {
                        on_start(paper.paper_id);
                        if entry != url {
                            reply.redirects.push(Response {
                                url: entry.into(),
                                status: 302,
                                headers: vec![("Location".into(), url.into())],
                                cached: false,
                            });
                        }
                        fs::write(&path, data).unwrap();
                        let metadata = path.metadata().unwrap();
                        reply.bytes = data.len() as u64;
                        reply.outcome = Some(Outcome {
                            status: Status::Completed,
                            file: Some((metadata.dev(), metadata.ino())),
                            writer_closed: true,
                            response: Some(Response {
                                url: url.into(),
                                status,
                                headers: range
                                    .into_iter()
                                    .map(|r| ("Content-Range".into(), r.into()))
                                    .chain(
                                        (url == CHALLENGED_API)
                                            .then(|| ("CF-Mitigated".into(), "Challenge".into())),
                                    )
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
                let mut seen = vec![];
                let result = lib.download_body(
                    id,
                    BodyDownload {
                        paper_id,
                        article: Article::current(&paper),
                        source: Source::Get(Get {
                            url: entry.into(),
                            headers: (entry == CHALLENGED_API)
                                .then(|| ("Wiley-TDM-Client-Token".into(), "synthetic".into()))
                                .into_iter()
                                .collect(),
                            ..Default::default()
                        }),
                        version: Some("published".into()),
                    },
                    |current| {
                        use std::io::Read;
                        current.file.read_to_end(&mut seen).unwrap();
                    },
                );
                if !data.starts_with(b"%PDF-") {
                    assert_eq!(seen, data);
                }
                result
            })
            .await
            .unwrap();
            let lib = Library::local().unwrap();
            if let Some(error) = expected_error {
                assert_eq!(result.unwrap_err().kind, error);
                let task = lib.acquisition_status(id).unwrap();
                assert!(
                    task.writer_closed
                        && task.bytes == data.len() as u64
                        && task.transfer == Transfer::Completed
                );
                assert!(lib.materials(paper_id).unwrap().items.is_empty());
                service.abort();
                return None;
            }
            result.unwrap();
            let item = lib.materials(paper_id).unwrap().items.pop().unwrap();
            assert_eq!(item.acquisition, AcquisitionMethod::Download);
            assert_eq!(fs::read(item.path.as_ref().unwrap()).unwrap(), b"%PDF-data");
            assert!(
                !serde_json::to_string(&lib.acquisition_status(id).unwrap())
                    .unwrap()
                    .contains("secret")
            );
            service.abort();
            Some(item)
        })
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
            published_dois: &["10.1234/reefs"],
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
                            // Promotion happens while the third transfer owns its private file.
                            if note.markdown == "!!" {
                                let formal = Publication {
                                    title: Some("Published reefs"),
                                    doi: Some("10.1234/reefs"),
                                    metadata: Metadata {
                                        publication_type: Some(PublicationType::Journal),
                                        ..Default::default()
                                    },
                                    ..Default::default()
                                };
                                assert!(matches!(
                                    library.complete(paper_id, formal).unwrap(),
                                    Admission::Promoted { .. }
                                ));
                            }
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
                    let body = download(&current).unwrap().value;
                    lib.remove_material(Original {
                        paper_id,
                        material_id: body.material_id,
                        original_id: body.original_id,
                    })
                    .unwrap();
                    assert_eq!(
                        download(&current).unwrap_err().kind,
                        ErrorKind::MaterialAssociationFailed
                    );
                    assert_eq!(lib.get("10.1234/reefs").unwrap().paper_id, paper_id);
                    assert!(lib.materials(paper_id).unwrap().items.is_empty());
                    assert_eq!(lib.read_note(paper_id).unwrap().markdown, "!!!");
                })
                .await
                .unwrap();
                service.abort();
            });
    });
}

#[test]
#[ignore = "isolated desktop-test bundle"]
fn response_reuse() {
    use std::io::Read;
    assert!(std::path::Path::new("AI4LD_DESKTOP_SAMPLE").is_file());
    let origin = std::env::var("GET_ORIGIN").unwrap();
    assert!(origin.starts_with("http://127.0.0.1:"));
    let lib = Library::local().unwrap();
    let Admission::Created(paper) = lib
        .admit(Publication {
            title: Some("Current page"),
            doi: Some("10.1234/reuse"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let article = Article::current(&paper);
    let candidate = |path: &str| BodyDownload {
        paper_id: paper.paper_id,
        article: article.clone(),
        version: None,
        source: Source::Get(Get {
            url: format!("{origin}/{path}"),
            referer: Some(format!("{origin}/paper")),
            ..Default::default()
        }),
    };
    for (path, expected, status, cached) in [
        (
            "landing",
            r#"<meta name="citation_pdf_url" content="/published.pdf">"#,
            200,
            false,
        ),
        (
            "index",
            r#"<meta name="citation_pdf_url" content="/published.pdf">"#,
            200,
            true,
        ),
        ("expired", r#"{"error":"expired signature"}"#, 403, false),
    ] {
        let id = Uuid::new_v4();
        let mut response = None;
        let outcome = lib.download_body(id, candidate(path), |current| {
            let mut text = String::new();
            current.file.read_to_string(&mut text).unwrap();
            response = Some((current.response.clone(), text, current.redirects.to_vec()));
        });
        assert_eq!(
            outcome.unwrap_err().kind,
            ai4ld_core::ErrorKind::InvalidBody
        );
        let (head, text, hops) = response.unwrap();
        println!(
            "response {path} status={} cached={}",
            head.status, head.cached
        );
        assert_eq!(head.status, status);
        assert_eq!(head.cached, cached);
        assert_eq!(text, expected);
        assert!(
            head.headers
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("x-structure") && v == "record")
        );
        if path == "landing" {
            assert_eq!(head.url, format!("{origin}/index"));
            assert_eq!(hops.len(), 1);
            assert_eq!(hops[0].status, 302);
            assert_eq!(hops[0].url, format!("{origin}/landing"));
        }
        assert!(lib.materials(paper.paper_id).unwrap().items.is_empty());
    }
    let mut different = candidate("different");
    different.source = Source::Get(Get {
        url: format!("{origin}/different").replace("127.0.0.1", "localhost"),
        ..Default::default()
    });
    assert_eq!(
        lib.download_body(Uuid::new_v4(), different, |_| {})
            .unwrap_err()
            .kind,
        ai4ld_core::ErrorKind::InvalidBody
    );
    for path in ["partial", "short"] {
        let id = Uuid::new_v4();
        assert!(
            lib.download_body(id, candidate(path), |_| panic!("not a discovery response"))
                .is_err()
        );
        let task = lib.acquisition_status(id).unwrap();
        assert!(
            task.writer_closed && task.bytes > 0 && task.material.is_none(),
            "{task:?}"
        );
        assert_eq!(
            task.transfer,
            if path == "partial" {
                Transfer::Completed
            } else {
                Transfer::Failed
            }
        );
    }
    let item = lib
        .download_body(Uuid::new_v4(), candidate("compressed"), |_| panic!())
        .unwrap()
        .value;
    assert_eq!(fs::read(item.path.unwrap()).unwrap(), b"%PDF-compressed");
}

#[test]
fn optional_publisher_access_stays_on_its_authorized_interface() {
    use ai4ld_core::provider::publisher::Access;
    let cases = [
        (
            "www.sciencedirect.com",
            "https://api.elsevier.com/content/article/doi/10.1234%2FAbC",
            "X-ELS-APIKey",
        ),
        (
            "onlinelibrary.wiley.com",
            "https://api.wiley.com/onlinelibrary/tdm/v1/articles/10.1234%2FAbC",
            "Wiley-TDM-Client-Token",
        ),
        (
            "journals.aps.org",
            "https://harvest.aps.org/v2/journals/articles/10.1234/AbC",
            "X-API-Key",
        ),
    ];
    let mut access = Access {
        elsevier: Some("synthetic"),
        wiley: Some("synthetic"),
        aps: Some("synthetic"),
        ..Default::default()
    };
    for (host, _, _) in cases {
        assert!(access.file(host, Some("10.1234/AbC"), None).is_none());
    }
    access.elsevier_pdf = true;
    access.wiley_tdm = true;
    access.aps_authorized = true;
    for (host, url, header) in cases {
        let (_, get) = access.file(host, Some("10.1234/AbC"), None).unwrap();
        assert_eq!(get.url, url);
        assert!(get.headers.contains(&(header.into(), "synthetic".into())));
        let target = reqwest::Url::parse(url).unwrap();
        let scoped = get.redirected(&target, &target.join("other").unwrap());
        assert_eq!(scoped.headers, get.headers);
        for next in [
            target.join("/other").unwrap(),
            target.join("https://other.example/").unwrap(),
        ] {
            let redirected = get.redirected(&target, &next);
            assert_eq!(
                redirected.headers,
                [("Accept".into(), "application/pdf".into())]
            );
        }
    }
    let public = Access {
        aps_oa: true,
        ..Default::default()
    };
    let (_, oa) = public
        .file("journals.aps.org", Some("10.1234/AbC"), None)
        .unwrap();
    assert_eq!(oa.headers, [("Accept".into(), "application/pdf".into())]);
    let pii = PdfPlatform::Pii("S014067362400123X".into());
    assert!(
        access
            .file("www.clinicalkey.com", None, Some(&pii))
            .is_none()
    );
    access.clinicalkey_access = true;
    assert!(
        access
            .file("www.clinicalkey.com", None, Some(&pii))
            .is_none()
    );
    access.clinicalkey_ready = true;
    assert_eq!(
        access
            .file("www.clinicalkey.com", None, Some(&pii))
            .unwrap()
            .1
            .url,
        "https://www.clinicalkey.com/service/content/pdf/watermarked/1-s2.0-S014067362400123X.pdf"
    );
}

#[test]
fn conditional_routes_require_the_specific_publisher_evidence() {
    use ai4ld_core::provider::publisher::Access;
    let doi = Some("10.1234/AbC%2Fpart(1)?x=Y");
    let mut access = Access::default();
    assert!(access.file("link.springer.com", doi, None).is_none());
    access.springer_in_press = true;
    assert!(access.file("www.nature.com", doi, None).is_none());
    let (rule, get) = access.file("link.springer.com", doi, None).unwrap();
    assert_eq!(rule, "R019");
    assert_eq!(
        get.url,
        "https://link.springer.com/content/pdf/10.1234/AbC%2Fpart(1)%3Fx=Y_reference.pdf"
    );
    assert!(access.file("iopscience.iop.org", doi, None).is_none());
    access.iop_doi_article = true;
    assert_eq!(
        access.file("iopscience.iop.org", doi, None).unwrap().0,
        "R029"
    );
    access.aps_journal = Some("../other");
    assert!(access.file("journals.aps.org", doi, None).is_none());
    access.aps_journal = Some("prl");
    assert_eq!(
        access.file("journals.aps.org", doi, None).unwrap().0,
        "R030"
    );
}

#[test]
fn elsevier_full_text_requires_the_target_and_scidir_pdf_link() {
    use ai4ld_core::provider::publisher::{Access, elsevier_pdf_links};
    let access = Access {
        elsevier: Some("synthetic"),
        elsevier_pdf: true,
        ..Default::default()
    };
    let (_, get) = access
        .file("www.sciencedirect.com", Some("10.1234/AbC"), None)
        .unwrap();
    let target = Identifier::Doi("10.1234/abc".into());
    let payload = serde_json::json!({"full-text-retrieval-response":{"coredata":{
        "prism:doi":"10.1234/AbC",
        "link":[{"@href":"https://example.org/not-pdf","@rel":"self"},
        {"@rel":"scidir-pdf","@href":"https://example.org/doi/pdf/10.1234/wrong"},
        {"@rel":"scidir-pdf","@href":"https://example.org/file.pdf"}]
    }}})
    .to_string();
    let read = |id: &Identifier, raw: &str| {
        elsevier_pdf_links(id, &reqwest::Url::parse(raw).unwrap(), payload.as_bytes())
    };
    assert_eq!(read(&target, &get.url), ["https://example.org/file.pdf"]);
    assert!(read(&Identifier::Doi("10.1234/another".into()), &get.url).is_empty());
    assert!(read(&target, "https://api.elsevier.com/other").is_empty());
}
