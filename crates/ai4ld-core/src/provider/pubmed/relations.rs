use super::*;
use crate::provider::{opencitations::Direction, pages::Relation};
use roxmltree::Node;

pub(crate) struct Relations {
    seed: String,
    window: usize,
    direction: &'static str,
    limit: Option<u64>,
    name: &'static str,
}

impl Relations {
    pub(crate) fn new(
        raw: &str,
        direction: Option<Direction>,
        limit: Option<u64>,
    ) -> Result<Self, Failure> {
        let Some(Identifier::Pmid(seed)) = pmid(raw).filter(|_| limit != Some(0)) else {
            return Err(Failure::InvalidRequest);
        };
        let (name, direction, window) = match direction {
            Some(Direction::References) => ("pubmed_pubmed_refs", "outgoing", 5000),
            None => ("pubmed_pubmed", "similar", 500),
            Some(Direction::Citations) => ("pubmed_pubmed_citedin", "incoming", 5000),
        };
        Ok(Self {
            seed,
            window,
            name,
            direction,
            limit,
        })
    }

    pub(crate) async fn fetch(
        &self,
        client: &Coordinator,
        wait: Wait,
        emit: &mut EmitRelations<'_>,
    ) -> crate::Result<Vec<Group>> {
        let body = Utility::Link {
            seed: self.seed.clone(),
            name: self.name,
        }
        .execute(client, wait.clone())
        .await;
        let mut group = Group {
            provider: "pubmed".into(),
            filter: Some(self.name.into()),
            observed_at: now(),
            retrieved: 0,
            total: None,
            limited: false,
            relevance_paging_risk: false,
            targets: vec![],
            problems: vec![],
        };
        let links = match body.and_then(|b| self.read(&b)) {
            Err(p) => {
                group.problems.push(p);
                return Ok(vec![group]);
            }
            Ok(links) => links,
        };
        // The native link window includes the seed in ranked recommendations.
        let at_window = links.len() >= self.window;
        let links: Vec<_> = links
            .into_iter()
            .enumerate()
            .filter(|(_, id)| id.as_deref() != Some(&self.seed))
            .collect();
        let count = links.len() as u64;
        if at_window {
            group.problems.push(Problem::PossiblyTruncated);
        } else {
            group.total = Some(count);
        }
        group.retrieved = count;
        let take = self.limit.unwrap_or(count);
        group.limited = take < count;
        let mut facts: Vec<_> = links
            .into_iter()
            .take(take as usize)
            .map(|(index, id)| {
                let problem = if id.is_some() {
                    Problem::UnresolvedWork
                } else {
                    if !group.problems.contains(&Problem::MissingEndpoint) {
                        group.problems.push(Problem::MissingEndpoint);
                    }
                    Problem::MissingEndpoint
                };
                (
                    Relation {
                        group: 0,
                        page: 0,
                        index: index as u64,
                        basis: self.name.into(),
                        direction: self.direction.into(),
                        problem: Some(problem),
                        result_id: None,
                        native: RelationEvidence::Pubmed {
                            seed: self.seed.clone(),
                            pmid: id,
                        },
                    },
                    None,
                )
            })
            .collect();
        let mut page = Page {
            group: 0,
            index: 0,
            total: count,
            targets: vec![],
            observed_at: group.observed_at,
            rows: vec![],
        };
        emit(&page, &group, &mut facts)?;
        for (index, batch) in facts.chunks(100).enumerate() {
            let mut ids = Vec::new();
            for (fact, _) in batch {
                if let Some(id) = target(fact)
                    && !ids.contains(id)
                {
                    ids.push(id.clone())
                }
            }
            if ids.is_empty() {
                continue;
            }
            let result = Utility::Fetch(ids.join(","))
                .execute(client, wait.clone())
                .await;
            page.index = index;
            page.observed_at = now();
            let rows = verify_batch(
                result.and_then(|b| article::parse(&b, page.observed_at)),
                &ids,
                &mut group,
                Batch::Relations,
            );
            let mut resolved: Vec<_> = batch
                .iter()
                .filter_map(|(fact, _)| {
                    let id = target(fact)?;
                    let row = &rows[ids.iter().position(|s| s == id)?];
                    let mut fact = fact.clone();
                    fact.problem = row.problem;
                    Some((fact, row.evidence.is_some().then_some(row)))
                })
                .collect();
            emit(&page, &group, &mut resolved)?;
            if group
                .problems
                .contains(&Problem::Transport(Failure::Cancelled))
            {
                break;
            }
        }
        Ok(vec![group])
    }

    fn read(&self, body: &[u8]) -> Result<Vec<Option<String>>, Problem> {
        let doc = document(body, "eLinkResult")?;
        let set = one(doc.root_element(), "LinkSet").ok_or(Problem::InvalidResponse)?;
        if field(set, "DbFrom") != Some("pubmed")
            || one(set, "IdList").and_then(|list| field(list, "Id")) != Some(&self.seed)
        {
            return Err(Problem::UnexpectedSeed);
        }
        let mut links = vec![];
        for db in set.children().filter(Node::is_element) {
            if db.has_tag_name("DbFrom") || db.has_tag_name("IdList") {
                continue;
            }
            if !db.has_tag_name("LinkSetDb") {
                return Err(Problem::InvalidResponse);
            }
            if field(db, "DbTo") != Some("pubmed") || field(db, "LinkName") != Some(self.name) {
                return Err(Problem::InvalidResponse);
            }
            for node in db.children().filter(Node::is_element) {
                if node.has_tag_name("DbTo") || node.has_tag_name("LinkName") {
                    continue;
                }
                if !node.has_tag_name("Link") {
                    return Err(Problem::InvalidResponse);
                }
                links.push(
                    field(node, "Id")
                        .filter(|id| {
                            !id.is_empty()
                                && !id.starts_with('0')
                                && id.bytes().all(|b| b.is_ascii_digit())
                        })
                        .map(str::to_owned),
                );
            }
        }
        Ok(links)
    }
}
fn one<'a>(parent: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    let mut nodes = parent.children().filter(|n| n.has_tag_name(name));
    let node = nodes.next()?;
    nodes.next().is_none().then_some(node)
}
fn field<'a>(parent: Node<'a, 'a>, name: &str) -> Option<&'a str> {
    let field = one(parent, name)?;
    if field.children().any(|n| n.is_element()) {
        return None;
    }
    field.text().map(str::trim)
}

fn target(r: &Relation) -> Option<&String> {
    match &r.native {
        RelationEvidence::Pubmed { pmid, .. } => pmid.as_ref(),
        _ => None,
    }
}
