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
    fn unique_match(self, record: Publication<'_>) -> Option<ConferenceMatch> {
        let title = normalized(record.title?);
        let authors = byline(record.authors);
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
        })
    }
}

impl ConferenceMatch {
    fn declared(&self, claims: &[ArxivClaim]) -> bool {
        let conference = normalized(&self.conference);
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
            if names.iter().any(|name| {
                field == format!("{} {name}", self.year) || field == format!("{name} {}", self.year)
            }) {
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
}

pub(super) fn verify(
    db: &Connection,
    record: Publication<'_>,
) -> rusqlite::Result<Option<ConferenceMatch>> {
    let Some(proof) = record.proceedings.and_then(|p| p.unique_match(record)) else {
        return Ok(None);
    };
    let formal = record.pmlr_identity().as_ref() == Some(&proof.article);
    let target = if formal { &proof.arxiv } else { &proof.article };
    let Some(id) = owner(db, target)? else {
        return Ok(None);
    };
    let saved = read_paper(db, id)?;
    if record
        .preprint_targets()
        .iter()
        .any(|target| *target != proof.arxiv)
        || saved
            .bibliography
            .has_preprints
            .iter()
            .any(|fact| fact.value != proof.arxiv)
        || saved.preprints.iter().any(|draft| {
            matches!(draft.primary_identity, Identifier::Arxiv(_))
                && draft.primary_identity != proof.arxiv
        })
    {
        return Ok(None);
    }
    let (conference, claims, title, book) = if formal {
        let Some(draft) = saved.preprint_of(&proof.arxiv) else {
            return Ok(None);
        };
        if !draft.published_dois.is_empty() {
            return Ok(None);
        }
        let (title, book) = if saved.is_preprint() {
            (saved.title.as_str(), &saved.bibliography)
        } else {
            (
                draft.title.as_deref().unwrap_or_default(),
                &draft.bibliography,
            )
        };
        (
            record.metadata.source_name,
            draft.arxiv_claims.clone(),
            title,
            book,
        )
    } else {
        if !matches!(record.preprint, Some(super::NativePreprint::Arxiv(_)))
            || !record.preprint_evidence().is_some_and(|draft| {
                draft.primary_identity == proof.arxiv && draft.published_dois.is_empty()
            })
        {
            return Ok(None);
        }
        let mut claims = record.arxiv_claims.to_vec();
        if let Some(id) = owner(db, &proof.arxiv)? {
            let existing = read_paper(db, id)?;
            if let Some(draft) = existing.preprint_of(&proof.arxiv) {
                if !draft.published_dois.is_empty() {
                    return Ok(None);
                }
                claims.extend_from_slice(&draft.arxiv_claims);
            }
        }
        (
            saved
                .bibliography
                .source_name
                .as_ref()
                .map(|f| f.value.as_str()),
            claims,
            saved.title.as_str(),
            &saved.bibliography,
        )
    };
    Ok((normalized(record.title.unwrap()) == normalized(title)
        && book
            .authors
            .as_ref()
            .is_some_and(|a| byline(&a.value) == byline(record.authors))
        && conference.is_some_and(|name| normalized(name) == normalized(&proof.conference))
        && proof.declared(&claims))
    .then_some(proof))
}
