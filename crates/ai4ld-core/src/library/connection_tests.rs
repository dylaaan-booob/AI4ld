use super::{Library, TransactionBehavior};
use rusqlite::ErrorCode;

// Keep a real read transaction open while acquiring the reserved write
// lock. On macOS this used to fail with SQLITE_IOERR_LOCK (3850).
#[test]
fn library_reader_allows_a_concurrent_writer_to_start_but_cannot_write() {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::in_app_dir(dir.path());
    assert!(library.reader().unwrap().is_none());
    assert!(!library.path.exists());

    // Use a scratch page in a disposable database, independent of the Paper schema.
    library
        .writer()
        .unwrap()
        .execute_batch("CREATE TABLE sample (n INTEGER)")
        .unwrap();
    let mut reader = library.reader().unwrap().unwrap();
    let read = reader.transaction().unwrap();
    let count = |db: &rusqlite::Connection| {
        db.query_row("SELECT COUNT(*) FROM sample", [], |row| {
            row.get::<_, u32>(0)
        })
        .unwrap()
    };
    assert_eq!(count(&read), 0);
    let mut writer = library.writer().unwrap();
    let write = writer
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap_or_else(|error| {
            panic!(
                "BEGIN IMMEDIATE failed, SQLite extended code {:?}",
                error.sqlite_error().map(|e| e.extended_code)
            )
        });
    write.execute("INSERT INTO sample VALUES (1)", []).unwrap();
    assert_eq!(count(&read), 0);
    read.commit().unwrap();
    write.commit().unwrap();

    assert_eq!(count(&reader), 1);
    let error = reader
        .execute("INSERT INTO sample VALUES (2)", [])
        .unwrap_err();
    assert_eq!(error.sqlite_error_code(), Some(ErrorCode::ReadOnly));
    assert_eq!(count(&reader), 1);
}
