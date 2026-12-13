//! One execution service owns every automatic visit in this Library.
//! Share only live work. The collecting completion commits the evidence once.
use super::*;
use std::sync::Mutex;
use tokio_util::sync::CancellationToken;

struct Visit {
    paper: Uuid,
    target: web::Article,
    owner: Uuid,
    demands: Vec<Uuid>,
    cancel: CancellationToken,
    done: CancellationToken,
}

static VISITS: Mutex<Vec<Visit>> = Mutex::new(Vec::new());

struct Demand {
    id: Uuid,
    owner: Uuid,
    cancel: CancellationToken,
    done: CancellationToken,
}

impl Demand {
    fn join(summary: &Summary) -> Self {
        let id = summary.completion_id;
        let target = &summary.web.as_ref().unwrap().target;
        let mut visits = VISITS.lock().unwrap();
        let visit = if let Some(v) = visits.iter_mut().find(|v| {
            v.paper == summary.paper_id && v.target == *target && !v.cancel.is_cancelled()
        }) {
            v
        } else {
            visits.push(Visit {
                owner: id,
                paper: summary.paper_id,
                target: target.clone(),
                demands: vec![],
                cancel: CancellationToken::new(),
                done: CancellationToken::new(),
            });
            visits.last_mut().unwrap()
        };
        visit.demands.push(id);
        Self {
            id,
            owner: visit.owner,
            cancel: visit.cancel.clone(),
            done: visit.done.clone(),
        }
    }

    fn withdraw(&self) {
        if let Some(v) = VISITS
            .lock()
            .unwrap()
            .iter_mut()
            .find(|v| v.owner == self.owner)
        {
            v.demands.retain(|id| *id != self.id);
            if v.demands.is_empty() {
                v.cancel.cancel();
            }
        }
    }
}

impl Drop for Demand {
    fn drop(&mut self) {
        if self.owner == self.id {
            VISITS.lock().unwrap().retain(|v| v.owner != self.id);
            self.done.cancel();
        } else {
            self.withdraw();
        }
    }
}

impl Library {
    pub(super) async fn automatic_web(
        &self,
        db: &Connection,
        summary: &mut Summary,
        wait: Wait,
    ) -> Result<()> {
        let current = read_paper(db, summary.paper_id)
            .optional()
            .map_err(|e| self.problem(e))?;
        let Some(paper) = current.filter(|p| !wait.cancel.is_cancelled() && web::eligible(p))
        else {
            summary.state = if wait.cancel.is_cancelled() {
                State::Cancelled
            } else {
                summary.api_state.clone().unwrap()
            };
            summary.finished_at_ms = Some(now());
            return self.save_completion(db, summary);
        };
        summary.web = Some(web::Report::new(&paper));
        // A standalone Library cannot use the local desktop's profile, mappings
        // or in-flight visits, even if it contains a copy of the same UUID.
        if !Self::local().is_ok_and(|local| local.path == self.path) {
            summary.web.as_mut().unwrap().problem = Some(web::Failure::HostUnavailable);
            summary.finish_web(State::Failed, wait.cancel.is_cancelled());
            return self.save_completion(db, summary);
        }
        summary.web_state = Some(State::Running);
        let demand = Demand::join(summary);
        if demand.owner != demand.id {
            summary.shared_web_with = Some(demand.owner);
        }
        self.save_completion(db, summary)?;
        if demand.owner == demand.id {
            let shared = Wait {
                cancel: demand.cancel.clone(),
                ..Default::default()
            };
            let task = self.complete_web(db, summary, shared, &wait.cancel);
            tokio::pin!(task);
            return tokio::select! {
                biased;
                _=wait.cancel.cancelled()=>{demand.withdraw();task.await}
                result=&mut task=>result,
            };
        }
        tokio::select! {
            _=wait.cancel.cancelled()=>{
                demand.withdraw();
                if demand.cancel.is_cancelled() {
                    demand.done.cancelled().await;
                }
                summary.web.as_mut().unwrap().problem=Some(web::Failure::Cancelled);
                summary.finish_web(State::Cancelled,true);
            }
            _=demand.done.cancelled()=>{
                let owner=self.read_completion(db,demand.owner)?;
                let Some(state)=owner.web_state.filter(|s| *s != State::Running) else {
                    return Err(self.problem("共享网页采集未结算"));
                };
                summary.web=owner.web;
                summary.finish_web(state,wait.cancel.is_cancelled());
            }
        }
        self.save_completion(db, summary)
    }
}
