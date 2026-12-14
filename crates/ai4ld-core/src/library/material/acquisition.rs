use super::*;
use crate::library::search::{decode, encode};

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Transfer {
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Acquisition {
    pub acquisition_id: Uuid,
    pub paper_id: Uuid,
    pub material_id: Uuid,
    pub kind: Kind,
    pub state: State,
    pub transfer: Transfer,
    pub bytes: u64,
    pub total: Option<u64>,
    pub writer_closed: bool,
    pub material: Option<Material>,
    pub error: Option<Error>,
    pub warnings: Vec<Error>,
    pub cancel_requested: bool,
    pub settled: bool,
}

fn read_acquisition(row: &rusqlite::Row<'_>) -> rusqlite::Result<Acquisition> {
    let mut summary: Acquisition = decode(row, 0)?;
    summary.cancel_requested = row.get(1)?;
    Ok(summary)
}

impl Acquisition {
    pub fn result(self) -> Result<Report<Material>> {
        if let Some(error) = self.error {
            return Err(error);
        }
        Ok(Report {
            value: self
                .material
                .ok_or_else(|| Error::new(ErrorKind::Runtime, "尚未确认原件关联", Path::new("")))?,
            warnings: self.warnings,
        })
    }
}

impl Library {
    fn acquisition_db(&self) -> Result<Connection> {
        self.open_existing(OpenFlags::SQLITE_OPEN_READ_WRITE)?
            .ok_or_else(|| self.problem("文献库不存在"))
    }

    pub fn acquisition_status(&self, id: Uuid) -> Result<Acquisition> {
        let db = self.acquisition_db()?;
        db.query_row(
            "SELECT summary,cancel_requested FROM material_acquisitions WHERE acquisition_id=?1",
            [id],
            read_acquisition,
        )
        .optional()
        .map_err(|e| self.problem(e))?
        .ok_or_else(|| {
            Error::new(
                ErrorKind::AcquisitionNotFound,
                "找不到材料获取任务",
                &self.path,
            )
            .because(id)
        })
    }

    pub(in crate::library) fn acquiring(
        &self,
        db: &Connection,
        paper: Uuid,
    ) -> Result<Vec<Acquisition>> {
        db.prepare(
            "SELECT summary,cancel_requested FROM material_acquisitions WHERE paper_id=?1 AND active ORDER BY rowid",
        )
        .and_then(|mut stmt| stmt.query_map([paper], read_acquisition)?.collect())
        .map_err(|e| self.problem(e))
    }

    pub(super) fn check_idle(
        &self,
        db: &Connection,
        paper_id: Uuid,
        material_id: Uuid,
        kind: Kind,
    ) -> Result<()> {
        let busy = self.acquiring(db, paper_id)?.into_iter().find(|other| {
            other.material_id == material_id || (kind == Kind::Body && other.kind == Kind::Body)
        });
        if let Some(task) = busy {
            return Err(Error::new(
                ErrorKind::MaterialBusy,
                "材料正在写入，请等待任务结算，或使用 material cancel 后再用 material wait 确认结算",
                &self.path,
            ).because(task.acquisition_id));
        }
        Ok(())
    }

    pub fn cancel_acquisition(&self, id: Uuid) -> Result<bool> {
        if self.acquisition_status(id)?.settled {
            return Ok(false);
        }
        let db = self.acquisition_db()?;
        db.execute("UPDATE material_acquisitions SET cancel_requested=1 WHERE acquisition_id=?1 AND active",[id]).map(|n|n==1).map_err(|e|self.problem(e))
    }

    pub(super) fn save_acquisition(&self, db: &Connection, task: &Acquisition) -> Result<()> {
        let changed = db.execute(
            "UPDATE material_acquisitions SET summary=?1, active=?2 WHERE acquisition_id=?3 AND active",
            params![encode(task).map_err(|e|self.problem(e))?,!task.settled,task.acquisition_id],
        ).map_err(|e| self.problem(e))?;
        if changed != 1 {
            return Err(self.problem("材料任务已不再执行"));
        }
        Ok(())
    }

    pub fn import_material(
        &self,
        request: Import,
        progress: impl FnMut(u64, u64),
    ) -> Result<Report<Material>> {
        self.execute_import(Uuid::new_v4(), request, || {}, progress)
    }

    pub(crate) fn execute_import(
        &self,
        id: Uuid,
        request: Import,
        accepted: impl FnOnce(),
        mut progress: impl FnMut(u64, u64),
    ) -> Result<Report<Material>> {
        let mut db = self.acquisition_db()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let (kind, previous) = self.check_target(&tx, request.target)?;
        let mut task = Acquisition {
            acquisition_id: id,
            paper_id: request.target.paper_id(),
            material_id: previous.map_or_else(Uuid::new_v4, |(item, _)| item.material_id),
            kind,
            state: State::Running,
            transfer: Transfer::Running,
            bytes: 0,
            total: None,
            writer_closed: false,
            material: None,
            error: None,
            warnings: vec![],
            cancel_requested: false,
            settled: false,
        };

        self.check_idle(&tx, task.paper_id, task.material_id, task.kind)?;
        tx.execute(
            "UPDATE papers SET revision=?1 WHERE paper_id=?2",
            params![Uuid::new_v4(), task.paper_id],
        )
        .map_err(|e| self.problem(e))?;
        tx.execute("INSERT INTO material_acquisitions(acquisition_id,paper_id,summary,active) VALUES(?1,?2,?3,1)",
        params![id,task.paper_id,encode(&task).map_err(|e|self.problem(e))?]).map_err(|e|self.problem(e))?;
        tx.commit().map_err(|e| self.problem(e))?;
        accepted();
        let result = self.copy_import(&mut db, &mut task, request, &mut progress);
        match &result {
            Ok(report) => task.warnings = report.warnings.clone(),
            Err(error) => {
                task.state = if error.kind == ErrorKind::MaterialCancelled {
                    State::Cancelled
                } else {
                    State::Failed
                };
                task.material = None;
                if task.transfer == Transfer::Running {
                    task.transfer = Transfer::Failed;
                }
                task.error = Some(error.clone());
            }
        }
        task.settled = true;
        self.save_acquisition(&db, &task)?;
        result
    }
}
