use super::*;
use crate::library::{
    Coverage, Lookup, Observation,
    sources::{SourceLookup, SourceResults, SourceStatus, SourceTarget},
};

impl Library {
    pub(super) fn apply_source(
        &self,
        tx: &Connection,
        paper_id: Uuid,
        target: Target,
        lookup: &SourceLookup,
        mut result: SourceResults,
    ) -> Result<Attempt> {
        let mut attempt = Attempt {
            target,
            satisfied: vec![],
            status: LookupStatus::Failed,
            problem: None,
            additional_problems: vec![],
            source_lookup: None,
        };
        let paper = read_paper(tx, paper_id)
            .optional()
            .map_err(|e| self.problem(e))?;
        let Some(paper) = paper.filter(|p| plan(p).iter().any(|(t, _)| t == &attempt.target))
        else {
            attempt.reject(Problem::TargetLost);
            return Ok(attempt);
        };
        self.record_sources(tx, lookup, &mut result)?;
        let SourceTarget::Issn(issn) = &lookup.target else {
            unreachable!()
        };
        let record_id = match result.report.status {
            SourceStatus::Confirmed => {
                let book = paper
                    .preprint_of(&attempt.target.version)
                    .map_or(&paper.bibliography, |d| &d.bibliography);
                let (ids, compatible) = book.source_candidates(tx).map_err(|e| self.problem(e))?;
                if compatible && ids.len() == 1 {
                    attempt.status = LookupStatus::Matched;
                    Some(result.sources[0].source.id.clone())
                } else {
                    attempt.reject(Problem::SourceConflict);
                    None
                }
            }
            SourceStatus::Empty if result.report.previously_known.is_empty() => {
                attempt.status = LookupStatus::Empty;
                Some(issn.clone())
            }
            _ => {
                if !result.sources.is_empty() {
                    attempt.status = LookupStatus::Partial;
                }
                match result.report.status {
                    SourceStatus::Ambiguous => attempt.reject(Problem::AmbiguousSource),
                    SourceStatus::Empty => attempt.reject(Problem::SourceConflict),
                    _ => (),
                }
                for &problem in &result.report.problems {
                    if problem == crossref::Problem::Transport(crate::provider::Failure::Cancelled)
                    {
                        attempt.status = LookupStatus::Cancelled;
                    }
                    attempt.reject(Problem::Provider(problem));
                }
                None
            }
        };
        if let Some(record_id) = record_id {
            let coverage = Coverage {
                lookup: Lookup {
                    target: attempt.target.key.clone(),
                    purpose: attempt.target.purpose.clone(),
                    status: attempt.status,
                },
                source: Observation {
                    provider: attempt.target.provider.clone(),
                    record_id,
                    observed_at: result.report.observed_at,
                },
            };
            super::super::metadata::record_coverage(
                tx,
                paper,
                [&attempt.target.version],
                &coverage,
            )
            .map_err(|e| self.problem(e))?;
        }
        attempt.source_lookup = Some(Box::new(result));
        Ok(attempt)
    }
}
