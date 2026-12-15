//! The same article evidence is shared by Web Completion and acquisition.
//! Request context belongs only to the current material task.
use super::{discovery::Candidate, *};
use crate::browser::{
    BrowserClient,
    task::{TaskId, TaskPage},
};
use crate::library::completion::web::Failure;
use crate::{
    browser::transfer::{Get, Source},
    library::{LinkKind, Location, Paper, PdfDiscoveryFacts, completion::web::Article},
};
use std::time::Duration;

pub(super) fn stored(paper: &Paper, article: &Article) -> Vec<Candidate> {
    if article.preprint {
        return vec![];
    }
    let mut out = Vec::new();
    for facts in paper
        .bibliography
        .discovery
        .iter()
        .rev()
        .filter_map(|f| f.value.pdf.as_deref())
        .filter(|facts| {
            facts.source.provider == "web"
                && facts.target == article.version
                && facts.revision == article.revision
        })
    {
        out.extend(links(paper, article, facts, &facts.locations));
    }
    out.sort_by_key(
        |candidate| match candidate.evidence.as_ref().unwrap().field.as_str() {
            "citation_pdf_url" => 0,
            "fulltext_pdf_url" => 1,
            _ => 2,
        },
    );
    out
}

// A DOI registration and a citation field on the same publisher are
// independent evidence. A repository or generic download label is not.
fn registered(paper: &Paper, target: &crate::library::Identifier, landing: &str) -> bool {
    use crate::library::PublicationType;
    if !paper
        .bibliography
        .publication_type
        .as_ref()
        .is_some_and(|v| {
            matches!(
                v.value,
                PublicationType::Journal | PublicationType::Conference
            )
        })
    {
        return false;
    }
    let Ok(page) = reqwest::Url::parse(landing) else {
        return false;
    };
    let entry = paper
        .bibliography
        .discovery
        .iter()
        .filter_map(|f| f.pdf_discovery())
        .filter(|f| {
            matches!(f.source.provider.as_str(), "handle" | "crossref") && f.target == *target
        })
        .flat_map(|f| {
            f.locations
                .into_iter()
                .map(move |l| (f.source.observed_at, l))
        })
        .filter(|(_, l)| l.kind == LinkKind::Landing && l.target.as_ref() == Some(target))
        .filter_map(|(observed, l)| {
            let url = reqwest::Url::parse(&l.url).ok()?;
            (!matches!(url.host_str()?, "doi.org" | "dx.doi.org")).then_some((
                observed,
                l.field == "resource.primary.URL",
                url,
            ))
        })
        .max_by_key(|(observed, primary, _)| (*observed, *primary));
    let Some((_, _, url)) = entry else {
        return false;
    };
    let normalized = |url: &reqwest::Url| {
        url.host_str()
            .unwrap_or_default()
            .trim_start_matches("www.")
            .to_owned()
    };
    normalized(&url) == normalized(&page) && (url.scheme() != "https" || page.scheme() == "https")
}

fn links(
    paper: &Paper,
    article: &Article,
    facts: &PdfDiscoveryFacts,
    locations: &[Location],
) -> Vec<Candidate> {
    let mut out = Vec::new();
    let Some(target) = &article.identity else {
        return out;
    };
    let referer = facts
        .locations
        .iter()
        .find(|l| l.kind == LinkKind::Landing)
        .map(|l| l.url.clone());
    let publisher = referer
        .as_deref()
        .is_some_and(|landing| registered(paper, target, landing));
    for loc in locations {
        if loc.kind != LinkKind::Pdf || loc.target != article.identity {
            continue;
        }
        let version_of_record =
            publisher && matches!(loc.field.as_str(), "citation_pdf_url" | "fulltext_pdf_url");
        let evidence = BodyEvidence {
            rule: match loc.field.as_str() {
                "citation_pdf_url" | "fulltext_pdf_url" => "P3",
                rule if rule.starts_with('R') => rule,
                _ => "P4",
            }
            .into(),
            target: target.clone(),
            provider: facts.source.provider.clone(),
            observed_at: facts.source.observed_at,
            field: loc.field.clone(),
            index: loc.index,
            version_of_record,
        };
        if match target {
            crate::library::Identifier::Pmlr(key) => {
                crate::provider::pmlr::pdf_matches(key, &loc.url)
            }
            _ => crate::library::pdf::eligible(target, &loc.url, false),
        } {
            out.push(Candidate {
                source: Source::Get(Get {
                    url: loc.url.clone(),
                    referer: referer.clone(),
                    ..Default::default()
                }),
                version: version_of_record.then(|| "publishedVersion".into()),
                evidence: Some(evidence),
            });
        }
    }
    out
}

