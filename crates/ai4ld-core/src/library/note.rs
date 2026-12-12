use super::Library;
use crate::{Error, ErrorKind, Result};
use rusqlite::{Connection, OptionalExtension};
use uuid::Uuid;

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PaperNote {
    pub paper_id: Uuid,
    pub markdown: String,
}

impl Library {
    pub fn read_note(&self, id: Uuid) -> Result<PaperNote> {
        let db = self.reader()?.ok_or_else(|| self.missing_paper(id))?;
        self.note_on(&db, id)
    }

    pub(super) fn missing_paper(&self, id: Uuid) -> Error {
        Error::new(ErrorKind::PaperNotFound, "未找到文献", &self.path).because(id)
    }

    fn note_on(&self, db: &Connection, id: Uuid) -> Result<PaperNote> {
        let markdown = db
            .query_row("SELECT note FROM papers WHERE paper_id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|e| self.problem(e))?
            .ok_or_else(|| self.missing_paper(id))?;
        Ok(PaperNote {
            paper_id: id,
            markdown,
        })
    }
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum NoteSave {
    Saved,
    Unchanged,
    NeedsReview {
        current: PaperNote,
        proposed: String,
    },
}

impl Library {
    pub fn save_note(&self, id: Uuid, base: &PaperNote, proposed: &str) -> Result<NoteSave> {
        use rusqlite::{OpenFlags, TransactionBehavior, params};

        let mut db = self
            .open_existing(OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_paper(id))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let current = self.note_on(&tx, id)?;
        if base.paper_id != id {
            return Err(Error::new(
                ErrorKind::InvalidNoteBase,
                "编辑基准属于另一篇文献",
                &self.path,
            )
            .because(format!("目标 {id}，基准 {}", base.paper_id)));
        }
        if current.markdown != base.markdown {
            return Ok(NoteSave::NeedsReview {
                current,
                proposed: proposed.to_owned(),
            });
        }
        if current.markdown == proposed {
            return Ok(NoteSave::Unchanged);
        }
        tx.execute(
            "UPDATE papers SET note = ?1 WHERE paper_id = ?2",
            params![proposed, id],
        )
        .map_err(|e| self.problem(e))?;
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(NoteSave::Saved)
    }
}
