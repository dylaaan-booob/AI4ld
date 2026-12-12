mod common;
use ai4ld_core::library::{Admission, Library, NativePreprint, Publication};
use common::Sandbox;
use serde_json::json;

#[test]
fn show_resolves_native_and_datacite_keys_and_distinguishes_version_claims() {
    let s = Sandbox::new();
    let lib = Library::in_app_dir(&s.path("Library/Application Support/AI4ld"));
    let Admission::Created(paper) = lib
        .admit(Publication {
            title: Some("Preprint"),
            preprint: Some(NativePreprint::Arxiv("https://arxiv.org/abs/2301.01001v2")),
            doi: Some("10.48550/arXiv.2301.01001"),
            published_dois: &["10.1234/Published"],
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let id = paper.paper_id.to_string();
    let detail = s.json(".", &["library", "show", &id]);
    assert_eq!(detail["paper_id"], id);
    assert_eq!(
        detail["direct_identifiers"],
        json!([{"arxiv":"2301.01001"},{"doi":"10.48550/arxiv.2301.01001"}])
    );
    assert_eq!(
        detail["preprints"][0]["primary_identity"],
        json!({"arxiv":"2301.01001"})
    );
    assert_eq!(
        detail["preprints"][0]["revisions"],
        json!([{"record":{"arxiv":"2301.01001"},"version":"v2"}])
    );
    assert_eq!(
        detail["preprints"][0]["published_dois"],
        json!([{"doi":"10.1234/published"}])
    );
    for key in [
        "arxiv:2301.01001",
        "https://arxiv.org/abs/2301.01001v2",
        "https://doi.org/10.48550/arXiv.2301.01001",
    ] {
        assert_eq!(s.json(".", &["library", "show", key]), detail);
    }
    s.failure(
        ".",
        &["library", "show", "10.1234/published"],
        "paper_not_found",
    );
    assert!(
        s.json(".", &["library", "list"])[0]
            .get("preprints")
            .is_none()
    );
}

#[test]
fn both_versions_reopen_the_same_formal_bibliography_and_keep_abstracts_opt_in() {
    use ai4ld_core::library::{Metadata, PublicationType};
    let s = Sandbox::new();
    let lib = Library::in_app_dir(&s.path("Library/Application Support/AI4ld"));
    let Admission::Created(draft) = lib
        .admit(Publication {
            title: Some("预印本标题"),
            preprint: Some(NativePreprint::Arxiv("2301.01001v2")),
            published_dois: &["10.1234/Paper"],
            metadata: Metadata {
                abstract_text: Some("初稿摘要"),
                publication_type: Some(PublicationType::Preprint),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    lib.admit(Publication {
        title: Some("正式出版"),
        doi: Some("10.1234/Paper"),
        metadata: Metadata {
            abstract_text: Some("出版摘要"),
            publication_type: Some(PublicationType::Journal),
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    let detail = s.json(".", &["library", "show", "arxiv:2301.01001v2"]);
    assert_eq!(detail, s.json(".", &["library", "show", "10.1234/Paper"]));
    assert_eq!(detail["title"], "正式出版");
    assert_eq!(detail["paper_id"], draft.paper_id.to_string());
    assert_eq!(detail["primary_identity"], json!({"doi":"10.1234/paper"}));
    assert_eq!(detail["preprints"][0]["title"], "预印本标题");
    assert_eq!(detail["preprints"][0]["revisions"][0]["version"], "v2");
    assert_eq!(
        detail["preprints"][0]["published_dois"][0],
        detail["primary_identity"]
    );
    assert!(!detail.to_string().contains("摘要"));
    let full = s.json(".", &["library", "show", "2301.01001", "--abstract"]);
    assert_eq!(full["bibliography"]["abstract_text"]["value"], "出版摘要");
    assert_eq!(
        full["preprints"][0]["bibliography"]["abstract_text"]["value"],
        "初稿摘要"
    );
}

#[test]
fn co_published_preprints_share_a_note_before_promotion_but_preserve_the_first_book() {
    use ai4ld_core::library::{Metadata, PublicationType};
    let a = Publication {
        title: Some("First draft"),
        doi: Some("10.1101/123456"),
        published_dois: &["10.1234/Published"],
        metadata: Metadata {
            publication_type: Some(PublicationType::Preprint),
            ..Default::default()
        },
        ..Default::default()
    };
    let b = Publication {
        title: Some("Second draft"),
        authors: &["B"],
        preprint: Some(NativePreprint::Arxiv("2401.01001v2")),
        doi: Some("10.48550/arXiv.2401.01001"),
        published_dois: &["https://doi.org/10.1234/published"],
        metadata: Metadata {
            abstract_text: Some("Only B"),
            ..Default::default()
        },
        ..Default::default()
    };
    for [first, next] in [[a, b], [b, a]] {
        let s = Sandbox::new();
        let lib = Library::in_app_dir(&s.path("Library/Application Support/AI4ld"));
        let Admission::Created(original) = lib.admit(first).unwrap() else {
            panic!()
        };
        let id = original.paper_id;
        lib.save_note(id, &lib.read_note(id).unwrap(), "共同笔记")
            .unwrap();
        lib.admit(next).unwrap();
        let books = s.json(".", &["library", "list"]);
        assert_eq!(books.as_array().unwrap().len(), 1);
        assert_eq!(books[0]["paper_id"], id.to_string());
        assert_eq!(books[0]["title"], first.title.unwrap());
        let show = s.json(".", &["library", "show", next.doi.unwrap()]);
        assert_eq!(show, s.json(".", &["library", "show", first.doi.unwrap()]));
        assert_eq!(show["primary_identity"], json!(original.primary_identity));
        assert!(!show.to_string().contains("Only B"));
        let full = s.json(".", &["library", "show", &id.to_string(), "--abstract"]);
        assert_eq!(full["bibliography"], json!(original.bibliography));
        assert_eq!(full["preprints"][0]["title"], first.title.unwrap());
        assert_eq!(full["preprints"][1]["title"], next.title.unwrap());
        let index = usize::from(first.doi == a.doi);
        assert_eq!(
            full["preprints"][index]["bibliography"]["abstract_text"]["value"],
            "Only B"
        );
        assert_eq!(full["preprints"][index]["revisions"][0]["version"], "v2");
        assert_eq!(full["preprints"][1 - index]["revisions"], json!([]));
        s.failure(
            ".",
            &["library", "show", "10.1234/Published"],
            "paper_not_found",
        );
        assert_eq!(
            s.cli(".", &["library", "note", "read", &id.to_string()])
                .stdout,
            "共同笔记".as_bytes()
        );
    }
}

#[test]
fn library_promotes_the_current_source_without_borrowing_any_preprint_platform() {
    use ai4ld_core::library::{Metadata, PublicationType};
    for (native, doi, platform) in [
        (
            NativePreprint::Arxiv("2401.01001v2"),
            "10.48550/arxiv.2401.01001",
            "arxiv",
        ),
        (
            NativePreprint::Biorxiv { version: Some("1") },
            "10.1101/123456",
            "biorxiv",
        ),
        (
            NativePreprint::Medrxiv { version: Some("2") },
            "10.1101/123456",
            "medrxiv",
        ),
    ] {
        let s = Sandbox::new();
        let lib = Library::in_app_dir(&s.path("Library/Application Support/AI4ld"));
        let Admission::Created(original) = lib
            .admit(Publication {
                title: Some("First draft"),
                preprint: Some(native),
                doi: Some(doi),
                published_dois: &["10.1234/formal"],
                ..Default::default()
            })
            .unwrap()
        else {
            panic!()
        };
        let id = original.paper_id.to_string();
        lib.admit(Publication {
            title: Some("Second draft"),
            doi: Some("10.1101/654321"),
            metadata: Metadata {
                publication_type: Some(PublicationType::Preprint),
                ..Default::default()
            },
            published_dois: &["10.1234/formal"],
            ..Default::default()
        })
        .unwrap();
        let before = s.json(".", &["library", "sources"]);
        assert_eq!(before.as_array().unwrap().len(), 1);
        assert_eq!(before[0]["source"], platform);
        let drafts = ["library", "list", "--source", platform];
        assert_eq!(s.json(".", &drafts)[0]["paper_id"], id);
        lib.admit(Publication {
            title: Some("Article"),
            doi: Some("10.1234/formal"),
            metadata: Metadata {
                publication_type: Some(PublicationType::Journal),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
        assert_eq!(s.json(".", &drafts), json!([]));
        assert_eq!(
            s.json(".", &["library", "sources"]),
            json!([{"source":"unresolved","name":null,"count":1}])
        );
        let papers = s.json(".", &["library", "list", "--source", "unresolved"]);
        assert_eq!(papers[0]["paper_id"], id);
        assert_eq!(papers[0]["primary_identity"]["doi"], "10.1234/formal");
        let paper = s.json(".", &["library", "show", doi]);
        let scopes = paper["source_scopes"].as_array().unwrap();
        assert_eq!(scopes.len(), 3);
        assert_eq!(scopes[0]["version"], paper["primary_identity"]);
        assert_eq!(scopes[0]["source"], "unresolved");
        assert_eq!(
            scopes[1]["version"],
            paper["preprints"][0]["primary_identity"]
        );
        assert_eq!(scopes[1]["source"], platform);
        assert_eq!(scopes[2]["source"], "unresolved");
        assert!(scopes.iter().all(|scope| scope["followed"] == false));
    }
}
