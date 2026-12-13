//! Web of Science Core Collection, Plain Text custom export.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    Encoding,
    Header,
    Structure,
    MissingEnd,
    Range,
    Count,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BrokenBatch {
    pub closed: u64,
    pub problem: Problem,
}

type Fields = BTreeMap<String, Vec<String>>;

#[derive(Debug)]
pub struct Batch {
    first: u64,
    records: Vec<Fields>,
}

/// The requested interval is one-based and inclusive. Do not expose a
/// partially parsed file, even if all but its last record closed normally.
pub fn parse_batch(bytes: &[u8], first: u64, last: u64) -> Result<Batch, BrokenBatch> {
    let text = String::from_utf8_lossy(bytes);
    let mut problem = matches!(text, std::borrow::Cow::Owned(_)).then_some(Problem::Encoding);
    let mut lines = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim_end)
        .filter(|s| !s.is_empty())
        .peekable();
    for expected in ["FN Clarivate Analytics Web of Science", "VR 1.0"] {
        if lines.next_if_eq(&expected).is_none() {
            problem.get_or_insert(Problem::Header);
        }
    }
    let mut records = vec![];
    let mut current: Option<Fields> = None;
    let mut previous = "";
    let mut ended = false;
    for line in lines {
        if ended {
            problem.get_or_insert(Problem::Structure);
        }
        if line == "EF" {
            if current.take().is_some() {
                problem.get_or_insert(Problem::Structure);
            }
            ended = true;
            continue;
        }
        if line == "ER" {
            if let Some(fields) = current.take() {
                records.push(fields)
            } else {
                problem.get_or_insert(Problem::Structure);
            }
            continue;
        }
        let (tag, value) = if let Some(value) = line.strip_prefix("   ") {
            (previous, value)
        } else {
            let (tag, value) = line.split_once(' ').unwrap_or((line, ""));
            if tag.len() != 2
                || !tag.as_bytes()[0].is_ascii_uppercase()
                || !matches!(tag.as_bytes()[1],b'A'..=b'Z'|b'0'..=b'9')
                || matches!(tag, "FN" | "VR" | "ER" | "EF")
            {
                problem.get_or_insert(Problem::Structure);
                continue;
            }
            if tag == "PT" && (current.replace(Fields::new()).is_some() || value.trim().is_empty())
            {
                problem.get_or_insert(Problem::Structure);
            }
            previous = tag;
            (tag, value)
        };
        if let Some(fields) = &mut current {
            fields
                .entry(tag.into())
                .or_default()
                .push(value.trim().into());
        } else {
            problem.get_or_insert(Problem::Structure);
        }
    }
    let closed = records.len() as u64;
    if !ended {
        problem.get_or_insert(Problem::MissingEnd);
    }
    if first == 0 || first > last {
        problem.get_or_insert(Problem::Range);
    } else if closed != last - first + 1 {
        problem.get_or_insert(Problem::Count);
    }
    if let Some(problem) = problem {
        return Err(BrokenBatch { closed, problem });
    }
    Ok(Batch { first, records })
}

