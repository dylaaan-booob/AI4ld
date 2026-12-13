use ai4ld_core::registry::{Registry, RegistryQuery};
use std::path::PathBuf;

#[test]
#[ignore = "requires the separately rebuilt CC0 registry for 2026-10-14"]
fn rebuilt_registry_preserves_real_source_relationships() {
    let path = PathBuf::from(std::env::var_os("OPENALEX_REGISTRY").unwrap());
    let manifest = serde_json::from_str(include_str!(
        "../../../tools/registry/2026-10-14/manifest.json"
    ))
    .unwrap();
    let registry = Registry::verify(&path, &manifest).unwrap();
    check_shared_issn(&registry);
    let missed = registry
        .lookup(RegistryQuery::Id("S100000117"), None)
        .unwrap();
    assert_eq!(missed.sources[0].kind, "journal");
    assert!(missed.sources[0].issns.is_empty());
    let alias = registry
        .lookup(RegistryQuery::Name("干旱区研究"), None)
        .unwrap();
    assert!(alias.sources.iter().any(|s| s.id == "S229566"));
    let conference = registry
        .lookup(RegistryQuery::Id("S104011845"), None)
        .unwrap();
    assert_eq!(conference.sources[0].kind, "conference");
    assert!(
        registry
            .lookup(RegistryQuery::Name("Journal of Medicine"), Some(1))
            .unwrap()
            .total
            > 1
    );
    let result = registry
        .lookup(RegistryQuery::Id("https://openalex.org/S137773608"), None)
        .unwrap();
    assert_eq!(result.release, "2026-10-14");
    assert_eq!(result.total, 1);
    let source = &result.sources[0];
    assert_eq!(source.id, "S137773608");
    assert_eq!(source.name, "Nature");
    assert_eq!(source.kind, "journal");
    assert_eq!(source.issn_l.as_deref(), Some("0028-0836"));
    assert_eq!(source.issns, ["0028-0836", "1476-4687"]);
    assert_eq!(source.publisher.as_deref(), Some("Nature Portfolio"));
}

#[path = "../src/registry/fixture.rs"]
mod fixture;
use ai4ld_core::registry::RegistryManifest;
use fixture::{fixture, fixture_manifest};

fn check_shared_issn(registry: &Registry) {
    let query = RegistryQuery::Issn(" 26986752 ");
    let limited = registry.lookup(query, Some(1)).unwrap();
    assert_eq!(limited.total, 2);
    assert_eq!(limited.sources.len(), 1);
    let all = registry
        .lookup(RegistryQuery::Issn("2698-6752"), None)
        .unwrap();
    assert_eq!(all.sources[0].id, "S7407053284");
    assert_eq!(all.sources[1].id, "S7407061930");
    assert_eq!(all.sources[1].issn_l.as_deref(), Some("2198-4298"));
    assert_eq!(
        registry
            .lookup(RegistryQuery::Issn("2698-6751"), None)
            .unwrap_err()
            .kind,
        ai4ld_core::ErrorKind::InvalidQuery
    );
}

#[test]
fn display_limit_cannot_hide_competing_source_ids() {
    let file = fixture();
    check_shared_issn(&Registry::open(file.path()).unwrap());
}

#[test]
fn exact_names_and_aliases_find_unnumbered_sources_without_merging_them() {
    let file = fixture();
    let registry = Registry::open(file.path()).unwrap();
    let names = |s: &str| registry.lookup(RegistryQuery::Name(s), None).unwrap();
    let same_title = names(" Ｅxample   Straße ");
    assert_eq!(same_title.total, 2);
    assert_eq!(same_title.sources[0].kind, "conference");
    assert_eq!(same_title.sources[1].kind, "journal");
    assert!(same_title.sources[1].issns.is_empty());
    let former = names("FORMER Name");
    assert_eq!(former.sources[0].aliases, ["Former Name"]);
    assert_eq!(former.sources[0].abbreviation.as_deref(), Some("E. S."));
    assert_eq!(names("E. S.").sources[0].id, "S10");
    assert_eq!(names("Example").total, 0);
    assert_eq!(names("E S").total, 0);
}

