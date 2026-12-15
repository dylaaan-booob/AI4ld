use crate::run::RunSandbox;
use std::{
    fs,
    time::{Duration, SystemTime},
};

pub fn cool_services(s: &RunSandbox, duration: Duration) {
    cool_except(s, duration, &[]);
}

pub fn cool_except(s: &RunSandbox, duration: Duration, allowed: &[&str]) {
    let deadline = SystemTime::now() + duration;
    let services = [
        "arxiv-service",
        "crossref-service",
        "doi-handle",
        "europe-pmc-service",
        "gokb-service",
        "ieee-metadata",
        "lcsh-service",
        "mesh-service",
        "ncbi-service",
        "openalex-service",
        "opencitations-service",
        "pmlr-service",
        "registry-service",
        "rxiv-service",
        "springer-metadata",
    ];
    let cooldowns = services
        .into_iter()
        .filter(|name| !allowed.contains(name))
        .map(|name| (name, deadline))
        .collect::<std::collections::BTreeMap<_, _>>();
    fs::write(
        s.path("Library/Application Support/AI4ld/provider-cooldowns.json"),
        serde_json::to_vec(&cooldowns).unwrap(),
    )
    .unwrap();
}

pub fn block_services(s: &RunSandbox) {
    cool_services(s, Duration::from_secs(600));
}

pub fn assert_cooled_completion(done: &serde_json::Value) {
    assert_blocked_completion(done, &[]);
}

// Credentialed services see the deliberately unreadable private directory
// before checking cooldowns. Public services still reach the cooldown.
pub fn assert_private_blocked_completion(done: &serde_json::Value) {
    assert_blocked_completion(done, &["openalex", "crossref", "pubmed"]);
}

fn assert_blocked_completion(done: &serde_json::Value, no_access: &[&str]) {
    assert_eq!(done["state"], "failed", "{done}");
    assert_eq!(done["delivery"], "accepted", "{done}");
    assert!(done["finished_at_ms"].is_number(), "{done}");
    let attempts = done["attempts"].as_array().unwrap();
    assert!(!attempts.is_empty());
    for attempt in attempts {
        assert_eq!(attempt["status"], "failed", "{attempt}");
        let provider = attempt["target"]["provider"].as_str().unwrap();
        let reason = if no_access.contains(&provider) {
            "no_access"
        } else {
            "service_limit"
        };
        assert_eq!(
            attempt["problem"],
            serde_json::json!({"provider":{"transport":reason}}),
            "{}",
            attempt["target"]
        );
    }
}
