use super::*;

// Revisions of one DOI may be pages apart. Persist each occurrence as it
// arrives, but defer candidate links and Library writes until the included
// range is known. Keep only result IDs and declaration keys in memory.
#[derive(Default)]
pub(super) struct Revisions {
    occurrences: Vec<Uuid>,
    targets: HashMap<String, Vec<String>>,
}

impl Revisions {
    pub fn retain(&mut self, id: Uuid, e: &Evidence) {
        self.occurrences.push(id);
        if let Some(doi) = &e.doi
            && !e.published_dois.is_empty()
        {
            let targets = self.targets.entry(doi.clone()).or_default();
            for key in &e.published_dois {
                if !targets.contains(key) {
                    targets.push(key.clone())
                }
            }
        }
    }

    pub fn classify(
        self,
        db: &Connection,
        summary: &mut Summary,
        original: &HashMap<Identifier, Uuid>,
        group: &mut pages::Group,
    ) -> rusqlite::Result<HashMap<Uuid, super::super::Paper>> {
        let mut before = HashMap::new();
        let mut read =
            db.prepare("SELECT summary,evidence FROM search_results WHERE result_id=?1")?;
        let mut write=db.prepare("UPDATE search_results SET summary=?2,candidate_id=?3,first=?4,paper_id=?5 WHERE result_id=?1")?;
        for id in self.occurrences {
            let (mut result, evidence): (SearchResult, Evidence) =
                read.query_row([id], |r| Ok((decode(r, 0)?, decode(r, 1)?)))?;
            let targets = evidence.doi.as_ref().and_then(|key| self.targets.get(key));
            let conflict = if let Some(targets) = targets {
                if targets.len() > 1 {
                    let problem = pages::Problem::CompetingPublication;
                    result.problem = Some(problem);
                    if !group.problems.contains(&problem) {
                        group.problems.push(problem)
                    }
                }
                revision_conflict(db, &evidence, targets.iter().cloned())?
            } else {
                None
            };
            super::classify(
                db,
                summary,
                original,
                &mut before,
                &mut result,
                &evidence,
                conflict,
            )?;
            write.execute(params![
                id,
                encode(&result)?,
                result.candidate_id,
                result.first,
                result.paper_id
            ])?;
        }
        update_counts(db, summary)?;
        Ok(before)
    }
}
