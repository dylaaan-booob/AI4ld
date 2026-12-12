use crate::run::RunSandbox;
use serde_json::json;
use std::fs;

// Model a prior Retry-After. No request should leave the sandbox before cancellation.
pub fn cool_crossref(s: &RunSandbox) {
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(50);
    fs::write(
        s.path("Library/Application Support/AI4ld/provider-cooldowns.json"),
        json!({"crossref-service":deadline}).to_string(),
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
