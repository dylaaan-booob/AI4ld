use super::*;

#[test]
fn offline_pmlr_select_shares_uuid_and_completion_across_processes() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    ai4ld_core::provider::pmlr_sample(
        &s.path("Library/Application Support/AI4ld"),
        session.parse().unwrap(),
    );
    check_concurrent_selection(&s, session, "pmlr-v300-example26a");
}

#[test]
#[ignore = "requires public PMLR pages and OpenAlex API access"]
fn online_pmlr_openalex_select_then_exact_and_refresh() {
    let s = RunSandbox::new();
    let project = "Research/study/main";
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let key = "pmlr-v300-hirose26a";
    let url = "https://proceedings.mlr.press/v300/hirose26a.html";
    let found = s.cli(
        ".",
        &[
            "search",
            "exact",
            session,
            "--provider",
            "openalex",
            "--work-id",
            "W7152366616",
        ],
    );
    let search: serde_json::Value = serde_json::from_slice(&found.stdout).unwrap();
    let rows = s.json(
        ".",
        &["search", "results", search["search_id"].as_str().unwrap()],
    );
    let candidate = rows[0]["candidate_id"].as_str().unwrap();
    let selected = s.json(project, &["search", "select", session, candidate]);
    let id = selected[0]["paper_id"]
        .as_str()
        .unwrap_or_else(|| panic!("{selected}"));
    assert!(selected[0]["completion_id"].is_null());
    let paper = s.json(".", &["library", "show", key, "--abstract"]);
    assert_eq!(paper["paper_id"], id);
    assert_eq!(paper["primary_identity"], json!({"pmlr":key}));
    assert_eq!(
        paper["title"],
        "Mixture Proportion Estimation and Weakly-supervised Kernel Test for Conditional Independence"
    );
    assert_eq!(
        paper["timeline"]["publication_date"],
        json!({"day":[2026,8,30]})
    );
    assert_eq!(paper["bibliography"]["pages"]["value"], "694-702");
    assert_eq!(
        s.json(".", &["search", "history", session])
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let original = s.json(
        project,
        &["search", "result", rows[0]["result_id"].as_str().unwrap()],
    );
    assert_eq!(original["evidence"]["source"]["provider"], "openalex");
    s.wait_for_exit();
    let exact = s.json(
        ".",
        &[
            "search",
            "exact",
            session,
            "--provider",
            "pmlr",
            "--article",
            url,
            key,
            "pmlr-v80-chen18h",
        ],
    );
    assert_eq!(exact["state"], "completed");
    assert_eq!(exact["retrieved"], 2);
    assert_eq!(exact["matched_papers"], 1);
    let complete = s.json(project, &["library", "complete", id, "--wait"]);
    assert_eq!(complete["attempts"], json!([]));
    let refresh = s.json(".", &["library", "refresh", id, "--pmlr", url, "--wait"]);
    assert_eq!(refresh["state"], "completed", "{refresh}");
    assert_eq!(
        refresh["attempts"][0]["target"]["key"],
        json!({"direct":{"pmlr":key}})
    );
}
