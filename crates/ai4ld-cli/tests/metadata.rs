mod common;
use ai4ld_core::library::{Library, Metadata, Observation, Publication};
use common::Sandbox;
use serde_json::json;

#[test]
fn show_can_include_the_abstract_with_its_origin_while_the_list_stays_short() {
    let s = Sandbox::new();
    let lib = Library::in_app_dir(&s.path("Library/Application Support/AI4ld"));
    let response = json!({"DOI":"10.1234/a","title":["Trial"],"abstract":"研究结论。","container-title":["Journal A"]});
    let source = Observation {
        provider: "crossref".into(),
        record_id: "10.1234/a".into(),
        observed_at: 1000,
    };
    lib.admit(Publication {
        title: response["title"][0].as_str(),
        doi: response["DOI"].as_str(),
        source: Some(&source),
        metadata: Metadata {
            abstract_text: response["abstract"].as_str(),
            source_name: response["container-title"][0].as_str(),
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    s.failure(
        ".",
        &["library", "show", "10.1234/missing", "--abstract"],
        "paper_not_found",
    );
    let list = s.json(".", &["library", "list"]);
    assert!(list[0].get("bibliography").is_none());
    assert!(!list.to_string().contains("研究结论"));
    let detail = s.json(".", &["library", "show", "10.1234/a"]);
    let book = &detail["bibliography"];
    assert_eq!(book["source_name"]["value"], "Journal A");
    assert_eq!(book["title_source"]["provider"], "crossref");
    assert!(!detail.to_string().contains("研究结论"));
    let full = s.json(".", &["library", "show", "10.1234/a", "--abstract"]);
    assert_eq!(
        full["bibliography"]["abstract_text"],
        json!({
            "value":"研究结论。",
            "source":{"provider":"crossref","record_id":"10.1234/a","observed_at":1000}
        })
    );
}
