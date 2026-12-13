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

use crate::run::process::Process;

pub fn child(s: &RunSandbox, args: &[&str]) -> Process {
    Process::cli(s, ".", args)
}

pub fn service(s: &RunSandbox) -> Process {
    Process::service(s)
}

// Forward one real request. Read the first reply byte to establish that
// the service handled it, then let the test drop the receipt.
pub fn intercept(
    s: &RunSandbox,
    args: &[&str],
    recorded: impl FnOnce(),
) -> (Process, std::os::unix::net::UnixStream) {
    use std::{
        fs,
        io::{Read, Write},
        os::unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    };
    let socket = s.path(".ai4ld/exec.sock");
    let real = s.path(".ai4ld/real.sock");
    fs::rename(&socket, &real).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let mut client = child(s, args);
    let mut incoming = client.accept(&listener);
    fs::rename(&real, &socket).unwrap();
    let mut upstream = UnixStream::connect(&socket).unwrap();
    upstream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    upstream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut version = [0];
    upstream.read_exact(&mut version).unwrap();
    recorded();
    incoming.write_all(&version).unwrap();
    let mut header = [0; 5];
    incoming.read_exact(&mut header).unwrap();
    assert_eq!(header[0], version[0]);
    let size = u32::from_be_bytes(header[1..].try_into().unwrap()) as usize;
    assert!(size <= 4 * 1024 * 1024);
    let mut body = vec![0; size];
    incoming.read_exact(&mut body).unwrap();
    upstream.write_all(&header).unwrap();
    upstream.write_all(&body).unwrap();
    upstream.read_exact(&mut [0]).unwrap();
    (client, incoming)
}