use crate::{
    library::{self, Discovery, Evidence, Identifier, IssnRole, Observation, PublicationType},
    provider::pages,
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Valid,
    ParseInvalid,
    Absent,
    Unselected,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Field {
    pub status: Status,
    pub values: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Record {
    pub position: u64,
    pub accession: Option<String>,
    pub fields: BTreeMap<String, Field>,
}

impl Batch {
    pub fn rows(self, scope: &[String], observed_at: u64) -> Vec<pages::Row> {
        self.records
            .into_iter()
            .enumerate()
            .map(|(i, raw)| row(raw, self.first + i as u64, scope, observed_at))
            .collect()
    }
}

// Eight selected controls plus the bibliographic and identity tags
// automatically supplied by the Core Collection Plain Text format.
const SELECTED: &str =
    "PT UT DI PM AU AF TI SO SN EI AB DT DE ID PD PY EA EY VL IS BP EP AR BE BN GP SE";

fn row(mut raw: Fields, position: u64, scope: &[String], observed_at: u64) -> pages::Row {
    let mut fields = BTreeMap::new();
    for tag in SELECTED.split_whitespace() {
        let values = raw.remove(tag).unwrap_or_default();
        let status = if values.is_empty() {
            Status::Absent
        } else if values.iter().any(String::is_empty) {
            Status::ParseInvalid
        } else {
            Status::Valid
        };
        fields.insert(tag.to_owned(), Field { status, values });
    }
    // Accession number (UT) and document delivery number (GA) are distinct.
    fields.insert(
        "GA".into(),
        Field {
            status: Status::Unselected,
            values: vec![],
        },
    );
    let mut identity = |tag: &str, normalize: fn(&str) -> Option<Identifier>| {
        let field = fields.get_mut(tag).unwrap();
        let id = match field.values.as_slice() {
            [] => return None,
            [one] => normalize(one),
            _ => None,
        };
        if id.is_none() {
            field.status = Status::ParseInvalid;
        }
        id
    };
    let accession = match identity("UT", library::normalize_wos) {
        Some(Identifier::Wos(s)) => Some(s),
        _ => None,
    };
    let doi = match identity("DI", library::normalize_doi) {
        Some(Identifier::Doi(s)) => Some(s),
        _ => None,
    };
    let reported = match identity("PM", library::normalize_pmid) {
        Some(Identifier::Pmid(s)) => Some(s),
        _ => None,
    };
    // Keep PM in native evidence. An independent source must pair it to DI.
    let pmid = reported.filter(|_| doi.is_none());
    let key = accession.as_ref().or(doi.as_ref()).or(pmid.as_ref());
    let text = |tag: &str| {
        let value = fields[tag].values.join(" ");
        (!value.trim().is_empty()).then_some(value)
    };
    let authors = if fields["AF"].status == Status::Valid {
        "AF"
    } else {
        "AU"
    };
    let mut discovery = Discovery {
        pmid: pmid.clone(),
        raw_type: text("DT"),
        ..Default::default()
    };
    if let Some(d) = &doi {
        discovery.observe_doi(&fields["DI"].values[0], d);
    }
    let mut e = Evidence {
        source: Observation {
            provider: "wos".into(),
            record_id: key
                .cloned()
                .unwrap_or_else(|| format!("position:{position}")),
            observed_at,
        },
        doi: doi.clone(),
        title: text("TI"),
        source_id: None,
        authors: fields[authors]
            .values
            .iter()
            .map(|a| (!a.is_empty()).then(|| a.clone()))
            .collect(),
        keywords: text("DE")
            .unwrap_or_default()
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        abstract_text: text("AB"),
        source_name: text("SO"),
        issns: vec![],
        volume: text("VL"),
        issue: text("IS"),
        pages: text("BP").map(|start| match text("EP") {
            Some(end) if end != start => format!("{start}-{end}"),
            _ => start,
        }),
        article_number: text("AR"),
        citation_count: None,
        discovery,
        publication_type: (text("PT").as_deref() == Some("J")).then_some(PublicationType::Journal),
        dates: vec![],
        relations: vec![],
        published_dois: vec![],
        has_preprints: vec![],
        linked_preprints: vec![],
        lookups: vec![],
    };
    for (tag, role) in [("SN", IssnRole::Print), ("EI", IssnRole::Electronic)] {
        let field = fields.get_mut(tag).unwrap();
        for value in &field.values {
            if library::normalize_issn(value).is_none() {
                field.status = Status::ParseInvalid;
            }
            e.observe_issn(value, role);
        }
    }
    let problem = if e.issns.is_empty() {
        Some(pages::Problem::MissingIssn)
    } else if !e.issns.iter().any(|n| scope.contains(n)) {
        Some(pages::Problem::OutOfScope)
    } else if key.is_none() {
        Some(pages::Problem::MissingIdentity)
    } else {
        None
    };
    e.dates = dates::events(&mut fields);
    e.discovery.wos = Some(Box::new(Record {
        position,
        accession,
        fields,
    }));
    pages::Row {
        problem,
        doi,
        work_id: None,
        evidence: Some(e),
    }
}
mod dates;

/// A completed download whose ownership and requested range the desktop
/// has verified. Its bytes still have to pass the Plain Text checks.
pub(crate) struct Export {
    pub bytes: Vec<u8>,
    pub total: u64,
    pub first: u64,
    pub last: u64,
}

impl Export {
    pub(crate) fn deliver(
        self,
        scope: &[String],
        limit: Option<u64>,
        observed_at: u64,
        mut emit: impl FnMut(&pages::Page, &pages::Group) -> crate::Result<()>,
    ) -> crate::Result<Vec<pages::Group>> {
        let mut group = pages::Group {
            provider: "wos".into(),
            total: Some(self.total),
            retrieved: 0,
            observed_at,
            limited: limit.is_some_and(|n| n < self.total),
            targets: vec![],
            filter: None,
            problems: vec![],
            relevance_paging_risk: false,
        };
        let target = limit.unwrap_or(self.total).min(self.total);
        match parse_batch(&self.bytes, self.first, self.last) {
            Ok(batch) if self.first == 1 && self.last <= target => {
                group.retrieved = self.last;
                if self.last < target {
                    group.problems.push(pages::Problem::PossiblyTruncated);
                }
                emit(
                    &pages::Page {
                        group: 0,
                        index: 0,
                        total: self.total,
                        observed_at,
                        targets: vec![],
                        rows: batch.rows(scope, observed_at),
                    },
                    &group,
                )?;
            }
            result => {
                let error = match result {
                    Err(error) => error,
                    Ok(batch) => BrokenBatch {
                        closed: batch.records.len() as u64,
                        problem: Problem::Range,
                    },
                };
                group.retrieved = error.closed;
                group
                    .problems
                    .push(pages::Problem::WosExport(error.problem));
            }
        }
        Ok(vec![group])
    }
}
