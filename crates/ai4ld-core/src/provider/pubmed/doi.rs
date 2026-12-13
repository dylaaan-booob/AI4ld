use super::*;
use serde_json::Value;
use std::collections::HashSet;

pub(crate) fn target(raw: &str) -> Option<Identifier> {
    normalize_doi(raw).filter(|_| !raw.contains(['"', '\\']) && !raw.chars().any(char::is_control))
}

fn has_content(v: &Value) -> bool {
    match v {
        Value::Object(map) => map.values().any(has_content),
        Value::Array(items) => items.iter().any(has_content),
        Value::String(s) => !s.is_empty(),
        Value::Null => false,
        _ => true,
    }
}

pub(super) fn check(v: &Value) -> Result<(), Problem> {
    for (name, value) in v.as_object().ok_or(Problem::InvalidResponse)? {
        match name.to_ascii_lowercase().as_str() {
            "error" | "errorlist" if has_content(value) => return Err(Problem::EntrezError),
            "warning" | "warninglist" if has_content(value) => return Err(Problem::EntrezWarning),
            _ => (),
        }
    }
    Ok(())
}

pub(super) fn json(body: &[u8], field: &str) -> Result<Value, Problem> {
    let mut root: Value = serde_json::from_slice(body).map_err(|_| Problem::InvalidResponse)?;
    check(&root)?;
    Ok(root[field].take())
}
pub(super) fn identifiers(value: &Value) -> Result<Vec<String>, Problem> {
    let mut seen = HashSet::new();
    value
        .as_array()
        .ok_or(Problem::InvalidResponse)?
        .iter()
        .map(|v| {
            let raw = v.as_str().ok_or(Problem::InvalidResponse)?;
            if !matches!(pmid(raw),Some(Identifier::Pmid(key)) if key==raw) {
                return Err(Problem::UnexpectedPmid);
            }
            if !seen.insert(raw) {
                return Err(Problem::Duplicate);
            }
            Ok(raw.into())
        })
        .collect()
}

pub(super) fn summaries(body: &[u8], ids: &[String], at: u64) -> Result<Vec<Evidence>, Problem> {
    let data = json(body, "result")?;
    check(&data)?;
    let uids = identifiers(&data["uids"])?;
    if uids.len() != ids.len() || !uids.iter().all(|id| ids.contains(id)) {
        return Err(Problem::UnexpectedPmid);
    }
    ids.iter()
        .map(|id| {
            let item = &data[id];
            check(item)?;
            if item["uid"] != *id {
                return Err(Problem::UnexpectedPmid);
            }
            let mut e = record(id, at);
            let value = |name: &str| {
                item[name]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned)
            };
            for field in item["articleids"]
                .as_array()
                .ok_or(Problem::InvalidResponse)?
            {
                identity(
                    &mut e,
                    field["idtype"].as_str().ok_or(Problem::InvalidResponse)?,
                    field["value"].as_str().ok_or(Problem::InvalidResponse)?,
                )
                .ok_or(Problem::InvalidResponse)?;
            }
            let types = item["pubtype"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>();
            if types.iter().any(|s| s.eq_ignore_ascii_case("preprint"))
                || item["references"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|v| {
                        ["reftype", "type"].iter().any(|k| {
                            v[k].as_str()
                                .is_some_and(|v| v.eq_ignore_ascii_case("preprintof"))
                        })
                    })
            {
                e.publication_type = Some(PublicationType::Preprint)
            } else if types
                .iter()
                .any(|v| v.eq_ignore_ascii_case("Journal Article"))
            {
                e.publication_type = Some(PublicationType::Journal)
            }
            e.title = value("title");
            e.source_name = value("fulljournalname").or_else(|| value("source"));
            e.issue = value("issue");
            e.volume = value("volume");
            e.pages = value("pages");
            for (field, role) in [("issn", IssnRole::Print), ("essn", IssnRole::Electronic)] {
                if let Some(raw) = value(field) {
                    e.observe_issn(&raw, role);
                }
            }
            // Summary uses abbreviated names. Keep them separate from a full EFetch byline.
            e.authors = item["authors"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|author| author["name"].as_str().map(str::to_owned))
                .collect();
            e.discovery.partial_authors = e.authors.clone();
            Ok(e)
        })
        .collect()
}

pub(super) async fn confirm(
    doi: &str,
    client: &Coordinator,
    wait: Wait,
    group: &mut Group,
) -> Result<Option<Evidence>, Problem> {
    let body = Utility::Doi(doi.into())
        .execute(client, wait.clone())
        .await?;
    let mut result = json(&body, "esearchresult")?;
    // Entrez marks the absence of this exact quoted phrase as a warning.
    // Any changed term or additional warning still invalidates the probe.
    let term = format!("\"{doi}\"[aid]");
    if result["count"] == "0"
        && result["querytranslation"] == term
        && result["warninglist"]
            == serde_json::json!({
                "phrasesignored":[], "quotedphrasesnotfound":[term],
                "outputmessages":["No items found."]
            })
    {
        result["warninglist"].take();
    }
    check(&result)?;
    let count = result["count"]
        .as_str()
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or(Problem::InvalidResponse)?;
    group.total = Some(count);
    let ids = identifiers(&result["idlist"])?;
    group.retrieved = ids.len() as u64;
    if count > 9999 {
        return Err(Problem::NativeWindow);
    }
    if count != group.retrieved || result["retstart"] != "0" {
        return Err(Problem::InvalidResponse);
    }
    if ids.is_empty() {
        if result
            .get("querytranslation")
            .is_some_and(|value| *value != term)
        {
            return Err(Problem::UnexpectedDoi);
        }
        return Ok(None);
    }
    let mut found = None;
    for batch in ids.chunks(100) {
        let body = Utility::Summary(batch.join(","))
            .execute(client, wait.clone())
            .await?;
        for mut e in summaries(&body, batch, now())? {
            if e.publication_type == Some(PublicationType::Preprint) {
                continue;
            }
            if e.doi.is_none() || e.publication_type.is_none() {
                let body = Utility::Fetch(e.source.record_id.clone())
                    .execute(client, wait.clone())
                    .await?;
                let mut articles = article::parse(&body, now())?;
                if articles.len() != 1 {
                    return Err(Problem::MissingPmid);
                }
                let full = articles.pop().unwrap().1.ok_or(Problem::InvalidResponse)?;
                if full.source.record_id != e.source.record_id {
                    return Err(Problem::UnexpectedPmid);
                }
                if (e.doi.is_some() && full.doi != e.doi)
                    || (e.discovery.pmcid.is_some()
                        && full.discovery.pmcid.is_some()
                        && e.discovery.pmcid != full.discovery.pmcid)
                {
                    return Err(Problem::InvalidResponse);
                }
                e = full;
            }
            match e.publication_type {
                Some(PublicationType::Journal) => (),
                Some(PublicationType::Preprint) => continue,
                _ => return Err(Problem::UnconfirmedDoi),
            }
            match &e.doi {
                None => return Err(Problem::MissingDoi),
                Some(key) if key != doi => return Err(Problem::UnexpectedDoi),
                _ => (),
            }
            e.lookups
                .push(matched(Identifier::Doi(doi.into()), "confirm_doi"));
            if found.replace(e).is_some() {
                return Err(Problem::Duplicate);
            }
        }
    }
    found.map(Some).ok_or(Problem::UnexpectedDoi)
}
