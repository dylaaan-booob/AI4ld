use super::*;
use crate::{
    library::Library,
    provider::{Wait, fixture::*},
};

const MANIFEST: &[u8] = include_bytes!("../../../../../tools/registry/2026-10-14/manifest.json");
const CHANNEL: &str =
    "https://raw.githubusercontent.com/dylaaan-booob/AI4ld/refs/heads/registry/openalex-sources";

#[tokio::test]
async fn check_only_reads_the_reviewed_manifest_without_provider_credentials() {
    let tmp = tempfile::tempdir().unwrap();
    // An inaccessible provider configuration must not block the public distribution channel.
    fs::write(tmp.path().join("private"), b"unavailable").unwrap();
    let registry = Library::in_app_dir(tmp.path()).source_registry();
    let (client, mut wire) = controlled(tmp.path());
    let (result, ()) = tokio::join!(registry.check(&client, Wait::default()), async {
        let (request, reply) = wire.recv().await.unwrap();
        assert_eq!(request.url().as_str(), format!("{CHANNEL}/manifest.json"));
        assert!(!request.headers().contains_key("authorization"));
        assert!(!request.headers().contains_key("crossref-api-key"));
        assert_eq!(request.headers()["accept"], "application/json");
        reply.send(Ok(response(200, MANIFEST))).unwrap();
    });
    assert_eq!(
        result.unwrap(),
        RegistryStatus::Available {
            installed: None,
            release: "2026-10-14".into(),
            bytes: 56_803_328
        }
    );
    assert_eq!(registry.status().unwrap(), RegistryStatus::NotInstalled);
}

use crate::registry::fixture::{fixture, fixture_for, fixture_manifest};

#[tokio::test(start_paused = true)]
async fn install_then_update_again_only_fetches_the_manifest_for_an_intact_edition() {
    let tmp = tempfile::tempdir().unwrap();
    let registry = Library::in_app_dir(tmp.path()).source_registry();
    let (client, mut wire) = controlled(tmp.path());
    let file = fixture();
    let bytes = fs::read(file.path()).unwrap();
    let manifest = serde_json::to_vec(&fixture_manifest(file.path())).unwrap();
    let (done, ()) = tokio::join!(registry.update(&client, Wait::default()), async {
        let (_, reply) = wire.recv().await.unwrap();
        let start = tokio::time::Instant::now();
        reply.send(Ok(response(200, &manifest))).unwrap();
        let (request, reply) = wire.recv().await.unwrap();
        assert_eq!(
            request.url().as_str(),
            format!("{CHANNEL}/2026-10-14/registry.sqlite")
        );
        assert_eq!(request.headers()["accept"], "application/octet-stream");
        assert!(start.elapsed() >= std::time::Duration::from_secs(1));
        reply.send(Ok(response(200, &bytes))).unwrap();
    });
    let release = "2026-10-14".to_string();
    assert_eq!(
        done.unwrap().value,
        RegistryStatus::Installed {
            release: release.clone()
        }
    );
    assert_eq!(
        registry
            .lookup(RegistryQuery::Issn("2698-6752"), None)
            .unwrap()
            .unwrap()
            .release,
        release
    );
    let (done, ()) = tokio::join!(registry.update(&client, Wait::default()), async {
        let (request, reply) = wire.recv().await.unwrap();
        assert_eq!(request.url().as_str(), format!("{CHANNEL}/manifest.json"));
        reply.send(Ok(response(200, &manifest))).unwrap();
    });
    assert_eq!(done.unwrap().value, RegistryStatus::Current { release });
}

fn edition(date: &str) -> (Vec<u8>, Vec<u8>) {
    let file = fixture_for(date);
    let mut manifest = fixture_manifest(file.path());
    manifest.release = date.into();
    (
        serde_json::to_vec(&manifest).unwrap(),
        fs::read(file.path()).unwrap(),
    )
}

