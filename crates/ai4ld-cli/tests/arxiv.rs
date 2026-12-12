mod common;
use common::Sandbox;
use serde_json::json;

#[test]
fn arxiv_exact_guide_and_local_validation_distinguish_revisions() {
    let s = Sandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let guide = s.json(".", &["search", "guide"]);
    assert!(
        guide
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["provider"] == "arxiv"
                && q["kind"] == "exact"
                && q["required"] == json!(["id"]))
    );
    for (path, flag) in [
        (["search", "exact", "--help"], "--id"),
        (["library", "refresh", "--help"], "--arxiv"),
    ] {
        let help = String::from_utf8(s.cli(".", &path).stdout).unwrap();
        assert!(help.contains(flag) && help.contains("arXiv"));
    }
    for (provider, flag, key) in [
        ("arxiv", "--doi", "10.48550/arxiv.1706.03762"),
        ("openalex", "--id", "1706.03762"),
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
        "1706.03762v0",
        "1706.03762vx",
        "cond-mat/020720",
        "10.48550/arXiv.1706.03762",
        "https://example.org/abs/1706.03762",
        "2313.01234",
    ] {
        s.failure(
            ".",
            &[
                "search",
                "exact",
                session,
                "--provider",
                "arxiv",
                "--id",
                "1706.03762",
                key,
            ],
            "invalid_query",
        );
    }
    assert_eq!(s.json(".", &["search", "history", session]), json!([]));
}