#[test]
fn unsupported_format_and_damaged_registry_never_masquerade_as_a_miss() {
    use ai4ld_core::ErrorKind::{InvalidRegistry, UnsupportedRegistryFormat};
    for (change, expected) in [
        ("PRAGMA user_version=3", UnsupportedRegistryFormat),
        (
            "UPDATE metadata SET value='v3' WHERE key='format'",
            UnsupportedRegistryFormat,
        ),
        (
            "UPDATE metadata SET value='2026-02-30' WHERE key='snapshot_date'",
            InvalidRegistry,
        ),
        (
            "UPDATE metadata SET value='works' WHERE key='upstream_entity'",
            InvalidRegistry,
        ),
        (
            "UPDATE metadata SET value='unknown' WHERE key='license'",
            InvalidRegistry,
        ),
        ("DROP TABLE aliases", InvalidRegistry),
    ] {
        let file = fixture();
        rusqlite::Connection::open(file.path())
            .unwrap()
            .execute_batch(change)
            .unwrap();
        assert_eq!(Registry::open(file.path()).unwrap_err().kind, expected);
    }
    let file = fixture();
    std::fs::write(file.path(), b"truncated").unwrap();
    assert_eq!(
        Registry::open(file.path()).unwrap_err().kind,
        InvalidRegistry
    );
}

#[test]
fn broken_source_relationships_do_not_establish_identity() {
    for change in [
        "UPDATE identifiers SET issn='2698-6751' WHERE issn='2698-6752'",
        "UPDATE sources SET issn_l='0028-0835' WHERE id=7407053284",
        "UPDATE sources SET type='' WHERE id=7407053284",
        "UPDATE sources SET title='' WHERE id=7407053284",
        "PRAGMA foreign_keys=OFF; UPDATE sources SET publisher_id=12 WHERE id=7407053284",
        "INSERT INTO aliases VALUES(7407053284,'alias',' ')",
        "INSERT INTO name_keys VALUES('unrelated',7407053284)",
    ] {
        let file = fixture();
        rusqlite::Connection::open(file.path())
            .unwrap()
            .execute_batch(change)
            .unwrap();
        let registry = Registry::open(file.path()).unwrap();
        let name = if change.contains("unrelated") {
            "unrelated"
        } else {
            "ZGD"
        };
        assert_eq!(
            registry
                .lookup(RegistryQuery::Name(name), None)
                .unwrap_err()
                .kind,
            ai4ld_core::ErrorKind::InvalidRegistry,
            "{change}"
        );
    }
}

#[test]
fn release_requires_matching_identity_digest_relationships_and_database_integrity() {
    use ai4ld_core::ErrorKind::{InvalidRegistry, UnsupportedRegistryFormat};
    let file = fixture();
    let path = file.path();
    let manifest = fixture_manifest(path);
    let verified = Registry::verify(path, &manifest).unwrap();
    assert_eq!(verified.release(), "2026-10-14");
    drop(verified);

    for (field, value, kind) in [
        ("release", "2026-10-15", InvalidRegistry),
        ("dataset_id", "works", InvalidRegistry),
        ("license", "unknown", InvalidRegistry),
        (
            "format",
            "allfold-openalex-sources-v3",
            UnsupportedRegistryFormat,
        ),
        (
            "sha256",
            "0000000000000000000000000000000000000000000000000000000000000000",
            InvalidRegistry,
        ),
    ] {
        let mut changed = serde_json::to_value(&manifest).unwrap();
        changed[field] = value.into();
        let changed = serde_json::from_value(changed).unwrap();
        assert_eq!(
            Registry::verify(path, &changed).unwrap_err().kind,
            kind,
            "{field}"
        );
    }
    let mut changed = manifest.clone();
    changed.bytes += 1;
    assert_eq!(
        Registry::verify(path, &changed).unwrap_err().kind,
        InvalidRegistry
    );
    changed = manifest;
    changed.rows.name_keys += 1;
    assert_eq!(
        Registry::verify(path, &changed).unwrap_err().kind,
        InvalidRegistry
    );

    rusqlite::Connection::open(path).unwrap().execute_batch(
        "PRAGMA foreign_keys=OFF; UPDATE identifiers SET source_id=1234 WHERE issn='2198-4298';"
    ).unwrap();
    assert_eq!(
        Registry::verify(path, &fixture_manifest(path))
            .unwrap_err()
            .kind,
        InvalidRegistry
    );
}

