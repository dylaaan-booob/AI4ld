use super::{
    Identifier, Library,
    material::{Acquisition, Material},
};
use crate::{Error, ErrorKind, Result};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use uuid::Uuid;

#[derive(Debug, serde::Serialize)]
pub struct DeletionPreview {
    pub paper_id: Uuid,
    pub title: String,
    pub primary_identity: Identifier,
    pub acquisitions: Vec<Acquisition>,
    pub materials: Vec<Material>,
    pub has_note: bool,
    pub revision: Uuid,
    pub impact: &'static str,
}

impl Library {
    pub fn delete_preview(&self, id: Uuid) -> Result<DeletionPreview> {
        let db = self.reader()?.ok_or_else(|| self.missing_paper(id))?;
        let tx = db.unchecked_transaction().map_err(|e| self.problem(e))?;
        let mut preview = self.preview_on(&tx, id)?;
        preview.acquisitions = self.acquiring(&tx, id)?;
        preview.materials = self
            .originals(&tx, id)?
            .into_iter()
            .map(|(item, _)| item)
            .collect();
        Ok(preview)
    }

    fn preview_on(&self, db: &Connection, id: Uuid) -> Result<DeletionPreview> {
        db.query_row(
            "SELECT title, primary_identity, note <> '', revision FROM papers WHERE paper_id=?1",
            [id],
            |row| Ok(DeletionPreview {
                paper_id: id,
                materials:vec![], acquisitions:vec![],
                title: row.get(0)?,
                primary_identity: row.get(1)?,
                has_note: row.get(2)?,
                revision: row.get(3)?,
                impact: "从全局文献库永久删除该文献、全部身份、书目证据、共享笔记和可核实的材料原件。在途材料获取将失去关联资格并收到停止请求。所有项目中的原 UUID 引用将失效。",
            }),
        )
        .optional()
        .map_err(|e| self.problem(e))?
        .ok_or_else(|| self.missing_paper(id))
    }

    /// The host must obtain explicit researcher authorization for this preview.
    pub fn delete(&self, id: Uuid, authorized_revision: Uuid) -> Result<crate::Report<()>> {
        let mut db = self
            .open_existing(OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.missing_paper(id))?;
        db.pragma_update(None, "foreign_keys", true)
            .map_err(|e| self.problem(e))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        if self.preview_on(&tx, id)?.revision != authorized_revision {
            return Err(Error::new(
                ErrorKind::UserInterventionRequired,
                "删除依据与当前文献不符，目标、身份、书目证据、材料、在途任务或笔记可能已变化。请重新预览并取得研究者的明确授权",
                &self.path,
            ).because(id));
        }
        let originals = self.originals(&tx, id)?;
        // The request becomes visible when the Paper disappears. The worker
        // still owns the transfer, its output and the final settlement.
        tx.execute(
            "UPDATE material_acquisitions SET cancel_requested=1 WHERE paper_id=?1 AND active",
            [id],
        )
        .map_err(|e| self.problem(e))?;
        super::search::revisions::withdraw(&tx, id).map_err(|e| self.problem(e))?;
        tx.execute("DELETE FROM papers WHERE paper_id=?1", [id])
            .map_err(|e| self.problem(e))?;
        tx.commit().map_err(|e| self.problem(e))?;
        let warnings = originals
            .into_iter()
            .filter_map(|(item, identity)| identity.retire(item).err())
            .collect();
        Ok(crate::Report {
            value: (),
            warnings,
        })
    }
}