async fn install(
    app: &std::path::Path,
    manifest: &[u8],
    body: &[u8],
) -> Result<Report<RegistryStatus>> {
    let registry = Library::in_app_dir(app).source_registry();
    let (client, mut wire) = controlled(app);
    let mut replies = [manifest, body].into_iter();
    tokio::select! {
        result = registry.update(&client, Wait::default()) => result,
        _ = async {
            while let Some((_, reply)) = wire.recv().await {
                reply.send(Ok(response(200, replies.next().unwrap()))).unwrap();
            }
        } => unreachable!()
    }
}

#[tokio::test(start_paused = true)]
async fn a_late_update_cannot_roll_back_a_concurrent_replacement_or_revive_a_removal() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path();
    let registry = Library::in_app_dir(app).source_registry();
    let (base, original) = edition("2026-10-13");
    let (next, candidate) = edition("2026-10-14");
    let (latest, newer) = edition("2026-10-15");
    install(app, &base, &original).await.unwrap();
    for remove in [false, true] {
        let (client, mut wire) = controlled(app);
        let reader = Library::in_app_dir(app).source_registry();
        let reader = std::thread::spawn(move || {
            for _ in 0..100 {
                if let Some(matches) = reader
                    .lookup(RegistryQuery::Issn("2698-6752"), None)
                    .unwrap()
                {
                    assert!(matches.release == "2026-10-13" || matches.release == "2026-10-15");
                    assert_eq!(matches.total, 2);
                }
            }
        });
        let (result, ()) = tokio::join!(registry.update(&client, Wait::default()), async {
            let (_, reply) = wire.recv().await.unwrap();
            reply
                .send(Ok(response(200, if remove { &latest } else { &next })))
                .unwrap();
            let (_, reply) = wire.recv().await.unwrap();
            assert_eq!(
                registry
                    .lookup(RegistryQuery::Issn("2698-6752"), None)
                    .unwrap()
                    .unwrap()
                    .release,
                "2026-10-13"
            );
            if remove {
                registry.remove().unwrap();
            } else {
                install(app, &latest, &newer).await.unwrap();
            }
            reply
                .send(Ok(response(200, if remove { &newer } else { &candidate })))
                .unwrap();
        });
        reader.join().unwrap();
        assert!(
            result.is_err(),
            "a superseded download must report the conflict"
        );

        if remove {
            assert_eq!(registry.status().unwrap(), RegistryStatus::NotInstalled);
        } else {
            assert_eq!(
                registry
                    .lookup(RegistryQuery::Issn("2698-6752"), None)
                    .unwrap()
                    .unwrap()
                    .release,
                "2026-10-15"
            );
            assert!(install(app, &next, &candidate).await.is_err());
            assert_eq!(
                registry
                    .lookup(RegistryQuery::Issn("2698-6752"), None)
                    .unwrap()
                    .unwrap()
                    .release,
                "2026-10-15"
            );
            registry.remove().unwrap();
            install(app, &base, &original).await.unwrap();
        }
    }
}

use crate::library::{
    search::{Query, State},
    sources::{SourceLookup, SourceRoute, SourceStatus, SourceTarget},
};

#[tokio::test(start_paused = true)]
async fn exact_misses_record_the_checked_release_and_the_actual_online_outcome() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path();
    let lib = Library::in_app_dir(app);
    let (manifest, db) = edition("2026-10-14");
    install(app, &manifest, &db).await.unwrap();
    let (client, mut wire) = controlled(app);
    let session = lib.create_session(None).unwrap().session_id;
    let lookup = SourceLookup {
        target: SourceTarget::Id("S137773608".into()),
        limit: 1,
    };
    for (http, state, status) in [
        (200, State::Completed, SourceStatus::Confirmed),
        (404, State::Completed, SourceStatus::Empty),
        (403, State::Failed, SourceStatus::Failed),
    ] {
        let id = uuid::Uuid::new_v4();
        let (done, ()) = tokio::join!(
            lib.execute_search(
                session,
                id,
                Query::SourceLookup(lookup.clone()),
                &client,
                Wait::default()
            ),
            async {
                let (request, reply) = wire.recv().await.unwrap();
                assert_eq!(
                    request.url().as_str(),
                    "https://api.openalex.org/sources/S137773608"
                );
                let answer = br#"{"id":"https://openalex.org/S137773608","display_name":"Nature","type":"journal","issn_l":"0028-0836","issn":["0028-0836","1476-4687"]}"#;
                reply.send(Ok(response(http, answer))).unwrap();
            }
        );
        assert_eq!(done.unwrap().state, state);
        let reopened = Library::in_app_dir(app);
        let report = reopened.search(id).unwrap().summary.source_lookup.unwrap();
        assert_eq!(report.registry_release.as_deref(), Some("2026-10-14"));
        assert_eq!(report.route, SourceRoute::Online);
        assert_eq!(report.status, status);
        let items = reopened.search_sources(id, Default::default()).unwrap();
        assert_eq!(items.len(), usize::from(http == 200));
        assert!(items.iter().all(|item| item.registry_release.is_none()));
    }
}

