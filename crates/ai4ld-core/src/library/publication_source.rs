use super::{Publication, PublicationType, normalize_issn};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssnRole {
    Print,
    Electronic,
    Linking,
    Unspecified,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceNumber {
    pub value: String,
    pub role: IssnRole,
}

impl SourceNumber {
    pub(crate) fn add(numbers: &mut Vec<Self>, raw: &str, role: IssnRole) {
        if let Some(value) = normalize_issn(raw) {
            let number = Self { value, role };
            if !numbers.contains(&number) {
                numbers.push(number);
            }
        }
    }
}

impl super::Evidence {
    pub(crate) fn observe_issn(&mut self, raw: &str, role: IssnRole) {
        let roles = &mut self.discovery.issn_roles;
        let before = roles.len();
        SourceNumber::add(roles, raw, role);
        if role != IssnRole::Linking
            && let Some(number) = roles.get(before)
            && !self.issns.contains(&number.value)
        {
            self.issns.push(number.value.clone());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Journal,
    Conference,
    PreprintPlatform,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLocation {
    pub index: Option<usize>,
    pub primary: bool,
    pub id: Option<String>,
    pub source_type: Option<String>,
    pub landing_page_url: Option<String>,
}

/// The venue reported by one observation of this publication record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicationSource {
    pub kind: SourceKind,
    pub name: Option<String>,
    pub source_id: Option<String>,
    pub issns: Vec<SourceNumber>,
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub article_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<SourceLocation>,
}

impl Publication<'_> {
    pub(super) fn publication_source(self) -> Option<PublicationSource> {
        let meta = self.metadata;
        // A typed provider observation can supply a serial number even
        // without location metadata. Bare matching clues are not evidence.
        let discovery = match meta.discovery {
            Some(observed) => observed,
            None if self.source.is_some() && meta.publication_type.is_some() => {
                &super::Discovery::default()
            }
            None => return None,
        };
        let kind = match meta.publication_type {
            Some(PublicationType::Journal) => SourceKind::Journal,
            Some(PublicationType::Conference) => SourceKind::Conference,
            Some(PublicationType::Preprint) => SourceKind::PreprintPlatform,
            None => SourceKind::Other,
        };
        let source_id = self.source_id.and_then(crate::source_id);
        let mut issns = discovery.issn_roles.clone();
        for raw in meta.issns.iter().copied().chain(self.issn) {
            if !issns.iter().any(|n| n.value == raw) {
                SourceNumber::add(&mut issns, raw, IssnRole::Unspecified);
            }
        }
        if meta.source_name.is_none() && source_id.is_none() && issns.is_empty() {
            return None;
        }
        Some(PublicationSource {
            kind,
            name: meta.source_name.map(str::to_owned),
            source_id,
            issns,
            version: discovery.version.clone(),
            volume: meta.volume.map(str::to_owned),
            issue: meta.issue.map(str::to_owned),
            pages: meta.pages.map(str::to_owned),
            article_number: meta.article_number.map(str::to_owned),
            location: discovery.openalex.as_ref().and_then(|work| {
                let Some(index) = work.selected else {
                    return work.unindexed_primary.as_deref().cloned();
                };
                let pos = work.positions.get(index)?;
                Some(SourceLocation {
                    index: Some(index),
                    primary: Some(index) == work.primary,
                    id: pos.id.clone(),
                    source_type: pos.source_type.clone(),
                    landing_page_url: discovery
                        .locations
                        .iter()
                        .find(|l| l.index == index && l.kind == super::LinkKind::Landing)
                        .map(|l| l.url.clone()),
                })
            }),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceAttribution {
    pub source_id: Option<String>,
    pub basis: SourceBasis,
    pub candidate_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceBasis {
    Direct,
    Issn,
    Unresolved,
}

impl super::Bibliography {
    pub(super) fn source_numbers(&self) -> Vec<String> {
        let mut numbers = vec![];
        for fact in &self.publication_sources {
            if fact.value.source_id.is_some() {
                // A direct position supersedes the need for new probes. Old
                // coverage still names valid targets for an explicit refresh.
                return self
                    .coverage
                    .iter()
                    .filter_map(|c| match &c.lookup.target {
                        super::LookupTarget::Issn(issn) => Some(issn.clone()),
                        _ => None,
                    })
                    .collect();
            }
            for number in &fact.value.issns {
                if number.role != IssnRole::Linking && !numbers.contains(&number.value) {
                    numbers.push(number.value.clone());
                }
            }
        }
        numbers
    }

    pub(super) fn source_candidates(
        &self,
        db: &rusqlite::Connection,
    ) -> rusqlite::Result<(std::collections::BTreeSet<String>, bool)> {
        use super::sources::{SourceTarget, identities};
        let mut ids = std::collections::BTreeSet::new();
        let mut compatible = true;
        for number in self.source_numbers() {
            for (id, kind) in identities(db, &SourceTarget::Issn(number))? {
                let kind = kind.as_str();
                compatible &= self.publication_sources.iter().all(|f| match f.value.kind {
                    SourceKind::Journal => kind == "journal",
                    SourceKind::Conference => kind == "conference",
                    SourceKind::PreprintPlatform => kind == "repository",
                    SourceKind::Other => matches!(kind, "book series" | "other"),
                });
                ids.insert(id);
            }
        }
        Ok((ids, compatible))
    }

    pub(super) fn attribute_source(&mut self, db: &rusqlite::Connection) -> rusqlite::Result<()> {
        use super::{LookupStatus, LookupTarget};
        let direct: std::collections::BTreeSet<_> = self
            .publication_sources
            .iter()
            .filter_map(|f| f.value.source_id.clone())
            .collect();
        if !direct.is_empty() {
            let unique = direct.len() == 1;
            self.source_attribution = Some(SourceAttribution {
                source_id: if unique {
                    direct.first().cloned()
                } else {
                    None
                },
                basis: if unique {
                    SourceBasis::Direct
                } else {
                    SourceBasis::Unresolved
                },
                candidate_ids: direct.into_iter().collect(),
            });
            return Ok(());
        }
        let numbers = self.source_numbers();
        if numbers.is_empty() {
            return Ok(());
        }
        let (mut ids, compatible) = self.source_candidates(db)?;
        let mut complete = true;
        let mut matched = false;
        for number in numbers {
            complete &= !super::sources::incomplete_check(db, &number)?;
            let key = LookupTarget::Issn(number);
            match self.coverage.iter().find(|c| {
                c.source.provider == "openalex"
                    && c.lookup.purpose == "source"
                    && c.lookup.target == key
            }) {
                Some(c) if c.lookup.status == LookupStatus::Matched => {
                    matched = true;
                    ids.insert(c.source.record_id.clone());
                }
                Some(c) if c.lookup.status == LookupStatus::Empty => (),
                _ => complete = false,
            }
        }
        let resolved = complete && matched && compatible && ids.len() == 1;
        self.source_attribution = Some(SourceAttribution {
            source_id: if resolved { ids.first().cloned() } else { None },
            basis: if resolved {
                SourceBasis::Issn
            } else {
                SourceBasis::Unresolved
            },
            candidate_ids: ids.into_iter().collect(),
        });
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct SourceCount {
    pub source: String,
    pub name: Option<String>,
    pub count: usize,
}

impl super::Bibliography {
    fn source_key(&self, draft_ids: &[super::Identifier]) -> &str {
        if let Some(attribution) = &self.source_attribution {
            return attribution.source_id.as_deref().unwrap_or("unresolved");
        }
        // The shared 10.1101 prefix and repository names cannot identify a platform.
        let mut platforms = draft_ids.iter().filter_map(|id| match id {
            super::Identifier::Arxiv(_) => Some("arxiv"),
            super::Identifier::Biorxiv(_) => Some("biorxiv"),
            super::Identifier::Medrxiv(_) => Some("medrxiv"),
            _ => None,
        });
        platforms
            .next()
            .filter(|first| platforms.all(|p| p == *first))
            .unwrap_or("unresolved")
    }
}

impl super::Library {
    // One current record per Paper, including those with no bibliography yet.
    fn visit_sources(
        &self,
        mut visit: impl FnMut(&rusqlite::Connection, super::PaperSummary, &str) -> rusqlite::Result<()>,
    ) -> crate::Result<()> {
        let Some(db) = self.reader()? else {
            return Ok(());
        };
        let tx = db.unchecked_transaction().map_err(|e| self.problem(e))?;
        let mut stmt = tx.prepare(
            "SELECT p.paper_id, p.title, p.primary_identity, d.evidence, b.payload
             FROM papers p
             LEFT JOIN preprints d ON d.paper_id=p.paper_id AND d.primary_identity=p.primary_identity
             LEFT JOIN bibliographies b ON b.paper_id=p.paper_id AND b.version=p.primary_identity
             ORDER BY p.rowid DESC",
        ).map_err(|e| self.problem(e))?;
        let papers = stmt
            .query_map([], |row| {
                let paper = super::PaperSummary {
                    paper_id: row.get(0)?,
                    title: row.get(1)?,
                    primary_identity: row.get(2)?,
                };
                let (mut book, ids) = if row.get_ref(3)? != rusqlite::types::ValueRef::Null {
                    let draft = super::search::decode::<super::Preprint>(row, 3)?;
                    (draft.bibliography, draft.direct_identifiers)
                } else if row.get_ref(4)? != rusqlite::types::ValueRef::Null {
                    (super::search::decode(row, 4)?, vec![])
                } else {
                    (Box::default(), vec![])
                };
                book.attribute_source(&tx)?;
                Ok((paper, book, ids))
            })
            .map_err(|e| self.problem(e))?;
        for row in papers {
            let (paper, book, ids) = row.map_err(|e| self.problem(e))?;
            visit(&tx, paper, book.source_key(&ids)).map_err(|e| self.problem(e))?;
        }
        Ok(())
    }

    pub fn source_counts(&self) -> crate::Result<Vec<SourceCount>> {
        use super::sources::{SourceTarget, known};
        let mut counts = std::collections::BTreeMap::<String, SourceCount>::new();
        self.visit_sources(|db, _, key| {
            if let Some(group) = counts.get_mut(key) {
                group.count += 1;
                return Ok(());
            }
            let name = match key {
                "unresolved" => None,
                "arxiv" => Some("arXiv".to_owned()),
                "biorxiv" => Some("bioRxiv".to_owned()),
                "medrxiv" => Some("medRxiv".to_owned()),
                id => known(db, &SourceTarget::Id(id.to_owned()))?
                    .into_iter()
                    .map(|(_, item)| item.source.name)
                    .find(|name| !name.is_empty()),
            };
            counts.insert(
                key.to_owned(),
                SourceCount {
                    source: key.to_owned(),
                    name,
                    count: 1,
                },
            );
            Ok(())
        })?;
        Ok(counts.into_values().collect())
    }

    pub fn list_by_source(&self, source: &str) -> crate::Result<Vec<super::PaperSummary>> {
        let key = match source.trim().to_ascii_lowercase().as_str() {
            key @ ("arxiv" | "biorxiv" | "medrxiv" | "unresolved") => key.to_owned(),
            _ => crate::source_id(source).ok_or_else(|| {
                crate::provider::invalid(
                    "请指定 library sources 列出的 OpenAlex Source ID、预印本平台或 unresolved",
                )
            })?,
        };
        let mut papers = vec![];
        self.visit_sources(|_, paper, source| {
            if source == key {
                papers.push(paper);
            }
            Ok(())
        })?;
        Ok(papers)
    }
}

#[derive(Debug, Serialize)]
pub struct RecordScope {
    pub version: super::Identifier,
    pub source: String,
    pub followed: bool,
    pub observed_issn: Vec<String>,
    pub selected_issn: Vec<String>,
    pub default_issn: Vec<String>,
}

impl super::Library {
    pub fn source_scopes(&self, paper: &super::Paper) -> crate::Result<Vec<RecordScope>> {
        let preferences = crate::Sources::read(&self.path.with_file_name("config.toml"))?;
        let scope = |version: &super::Identifier,
                     book: &super::Bibliography,
                     ids: &[super::Identifier]| {
            let source = book.source_key(ids);
            let kind = book.publication_type.as_ref().map(|fact| fact.value);
            let journal = preferences
                .journals
                .iter()
                .find(|j| kind == Some(PublicationType::Journal) && j.source_id == source);
            let conference = kind == Some(PublicationType::Conference)
                && preferences.conference.iter().any(|id| id == source);
            let mut observed_issn = vec![];
            for fact in &book.publication_sources {
                for number in &fact.value.issns {
                    if number.role != IssnRole::Linking && !observed_issn.contains(&number.value) {
                        observed_issn.push(number.value.clone());
                    }
                }
            }
            RecordScope {
                version: version.clone(),
                source: source.to_owned(),
                followed: journal.is_some() || conference,
                default_issn: preferences
                    .issn
                    .iter()
                    .filter(|n| observed_issn.contains(n))
                    .cloned()
                    .collect(),
                observed_issn,
                selected_issn: journal.map(|j| j.issn.clone()).unwrap_or_default(),
            }
        };
        let current = paper
            .preprints
            .iter()
            .find(|p| p.primary_identity == paper.primary_identity);
        let mut scopes = vec![scope(
            &paper.primary_identity,
            &paper.bibliography,
            current.map_or(&[], |draft| draft.direct_identifiers.as_slice()),
        )];
        for draft in &paper.preprints {
            if draft.primary_identity != paper.primary_identity {
                scopes.push(scope(
                    &draft.primary_identity,
                    &draft.bibliography,
                    &draft.direct_identifiers,
                ));
            }
        }
        Ok(scopes)
    }
}

impl super::Library {
    // Only a single typed observation can pair the two media without a Source ID.
    // Keep competing pairs separate. Two titles sharing one number do not make a chain.
    pub(crate) fn journal_pairs(&self) -> crate::Result<Vec<(String, String)>> {
        let Some(db) = self.reader()? else {
            return Ok(vec![]);
        };
        let mut stmt = db
            .prepare(
                "SELECT DISTINCT json_extract(venue.value,'$.value.issns')
             FROM bibliographies b, json_each(b.payload,'$.publication_sources') venue
             WHERE json_extract(venue.value,'$.value.kind')='journal'
             AND json_extract(venue.value,'$.source.provider') IS NOT NULL",
            )
            .map_err(|e| self.problem(e))?;
        let observations = stmt
            .query_map([], |r| super::search::decode::<Vec<SourceNumber>>(r, 0))
            .map_err(|e| self.problem(e))?;
        let mut pairs = vec![];
        for row in observations {
            let numbers = row.map_err(|e| self.problem(e))?;
            let role = |role| {
                numbers
                    .iter()
                    .filter(move |n| n.role == role)
                    .map(|n| n.value.clone())
                    .collect::<Vec<_>>()
            };
            if let ([print], [electronic]) = (
                role(IssnRole::Print).as_slice(),
                role(IssnRole::Electronic).as_slice(),
            ) && print != electronic
            {
                pairs.push((print.clone(), electronic.clone()));
            }
        }
        Ok(pairs)
    }
}