#[test]
fn manifest_and_sqlite_checks_alone_cannot_confirm_broken_search_or_linking_issns() {
    for change in [
        "UPDATE identifiers SET issn='2698-6751' WHERE issn='2698-6752'",
        "UPDATE sources SET issn_l='0028-0835' WHERE id=7407053284",
        "UPDATE identifiers SET issn='2698-6751' WHERE issn='2698-6752';
         UPDATE sources SET issn_l='2698-6751' WHERE id=7407053284",
    ] {
        let file = fixture();
        let path = file.path();
        rusqlite::Connection::open(path)
            .unwrap()
            .execute_batch(change)
            .unwrap();
        let error = Registry::verify(path, &fixture_manifest(path)).unwrap_err();
        assert_eq!(
            error.kind,
            ai4ld_core::ErrorKind::InvalidRegistry,
            "{change}"
        );
        assert_eq!(error.cause.as_deref(), Some("名录含无效 ISSN"), "{change}");
    }
}

#[test]
fn a_linking_issn_can_be_verified_without_becoming_a_search_number() {
    let file = fixture();
    let path = file.path();
    rusqlite::Connection::open(path)
        .unwrap()
        .execute("UPDATE sources SET issn_l='0028-0836' WHERE id=11", [])
        .unwrap();
    let registry = Registry::verify(path, &fixture_manifest(path)).unwrap();
    let by_id = registry.lookup(RegistryQuery::Id("S11"), None).unwrap();
    assert_eq!(by_id.sources[0].issn_l.as_deref(), Some("0028-0836"));
    assert!(by_id.sources[0].issns.is_empty());
    assert_eq!(
        registry
            .lookup(RegistryQuery::Issn("0028-0836"), None)
            .unwrap()
            .total,
        0
    );
}

#[test]
fn projected_registry_keeps_linking_and_search_numbers_distinct() {
    let work = tempfile::tempdir().unwrap();
    let inputs = work.path().join("sample");
    let output = std::process::Command::new("python3")
        .args([
            "-I",
            "-B",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tools/registry/sample.py"
            ),
        ])
        .arg(&inputs)
        .current_dir(work.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let manifest = serde_json::from_slice(&output.stdout).unwrap();
    let registry = Registry::verify(&inputs.join("candidate.sqlite"), &manifest).unwrap();
    assert_eq!(registry.release(), "2026-01-01");
    let one = |query| {
        let hits = registry.lookup(query, None).unwrap();
        assert_eq!(hits.total, 1);
        assert_eq!(hits.sources.len(), 1);
        hits.sources.into_iter().next().unwrap()
    };
    let linking = one(RegistryQuery::Id("S100000117"));
    assert_eq!(linking.id, "S100000117");
    assert_eq!(linking.issn_l.as_deref(), Some("0036-8075"));
    assert!(linking.issns.is_empty());
    let by_number = registry
        .lookup(RegistryQuery::Issn("0036-8075"), None)
        .unwrap();
    assert_eq!(by_number.total, 0);
    assert!(by_number.sources.is_empty());

    let nature = one(RegistryQuery::Id("S137773608"));
    assert_eq!(nature.id, "S137773608");
    assert_eq!(nature.issn_l.as_deref(), Some("0028-0836"));
    assert_eq!(nature.issns, ["0028-0836", "1476-4687"]);
    assert_eq!(nature.publisher.as_deref(), Some("Nature Portfolio"));
    assert_eq!(nature.abbreviation.as_deref(), Some("Nat."));
    assert_eq!(nature.aliases, ["Example"]);
    for number in ["0028-0836", "1476-4687"] {
        assert_eq!(one(RegistryQuery::Issn(number)), nature);
    }
    for name in ["Nature", " ＥＸample ", "NAT."] {
        assert_eq!(one(RegistryQuery::Name(name)), nature);
    }

    check_shared_issn(&registry);
    for (id, linking, numbers) in [
        ("S7407053284", "2698-6752", &["2698-6752"][..]),
        ("S7407061930", "2198-4298", &["2198-4298", "2698-6752"]),
    ] {
        let source = one(RegistryQuery::Id(id));
        assert_eq!(source.id, id);
        assert_eq!(source.issn_l.as_deref(), Some(linking));
        assert_eq!(source.issns, numbers);
    }

    let conference = one(RegistryQuery::Id("S10"));
    assert_eq!(conference.kind, "conference");
    assert_eq!(conference.aliases, ["Ｆormer   Straße"]);
    assert_eq!(conference.publisher, None);
    assert_eq!(one(RegistryQuery::Name("former STRASSE")), conference);
    for id in ["S10", "S11", "S12"] {
        let source = one(RegistryQuery::Id(id));
        assert_eq!(source.id, id);
        assert_eq!(source.issn_l, None);
        assert!(source.issns.is_empty());
    }
}
