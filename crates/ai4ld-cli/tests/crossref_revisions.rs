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
    let base = s.json(".", &["library", "note", "read", &id, "--base"]);
    fs::write(s.path("base.json"), base.to_string()).unwrap();
    fs::write(s.path("note.md"), "Keep the early citation").unwrap();
    s.json(
        ".",
        &[
            "library",
            "note",
            "save",
            &id,
            "--base",
            "base.json",
            "--proposed",
            "note.md",
        ],
    );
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

const PPR1: &str = "PPR:PPR36064";
const PPR3: &str = "PPR:PPR97325";

fn verify_releases(s: &RunSandbox, id: &str) -> serde_json::Value {
    let paper = s.json(".", &["library", "show", id]);
    for key in [PPR1, PPR3, EARLY, LATE] {
        assert_eq!(s.json(PROJECT, &["library", "show", key]), paper);
    }
    assert_eq!(paper["preprints"].as_array().unwrap().len(), 1);
    let draft = &paper["preprints"][0];
    let versions = draft["revisions"].as_array().unwrap();
    assert_eq!(versions.len(), 3);
    for (key, number, doi) in [(PPR1, "v1", EARLY), (PPR3, "v3", LATE)] {
        assert!(
            versions.iter().any(|r| r["record"]["europe_pmc"] == key
                && r["version"] == number
                && r["doi"] == doi),
            "{versions:?}"
        );
    }
    assert_eq!(draft["bibliography_revision"]["version"], "v3");
    assert_eq!(draft["bibliography_revision"]["doi"], LATE);
    assert_eq!(
        paper["timeline"]["first_public"],
        json!({"day":[2018,2,19]})
    );
    paper
}

#[test]
fn offline_crossref_and_ppr_reuse_each_revision_across_processes() {
    use ai4ld_core::provider::{crossref, europe_pmc};
    for native_first in [true, false] {
        let s = RunSandbox::new();
        let app = s.path(APP);
        let mut owner = None;
        for native in [native_first, !native_first] {
            let session = s.json(".", &["search", "session", "create"]);
            let session = session["session_id"].as_str().unwrap();
            let sample = if native {
                europe_pmc::revision_sample
            } else {
                crossref::revision_sample
            };
            for later in [true, false] {
                sample(&app, session.parse().unwrap(), later);
            }
            let candidates = s.json(PROJECT, &["search", "candidates", session]);
            assert_eq!(candidates.as_array().unwrap().len(), 1);
            if let Some(id) = &owner {
                assert_eq!(&candidates[0]["paper_id"], id);
            } else {
                let id = select(&s, session, candidates[0]["candidate_id"].as_str().unwrap());
                owner = Some(id);
                fs::remove_file(app.join("private")).unwrap();
                fs::remove_file(app.join("provider-cooldowns.json")).unwrap();
            }
        }
        let p = verify_releases(&s, owner.as_deref().unwrap());
        assert_eq!(p["title"], if native_first { "PPR97325" } else { "Later" });
        assert_eq!(p["bibliography"]["coverage"].as_array().unwrap().len(), 4);
    }
}

#[test]
#[ignore = "uses public Crossref and Europe PMC REST"]
fn online_crossref_and_ppr_chemrxiv_then_article() {
    let s = RunSandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let session = session["session_id"].as_str().unwrap();
    for (provider, flag, key) in [
        ("crossref", "--doi", LATE),
        ("crossref", "--doi", EARLY),
        ("europe-pmc", "--key", PPR1),
        ("europe-pmc", "--key", PPR3),
        ("europe-pmc", "--key", "MED:31012313"),
    ] {
        let summary = s.json(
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
        );
        assert_eq!(summary["confirmed"], 1, "{key}: {summary}");
    }
    let candidates = s.json(PROJECT, &["search", "candidates", session]);
    assert_eq!(candidates.as_array().unwrap().len(), 1, "{candidates}");
    s.wait_for_exit();
    let id = select(&s, session, candidates[0]["candidate_id"].as_str().unwrap());
    let paper = verify_releases(&s, &id);
    assert_eq!(
        s.json(".", &["library", "show", "10.1021/acsinfecdis.9b00099"]),
        paper
    );
    assert_eq!(
        paper["primary_identity"],
        json!({"doi":"10.1021/acsinfecdis.9b00099"})
    );
}