async fn on_page<T>(
    lib: &Library,
    db: &Connection,
    task: &mut Acquisition,
    host: &BrowserClient,
    id: TaskId,
    page: &mut Option<TaskPage>,
    observe: impl AsyncFnOnce(
        TaskPage,
        &mut dyn FnMut(Option<crate::access::prepare::Pending>) -> std::result::Result<(), Failure>,
    ) -> std::result::Result<T, Failure>,
) -> Result<Option<T>> {
    let acquisition_id = task.acquisition_id;
    let visit = async {
        let page = match *page {
            Some(page) => page,
            None => {
                let current = match host.new_task_page(id).await {
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        host.wait_for_page_capacity(id).await?;
                        host.new_task_page(id).await?
                    }
                    other => other?,
                };
                *page = Some(current);
                current
            }
        };
        observe(page, &mut |pending| {
            if task.intervention != pending {
                task.intervention = pending;
                lib.save_acquisition(db, task)
                    .map_err(|_| Failure::ProgressUnavailable)?;
            }
            Ok(())
        })
        .await
    };
    tokio::pin!(visit);
    let result = loop {
        tokio::select! {
            value=&mut visit=>break value,
            _=tokio::time::sleep(Duration::from_millis(100))=>{
                if lib.cancel_requested(db,acquisition_id).unwrap_or(true) {
                    let _=host.cancel_task(id).await;
                    break Err(Failure::Cancelled);
                }
            }
        }
    };
    match result {
        Ok(value) => Ok(Some(value)),
        Err(Failure::Cancelled) => Err(Error::new(
            ErrorKind::MaterialCancelled,
            "正文验证已取消",
            &lib.path,
        )),
        Err(Failure::ProgressUnavailable) => Err(Error::new(
            ErrorKind::Runtime,
            "无法写入正文验证进度",
            &lib.path,
        )),
        Err(_) => Ok(None),
    }
}

pub(super) async fn verify(
    lib: &Library,
    db: &Connection,
    task: &mut Acquisition,
    host: &BrowserClient,
    address: String,
) -> Result<()> {
    let id = host
        .begin_task()
        .await
        .map_err(|e| Error::io(&lib.path, e))?;
    let article = task.article.clone().unwrap();
    let result = on_page(
        lib,
        db,
        task,
        host,
        id,
        &mut None,
        async |page, progress| article.verify_access(host, page, address, progress).await,
    )
    .await;
    task.intervention = None;
    finish(host, id, lib).await?;
    result?.ok_or_else(|| {
        Error::new(
            ErrorKind::AccessConflict,
            "未能确认正文站点验证已通过",
            &lib.path,
        )
    })
}

