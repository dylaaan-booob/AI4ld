mod common;
use common::Sandbox;
use serde_json::json;

#[test]
fn europe_pmc_exact_guide_and_invalid_keys_are_local() {
    let s = Sandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let guide = s.json(".", &["search", "guide"]);
    assert!(
        guide
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["provider"] == "europe_pmc"
                && q["kind"] == "exact"
                && q["usage"].as_str().unwrap().contains("--key"))
    );
    for (cmd, sub) in [("search", "exact"), ("library", "refresh")] {
        let help = s.cli(".", &[cmd, sub, "--help"]);
        assert!(
            String::from_utf8(help.stdout)
                .unwrap()
                .contains("Europe PMC")
        );
    }
    for key in ["MED", "MED:abc", "PMC:12", "PPR:42", "MED:2 OR SRC:PMC"] {
        s.failure(
            ".",
            &[
                "search",
                "exact",
                session,
                "--provider",
                "europe-pmc",
                "--key",
                "MED:12",
                key,
            ],
            "invalid_query",
        );
    }
    for (provider, arg) in [
        ("europe-pmc", "--doi"),
        ("openalex", "--key"),
        ("arxiv", "--key"),
    ] {
        s.expect_exit(
            ".",
            &[
                "search",
                "exact",
                session,
                "--provider",
                provider,
                arg,
                "MED:2",
            ],
            2,
        );
    }
    assert_eq!(s.json(".", &["search", "history", session]), json!([]));
}

#[test]
fn publication_pair_guide_and_targeted_refresh_are_local() {
    let s = Sandbox::new();
    for (cmd, sub, needle) in [
        ("library", "refresh", "--europe-pmc-reverse"),
        ("search", "select", "EFetch"),
    ] {
        let help = s.cli(".", &[cmd, sub, "--help"]);
        assert!(String::from_utf8(help.stdout).unwrap().contains(needle));
    }
    let guide = s.json(".", &["search", "guide"]);
    assert!(guide.as_array().unwrap().iter().any(|q| {
        q["provider"] == "europe_pmc"
            && q["limitations"]
                .as_str()
                .unwrap()
                .contains("--europe-pmc-reverse")
    }));
}
