use super::{Connection, Identifier, LazyLock, Publication, Regex, owner, preprint, read_paper};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

fn article_url(value: &str) -> Option<String> {
    static URL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^https?://proceedings\.mlr\.press/(v[1-9][0-9]*)/([A-Za-z0-9][A-Za-z0-9_-]*)\.html$",
        )
        .unwrap()
    });
    let parts = URL.captures(value)?;
    Some(format!("pmlr-{}-{}", &parts[1], &parts[2]))
}

pub(crate) fn volume(key: &str) -> Option<&str> {
    static KEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^pmlr-v([1-9][0-9]*)-[A-Za-z0-9][A-Za-z0-9_-]*$").unwrap());
    Some(KEY.captures(key)?.get(1)?.as_str())
}

pub(crate) fn lookup(value: &str) -> Option<Identifier> {
    volume(value)
        .map(|_| value.to_owned())
        .or_else(|| article_url(value))
        .map(Identifier::Pmlr)
}

impl Publication<'_> {
    pub(super) fn pmlr_identity(self) -> Option<Identifier> {
        let source = self.source?;
        let key = source.record_id.as_str();
        let number = volume(key)?;
        (source.provider.eq_ignore_ascii_case("pmlr")
            && self
                .pmlr_url
                .is_none_or(|url| article_url(url).as_deref() == Some(key))
            && self.metadata.volume.is_none_or(|v| v == number))
        .then(|| Identifier::Pmlr(key.to_owned()))
    }
}

/// Native fields of an arXiv Atom entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArxivClaim {
    Comment(String),
    JournalRef(String),
}

#[derive(Debug, Clone, Copy)]
pub struct ProceedingsEntry<'a> {
    pub title: &'a str,
    pub authors: &'a [&'a str],
    pub url: &'a str,
}

/// Supply the complete official volume when checking either version against the other.
#[derive(Debug, Clone, Copy)]
pub struct PmlrProceedings<'a> {
    pub arxiv: &'a str,
    pub canonical_url: &'a str,
    pub conference: &'a str,
    pub year: u16,
    pub entries: &'a [ProceedingsEntry<'a>],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConferenceMatch {
    pub article: Identifier,
    pub arxiv: Identifier,
    pub volume_url: String,
    pub conference: String,
    pub year: u16,
    pub revision: String,
    pub claims: Vec<ArxivClaim>,
    pub title: String,
    pub authors: Vec<String>,
}

pub(crate) fn normalized(value: &str) -> String {
    caseless::default_case_fold_str(&value.nfkc().collect::<String>())
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn byline(authors: &[impl AsRef<str>]) -> Vec<String> {
    authors.iter().map(|a| normalized(a.as_ref())).collect()
}

impl PmlrProceedings<'_> {
    fn unique_match(self, record: &Citation) -> Option<ConferenceMatch> {
        let title = normalized(&record.title);
        let authors = byline(&record.authors);
        if title.is_empty() || authors.is_empty() || authors.iter().any(String::is_empty) {
            return None;
        }
        let mut key = None;
        for entry in self.entries.iter().filter(|e| normalized(e.title) == title) {
            let names = byline(entry.authors);
            if names.is_empty() || names.iter().any(String::is_empty) {
                return None;
            }
            if names == authors {
                if key.is_some() {
                    return None;
                }
                key = Some(article_url(entry.url)?);
            }
        }
        let key = key?;
        let url = format!("https://proceedings.mlr.press/v{}/", volume(&key)?);
        if self.canonical_url != url || !(1000..=9999).contains(&self.year) {
            return None;
        }
        Some(ConferenceMatch {
            article: Identifier::Pmlr(key),
            arxiv: preprint::arxiv(self.arxiv)?.primary_identity,
            volume_url: url,
            conference: self.conference.to_owned(),
            year: self.year,
            title: record.title.clone(),
            authors: record.authors.clone(),
            revision: record.revision.clone()?,
            claims: record.claims.clone(),
        })
    }
}

