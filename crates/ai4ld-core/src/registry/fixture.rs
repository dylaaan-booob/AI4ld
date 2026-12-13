pub fn fixture() -> tempfile::NamedTempFile {
    fixture_for("2026-10-14")
}

pub fn fixture_for(date: &str) -> tempfile::NamedTempFile {
    let file = tempfile::NamedTempFile::new().unwrap();
    let db = rusqlite::Connection::open(file.path()).unwrap();
    db.execute_batch(include_str!("../../../../tools/registry/v2.sql"))
        .unwrap();
    db.execute_batch(
        "PRAGMA application_id=1095125586;
         PRAGMA user_version=2;
         INSERT INTO metadata VALUES
            ('upstream','OpenAlex'),('upstream_entity','sources'),
            ('snapshot_date','2026-10-14'), ('license','CC0-1.0'),
            ('format','allfold-openalex-sources-v2'), ('layout','compact'),
            ('normalization','NFKC+casefold+whitespace');
         INSERT INTO sources VALUES
            (7407053284,'journal','ZGD','2698-6752',NULL),
            (7407061930,'journal','Zeitschrift für Geographiedidaktik','2198-4298',NULL);
         INSERT INTO identifiers VALUES
            ('2698-6752',7407053284), ('2698-6752',7407061930), ('2198-4298',7407061930);
         INSERT INTO name_keys VALUES
            ('zgd',7407053284), ('zeitschrift für geographiedidaktik',7407061930);
         INSERT INTO sources VALUES
            (10,'conference','Example Straße',NULL,NULL),(11,'journal','Example Straße',NULL,NULL);
         INSERT INTO aliases VALUES (10,'alias','Former Name'),(10,'abbreviation','E. S.');
         INSERT INTO name_keys VALUES
            ('example strasse',10),('example strasse',11),('former name',10),('e. s.',10);",
    )
    .unwrap();
    db.execute(
        "UPDATE metadata SET value=?1 WHERE key='snapshot_date'",
        [date],
    )
    .unwrap();
    file
}

pub fn fixture_manifest(path: &std::path::Path) -> super::RegistryManifest {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).unwrap();
    serde_json::from_value(serde_json::json!({
        "dataset_id": "openalex-source-registry",
        "release":"2026-10-14", "license":"CC0-1.0",
        "format":"allfold-openalex-sources-v2",
        "rows":{"sources":4,"identifiers":3,"publishers":0,"aliases":2,"name_keys":6},
        "bytes": bytes.len(), "sha256":format!("{:x}", Sha256::digest(bytes))
    }))
    .unwrap()
}
