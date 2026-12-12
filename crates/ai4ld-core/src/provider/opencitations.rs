use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    References,
    Citations,
}

impl Direction {
    pub(super) fn operation(self) -> &'static str {
        match self {
            Self::References => "references",
            Self::Citations => "citations",
        }
    }
}

use super::{Coordinator, Failure, Request, Wait, pages::*};
use crate::library::{Identifier, normalize_doi, normalize_pmid};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Seed {
    Doi(String),
    Pmid(String),
    Omid(String),
}

impl Seed {
    fn canonical(&self) -> Option<Pid> {
        let (namespace, value) = match self {
            Self::Doi(raw) => {
                let Identifier::Doi(value) = normalize_doi(raw)? else {
                    return None;
                };
                ("doi", value)
            }
            Self::Pmid(raw) => {
                let Identifier::Pmid(value) =
                    normalize_pmid(raw.trim().strip_prefix("pmid:").unwrap_or(raw))?
                else {
                    return None;
                };
                ("pmid", value)
            }
            Self::Omid(raw) => {
                let value = raw.trim().strip_prefix("omid:").unwrap_or(raw.trim());
                let id = value.strip_prefix("br/")?;
                if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                ("omid", value.to_owned())
            }
        };
        Some(Pid {
            namespace: namespace.into(),
            value,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pid {
    pub namespace: String,
    pub value: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Endpoint {
    pub raw: Option<String>,
    pub identifiers: Vec<Pid>,
}

impl Endpoint {
    fn read(value: &Value) -> Self {
        let raw = value.as_str().map(str::to_owned);
        let identifiers = raw
            .as_deref()
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|s| {
                let (namespace, value) = s.split_once(':')?;
                (!namespace.is_empty() && !value.is_empty()).then(|| Pid {
                    namespace: namespace.to_ascii_lowercase(),
                    value: value.to_owned(),
                })
            })
            .collect();
        Self { raw, identifiers }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Citation {
    pub oci: Option<String>,
    pub citing: Endpoint,
    pub cited: Endpoint,
    pub creation: Option<String>,
    pub timespan: Option<String>,
    pub journal_sc: Option<bool>,
    pub author_sc: Option<bool>,
}

fn is_index_row(item: &Value) -> bool {
    !item.get("error").is_some_and(|v| !v.is_null())
        && !item.get("errors").is_some_and(|v| !v.is_null())
        && ["oci", "citing", "cited"]
            .iter()
            .any(|field| item[field].is_string())
}

fn valid_oci(value: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    value
        .strip_prefix("oci:")
        .unwrap_or(value)
        .split_once('-')
        .is_some_and(|(a, b)| digits(a) && digits(b))
}

impl Citation {
    fn read(item: &Value) -> Self {
        let text = |field: &str| {
            item[field]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
        };
        let flag = |field: &str| match item[field].as_str() {
            Some("yes") => Some(true),
            Some("no") => Some(false),
            _ => None,
        };
        Self {
            oci: text("oci"),
            citing: Endpoint::read(&item["citing"]),
            cited: Endpoint::read(&item["cited"]),
            creation: text("creation"),
            timespan: text("timespan"),
            journal_sc: flag("journal_sc"),
            author_sc: flag("author_sc"),
        }
    }
}

pub(crate) struct Relations {
    seed: Pid,
    limit: Option<u64>,
    direction: Direction,
}

impl Relations {
    pub(crate) fn new(
        seed: &Seed,
        direction: Direction,
        limit: Option<u64>,
    ) -> Result<Self, Failure> {
        if limit == Some(0) {
            return Err(Failure::InvalidRequest);
        }
        Ok(Self {
            seed: seed.canonical().ok_or(Failure::InvalidRequest)?,
            limit,
            direction,
        })
    }

    pub(crate) async fn fetch(
        &self,
        client: &Coordinator,
        wait: Wait,
        emit: &mut EmitRelations<'_>,
    ) -> crate::Result<Vec<Group>> {
        let response = client
            .execute(
                Request::OpenCitations(
                    self.direction,
                    format!("{}:{}", self.seed.namespace, self.seed.value),
                ),
                wait,
            )
            .await;
        let mut group = Group {
            provider: "opencitations".into(),
            observed_at: std::time::SystemTime::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_millis() as u64,
            problems: vec![],
            filter: None,
            total: None,
            retrieved: 0,
            limited: false,
            relevance_paging_risk: false,
            targets: vec![],
        };
        let rows = response.map_err(Problem::Transport).and_then(|r| {
            if r.status != 200 {
                return Err(Problem::Transport(Failure::Http(r.status)));
            }
            let rows = serde_json::from_slice::<Vec<Value>>(&r.body)
                .map_err(|_| Problem::InvalidResponse)?;
            if !rows.is_empty() && !rows.iter().any(is_index_row) {
                return Err(Problem::InvalidResponse);
            }
            Ok(rows)
        });
        let rows = match rows {
            Ok(rows) => rows,
            Err(p) => {
                group.problems.push(p);
                return Ok(vec![group]);
            }
        };
        let total = rows.len() as u64;
        group.total = Some(total);
        group.retrieved = self.limit.unwrap_or(total).min(total);
        group.limited = group.retrieved < total;
        let mut seen = std::collections::HashSet::new();
        let mut relations: Vec<_> = rows
            .iter()
            .take(group.retrieved as usize)
            .enumerate()
            .map(|(i, item)| {
                let citation = Citation::read(item);
                let (direction, seed, target) = match self.direction {
                    Direction::References => ("outgoing", &citation.citing, &citation.cited),
                    Direction::Citations => ("incoming", &citation.cited, &citation.citing),
                };
                let problem = if !is_index_row(item)
                    || citation.oci.as_deref().is_some_and(|s| !valid_oci(s))
                {
                    Some(Problem::InvalidResponse)
                } else if !seed.identifiers.iter().any(|pid| {
                    pid.namespace == self.seed.namespace
                        && if pid.namespace == "doi" {
                            caseless::default_case_fold_str(&pid.value) == self.seed.value
                        } else {
                            pid.value == self.seed.value
                        }
                }) {
                    Some(Problem::UnexpectedSeed)
                } else if target.identifiers.is_empty() {
                    Some(Problem::MissingEndpoint)
                } else if let Some(oci) = &citation.oci {
                    (!seen.insert(oci.clone())).then_some(Problem::Duplicate)
                } else {
                    Some(Problem::MissingOci)
                };
                if let Some(p) = problem
                    && !group.problems.contains(&p)
                {
                    group.problems.push(p);
                }
                (
                    Relation {
                        group: 0,
                        page: 0,
                        index: i as u64,
                        direction: direction.into(),
                        basis: self.direction.operation().into(),
                        problem,
                        result_id: None,
                        native: RelationEvidence::OpenCitations(citation),
                    },
                    None,
                )
            })
            .collect();
        emit(
            &Page {
                group: 0,
                index: 0,
                total,
                targets: vec![],
                observed_at: group.observed_at,
                rows: vec![],
            },
            &group,
            &mut relations,
        )?;
        Ok(vec![group])
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) const REFERENCES_SAMPLE: &[u8] = br#"[{
                "oci":"06101801781-06101802023",
                "citing":"omid:br/06101801781 doi:10.7717/peerj-cs.421 openalex:W3134956838 pmid:33817056",
                "cited":"omid:br/06101802023 pmid:33816816 doi:10.7287/peerj.preprints.26727v1 doi:10.7717/peerj-cs.163",
                "creation":"2021-03-10","timespan":"P2Y5M21D","journal_sc":"yes","author_sc":"no"
            }]"#;
