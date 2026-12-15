use super::{
    Lookup, Metadata, Observation, Publication, PublicationEvent, PublicationType, Relation,
};
use serde::{Deserialize, Serialize};

/// A provider observation of one publication, retained independently of Library membership.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Evidence {
    pub source: Observation,
    pub doi: Option<String>,
    pub title: Option<String>,
    pub source_id: Option<String>,
    pub keywords: Vec<String>,
    pub authors: Vec<Option<String>>,
    pub publication_type: Option<PublicationType>,
    pub abstract_text: Option<String>,
    pub source_name: Option<String>,
    pub issns: Vec<String>,
    pub volume: Option<String>,
    pub issue: Option<String>,
    pub pages: Option<String>,
    pub article_number: Option<String>,
    pub citation_count: Option<u64>,
    pub discovery: Discovery,
    pub dates: Vec<PublicationEvent>,
    pub relations: Vec<Relation>,
    pub published_dois: Vec<String>,
    pub has_preprints: Vec<String>,
    /// Independently identified publication records in the same observation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_preprints: Vec<Evidence>,
    pub lookups: Vec<Lookup>,
}

impl Evidence {
    /// Borrow the same evidence for matching, selection or targeted completion.
    pub fn with_publication<T>(&self, use_record: impl FnOnce(Publication<'_>) -> T) -> T {
        // A secondary location identifies its own publication. Work-level
        // bibliographic fields remain discoverable in the original result.
        let own_work = !self.discovery.location_only();
        let authors = self
            .authors
            .iter()
            .map(|s| s.as_deref().unwrap_or_default())
            .collect::<Vec<_>>();
        let issns = self.issns.iter().map(String::as_str).collect::<Vec<_>>();
        let mut versions = vec![];
        let preprint = match (self.source.provider.as_str(), &self.discovery.europe_pmc) {
            ("biorxiv", _) => Some(super::NativePreprint::Biorxiv {
                version: self.discovery.version.as_deref(),
            }),
            ("medrxiv", _) => Some(super::NativePreprint::Medrxiv {
                version: self.discovery.version.as_deref(),
            }),
            ("arxiv", _) => Some(super::NativePreprint::Arxiv(&self.source.record_id)),
            ("europe_pmc", Some(entry)) if self.source.record_id.starts_with("PPR:") => {
                versions.push(super::PprVersion {
                    key: &self.source.record_id,
                    number: entry.number.map(u64::from),
                });
                versions.extend(
                    entry
                        .versions
                        .iter()
                        .filter(|v| v.role == VersionRole::Revision)
                        .map(|v| super::PprVersion {
                            key: &v.key,
                            number: v.number.map(u64::from),
                        }),
                );
                Some(super::NativePreprint::EuropePmc {
                    versions: &versions,
                })
            }
            _ => None,
        };
        use_record(Publication {
            source: Some(&self.source),
            preprint,
            arxiv_claims: self
                .discovery
                .arxiv
                .as_ref()
                .map_or(&[], |a| a.claims.as_slice()),
            wos: self
                .discovery
                .wos
                .as_ref()
                .and_then(|r| r.accession.as_deref()),
            pmid: self.discovery.pmid.as_deref(),
            pmcid: self.discovery.pmcid.as_deref(),
            europe_pmc: (self.source.provider == "europe_pmc").then_some(&self.source.record_id),
            doi: self.doi.as_deref(),
            title: self
                .title
                .as_deref()
                .filter(|_| own_work || self.publication_type == Some(PublicationType::Conference)),
            source_id: self.source_id.as_deref(),
            openalex_work: (self.source.provider == "openalex").then_some(&self.source.record_id),
            authors: if own_work && self.discovery.partial_authors.is_empty() {
                &authors
            } else {
                &[]
            },
            has_preprints: &self
                .has_preprints
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            published_dois: &self
                .published_dois
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            issn: issns.first().copied(),
            metadata: Metadata {
                subjects: &self
                    .discovery
                    .mesh
                    .iter()
                    .map(|m| m.descriptor.name.as_str())
                    .collect::<Vec<_>>(),
                publication_type: self.publication_type,
                abstract_text: self.abstract_text.as_deref().filter(|_| own_work),
                source_name: self.source_name.as_deref(),
                issns: &issns,
                keywords: &self
                    .keywords
                    .iter()
                    .filter(|_| own_work)
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                volume: self.volume.as_deref(),
                issue: self.issue.as_deref(),
                pages: self.pages.as_deref(),
                article_number: self.article_number.as_deref(),
                citation_count: self.citation_count.filter(|_| own_work),
                discovery: Some(&self.discovery),
                dates: &self.dates,
                relations: &self.relations,
                lookups: &self.lookups,
            },
            ..Publication::default()
        })
    }
}

pub fn normalize_issn(value: &str) -> Option<String> {
    let s = value.trim().to_ascii_uppercase();
    let digits = s.replace('-', "");
    if digits.len() != 8 || s.len() != 8 && (s.len() != 9 || s.as_bytes()[4] != b'-') {
        return None;
    }
    let mut total = 0;
    for (i, b) in digits.bytes().enumerate() {
        let d = match b {
            b'0'..=b'9' => b - b'0',
            b'X' if i == 7 => 10,
            _ => return None,
        };
        total += (8 - i) * usize::from(d);
    }
    // The all-zero placeholder passes the checksum but cannot identify a serial.
    (total > 0 && total % 11 == 0).then(|| format!("{}-{}", &digits[..4], &digits[4..]))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    Pdf,
    Landing,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub target: Option<super::Identifier>,
    pub field: String,
    pub index: usize,
    pub kind: LinkKind,
    pub url: String,
    pub version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pmid: Option<String>,
    pub doi: Option<String>,
    pub text: Option<String>,
}

/// A conference declaration can only be tested against the title and
/// byline observed on that same revision, even after a subsequent retitle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArxivEntry {
    pub doi: Option<String>,
    pub primary_category: Option<String>,
    pub categories: Vec<String>,
    pub claims: Vec<super::ArxivClaim>,
    pub title: Option<String>,
    pub authors: Vec<Option<String>>,
}

