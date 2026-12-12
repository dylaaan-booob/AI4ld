use super::{Association, RunResult, RunSummary, Status};
use crate::{Error, ErrorKind, Result, storage};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

fn problem(path: &Path, cause: impl ToString) -> Error {
    Error::new(ErrorKind::RunStore, "无法访问运行记录", path).because(cause)
}

pub(super) fn root() -> Result<PathBuf> {
    Ok(storage::app_dir()
        .map_err(|e| problem(Path::new("runs"), e))?
        .join("runs"))
}

pub(super) fn claim(record: &RunResult) -> Result<Option<Status>> {
    let dir = root()?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|e| problem(&dir, e))?;
    let path = dir.join("runs.sqlite");
    let db = Connection::open(&path).map_err(|e| problem(&path, e))?;
    db.execute(
        "CREATE TABLE IF NOT EXISTS runs (run_id TEXT PRIMARY KEY, record TEXT NOT NULL, supplements TEXT NOT NULL DEFAULT '[]')",
        [],
    )
    .map_err(|e| problem(&path, e))?;
    let data = serde_json::to_string(record).map_err(|e| problem(&path, e))?;
    let inserted = db
        .execute(
            "INSERT INTO runs (run_id, record) VALUES (?1, ?2) ON CONFLICT(run_id) DO NOTHING",
            params![record.status.run_id, data],
        )
        .map_err(|e| problem(&path, e))?;
    if inserted == 1 {
        return Ok(None);
    }
    // Reuse the writer. Concurrent read-only opens in the same service can
    // interfere with SQLite file locking on macOS (SQLITE_IOERR_LOCK).
    let data = load(&db, &record.status.run_id).map_err(|e| problem(&path, e))?;
    serde_json::from_str(&data)
        .map(Some)
        .map_err(|e| problem(&path, e))
}

pub(super) fn save(record: &RunResult) -> Result<()> {
    let path = root()?.join("runs.sqlite");
    let data = serde_json::to_string(record).map_err(|e| problem(&path, e))?;
    let changed = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .and_then(|db| {
            db.execute(
                // Preserve a snapshot added by another client during execution.
                "UPDATE runs SET record = json_insert(?2, '$.snapshot', json_extract(record, '$.snapshot')) WHERE run_id = ?1",
                params![record.status.run_id, data],
            )
        })
        .map_err(|e| problem(&path, e))?;
    if changed != 1 {
        return Err(problem(&path, "运行记录缺失"));
    }
    Ok(())
}

fn load(db: &Connection, id: &str) -> rusqlite::Result<String> {
    db.query_row("SELECT record FROM runs WHERE run_id = ?1", [id], |row| {
        row.get(0)
    })
}

pub(super) fn read(id: &str) -> Result<RunResult> {
    let path = root()?.join("runs.sqlite");
    let missing = || Error::new(ErrorKind::RunNotFound, "未找到运行记录", &path);
    if !path.try_exists().map_err(|e| problem(&path, e))? {
        return Err(missing());
    }
    let id = super::RunId::parse_str(id)
        .map_err(|_| missing())?
        .to_string();
    let data: String = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|db| load(&db, &id).optional())
        .map_err(|e| problem(&path, e))?
        .ok_or_else(missing)?;
    serde_json::from_str(&data).map_err(|e| problem(&path, e))
}

pub(super) fn list() -> Result<Vec<RunSummary>> {
    let path = root()?.join("runs.sqlite");
    if !path.try_exists().map_err(|e| problem(&path, e))? {
        return Ok(vec![]);
    }
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| problem(&path, e))?;
    let records = db
        .prepare("SELECT record FROM runs ORDER BY rowid DESC")
        .and_then(|mut stmt| {
            stmt.query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(|e| problem(&path, e))?;
    records
        .into_iter()
        .map(|data| {
            let record: RunResult = serde_json::from_str(&data).map_err(|e| problem(&path, e))?;
            Ok(RunSummary {
                status: record.status,
                directory: record.directory,
                program: record.program,
                workspace: record.workspace,
            })
        })
        .collect()
}

pub(super) fn create_logs(record: &RunResult) -> Result<(fs::File, fs::File)> {
    let dir = record.stdout.parent().unwrap();
    fs::create_dir(dir).map_err(|e| problem(dir, e))?;
    let create = |path: &Path| fs::File::create_new(path).map_err(|e| problem(path, e));
    Ok((create(&record.stdout)?, create(&record.stderr)?))
}

// A later runtime save must not overwrite a concurrent supplement.
pub(super) fn append(id: &str, file: &Association) -> Result<()> {
    let path = root()?.join("runs.sqlite");
    let data = serde_json::to_string(file).map_err(|e| problem(&path, e))?;
    let changed = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .and_then(|db| db.execute(
            "UPDATE runs SET supplements = json_insert(supplements, '$[#]', json(?2)) WHERE run_id = ?1",
            params![id, data],
        ))
        .map_err(|e| problem(&path, e))?;
    if changed != 1 {
        return Err(problem(&path, "运行记录缺失"));
    }
    Ok(())
}

pub(super) fn supplements(id: &str) -> Result<Vec<Association>> {
    let path = root()?.join("runs.sqlite");
    let data: String = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|db| {
            db.query_row(
                "SELECT supplements FROM runs WHERE run_id = ?1",
                [id],
                |row| row.get(0),
            )
        })
        .map_err(|e| problem(&path, e))?;
    serde_json::from_str(&data).map_err(|e| problem(&path, e))
}

pub(super) fn save_snapshot(id: &str, snapshot: &super::Snapshot) -> Result<()> {
    let path = root()?.join("runs.sqlite");
    let data = serde_json::to_string(snapshot).map_err(|e| problem(&path, e))?;
    let changed = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .and_then(|db| {
            db.execute(
                "UPDATE runs SET record = json_set(record, '$.snapshot', json(?2)) WHERE run_id = ?1",
                params![id, data],
            )
        })
        .map_err(|e| problem(&path, e))?;
    if changed != 1 {
        return Err(problem(&path, "运行记录缺失"));
    }
    Ok(())
}
