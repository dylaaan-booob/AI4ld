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

#[test]
fn detail_explains_each_date_against_its_source_and_keeps_the_list_short() {
    use ai4ld_core::library::{EventDate::*, EventKind::*, PublicationEvent};
    let s = Sandbox::new();
    let lib = Library::in_app_dir(&s.path("Library/Application Support/AI4ld"));
    let doi = "10.1234/article";
    let aggregate = PublicationEvent {
        date: Day(2022, 1, 2),
        raw: "2022-01-02".into(),
        label: "publication_date".into(),
        native: false,
        kind: Published,
        revision: None,
        first_version: false,
    };
    let official = PublicationEvent {
        native: true,
        date: Month(2024, 3),
        raw: "[2024,3]".into(),
        label: "published-print".into(),
        ..aggregate.clone()
    };
    let accepted = PublicationEvent {
        kind: Accepted,
        date: Year(2021),
        raw: "[2021]".into(),
        label: "accepted".into(),
        ..official.clone()
    };
    for (provider, record_id, dates) in [
        ("openalex", "W402", vec![aggregate]),
        ("crossref", doi, vec![accepted, official]),
    ] {
        lib.admit(Publication {
            title: Some("Study"),
            doi: Some(doi),
            source: Some(&Observation {
                provider: provider.into(),
                record_id: record_id.into(),
                observed_at: 1740000000000,
            }),
            metadata: Metadata {
                dates: &dates,
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    }
    let detail = s.json(".", &["library", "show", doi]);
    let timeline = &detail["timeline"];
    assert_eq!(timeline["publication_date"], json!({"month":[2024,3]}));
    assert_eq!(timeline["first_public"], json!({"month":[2024,3]}));
    let assessed = timeline["assessments"].as_array().unwrap();
    assert_eq!(assessed.len(), 3);
    for (assessment, (reason, provider, label)) in assessed.iter().zip([
        ("replaced_by_native", "openalex", "publication_date"),
        ("not_publication", "crossref", "accepted"),
        ("selected", "crossref", "published-print"),
    ]) {
        assert_eq!(assessment["first_public"], reason);
        assert_eq!(assessment["publication_date"], reason);
        assert_eq!(assessment["version"], json!({"doi":doi}));
        let index = assessment["index"].as_u64().unwrap() as usize;
        let fact = &detail["bibliography"]["dates"][index];
        assert_eq!(fact["source"]["provider"], provider);
        assert_eq!(fact["event"]["label"], label);
    }
    let list = s.json(".", &["library", "list"]);
    assert!(list[0].get("timeline").is_none());
    assert!(list[0].get("bibliography").is_none());
}
