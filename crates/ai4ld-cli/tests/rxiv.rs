mod common;
use common::Sandbox;
use serde_json::json;

#[test]
fn rxiv_guide_configuration_and_invalid_combinations_stay_local() {
    let s = Sandbox::new();
    let guide = s.json(".", &["search", "guide"]);
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    for provider in ["biorxiv", "medrxiv"] {
        for kind in ["exact", "interval"] {
            assert!(
                guide
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|q| q["provider"] == provider && q["kind"] == kind)
            );
            assert!(
                String::from_utf8(s.cli(".", &["search", kind, "--help"]).stdout)
                    .unwrap()
                    .contains(provider)
            );
        }
        s.expect_exit(
            ".",
            &[
                "search",
                "keyword",
                id,
                "--provider",
                provider,
                "--search",
                "cell",
            ],
            2,
        );
        s.expect_exit(
            ".",
            &[
                "search",
                "exact",
                id,
                "--provider",
                provider,
                "--work-id",
                "W3",
            ],
            2,
        );
        s.failure(
            ".",
            &[
                "search",
                "exact",
                id,
                "--provider",
                provider,
                "--doi",
                "10.1000/other",
            ],
            "invalid_query",
        );
        let range = [
            "search",
            "interval",
            id,
            "--provider",
            provider,
            "--from",
            "2025-03-21",
        ];
        s.expect_exit(".", &range, 2);
        for to in ["2025-03-20", "2025-02-30"] {
            s.failure(".", &[&range[..], &["--to", to]].concat(), "invalid_query");
        }
    }
    assert_eq!(s.json(".", &["search", "history", id]), json!([]));
    let set = ["config", "sources", "set"];
    s.json(
        ".",
        &[
            &set[..],
            &[
                "--arxiv",
                "cs.LG",
                "--biorxiv",
                "Cell Biology",
                "cell_biology",
            ],
        ]
        .concat(),
    );
    let saved = s.json(
        ".",
        &[&set[..], &["--medrxiv", "infectious_diseases"]].concat(),
    );
    assert_eq!(saved["arxiv"], json!(["cs.LG"]));
    assert_eq!(saved["biorxiv"], json!(["cell biology"]));
    assert_eq!(saved["medrxiv"], json!(["infectious diseases"]));
    s.failure(
        ".",
        &[&set[..], &["--biorxiv", "?bad"]].concat(),
        "config_error",
    );
    assert_eq!(s.json(".", &["config", "sources", "show"]), saved);
    let cleared = s.json(".", &[&set[..], &["--medrxiv"]].concat());
    assert!(cleared["medrxiv"].is_null());
    assert_eq!(cleared["biorxiv"], saved["biorxiv"]);
}
