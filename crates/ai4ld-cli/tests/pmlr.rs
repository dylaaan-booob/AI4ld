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