pub(super) fn refresh(
    lib: &Library,
    db: &mut Connection,
    task: &mut Acquisition,
    session: &mut body::BodySession<'_>,
    paper: &mut Paper,
    article: &Article,
) -> Result<Vec<Candidate>> {
    use crate::library::{Discovery, Fact};
    if article.preprint || article.address.is_none() {
        return Ok(vec![]);
    }
    lib.check_body_access(db, task)?;
    let host = session.host;
    let id = session
        .runtime
        .block_on(host.begin_task())
        .map_err(|e| Error::io(&lib.path, e))?;
    session.article_task = Some(id);
    use crate::library::completion::web::PdfVisit;
    let mut from_document = None;
    let mut page = None;
    let (current, native) = loop {
        lib.check_body_access(db, task)?;
        let result = session.runtime.block_on(on_page(
            lib,
            db,
            task,
            host,
            id,
            &mut page,
            async |page, progress| article.visit_pdf(host, page, from_document, progress).await,
        ));
        match result? {
            Some(PdfVisit::Login(document)) => {
                session
                    .runtime
                    .block_on(lib.recover_body(db, task, &mut session.recovery))?;
                from_document = Some(document);
            }
            Some(PdfVisit::Ready(current, native)) => break (current, native),
            None => {
                session.close_article(lib)?;
                return Ok(vec![]);
            }
        }
    };
    session.excluded.extend(current.excluded);
    let facts = current.facts;
    let mut out = links(paper, article, &facts, &current.links);
    if let Some(action) = native {
        out.push(Candidate {
            source: Source::Native(action),
            version: None,
            evidence: Some(BodyEvidence {
                rule: "P4".into(),
                target: article.identity.clone().unwrap(),
                provider: "web".into(),
                observed_at: facts.source.observed_at,
                field: "article_action".into(),
                index: 0,
                version_of_record: false,
            }),
        });
    } else {
        session.close_article(lib)?;
    }
    let fact = Fact {
        source: Some(facts.source.clone()),
        value: Discovery {
            pdf: Some(Box::new(facts)),
            ..Default::default()
        },
    };
    lib.save_body_facts(db, task, fact.clone())?;
    paper.bibliography.discovery.push(fact);
    Ok(out)
}

impl Library {
    /// Discovery forwards observations only. Re-read inside the write
    /// transaction so a stale request cannot update a promoted record.
    pub(super) fn save_body_facts(
        &self,
        db: &mut Connection,
        task: &Acquisition,
        fact: crate::library::Fact<crate::library::Discovery>,
    ) -> Result<()> {
        use crate::library::{Metadata, Publication, metadata, read_paper};
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| self.problem(e))?;
        self.check_body_access(&tx, task)?;
        let mut paper = read_paper(&tx, task.paper_id).map_err(|e| self.problem(e))?;
        let record = Publication {
            source: fact.source.as_ref(),
            metadata: Metadata {
                discovery: Some(&fact.value),
                ..Default::default()
            },
            ..Default::default()
        };
        let changed = if let Some(draft) = paper
            .preprints
            .iter_mut()
            .find(|p| p.primary_identity == paper.primary_identity)
        {
            let book = draft.bibliography.clone();
            draft
                .bibliography
                .merge_observation(&paper.primary_identity, record);
            if draft.bibliography != book {
                draft
                    .save(&tx, task.paper_id)
                    .map_err(|e| self.problem(e))?;
                true
            } else {
                false
            }
        } else {
            metadata::supplement(&tx, &mut paper, record, None).map_err(|e| self.problem(e))?
        };
        if changed {
            tx.execute(
                "UPDATE papers SET revision=?1 WHERE paper_id=?2",
                params![Uuid::new_v4(), task.paper_id],
            )
            .map_err(|e| self.problem(e))?;
        }
        tx.commit().map_err(|e| self.problem(e))
    }
}

impl body::BodySession<'_> {
    pub(super) fn close_article(&mut self, lib: &Library) -> Result<()> {
        let Some(id) = self.article_task.take() else {
            return Ok(());
        };
        self.runtime.block_on(finish(self.host, id, lib))
    }
}

async fn finish(host: &BrowserClient, id: TaskId, lib: &Library) -> Result<()> {
    if host.finish_task(id).await.is_err() {
        let _ = host.cancel_task(id).await;
    }
    tokio::time::timeout(std::time::Duration::from_secs(30), host.wait_task_end(id))
        .await
        .ok()
        .and_then(|r| r.ok())
        .map(|_| ())
        .ok_or_else(|| Error::new(ErrorKind::Runtime, "无法确认正文页面已关闭", &lib.path))
}