impl ConferenceMatch {
    /// A confirmed match can add a late key to the same DOI-free conference
    /// record. It cannot replace a differently identified formal publication.
    pub(super) fn confirms_existing(&self, paper: &super::Paper) -> bool {
        let book = &paper.bibliography;
        paper.preprint_of(&self.arxiv).is_some()
            && book
                .publication_type
                .as_ref()
                .is_some_and(|kind| kind.value == super::PublicationType::Conference)
            && normalized(&paper.title) == normalized(&self.title)
            && book
                .authors
                .as_ref()
                .is_some_and(|a| byline(&a.value) == byline(&self.authors))
            && book
                .source_name
                .as_ref()
                .is_some_and(|s| normalized(&s.value) == normalized(&self.conference))
            && book.volume.as_ref().is_none_or(|v| {
                self.volume_url == format!("https://proceedings.mlr.press/v{}/", v.value)
            })
    }

    pub(super) fn compatible(&self, claims: &[ArxivClaim]) -> bool {
        let mut together = self.claims.clone();
        together.extend_from_slice(claims);
        self.declared(&together)
    }

    fn declared(&self, claims: &[ArxivClaim]) -> bool {
        declares(&self.conference, self.year, claims)
    }
}

fn declares(conference: &str, year: u16, claims: &[ArxivClaim]) -> bool {
    let conference = normalized(conference);
    if conference.is_empty() {
        return false;
    }
    let mut names = vec![conference.as_str()];
    if conference == "international conference on artificial intelligence and statistics" {
        names.push("aistats");
    }
    let mut confirmed = false;
    for claim in claims {
        let (ArxivClaim::Comment(text) | ArxivClaim::JournalRef(text)) = claim;
        let raw = normalized(text);
        let declared = [
            "accepted at ",
            "accepted by ",
            "accepted for ",
            "accepted to ",
            "published at ",
            "published in ",
            "to appear at ",
            "to appear in ",
            "presented at ",
        ]
        .iter()
        .find_map(|prefix| raw.strip_prefix(prefix));
        let field = declared.unwrap_or(&raw);
        if names
            .iter()
            .any(|name| field == format!("{year} {name}") || field == format!("{name} {year}"))
        {
            confirmed = true;
        } else if declared.is_some()
            || matches!(claim, ArxivClaim::JournalRef(_))
            || field
                .split_whitespace()
                .any(|v| v.parse::<u16>().is_ok_and(|y| (1900..=2099).contains(&y)))
        {
            return false;
        }
    }
    confirmed
}

/// Keep the identifying fields of one observation together. A later title or
/// a comment on a different revision cannot fill a gap in this observation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Citation {
    pub key: Identifier,
    pub title: String,
    pub authors: Vec<String>,
    pub conference: Option<String>,
    pub revision: Option<String>,
    pub bibtex_year: Option<u16>,
    pub claims: Vec<ArxivClaim>,
}

impl Citation {
    pub fn from(record: Publication<'_>) -> Option<Self> {
        let (key, revision) = match record.preprint {
            Some(super::NativePreprint::Arxiv(raw)) => {
                let (base, revision) = preprint::arxiv_id(raw)?;
                (
                    Identifier::Arxiv(base.into()),
                    Some(format!("v{}", revision?)),
                )
            }
            _ => (record.pmlr_identity()?, None),
        };
        Some(Self {
            key,
            revision,
            bibtex_year: record.metadata.discovery.and_then(|d| d.pmlr_bibtex_year),
            title: record.title.unwrap_or_default().to_owned(),
            authors: record.authors.iter().map(|s| s.to_string()).collect(),
            conference: record.metadata.source_name.map(str::to_owned),
            claims: record.arxiv_claims.to_owned(),
        })
    }

