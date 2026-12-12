use super::{Library, TransactionBehavior};
use rusqlite::ErrorCode;

fn sqlite<T>(operation: &str, result: rusqlite::Result<T>) -> T {
    result.unwrap_or_else(|error| {
        let code = error.sqlite_error().map(|e| e.extended_code);
        panic!("{operation} failed, SQLite extended code {code:?}")
    })
}

// Keep a real read transaction open while acquiring the reserved write
// lock. On macOS this used to fail with SQLITE_IOERR_LOCK (3850).
#[test]
fn library_reader_allows_a_concurrent_writer_to_start_but_cannot_write() {
    let dir = tempfile::tempdir().expect("create disposable Library");
    let library = Library::in_app_dir(dir.path());
    let reader = || {
        library
            .reader()
            .unwrap_or_else(|e| panic!("open reader: {:?}", e.kind))
    };
    let writer = || {
        library
            .writer()
            .unwrap_or_else(|e| panic!("open writer: {:?}", e.kind))
    };
    assert!(reader().is_none());
    assert!(!library.path.exists());

    // The scratch table keeps the lock test independent of the Paper schema.
    sqlite(
        "create sample",
        writer().execute_batch("CREATE TABLE sample (n INTEGER)"),
    );
    let mut reader = reader().expect("existing Library");
    let read = sqlite("open read transaction", reader.transaction());
    let count = |db: &rusqlite::Connection| {
        sqlite(
            "count sample",
            db.query_row("SELECT COUNT(*) FROM sample", [], |row| {
                row.get::<_, u32>(0)
            }),
        )
    };
    assert_eq!(count(&read), 0);
    let mut writer = writer();
    let write = sqlite(
        "BEGIN IMMEDIATE",
        writer.transaction_with_behavior(TransactionBehavior::Immediate),
    );
    sqlite(
        "insert sample",
        write.execute("INSERT INTO sample VALUES (1)", []),
    );
    assert_eq!(count(&read), 0);
    sqlite("release reader", read.commit());
    sqlite("commit writer", write.commit());

    assert_eq!(count(&reader), 1);
    let error = reader
        .execute("INSERT INTO sample VALUES (2)", [])
        .expect_err("reader must reject writes");
    assert_eq!(error.sqlite_error_code(), Some(ErrorCode::ReadOnly));
    assert_eq!(count(&reader), 1);
}
