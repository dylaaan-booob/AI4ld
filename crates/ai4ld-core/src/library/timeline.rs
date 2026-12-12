use super::{DateFact, EventDate, EventKind::*, Identifier, Paper, PublicationEvent};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Timeline {
    pub publication_date: Option<EventDate>,
    pub first_public: Option<EventDate>,
    pub assessments: Vec<DateAssessment>,
}

#[derive(Debug, Serialize)]
pub struct DateAssessment {
    pub version: Identifier,
    /// Zero-based index into this version's bibliography.dates.
    pub index: usize,
    pub date: EventDate,
    pub publication_date: DateUse,
    pub first_public: DateUse,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DateUse {
    Selected,
    LaterDate,
    LessPrecise,
    OtherVersion,
    NotPublication,
    NotPublicEvent,
    OnlineFallback,
    FirstVersionUnconfirmed,
    LaterRevision,
    ContradictedByRevision,
    ReplacedByNative,
    CorrectedBySource,
    Future,
}

fn today() -> EventDate {
    // SAFETY: localtime_r writes to our own buffer. It is read only on success.
    let mut local = std::mem::MaybeUninit::uninit();
    let time = unsafe {
        let now = libc::time(std::ptr::null_mut());
        assert!(!libc::localtime_r(&now, local.as_mut_ptr()).is_null());
        local.assume_init()
    };
    EventDate::Day(
        (time.tm_year + 1900) as u16,
        (time.tm_mon + 1) as u8,
        time.tm_mday as u8,
    )
}

impl EventDate {
    pub(super) fn precedes(self, other: Self) -> bool {
        self.order() < other.start()
    }

    fn start(self) -> (u16, u8, u8) {
        match self {
            Self::Year(y) => (y, 1, 1),
            Self::Month(y, m) => (y, m, 1),
            Self::Day(y, m, d) => (y, m, d),
        }
    }