    pub fn same_work(&self, other: &Self) -> bool {
        !normalized(&self.title).is_empty()
            && normalized(&self.title) == normalized(&other.title)
            && !self.authors.is_empty()
            && self.authors.iter().all(|a| !normalized(a).is_empty())
            && byline(&self.authors) == byline(&other.authors)
    }

    pub fn declared_by(&self, draft: &Self) -> bool {
        let Some(name) = self.conference.as_deref() else {
            return false;
        };
        draft.claims.iter().any(|claim| {
            let (ArxivClaim::Comment(raw) | ArxivClaim::JournalRef(raw)) = claim;
            normalized(raw)
                .split_whitespace()
                .filter_map(|s| s.parse::<u16>().ok())
                .any(|year| {
                    (1900..=2099).contains(&year)
                        && self.bibtex_year.is_none_or(|expected| expected == year)
                        && declares(name, year, &draft.claims)
                })
        })
    }

    pub fn store(
        &self,
        db: &Connection,
        paper: Option<super::Uuid>,
        candidate: Option<super::Uuid>,
    ) -> rusqlite::Result<()> {
        db.execute(
            "INSERT OR IGNORE INTO conference_records VALUES(?1,?2,?3,?4,?5)",
            rusqlite::params![
                paper,
                candidate,
                self.key,
                normalized(&self.title),
                super::search::encode(self)?
            ],
        )?;
        Ok(())
    }
}

impl PmlrProceedings<'_> {
    pub(crate) fn confirm(self, article: &Citation, draft: &Citation) -> Option<ConferenceMatch> {
        if !draft.same_work(article)
            || normalized(article.conference.as_deref()?) != normalized(self.conference)
        {
            return None;
        }
        let proof = self.unique_match(draft)?;
        (proof.article == article.key && proof.arxiv == draft.key && proof.declared(&draft.claims))
            .then_some(proof)
    }
}

pub(super) fn verify(
    db: &Connection,
    record: Publication<'_>,
) -> rusqlite::Result<Option<ConferenceMatch>> {
    let (Some(volume), Some(current)) = (record.proceedings, Citation::from(record)) else {
        return Ok(None);
    };
    let Some(arxiv) = preprint::arxiv(volume.arxiv).map(|p| p.primary_identity) else {
        return Ok(None);
    };
    let formal = matches!(current.key, Identifier::Pmlr(_));
    let target = if formal {
        arxiv.clone()
    } else if let Some(proof) = volume.unique_match(&current) {
        proof.article
    } else {
        return Ok(None);
    };
    let Some(id) = owner(db, &target)? else {
        return Ok(None);
    };
    let saved = read_paper(db, id)?;
    if record
        .preprint_targets()
        .iter()
        .any(|target| *target != arxiv)
        || saved
            .bibliography
            .has_preprints
            .iter()
            .any(|fact| fact.value != arxiv)
        || saved.preprints.iter().any(|draft| {
            matches!(draft.primary_identity, Identifier::Arxiv(_))
                && draft.primary_identity != arxiv
        })
        || !record.published_targets(&record.identifiers()).is_empty()
    {
        return Ok(None);
    }
    let mut candidates = db.prepare(
        "SELECT evidence FROM conference_records WHERE paper_id=?1 AND identity=?2 ORDER BY rowid",
    )?;
    let mut rows = candidates.query(rusqlite::params![id, target])?;
    while let Some(row) = rows.next()? {
        let other: Citation = super::search::decode(row, 0)?;
        let (article, draft) = if formal {
            (&current, &other)
        } else {
            (&other, &current)
        };
        let Some(proof) = volume.confirm(article, draft) else {
            continue;
        };
        if let Some(id) = owner(db, &arxiv)?
            && let Some(existing) = read_paper(db, id)?.preprint_of(&arxiv)
        {
            let mut claims = draft.claims.clone();
            claims.extend_from_slice(&existing.arxiv_claims);
            if !existing.published_dois.is_empty() || !proof.declared(&claims) {
                return Ok(None);
            }
        }
        return Ok(Some(proof));
    }
    Ok(None)
}
