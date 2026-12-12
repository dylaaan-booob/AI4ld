mod common;
use ai4ld_core::library::*;
use common::Sandbox;
use serde_json::json;

#[test]
fn show_reopens_a_publisher_record_and_its_verified_arxiv_evidence() {
    let sandbox = Sandbox::new();
    let library = Library::in_app_dir(&sandbox.path("Library/Application Support/AI4ld"));
    let key = "pmlr-v300-example26a";
    let url = "https://proceedings.mlr.press/v300/example26a.html";
    let title = "Learning from observations";
    let authors = &["Li Tao", "Alice Green"];
    let source = Observation {
        provider: "pmlr".into(),
        record_id: key.into(),
        observed_at: 1,
    };
    let Admission::Created(paper) = library
        .admit(Publication {
            title: Some(title),
            authors,
            source: Some(&source),
            pmlr_url: Some(url),
            metadata: Metadata {
                source_name: Some("AISTATS"),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let detail = sandbox.json(".", &["library", "show", url]);
    assert_eq!(detail["primary_identity"], json!({"pmlr":key}));
    assert!(detail.get("preprints").is_none());
    sandbox.failure(".", &["library", "show", "2604.12345"], "paper_not_found");
    library
        .admit(Publication {
            title: Some(title),
            authors,
            preprint: Some(NativePreprint::Arxiv("2604.12345v1")),
            arxiv_claims: &[ArxivClaim::Comment("AISTATS 2026".into())],
            proceedings: Some(PmlrProceedings {
                arxiv: "2604.12345",
                canonical_url: "https://proceedings.mlr.press/v300/",
                conference: "AISTATS",
                year: 2026,
                entries: &[ProceedingsEntry {
                    title,
                    authors,
                    url,
                }],
            }),
            ..Default::default()
        })
        .unwrap();
    let detail = sandbox.json(".", &["library", "show", key]);
    assert_eq!(detail["paper_id"], paper.paper_id.to_string());
    assert_eq!(
        detail["bibliography"]["conference_match"]["article"],
        json!({"pmlr":key})
    );
    assert_eq!(detail["bibliography"]["conference_match"]["year"], 2026);
    assert_eq!(
        detail["preprints"][0]["arxiv_claims"],
        json!([{"comment":"AISTATS 2026"}])
    );
    for other in [url, "arxiv:2604.12345"] {
        assert_eq!(detail, sandbox.json(".", &["library", "show", other]));
    }
    let help = sandbox.cli(".", &["library", "show", "--help"]);
    assert!(String::from_utf8(help.stdout).unwrap().contains("PMLR"));
}

#[test]
fn pmlr_guide_help_and_invalid_targets_are_local() {
    let s = Sandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let guide = s.json(".", &["search", "guide"]);
    assert!(
        guide
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["provider"] == "pmlr"
                && q["kind"] == "exact"
                && q["usage"].as_str().unwrap().contains("--article")
                && q["limitations"].as_str().unwrap().contains("查卷"))
    );
    let select = s.cli(".", &["search", "select", "--help"]);
    assert!(String::from_utf8(select.stdout).unwrap().contains("arXiv"));
    let help = s.cli(".", &["search", "exact", "--help"]);
    assert!(String::from_utf8(help.stdout).unwrap().contains("PMLR"));
    for (provider, flag, key) in [
        ("pmlr", "--doi", "10.1234/abc"),
        ("crossref", "--article", "pmlr-v300-hirose26a"),
        ("openalex", "--article", "pmlr-v300-hirose26a"),
    ] {
        s.expect_exit(
            ".",
            &[
                "search",
                "exact",
                session,
                "--provider",
                provider,
                flag,
                key,
            ],
            2,
        );
    }
    for key in [
        "pmlr-v0-a",
        "https://proceedings.mlr.press/v300/",
        "https://example.org/v300/hirose26a.html",
        "https://proceedings.mlr.press/v300/hirose26a.html?token=bad",
    ] {
        s.failure(
            ".",
            &[
                "search",
                "exact",
                session,
                "--provider",
                "pmlr",
                "--article",
                "pmlr-v300-hirose26a",
                key,
            ],
            "invalid_query",
        );
    }
    assert_eq!(s.json(".", &["search", "history", session]), json!([]));
    assert!(!s.path(".ai4ld").exists());
}
