use crate::run::RunSandbox;
use std::{
    fs,
    time::{Duration, SystemTime},
};

// Keep cancellation tests queued inside the 60s budget. Longer cooling
// rejects the request locally, so delivery tests can check service_limit.
pub fn hold_for_cancel(s: &RunSandbox) {
    cool_services(s, Duration::from_secs(50));
}

pub fn cool_services(s: &RunSandbox, duration: Duration) {
    let deadline = SystemTime::now() + duration;
    let services = [
        "arxiv-service",
        "crossref-service",
        "europe-pmc-service",
        "lcsh-service",
        "mesh-service",
        "ncbi-service",
        "openalex-service",
        "opencitations-service",
        "pmlr-service",
        "registry-service",
        "rxiv-service",
    ];
    let cooldowns = services
        .map(|name| (name, deadline))
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>();
    fs::write(
        s.path("Library/Application Support/AI4ld/provider-cooldowns.json"),
        serde_json::to_vec(&cooldowns).unwrap(),
    )
    .unwrap();
}

pub fn child(s: &RunSandbox, args: &[&str]) -> std::process::Child {
    use std::process::Stdio;
    s.command(env!("CARGO_BIN_EXE_ai4ld"), ".")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

pub fn service(s: &RunSandbox) -> std::process::Child {
    use std::io::Read;
    let mut runtime = child(s, &["--execution-runtime"]);
    runtime.stdout.take().unwrap().read_exact(&mut [0]).unwrap();
    runtime
}
