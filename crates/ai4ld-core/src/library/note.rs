use super::Library;
use crate::{Error, ErrorKind, Result, git};
use rusqlite::{Connection, OptionalExtension};
use std::fs;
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
        candidate: String,
        conflicted: bool,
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
            tx.rollback().map_err(|e| self.problem(e))?;
            return merge_note(current, &base.markdown, proposed);
        }
        if current.markdown == proposed {
            return Ok(NoteSave::Unchanged);
        }
        if proposed
            .lines()
            .any(|line| matches!(line.trim(), "<<<<<<< Current" | ">>>>>>> Proposed"))
        {
            return Err(Error::new(
                ErrorKind::UnresolvedNoteConflict,
                "提案仍含合并冲突标记，请解决冲突后再次提交",
                &self.path,
            )
            .because(id));
        }
        tx.execute(
            "UPDATE papers SET note = ?1, revision = ?2 WHERE paper_id = ?3",
            params![proposed, Uuid::new_v4(), id],
        )
        .map_err(|e| self.problem(e))?;
        tx.commit().map_err(|e| self.problem(e))?;
        Ok(NoteSave::Saved)
    }
}

fn merge_note(current: PaperNote, base: &str, proposed: &str) -> Result<NoteSave> {
    let dir = tempfile::tempdir().map_err(|e| Error::io(&std::env::temp_dir(), e))?;
    for (name, text) in [
        ("Current", current.markdown.as_str()),
        ("Base", base),
        ("Proposed", proposed),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, text).map_err(|e| Error::io(&path, e))?;
    }
    let failure = || {
        Error::new(
            ErrorKind::NoteMergeFailed,
            "Git 无法合并文献笔记，提案未保存",
            dir.path(),
        )
    };
    let output = git::command(dir.path())
        .args([
            "-c",
            "merge.conflictStyle=merge",
            "merge-file",
            "-p",
            "Current",
            "Base",
            "Proposed",
        ])
        .output()
        .map_err(|e| failure().because(e))?;
    let candidate = String::from_utf8(output.stdout).map_err(|e| failure().because(e))?;
    // Git returns the conflict count (capped at 127). A failed launcher
    // can use the same exit codes without producing a conflict block.
    let conflicted = match output.status.code() {
        Some(0) => false,
        Some(1..=127) if candidate.lines().any(|line| line == "<<<<<<< Current") => true,
        _ => {
            return Err(failure().because(format!(
                "{} {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
    };
    Ok(NoteSave::NeedsReview {
        current,
        proposed: proposed.to_owned(),
        candidate,
        conflicted,
    })
}