#[tokio::test(start_paused = true)]
async fn a_large_transfer_has_time_to_finish_when_one_subscriber_cancels() {
    let tmp = tempfile::tempdir().unwrap();
    let registry = Library::in_app_dir(tmp.path()).source_registry();
    let (manifest, db) = edition("2026-10-14");
    let (client, mut wire) = controlled(tmp.path());
    let wait = Wait::default();
    let cancel = wait.cancel.clone();
    let (cancelled, other, ()) = tokio::join!(
        registry.update(&client, wait),
        registry.update(&client, Wait::default()),
        async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200, &manifest))).unwrap();
            let (_, reply) = wire.recv().await.unwrap();
            cancel.cancel();
            tokio::time::sleep(std::time::Duration::from_secs(61)).await;
            assert_eq!(registry.status().unwrap(), RegistryStatus::NotInstalled);
            let _ = reply.send(Ok(response(200, &db)));
        }
    );
    let error = cancelled.unwrap_err();
    assert!(error.cause.unwrap().contains("cancelled"));
    assert!(matches!(
        other.unwrap().value,
        RegistryStatus::Installed { .. }
    ));
    assert!(wire.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
#[ignore = "requires the rebuilt 2026-10-14 CC0 snapshot in OPENALEX_REGISTRY"]
async fn rebuilt_registry_update_preserves_the_installed_edition_until_verified() {
    use sha2::{Digest, Sha256};
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path();
    let library = Library::in_app_dir(app);
    let registry = library.source_registry();
    let snapshot = std::env::var_os("OPENALEX_REGISTRY").unwrap();
    let bytes = fs::read(&snapshot).unwrap();
    // Only the edition changes in this simulated predecessor of the real release.
    let copy = tempfile::NamedTempFile::new().unwrap();
    fs::copy(&snapshot, copy.path()).unwrap();
    rusqlite::Connection::open(copy.path())
        .unwrap()
        .execute(
            "UPDATE metadata SET value='2026-10-13' WHERE key='snapshot_date'",
            [],
        )
        .unwrap();
    let mut previous: RegistryManifest = serde_json::from_slice(MANIFEST).unwrap();
    let before = fs::read(copy.path()).unwrap();
    previous.release = "2026-10-13".into();
    previous.sha256 = format!("{:x}", Sha256::digest(&before));
    previous.bytes = before.len() as u64;
    install(app, &serde_json::to_vec(&previous).unwrap(), &before)
        .await
        .unwrap();
    let check = |release: &str| {
        let matches = registry
            .lookup(RegistryQuery::Issn("2698-6752"), None)
            .unwrap()
            .unwrap();
        assert_eq!(matches.release, release);
        assert_eq!(matches.sources[0].id, "S7407053284");
        assert_eq!(matches.sources[1].id, "S7407061930");
    };
    let (client, mut wire) = controlled(app);
    let session = library.create_session(None).unwrap().session_id;
    let id = uuid::Uuid::new_v4();
    let nature = SourceTarget::Id("S137773608".into());
    let query = Query::SourceLookup(SourceLookup {
        target: nature.clone(),
        limit: 1,
    });
    let result = library
        .execute_search(session, id, query, &client, Wait::default())
        .await
        .unwrap();
    assert_eq!(result.source_lookup.unwrap().route, SourceRoute::Registry);
    check("2026-10-13");
    for (field, value, kind) in [
        ("dataset_id", "other", ErrorKind::InvalidRegistry),
        ("license", "other", ErrorKind::InvalidRegistry),
        ("release", "2026-02-30", ErrorKind::InvalidRegistry),
        ("format", "v3", ErrorKind::UnsupportedRegistryFormat),
        (
            "sha256",
            "0000000000000000000000000000000000000000000000000000000000000000",
            ErrorKind::InvalidRegistry,
        ),
    ] {
        let mut manifest: serde_json::Value = serde_json::from_slice(MANIFEST).unwrap();
        manifest[field] = value.into();
        let error = install(app, &serde_json::to_vec(&manifest).unwrap(), &bytes)
            .await
            .unwrap_err();
        assert_eq!(error.kind, kind);
        check("2026-10-13");
    }
    let short = install(app, MANIFEST, &bytes[..bytes.len() - 1])
        .await
        .unwrap_err();
    assert_eq!(short.kind, ErrorKind::InvalidRegistry);
    let bad_sqlite = b"incomplete sqlite";
    let mut manifest: RegistryManifest = serde_json::from_slice(MANIFEST).unwrap();
    manifest.bytes = bad_sqlite.len() as u64;
    manifest.sha256 = format!("{:x}", Sha256::digest(bad_sqlite));
    assert_eq!(
        install(app, &serde_json::to_vec(&manifest).unwrap(), bad_sqlite)
            .await
            .unwrap_err()
            .kind,
        ErrorKind::InvalidRegistry
    );
    for cancel in [true, false] {
        let wait = Wait::default();
        let token = wait.cancel.clone();
        let (done, ()) = tokio::join!(registry.update(&client, wait), async {
            let (_, reply) = wire.recv().await.unwrap();
            reply.send(Ok(response(200, MANIFEST))).unwrap();
            let (_, reply) = wire.recv().await.unwrap();
            check("2026-10-13");
            if cancel {
                token.cancel();
                let _ = reply.send(Ok(response(200, &bytes)));
            } else {
                reply.send(Err(Failure::Network)).unwrap();
                for _ in 0..2 {
                    let (request, reply) = wire.recv().await.unwrap();
                    assert!(
                        request
                            .url()
                            .path()
                            .ends_with("/2026-10-14/registry.sqlite")
                    );
                    reply.send(Err(Failure::Network)).unwrap();
                }
            }
        });
        let error = done.unwrap_err();
        assert_eq!(error.kind, ErrorKind::RegistryAccess);
        assert!(
            error
                .cause
                .unwrap()
                .contains(if cancel { "cancelled" } else { "network" })
        );
        check("2026-10-13");
    }
    let reader = Library::in_app_dir(app).source_registry();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let finished = stop.clone();
    let reading = std::thread::spawn(move || {
        let mut reads = 0;
        while !finished.load(std::sync::atomic::Ordering::Acquire) {
            let r = reader
                .lookup(RegistryQuery::Name("Nature"), None)
                .unwrap()
                .unwrap();
            assert!(r.release == "2026-10-13" || r.release == "2026-10-14");
            assert!(r.sources.iter().any(|entry| entry.id == "S137773608"));
            reads += 1;
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        reads
    });
    let updated = install(app, MANIFEST, &bytes).await;
    stop.store(true, std::sync::atomic::Ordering::Release);
    assert!(reading.join().unwrap() > 0);
    assert_eq!(
        serde_json::to_value(updated.unwrap().value).unwrap(),
        serde_json::json!({
            "state":"updated","previous":"2026-10-13","release":"2026-10-14"
        })
    );
    check("2026-10-14");
    assert_eq!(registry.remove().unwrap(), RegistryStatus::Removed);
    let reopened = Library::in_app_dir(app);
    assert_eq!(
        reopened.known_sources(&nature).unwrap()[0]
            .registry_release
            .as_deref(),
        Some("2026-10-13")
    );
    assert_eq!(
        reopened.search_sources(id, Default::default()).unwrap()[0]
            .registry_release
            .as_deref(),
        Some("2026-10-13")
    );
    assert_eq!(
        reopened
            .search_history(session, Default::default())
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test(start_paused = true)]
async fn concurrent_callers_share_one_download_and_observe_the_same_verified_edition() {
    let tmp = tempfile::tempdir().unwrap();
    let registry = Library::in_app_dir(tmp.path()).source_registry();
    let (manifest, db) = edition("2026-10-14");
    let (client, mut wire) = controlled(tmp.path());
    let (first, second, ()) = tokio::join!(
        registry.update(&client, Wait::default()),
        registry.update(&client, Wait::default()),
        async {
            for body in [&manifest, &db] {
                let (_, reply) = wire.recv().await.unwrap();
                reply.send(Ok(response(200, body))).unwrap();
            }
        }
    );
    let results = [first.unwrap().value, second.unwrap().value];
    let release = "2026-10-14".to_owned();
    assert!(results.contains(&RegistryStatus::Current {
        release: release.clone()
    }));
    assert!(results.contains(&RegistryStatus::Installed { release }));
    assert!(wire.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn cancelling_an_accepted_local_search_does_not_record_new_evidence() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library::in_app_dir(tmp.path());
    let (manifest, db) = edition("2026-10-14");
    install(tmp.path(), &manifest, &db).await.unwrap();
    let (client, mut wire) = controlled(tmp.path());
    let session = lib.create_session(None).unwrap().session_id;
    let id = uuid::Uuid::new_v4();
    let target = SourceTarget::Issn("2698-6752".into());
    let lookup = SourceLookup {
        target: target.clone(),
        limit: 1,
    };
    let wait = Wait::default();
    wait.cancel.cancel();
    let done = lib
        .execute_search(session, id, Query::SourceLookup(lookup), &client, wait)
        .await
        .unwrap();
    assert_eq!(done.state, State::Cancelled);
    assert!(
        lib.search_sources(id, Default::default())
            .unwrap()
            .is_empty()
    );
    assert!(lib.known_sources(&target).unwrap().is_empty());
    assert!(wire.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn corrupt_preferences_cannot_replace_the_installed_edition() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path();
    let registry = Library::in_app_dir(app).source_registry();
    let (before, bytes) = edition("2026-10-13");
    install(app, &before, &bytes).await.unwrap();
    fs::write(app.join("config.toml"), "[broken").unwrap();
    let (manifest, new) = edition("2026-10-14");
    let failure = install(app, &manifest, &new).await.unwrap_err();
    assert_eq!(failure.kind, ErrorKind::Config);
    assert_eq!(
        registry.status().unwrap(),
        RegistryStatus::Installed {
            release: "2026-10-13".into()
        }
    );
}

#[tokio::test(start_paused = true)]
async fn a_preference_write_failure_preserves_the_receipt_and_a_current_update_rechecks() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path();
    let config = app.join("config.toml");
    fs::write(
        &config,
        "[[sources.journals]]\nsource_id='S7407061930'\nname='ZFG'\nissn=[]\n",
    )
    .unwrap();
    fs::create_dir(app.join("config.toml.lock")).unwrap();
    let (manifest, bytes) = edition("2026-10-14");
    let installed = install(app, &manifest, &bytes).await.unwrap();
    assert!(matches!(installed.value, RegistryStatus::Installed { .. }));
    assert_eq!(installed.warnings[0].kind, ErrorKind::Config);
    fs::remove_dir(app.join("config.toml.lock")).unwrap();
    let current = install(app, &manifest, &[]).await.unwrap();
    assert!(matches!(current.value, RegistryStatus::Current { .. }));
    assert!(current.warnings.is_empty());
    assert_eq!(crate::Sources::read(&config).unwrap().issn, ["2198-4298"]);
}
