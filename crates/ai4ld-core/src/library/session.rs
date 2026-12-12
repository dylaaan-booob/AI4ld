use super::Library;
use crate::{Error, ErrorKind, Result};
use rusqlite::{OpenFlags, OptionalExtension, Row, params};
use uuid::Uuid;

#[derive(Debug, serde::Serialize)]
pub struct SearchSession {
    pub session_id: Uuid,
    pub context: Option<String>,
}

impl SearchSession {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            session_id: row.get(0)?,
            context: row.get(1)?,
        })
    }
}

impl Library {
    pub fn create_session(&self, context: Option<String>) -> Result<SearchSession> {
        let mut db = self.writer()?;
        let tx = self.initialize(&mut db)?;
        let session_id = Uuid::new_v4();
        tx.execute(
            "INSERT INTO search_sessions (session_id, context) VALUES (?1, ?2)",
            params![session_id, context],
        )
        .map_err(|e| self.problem(e))?;
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(SearchSession {
            session_id,
            context,
        })
    }

    pub fn list_sessions(&self) -> Result<Vec<SearchSession>> {
        let Some(db) = self.reader()? else {
            return Ok(vec![]);
        };
        db.prepare("SELECT session_id, context FROM search_sessions ORDER BY rowid DESC")
            .and_then(|mut stmt| stmt.query_map([], SearchSession::from_row)?.collect())
            .map_err(|e| self.problem(e))
    }

    pub fn session(&self, id: Uuid) -> Result<SearchSession> {
        let db = self.reader()?.ok_or_else(|| self.missing_session(id))?;
        db.query_row(
            "SELECT session_id, context FROM search_sessions WHERE session_id=?1",
            [id],
            SearchSession::from_row,
        )
        .optional()
        .map_err(|e| self.problem(e))?
        .ok_or_else(|| self.missing_session(id))
    }

    pub fn delete_session(&self, id: Uuid) -> Result<()> {
        let db = self
            .open_existing(OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_session(id))?;
        db.pragma_update(None, "foreign_keys", true)
            .map_err(|e| self.problem(e))?;
        let removed = db
            .execute("DELETE FROM search_sessions WHERE session_id=?1", [id])
            .map_err(|e| self.problem(e))?;
        if removed == 0 {
            return Err(self.missing_session(id));
        }
        Ok(())
    }

    pub(super) fn missing_session(&self, id: Uuid) -> Error {
        Error::new(
            ErrorKind::SearchSessionNotFound,
            "未找到文献调查",
            &self.path,
        )
        .because(id)
    }
}