/// Native declarations and category on this revision, including the NA marker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RxivEntry {
    pub category: Option<String>,
    pub published: Option<String>,
}

/// Ordered evidence from a single source record. Gaps identify partial fields.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discovery {
    /// Qualified Crossref alternative-id entries, with their original positions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternative_ids: Vec<(usize, super::PdfPlatform)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pdf: Option<Box<super::PdfDiscoveryFacts>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wos: Option<Box<crate::provider::wos::records::Record>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issn_roles: Vec<super::SourceNumber>,
    /// Different sources asserted for one primary publication position.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub competing_locations: Vec<super::PublicationSource>,
    /// The OpenAlex conference position confirmed by this publisher response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_location: Option<Box<super::Fact<super::PublicationSource>>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mesh: Vec<MeshHeading>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub europe_pmc: Option<Box<EuropePmcEntry>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pmid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pmcid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arxiv: Option<Box<ArxivEntry>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rxiv: Option<Box<RxivEntry>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pmlr_bibtex_year: Option<u16>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doi_spellings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openalex: Option<WorkAssociation>,
    pub raw_type: Option<String>,
    pub subtype: Option<String>,
    pub version: Option<String>,
    pub partial_authors: Vec<Option<String>>,
    pub references: Vec<Reference>,
    pub locations: Vec<Location>,
    pub gaps: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct OpenAlexLabel {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Default, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct TopicHierarchy {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<OpenAlexLabel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<OpenAlexLabel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subfield: Option<OpenAlexLabel>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct OpenAlexSubject {
    #[serde(flatten)]
    pub name: OpenAlexLabel,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<serde_json::Number>,
    #[serde(flatten)]
    pub hierarchy: TopicHierarchy,
}

/// Indices refer to the upstream locations array, including gaps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkAssociation {
    /// Assignments made for this Work, independent of any vocabulary lookup.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<OpenAlexSubject>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub topics: Vec<OpenAlexSubject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_topic: Option<Box<OpenAlexSubject>>,
    pub top_doi: Option<String>,
    /// The Work can retain these from another version, including a preprint.
    pub pmid: Option<String>,
    pub pmcid: Option<String>,
    pub primary: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unindexed_primary: Option<Box<super::SourceLocation>>,
    pub selected: Option<usize>,
    pub positions: Vec<PublicationPosition>,
    /// A separate upstream field, not necessarily a member of locations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_oa_location: Option<Box<BestLocation>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial_pdf: bool,
    pub locations_count: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BestLocation {
    pub position: PublicationPosition,
    pub landing_page_url: Option<String>,
    pub pdf_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicationPosition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_type: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invalid_doi: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preprint_repository: bool,
    /// The provider returned a temporary URL. Keep its place, not the request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refresh_pdf: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicting_dois: Vec<String>,
    pub id: Option<String>,
    pub doi: Option<String>,
    pub version: Option<String>,
    pub source_id: Option<String>,
    pub source_name: Option<String>,
    pub source_type: Option<String>,
    pub issns: Vec<String>,
}

impl Discovery {
    pub(crate) fn observe_doi(&mut self, raw: &str, key: &str) {
        if let Some(spelling) = super::doi_spelling(raw)
            && caseless::default_case_fold_str(spelling) == key
            && !self.doi_spellings.iter().any(|s| s == spelling)
        {
            self.doi_spellings.push(spelling.into());
        }
    }

    pub(super) fn secondary_position(&self) -> bool {
        self.openalex
            .as_ref()
            .is_some_and(|w| w.selected != w.primary)
    }

    pub(super) fn location_only(&self) -> bool {
        self.openalex.is_some() && self.gaps.iter().any(|g| g == "work_association")
    }
}

impl Evidence {
    pub(crate) fn preprint_position(&self, doi: &str) -> Option<usize> {
        self.linked_preprints
            .iter()
            .find(|p| p.doi.as_deref() == Some(doi))
            .and_then(|p| p.discovery.openalex.as_ref()?.selected)
    }

    // An untyped Paper must first absorb the type of its own DOI. Otherwise
    // treating the published record as the first arrival reverses its role.
    pub(super) fn untyped_draft_index(&self, paper: &super::Paper) -> Option<usize> {
        if paper.bibliography.publication_type.is_some() || !paper.preprints.is_empty() {
            return None;
        }
        self.linked_preprints.iter().position(|draft| {
            draft.with_publication(|r| {
                r.identifiers()
                    .iter()
                    .any(|k| paper.direct_identifiers.contains(k))
            })
        })
    }

    pub(super) fn admission_order(
        &self,
        paper: Option<&super::Paper>,
    ) -> impl Iterator<Item = &Evidence> {
        let drafts = &self.linked_preprints;
        let first = paper.and_then(|p| self.untyped_draft_index(p));
        first
            .map(|i| &drafts[i])
            .into_iter()
            .chain(std::iter::once(self))
            .chain(
                drafts
                    .iter()
                    .enumerate()
                    .filter_map(move |(i, d)| (Some(i) != first).then_some(d)),
            )
    }

    /// Only augment the original Paper. An observation can confirm several
    /// records, but no part of a conflicting observation may be committed.
    pub(super) fn apply_to(
        &self,
        db: &rusqlite::Connection,
        paper: &super::Paper,
    ) -> rusqlite::Result<super::Admission> {
        use super::Admission;
        let id = paper.paper_id;
        let apply = |e: &Evidence| {
            e.with_publication(|r| super::admit_record(db, r, r.identifiers(), Some(id)))
        };
        if self.linked_preprints.is_empty() {
            return apply(self);
        }
        db.execute_batch("SAVEPOINT apply_observation")?;
        let mut records = self.admission_order(Some(paper));
        let mut result = apply(
            records
                .next()
                .expect("observation contains at least one record"),
        )?;
        for record in records {
            if matches!(
                result,
                Admission::Conflict(_) | Admission::InsufficientEvidence
            ) {
                break;
            }
            result = apply(record)?;
        }
        if matches!(
            result,
            Admission::Conflict(_) | Admission::InsufficientEvidence
        ) {
            db.execute_batch("ROLLBACK TO apply_observation")?;
        }
        db.execute_batch("RELEASE apply_observation")?;
        Ok(result)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeshTerm {
    pub name: String,
    pub ui: Option<String>,
    pub major: Option<bool>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeshHeading {
    pub descriptor: MeshTerm,
    pub qualifiers: Vec<MeshTerm>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EuropePmcEntry {
    pub comments: Vec<EuropePmcLink>,
    /// Disjoint Preprint of statements. Their identifiers are lookup clues
    /// until a formal record establishes the common target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub separate_targets: Vec<Vec<super::Identifier>>,
    pub versions: Vec<EuropePmcVersion>,
    pub number: Option<u32>,
    pub related_pmid: Option<String>,
    pub related_pmcid: Option<String>,
    pub raw_doi: Option<String>,
    pub publisher: Option<String>,
    pub publication_types: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EuropePmcVersion {
    pub key: String,
    pub number: Option<u32>,
    pub date: Option<PublicationEvent>,
    pub doi: Option<String>,
    pub role: VersionRole,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionRole {
    Revision,
    Preprint,
    Published,
    Related,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EuropePmcLink {
    pub kind: String,
    pub key: Option<String>,
    pub doi: Option<String>,
    pub note: Option<String>,
}
