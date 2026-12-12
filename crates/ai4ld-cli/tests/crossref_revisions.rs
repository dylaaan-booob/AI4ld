mod common;
#[allow(dead_code)]
#[path = "common/run.rs"]
mod run;
use run::RunSandbox;
use serde_json::json;
use std::fs;

const EARLY: &str = "10.26434/chemrxiv.5901226.v1";
const LATE: &str = "10.26434/chemrxiv.5901226.v3";
const PROJECT: &str = "Research/study/main";
const APP: &str = "Library/Application Support/AI4ld";

fn select(s: &RunSandbox, session: &str, candidate: &str) -> String {
    let app = s.path(APP);
    fs::write(app.join("private"), "blocked").unwrap();
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
    fs::write(
        app.join("provider-cooldowns.json"),
        json!({"europe-pmc-service":deadline,"ncbi-service":deadline}).to_string(),
    )
    .unwrap();
    let r = s.json(PROJECT, &["search", "select", session, candidate]);
    let done = s.json(
        ".",
        &[
            "completion",
            "wait",
            r[0]["completion_id"].as_str().unwrap(),
        ],
    );
    assert_eq!(done["state"], "failed", "{done}");
    s.wait_for_exit();
    r[0]["paper_id"].as_str().unwrap().into()
}

fn save_note(s: &RunSandbox, id: &str, text: &str) {
    let base = s.json(".", &["library", "note", "read", id, "--base"]);
    fs::write(s.path("base.json"), base.to_string()).unwrap();
    fs::write(s.path("note.md"), text).unwrap();
    s.json(
        ".",
        &[
            "library",
            "note",
            "save",
            id,
            "--base",
            "base.json",
            "--proposed",
            "note.md",
        ],
    );
}

fn assert_pair(s: &RunSandbox, id: &str) {
    let p = s.json(PROJECT, &["library", "show", EARLY, "--abstract"]);
    assert_eq!(p, s.json(".", &["library", "show", LATE, "--abstract"]));
    assert_eq!(p["paper_id"], id);
    assert_eq!(p["preprints"].as_array().unwrap().len(), 1);
    let draft = &p["preprints"][0];
    assert_eq!(draft["revisions"].as_array().unwrap().len(), 2);
    assert_eq!(draft["bibliography_revision"]["doi"], LATE);
    assert!(draft["bibliography_revision"].get("version").is_none());
    assert_eq!(p["bibliography"]["title_source"]["record_id"], LATE);
    assert_eq!(
        p["timeline"]["publication_date"],
        json!({"day":[2018,2,19]})
    );
    assert_eq!(p["timeline"]["first_public"], json!(null));
    assert!(
        p["bibliography"]["relations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["source"]["record_id"] == LATE
                && r["value"]["kind"] == "has-version"
                && r["value"]["asserted_by"] == "object"
                && r["value"]["target"] == EARLY)
    );
}

#[test]
fn offline_crossref_revision_preserves_note_across_sessions() {
    let s = RunSandbox::new();
    let app = s.path(APP);
    let session = s.json(".", &["search", "session", "create"]);
    let session = session["session_id"].as_str().unwrap();
    let sample = |session: &str, later| {
        ai4ld_core::provider::crossref::revision_sample(&app, session.parse().unwrap(), later)
            .to_string()
    };
    let search = sample(session, false);
    let rows = s.json(PROJECT, &["search", "results", &search]);
    let first = rows[0]["result_id"].as_str().unwrap();
    let original = s.json(".", &["search", "result", first]);
    let id = select(&s, session, rows[0]["candidate_id"].as_str().unwrap());
    s.failure(".", &["library", "show", LATE], "paper_not_found");
    save_note(&s, &id, "Keep the early citation");
    fs::remove_file(app.join("private")).unwrap();
    fs::remove_file(app.join("provider-cooldowns.json")).unwrap();
    let other = s.json(PROJECT, &["search", "session", "create"]);
    let session = other["session_id"].as_str().unwrap();
    sample(session, true);
    assert_eq!(
        s.json(".", &["search", "candidates", session])[0]["paper_id"],
        id
    );
    assert_pair(&s, &id);
    assert_eq!(
        s.cli(PROJECT, &["library", "note", "read", &id]).stdout,
        b"Keep the early citation"
    );
    assert_eq!(s.json(".", &["search", "result", first]), original);
}

#[test]
#[ignore = "uses public Crossref REST"]
fn online_crossref_chemrxiv_unilateral_revision() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let session = session["session_id"].as_str().unwrap();
    for doi in [LATE, EARLY] {
        let summary = s.json(
            ".",
            &[
                "search",
                "exact",
                session,
                "--provider",
                "crossref",
                "--doi",
                doi,
            ],
        );
        assert_eq!(summary["confirmed"], 1, "{summary}");
    }
    let candidates = s.json(PROJECT, &["search", "candidates", session]);
    assert_eq!(candidates.as_array().unwrap().len(), 1, "{candidates}");
    assert_eq!(s.json(".", &["library", "list"]), json!([]));
    s.wait_for_exit();
    let id = select(&s, session, candidates[0]["candidate_id"].as_str().unwrap());
    assert_pair(&s, &id);
}

