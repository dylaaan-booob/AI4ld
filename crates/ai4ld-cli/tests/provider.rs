mod common;

use common::Sandbox;
use std::{fs, io::Write, os::unix::fs::MetadataExt, process::Stdio};

fn set(s: &Sandbox, field: &str, input: &str, expected: i32) -> serde_json::Value {
    let mut child = s
        .command(env!("CARGO_BIN_EXE_ai4ld"), ".")
        .args(["config", "provider", "set", field])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{input}").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(expected), "{out:?}");
    assert!(!format!("{out:?}").contains("secret"));
    if expected == 0 {
        assert!(out.stderr.is_empty());
        serde_json::from_slice(&out.stdout).unwrap()
    } else {
        assert!(out.stdout.is_empty());
        serde_json::from_slice(&out.stderr).unwrap()
    }
}

#[test]
fn access_is_application_wide_private_and_survives_concurrent_updates() {
    let s = Sandbox::new();
    let show = ["config", "provider", "show"];
    assert_eq!(s.json(".", &show)["openalex_key"], false);
    assert_eq!(s.json(".", &show)["opencitations_token"], false);
    s.cli(".", &["config", "set", "research-dir", "Projects"]);
    std::thread::scope(|scope| {
        scope.spawn(|| set(&s, "ncbi-key", "fixture-secret", 0));
        scope.spawn(|| set(&s, "opencitations-token", "secret-token", 0));
        scope.spawn(|| set(&s, "openalex-key", "secret", 0));
        scope.spawn(|| set(&s, "crossref-mailto", "a@example.org", 0));
    });
    let app = s.path("Library/Application Support/AI4ld");
    assert!(
        !fs::read_to_string(app.join("config.toml"))
            .unwrap()
            .contains("secret")
    );
    assert_eq!(
        fs::metadata(app.join("private")).unwrap().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(app.join("private/providers.json"))
            .unwrap()
            .mode()
            & 0o777,
        0o600
    );
    let settings = s.json("Projects", &show);
    assert_eq!(
        settings,
        serde_json::json!({"ncbi_key":true,"opencitations_token":true,"openalex_key":true,"crossref_key":false,"crossref_mailto":"a@example.org"})
    );
    assert_eq!(
        set(&s, "openalex-key", "secret newline\nother", 1)["code"],
        "config_error"
    );
    assert_eq!(s.json(".", &show), settings);
    assert_eq!(
        set(&s, "crossref-key", "another-secret", 0)["crossref_key"],
        true
    );
    assert_eq!(
        s.json(".", &["config", "provider", "clear", "openalex-key"])["openalex_key"],
        false
    );
    assert_eq!(
        s.json(".", &["config", "provider", "clear", "opencitations-token"])["opencitations_token"],
        false
    );
    assert_eq!(
        s.json(".", &["config", "provider", "clear", "ncbi-key"])["ncbi_key"],
        false
    );
    assert_eq!(s.json(".", &show)["crossref_key"], true);
    s.expect_exit(
        ".",
        &["config", "provider", "clear", "crossref-key", "extra"],
        2,
    );
}
#[test]
fn unsafe_access_is_rejected_without_echoing_the_key() {
    let s = Sandbox::new();
    let out = s.expect_exit(
        ".",
        &["config", "provider", "set", "openalex-key", "fake-secret"],
        2,
    );
    assert!(!String::from_utf8_lossy(&out.stderr).contains("fake-secret"));
    set(&s, "openalex-key", "fake-secret", 0);
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(
        s.path("Library/Application Support/AI4ld/private/providers.json"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let diagnostic = s.failure(".", &["config", "provider", "show"], "config_error");
    assert!(!diagnostic.to_string().contains("fake-secret"));
}
