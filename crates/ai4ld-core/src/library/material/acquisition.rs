use super::*;
use crate::library::completion::{self, Delivery};
use crate::library::search::{decode, encode};

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Unconfirmed,
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Transfer {
    NotStarted,
    Running,
    Completed,
    Failed,
    Cancelled,
    Unconfirmed,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Acquisition {
    pub acquisition_id: Uuid,
    pub paper_id: Uuid,
    pub material_id: Uuid,
    pub kind: Kind,
    pub target: Target,
    #[serde(skip)]
    pub(super) article: Option<Box<crate::library::completion::web::Article>>,
    // Only identifiers from the accepted transfer are needed at commit.
    #[serde(skip)]
    pub(super) observed: discovery::ObservedIds,
    pub reused: bool,
    pub attempts: Vec<Attempt>,
    pub fallback: bool,
    pub state: State,
    pub delivery: Delivery,
    pub transfer: Transfer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intervention: Option<crate::access::prepare::Pending>,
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
    fn new(id: Uuid, target: Target, kind: Kind) -> Self {
        Self {
            acquisition_id: id,
            paper_id: target.paper_id(),
            target,
            article: None,
            observed: Default::default(),
            reused: false,
            attempts: Vec::new(),
            fallback: false,
            material_id: match target {
                Target::New { .. } => Uuid::new_v4(),
                Target::Repair(old) | Target::Replace(old) => old.material_id,
            },
            kind,
            state: State::Running,
            delivery: Delivery::Accepted,
            transfer: Transfer::Running,
            intervention: None,
            bytes: 0,
            total: None,
            writer_closed: false,
            material: None,
            error: None,
            warnings: vec![],
            cancel_requested: false,
            settled: false,
        }
    }

    fn settle_attempt(&mut self) {
        if let Some(attempt) = self
            .attempts
            .iter_mut()
            .find(|a| a.transfer == Transfer::Running)
        {
            attempt.transfer = self.transfer;
            attempt.bytes = self.bytes;
            attempt.writer_closed = self.writer_closed;
        }
    }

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

    fn acquisition_owner(&self, id: Uuid) -> PathBuf {
        self.path
            .with_file_name(format!("material-{id}-execute.lock"))
    }

    pub fn acquisition_status(&self, id: Uuid) -> Result<Acquisition> {
        let mut db = self.acquisition_db()?;
        let task = self.read_task(&db, id)?;
        if task.settled || !self.owner_lost(&self.acquisition_owner(id))? {
            return Ok(task);
        }
        // Re-read under the writer lock. The association or cleanup can have
        // committed between reading the snapshot and testing ownership.
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let mut task = self.read_task(&tx, id)?;
        if !task.settled {
            task.intervention = None;
            if task.state != State::Succeeded {
                task.state = State::Unconfirmed;
                if task.transfer == Transfer::Running {
                    task.transfer = Transfer::Unconfirmed;
                }
                task.settle_attempt();
                task.error = Some(Error::new(
                    ErrorKind::Runtime,
                    "材料执行器失联，未确认原件关联，不会重新执行",
                    &self.path,
                ));
            }
            task.warnings.push(Error::new(
                ErrorKind::MaterialCleanupFailed,
                "执行器失联，无法确认清理结果，保留现场",
                &self.path,
            ));
            task.settled = true;
            self.save_acquisition(&tx, &task)?;
            tx.commit().map_err(|e| self.problem(e))?;
        }
        Ok(task)
    }

    fn read_task(&self, db: &Connection, id: Uuid) -> Result<Acquisition> {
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
        let tasks: Vec<Acquisition> = db
            .prepare(
                "SELECT summary,cancel_requested FROM material_acquisitions
             WHERE paper_id=?1 AND active ORDER BY rowid",
            )
            .and_then(|mut stmt| stmt.query_map([paper], read_acquisition)?.collect())
            .map_err(|e| self.problem(e))?;
        let mut live = vec![];
        for task in tasks {
            if !self.owner_lost(&self.acquisition_owner(task.acquisition_id))? {
                live.push(task);
            }
        }
        Ok(live)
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
        db.execute(
            "UPDATE material_acquisitions SET cancel_requested=1
             WHERE acquisition_id=?1 AND active",
            [id],
        )
        .map(|n| n == 1)
        .map_err(|e| self.problem(e))
    }

    pub(crate) fn cancel_requested(&self, db: &Connection, id: Uuid) -> Result<bool> {
        db.query_row(
            "SELECT cancel_requested FROM material_acquisitions WHERE acquisition_id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(|e| self.problem(e))
    }

    pub(crate) fn save_acquisition(&self, db: &Connection, task: &Acquisition) -> Result<()> {
        let changed = db
            .execute(
                "UPDATE material_acquisitions SET summary=?1, active=?2
             WHERE acquisition_id=?3 AND paper_id=?4 AND active",
                params![
                    encode(task).map_err(|e| self.problem(e))?,
                    !task.settled,
                    task.acquisition_id,
                    task.paper_id,
                ],
            )
            .map_err(|e| self.problem(e))?;
        if changed != 1 {
            return Err(self.problem("材料任务已不再执行"));
        }
        Ok(())
    }

    // The same primary key arbitrates a lost receipt and a delayed acceptance.
    // A terminal delivery record prevents a late worker from starting a copy.
    pub(crate) fn reconcile_material_delivery(
        &self,
        id: Uuid,
        target: Target,
        delivery: Delivery,
        error: Error,
    ) -> Result<()> {
        let db = self.acquisition_db()?;
        let paper = target.paper_id();
        let kind = match target {
            Target::New { kind, .. } => kind,
            Target::Repair(old) | Target::Replace(old) => {
                // A lost receipt can arrive after replacement or removal. Prefer
                // the accepted task. A removed target cannot admit a late copy.
                if let Ok(task) = self.read_task(&db, id) {
                    return if task.delivery == Delivery::Accepted {
                        Ok(())
                    } else {
                        Err(error)
                    };
                }
                let Some((item, _)) = self
                    .selected_originals(&db, paper, Some(old.material_id))?
                    .pop()
                else {
                    return Err(error);
                };
                item.kind
            }
        };
        let mut task = Acquisition::new(id, target, kind);
        task.delivery = delivery;
        task.state = State::Failed;
        task.transfer = Transfer::NotStarted;
        task.settled = true;
        task.error = Some(error.clone());
        let inserted = db
            .execute(
                "INSERT INTO material_acquisitions(acquisition_id,paper_id,summary,active)
             VALUES(?1,?2,?3,0) ON CONFLICT(acquisition_id) DO NOTHING",
                params![id, paper, encode(&task).map_err(|e| self.problem(e))?],
            )
            .map_err(|e| self.problem(e))?;
        if inserted == 0 && self.acquisition_status(id)?.delivery == Delivery::Accepted {
            Ok(())
        } else {
            Err(error)
        }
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
        self.execute_acquisition(id, request.target, accepted, |db, task| {
            self.copy_import(db, task, request, &mut progress)
        })
    }

    pub(crate) fn execute_acquisition(
        &self,
        id: Uuid,
        target: Target,
        accepted: impl FnOnce(),
        acquire: impl FnOnce(&mut Connection, &mut Acquisition) -> Result<Report<Material>>,
    ) -> Result<Report<Material>> {
        self.with_acquisition(
            id,
            accepted,
            |tx| {
                let (kind, _) = self.check_target(tx, target)?;
                Ok(Acquisition::new(id, target, kind))
            },
            acquire,
        )
    }

    pub(crate) fn acquire_body(
        &self,
        id: Uuid,
        target: Target,
        accepted: impl FnOnce(),
    ) -> Result<Report<Material>> {
        self.with_acquisition(
            id,
            accepted,
            |tx| {
                let mut task = Acquisition::new(id, target, Kind::Body);
                task.transfer = Transfer::NotStarted;
                if let Target::New {
                    paper_id,
                    kind: Kind::Body,
                } = target
                    && let Some((body, _)) = self
                        .originals(tx, paper_id)?
                        .into_iter()
                        .find(|(m, _)| m.kind == Kind::Body)
                {
                    let original = Original {
                        paper_id,
                        material_id: body.material_id,
                        original_id: body.original_id,
                    };
                    self.check_target(tx, Target::Replace(original))?;
                    task.material_id = body.material_id;
                    task.material = Some(body);
                    task.state = State::Succeeded;
                    task.settled = true;
                    task.reused = true;
                    return Ok(task);
                }
                if self.check_target(tx, target)?.0 != Kind::Body {
                    return Err(Error::new(
                        ErrorKind::StaleOriginal,
                        "请选择对应 Paper 的正文",
                        &self.path,
                    ));
                }
                let paper =
                    crate::library::read_paper(tx, task.paper_id).map_err(|e| self.problem(e))?;
                task.article = Some(Box::new(crate::library::completion::web::Article::current(
                    &paper,
                )));
                Ok(task)
            },
            |db, task| {
                let mut report = self.discover_body(db, task)?;
                // Association is committed. Only hand off the metadata refresh,
                // never wait for the provider or revoke the new original.
                if let Some(refresh) = task
                    .article
                    .as_deref()
                    .and_then(|article| discovery::preprint::refresh(article, &report.value))
                {
                    match crate::run::complete(
                        task.paper_id,
                        completion::Mode::Refresh(refresh),
                        false,
                    ) {
                        Ok(delivery) => report.warnings.extend(delivery.warnings),
                        Err(problem) => report.warnings.push(problem),
                    }
                }
                Ok(report)
            },
        )
    }

    fn with_acquisition(
        &self,
        id: Uuid,
        accepted: impl FnOnce(),
        prepare: impl FnOnce(&Connection) -> Result<Acquisition>,
        acquire: impl FnOnce(&mut Connection, &mut Acquisition) -> Result<Report<Material>>,
    ) -> Result<Report<Material>> {
        let mut db = self.acquisition_db()?;
        let _owner = self.claim_owner(self.acquisition_owner(id))?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        let mut task = prepare(&tx)?;

        if !task.reused {
            self.check_idle(&tx, task.paper_id, task.material_id, task.kind)?;
            tx.execute(
                "UPDATE papers SET revision=?1 WHERE paper_id=?2",
                params![Uuid::new_v4(), task.paper_id],
            )
            .map_err(|e| self.problem(e))?;
        }
        tx.execute(
            "INSERT INTO material_acquisitions(acquisition_id,paper_id,summary,active)
             VALUES(?1,?2,?3,?4)",
            params![
                id,
                task.paper_id,
                encode(&task).map_err(|e| self.problem(e))?,
                !task.settled
            ],
        )
        .map_err(|e| self.problem(e))?;
        tx.commit().map_err(|e| self.problem(e))?;
        accepted();
        if task.reused {
            return task.result();
        }
        let result = acquire(&mut db, &mut task);
        task.intervention = None;
        match &result {
            Ok(report) => task.warnings = report.warnings.clone(),
            Err(error) => {
                task.state = if task.transfer == Transfer::Unconfirmed {
                    State::Unconfirmed
                } else if error.kind == ErrorKind::MaterialCancelled {
                    State::Cancelled
                } else {
                    State::Failed
                };
                task.material = None;
                if task.transfer == Transfer::Running {
                    task.transfer = Transfer::Failed;
                }
                task.settle_attempt();
                task.error = Some(error.clone());
            }
        }
        task.settled = true;
        if let Err(problem) = self.save_acquisition(&db, &task) {
            // An auxiliary cleanup write cannot revoke the committed original.
            let mut report = result?;
            report.warnings.push(problem);
            return Ok(report);
        }
        result
    }
}