    // Dates form nested calendar periods. Sort each period after its refinements,
    // but before the next period. The sentinels never enter a displayed date.
    fn order(self) -> (u16, u8, u8) {
        match self {
            Self::Year(y) => (y, 13, 32),
            Self::Month(y, m) => (y, m, 32),
            Self::Day(y, m, d) => (y, m, d),
        }
    }
}

impl Paper {
    pub fn timeline(&self) -> Timeline {
        let today = today();
        let mut assessments = Vec::new();
        assess(
            &mut assessments,
            &self.bibliography,
            self.is_preprint(),
            true,
            today,
        );
        for draft in &self.preprints {
            if draft.primary_identity == self.primary_identity {
                continue;
            }
            assess(&mut assessments, &draft.bibliography, true, false, today);
        }
        Timeline {
            publication_date: select(&mut assessments, |a| &mut a.publication_date),
            first_public: select(&mut assessments, |a| &mut a.first_public),
            assessments,
        }
    }
}

fn later_revision(e: &PublicationEvent) -> bool {
    e.kind == Revised || e.kind == Posted && e.revision.is_some_and(|v| v > 1)
}

fn first_posting(e: &PublicationEvent) -> bool {
    e.kind == Posted && e.first_version && e.revision.is_none_or(|v| v == 1)
}

fn assess(
    output: &mut Vec<DateAssessment>,
    book: &super::Bibliography,
    preprint: bool,
    current: bool,
    today: EventDate,
) {
    use DateUse::*;
    let facts = &book.dates;
    let events = facts.iter().map(|f| &f.event);
    let native = events.clone().any(|e| {
        e.native
            && if preprint {
                first_posting(e)
            } else {
                matches!(e.kind, Published | PublishedOnline)
            }
    });
    let has_book_date = events
        .clone()
        .any(|e| matches!(e.kind, Published | SourceDate) && (e.native || !native));
    // Atom published is a statement about the initial posting, even when
    // the entry itself describes a later revision. An old citation fetched
    // today must not override a correction from a newer revision.
    let revision_date = |fact: &DateFact| {
        if fact.source.provider == "europe_pmc"
            && fact.source.record_id.starts_with("PPR:")
            && fact.event.native
        {
            let revision = fact.event.revision?;
            let v = book
                .discovery
                .iter()
                .find(|f| {
                    f.source.as_ref().is_some_and(|s| {
                        s.provider == fact.source.provider && s.record_id == fact.source.record_id
                    })
                })
                .and_then(|f| f.value.europe_pmc.as_ref()?.number)?;
            return Some((("europe_pmc", Some(revision)), v));
        }
        if !fact.event.native {
            return None;
        }
        let (provider, v) = match fact.source.provider.as_str() {
            "arxiv" => ("arxiv", super::arxiv_id(&fact.source.record_id)?.1?),
            "medrxiv" => ("medrxiv", fact.event.revision?),
            "biorxiv" => ("biorxiv", fact.event.revision?),
            _ => return None,
        };
        let key = if first_posting(&fact.event) {
            None
        } else if later_revision(&fact.event) {
            Some(v)
        } else {
            return None;
        };
        Some(((provider, key), v))
    };
    let mut latest = std::collections::HashMap::new();
    for (i, fact) in facts.iter().enumerate() {
        if let Some((key, v)) = revision_date(fact) {
            let rank = (v, fact.source.observed_at, i);
            let best = latest.entry(key).or_insert(rank);
            *best = (*best).max(rank);
        }
    }
    let superseded = |index: usize, fact: &DateFact| {
        revision_date(fact)
            .and_then(|(k, _)| latest.get(&k))
            .is_some_and(|(_, _, winner)| {
                *winner != index && facts[*winner].event.date != fact.event.date
            })
    };
    let earliest_revision = facts
        .iter()
        .enumerate()
        .filter(|(i, f)| later_revision(&f.event) && !superseded(*i, f))
        .map(|(_, f)| &f.event)
        .map(|e| e.date.order())
        .min();
    for (index, fact) in facts.iter().enumerate() {
        let e = &fact.event;
        let basis = match e.kind {
            _ if superseded(index, fact) => CorrectedBySource,
            _ if later_revision(e) => LaterRevision,
            Posted if preprint && first_posting(e) && native && !e.native => ReplacedByNative,
            Posted if preprint => Selected,
            Published | SourceDate if !preprint && native && !e.native => ReplacedByNative,
            Published | PublishedOnline | SourceDate if !preprint => Selected,
            _ => NotPublication,
        };
        let publication_date = match basis {
            _ if !current => OtherVersion,
            Selected if e.kind == PublishedOnline && has_book_date => OnlineFallback,
            _ => basis,
        };
        let first_public = match basis {
            Selected if e.kind == SourceDate => NotPublicEvent,
            Selected if preprint && !first_posting(e) => FirstVersionUnconfirmed,
            Selected if preprint && earliest_revision.is_some_and(|r| r < e.date.start()) => {
                ContradictedByRevision
            }
            Selected if e.date.start() > today.start() => Future,
            _ => basis,
        };
        output.push(DateAssessment {
            version: fact.version.clone(),
            index,
            date: e.date,
            publication_date,
            first_public,
        });
    }
}

// Retain every independently qualifying fact at the winning precision and date.
fn select(
    assessments: &mut [DateAssessment],
    usage: impl Fn(&mut DateAssessment) -> &mut DateUse,
) -> Option<EventDate> {
    use DateUse::*;
    let winner = assessments
        .iter_mut()
        .filter_map(|a| (*usage(a) == Selected).then_some(a.date))
        .min_by_key(|d| d.order())?;
    for a in assessments {
        if *usage(a) == Selected && a.date != winner {
            *usage(a) = if winner.order() < a.date.start() {
                LaterDate
            } else {
                LessPrecise
            };
        }
    }
    Some(winner)
}