#[test]
fn offline_crossref_revision_completion_tracks_the_unbound_target_and_retry() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let session = session["session_id"].as_str().unwrap();
    let search = ai4ld_core::provider::crossref::revision_sample(
        &s.path(APP),
        session.parse().unwrap(),
        true,
    )
    .to_string();
    let rows = s.json(PROJECT, &["search", "results", &search]);
    let first = rows[0]["result_id"].as_str().unwrap();
    let original = s.json(".", &["search", "result", first]);
    let id = select(&s, session, rows[0]["candidate_id"].as_str().unwrap());
    let auto = s.json(".", &["completion", "history", &id]);
    let target = json!({"direct":{"doi":EARLY}});
    assert!(
        auto[0]["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["target"]["provider"] == "crossref" && a["target"]["key"] == target)
    );
    save_note(&s, &id, "Trace earlier results");
    let done = s.json(
        PROJECT,
        &["library", "refresh", &id, "--doi", EARLY, "--wait"],
    );
    assert_eq!(done["attempts"].as_array().unwrap().len(), 1);
    assert_eq!(done["attempts"][0]["target"]["key"], target);
    assert_eq!(done["attempts"][0]["status"], "failed");
    s.wait_for_exit();
    assert_eq!(
        s.json(".", &["completion", "history", &id]),
        json!([auto[0], done])
    );
    s.failure(".", &["library", "show", EARLY], "paper_not_found");
    assert_eq!(
        s.json(PROJECT, &["search", "history", session])
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(s.json(".", &["search", "result", first]), original);
    assert_eq!(
        s.cli(PROJECT, &["library", "note", "read", &id]).stdout,
        b"Trace earlier results"
    );
}

#[test]
#[ignore = "uses public Crossref REST for three releases and the article"]
fn online_crossref_chemrxiv_revision_completion_and_promotion() {
    const MIDDLE: &str = "10.26434/chemrxiv.5901226.v2";
    const ARTICLE: &str = "10.1021/acsinfecdis.9b00099";
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let session = session["session_id"].as_str().unwrap();
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
    fs::write(
        s.path(APP).join("provider-cooldowns.json"),
        json!({"europe-pmc-service":deadline,"ncbi-service":deadline,"openalex-service":deadline})
            .to_string(),
    )
    .unwrap();
    let search = s.json(
        ".",
        &[
            "search",
            "exact",
            session,
            "--provider",
            "crossref",
            "--doi",
            LATE,
        ],
    );
    assert_eq!(search["confirmed"], 1, "{search}");
    let rows = s.json(
        ".",
        &["search", "results", search["search_id"].as_str().unwrap()],
    );
    let receipt = s.json(
        PROJECT,
        &[
            "search",
            "select",
            session,
            rows[0]["candidate_id"].as_str().unwrap(),
        ],
    );
    let id = receipt[0]["paper_id"].as_str().unwrap();
    let done = s.json(
        ".",
        &[
            "completion",
            "wait",
            receipt[0]["completion_id"].as_str().unwrap(),
        ],
    );
    assert_eq!(done["state"], "partial", "{done}");
    let attempts = done["attempts"].as_array().unwrap();
    assert_eq!(
        attempts
            .iter()
            .filter(|a| a["target"]["provider"] == "crossref")
            .count(),
        3,
        "{done}"
    );
    for doi in [EARLY, MIDDLE, ARTICLE] {
        assert!(
            attempts
                .iter()
                .any(|a| a["target"]["key"]["direct"]["doi"] == doi
                    && a["target"]["provider"] == "crossref"
                    && a["status"] == "matched"),
            "{done}"
        );
    }
    s.wait_for_exit();
    let paper = s.json(".", &["library", "show", EARLY]);
    assert_eq!(paper["paper_id"], id);
    assert_eq!(paper["primary_identity"]["doi"], ARTICLE);
    assert_eq!(paper["preprints"].as_array().unwrap().len(), 1);
    let draft = &paper["preprints"][0];
    assert_eq!(draft["bibliography_revision"]["doi"], LATE);
    let revisions = draft["revisions"].as_array().unwrap();
    assert_eq!(revisions.len(), 3);
    for doi in [EARLY, MIDDLE, LATE] {
        assert!(
            revisions
                .iter()
                .any(|r| r["doi"] == doi && r.get("version").is_none())
        );
    }
    save_note(&s, id, "Keep after refresh");
    assert_eq!(
        s.json(PROJECT, &["search", "history", session])
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let refresh = s.json(
        PROJECT,
        &["library", "refresh", id, "--doi", EARLY, "--wait"],
    );
    assert_eq!(
        refresh["attempts"].as_array().unwrap().len(),
        1,
        "{refresh}"
    );
    assert_eq!(refresh["attempts"][0]["status"], "matched", "{refresh}");
    assert_eq!(
        s.cli(".", &["library", "note", "read", id]).stdout,
        b"Keep after refresh"
    );
}
