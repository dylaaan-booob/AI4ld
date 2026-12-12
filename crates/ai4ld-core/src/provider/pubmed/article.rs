use super::*;
use roxmltree::{Document, Node};

fn text(node: Node) -> Option<String> {
    let value = node
        .descendants()
        .filter(|n| n.is_text())
        .filter_map(|n| n.text())
        .collect::<String>();
    (!value.trim().is_empty()).then(|| value.trim().to_owned())
}
fn children<'a>(node: Node<'a, 'a>, name: &'static str) -> impl Iterator<Item = Node<'a, 'a>> {
    node.children().filter(move |n| n.has_tag_name(name))
}
fn child<'a>(node: Node<'a, 'a>, name: &'static str) -> Option<Node<'a, 'a>> {
    children(node, name).next()
}
fn field(node: Node, name: &'static str) -> Option<String> {
    text(child(node, name)?)
}

fn event(node: Node, label: &str, kind: EventKind) -> Option<PublicationEvent> {
    let y = field(node, "Year")?;
    let mut raw = y.clone();
    let year = y.parse().ok()?;
    let date = if let Some(m) = field(node, "Month") {
        raw.push_str(&format!(" {m}"));
        let month = m.parse().ok().or_else(|| {
            [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ]
            .iter()
            .position(|v| m.eq_ignore_ascii_case(v))
            .map(|i| i as u8 + 1)
        })?;
        if let Some(d) = field(node, "Day") {
            raw.push_str(&format!(" {d}"));
            EventDate::Day(year, month, d.parse().ok()?)
        } else {
            EventDate::Month(year, month)
        }
    } else {
        EventDate::Year(year)
    };
    date.valid().then(|| PublicationEvent {
        date,
        raw,
        kind,
        label: label.into(),
        native: true,
        revision: None,
        first_version: false,
    })
}

fn mesh(node: Node) -> Option<MeshTerm> {
    Some(MeshTerm {
        name: text(node)?,
        ui: node.attribute("UI").map(str::to_owned),
        major: match node.attribute("MajorTopicYN") {
            Some("Y") => Some(true),
            Some("N") => Some(false),
            _ => None,
        },
    })
}

fn author(n: Node) -> Option<String> {
    if let Some(team) = field(n, "CollectiveName") {
        return Some(team);
    }
    let parts = [
        field(n, "ForeName").or_else(|| field(n, "Initials")),
        field(n, "LastName"),
        field(n, "Suffix"),
    ];
    let name = parts.into_iter().flatten().collect::<Vec<_>>().join(" ");
    (!name.is_empty()).then_some(name)
}

fn reference(n: Node) -> Reference {
    let mut item = Reference {
        doi: None,
        pmid: None,
        text: field(n, "Citation"),
    };
    if let Some(list) = child(n, "ArticleIdList") {
        for id in children(list, "ArticleId") {
            let Some(value) = text(id) else { continue };
            match id.attribute("IdType") {
                Some("pubmed") if let Some(Identifier::Pmid(v)) = pmid(&value) => {
                    item.pmid = Some(v)
                }
                Some("doi") if let Some(Identifier::Doi(v)) = normalize_doi(&value) => {
                    item.doi = Some(v)
                }
                _ => (),
            }
        }
    }
    item
}

fn article(node: Node, at: u64) -> Option<Evidence> {
    let citation = child(node, "MedlineCitation")?;
    let article = child(citation, "Article")?;
    let id = field(citation, "PMID")?;
    if children(citation, "PMID").count() != 1 {
        return None;
    }
    let mut e = record(&id, at);
    e.lookups.insert(0, matched(Identifier::Pmid(id), "efetch"));
    let mut preprint = child(article, "PublicationTypeList").is_some_and(|list| {
        children(list, "PublicationType")
            .filter_map(text)
            .any(|t| t.eq_ignore_ascii_case("Preprint"))
    });
    if let Some(list) = child(citation, "CommentsCorrectionsList") {
        for link in children(list, "CommentsCorrections") {
            let Some(kind) = link.attribute("RefType") else {
                continue;
            };
            preprint |= kind.eq_ignore_ascii_case("PreprintOf");
            if let Some(Identifier::Pmid(target)) = field(link, "PMID").as_deref().and_then(pmid) {
                if kind.eq_ignore_ascii_case("PreprintIn") {
                    e.has_preprints.push(format!("pmid:{target}"));
                }
                e.relations.push(crate::library::Relation {
                    kind: kind.into(),
                    namespace: "pmid".into(),
                    target,
                });
            }
        }
    }
    e.publication_type = if preprint {
        Some(PublicationType::Preprint)
    } else if !e.has_preprints.is_empty()
        || child(article, "Journal").is_some()
        || child(article, "PublicationTypeList").is_some_and(|list| {
            children(list, "PublicationType")
                .filter_map(text)
                .any(|t| t.eq_ignore_ascii_case("Journal Article"))
        })
    {
        Some(PublicationType::Journal)
    } else {
        None
    };
    if let Some(data) = child(node, "PubmedData") {
        for list in children(data, "ArticleIdList") {
            for id in children(list, "ArticleId") {
                identity(&mut e, id.attribute("IdType")?, &text(id)?)?;
            }
        }
        for list in children(data, "ReferenceList") {
            e.discovery.references.extend(
                list.descendants()
                    .filter(|n| n.has_tag_name("Reference"))
                    .map(reference),
            );
        }
        for history in children(data, "History") {
            for date in children(history, "PubMedPubDate") {
                let Some(label) = date.attribute("PubStatus") else {
                    continue;
                };
                let kind = match label {
                    "accepted" => EventKind::Accepted,
                    "received" => EventKind::Received,
                    "epublish" | "aheadofprint" => EventKind::PublishedOnline,
                    "ppublish" => EventKind::Published,
                    "revised" => EventKind::Revised,
                    _ => continue,
                };
                e.dates
                    .extend(event(date, &format!("PubMedPubDate:{label}"), kind));
            }
        }
    }
    for location in children(article, "ELocationID") {
        if location.attribute("EIdType") == Some("doi")
            && location.attribute("ValidYN").unwrap_or("Y") == "Y"
        {
            identity(&mut e, "doi", &text(location)?)?;
        }
    }
    for date in children(article, "ArticleDate") {
        if date.attribute("DateType") == Some("Electronic") {
            e.dates.extend(event(
                date,
                "ArticleDate:Electronic",
                EventKind::PublishedOnline,
            ));
        }
    }
    if let Some(journal) = child(article, "Journal") {
        e.source_name = field(journal, "Title");
        if let Some(issue) = child(journal, "JournalIssue") {
            e.volume = field(issue, "Volume");
            e.issue = field(issue, "Issue");
            if let Some(date) = child(issue, "PubDate") {
                e.dates.extend(event(
                    date,
                    "JournalIssue:PubDate",
                    if preprint {
                        EventKind::Posted
                    } else {
                        EventKind::Published
                    },
                ));
            }
        }
        for value in [
            field(journal, "ISSN"),
            child(citation, "MedlineJournalInfo").and_then(|n| field(n, "ISSNLinking")),
        ]
        .into_iter()
        .flatten()
        .filter_map(|v| normalize_issn(&v))
        {
            if !e.issns.contains(&value) {
                e.issns.push(value)
            }
        }
    }
    e.title = field(article, "ArticleTitle");
    if let Some(list) = child(article, "AuthorList") {
        e.authors = children(list, "Author").map(author).collect();
        if list.attribute("CompleteYN") == Some("N") || e.authors.iter().any(Option::is_none) {
            e.discovery.partial_authors = e.authors.clone();
        }
    }
    if let Some(parts) = child(article, "Abstract") {
        let abstract_text = children(parts, "AbstractText")
            .filter_map(|n| {
                let value = text(n)?;
                Some(match n.attribute("Label") {
                    Some(label) => format!("{label}: {value}"),
                    None => value,
                })
            })
            .collect::<Vec<_>>()
            .join("\n");
        e.abstract_text = (!abstract_text.is_empty()).then_some(abstract_text);
    }
    e.pages = child(article, "Pagination").and_then(|n| field(n, "MedlinePgn"));
    for list in children(citation, "KeywordList") {
        e.keywords
            .extend(children(list, "Keyword").filter_map(text));
    }
    for list in children(citation, "MeshHeadingList") {
        e.discovery
            .mesh
            .extend(children(list, "MeshHeading").filter_map(|n| {
                Some(MeshHeading {
                    descriptor: mesh(child(n, "DescriptorName")?)?,
                    qualifiers: children(n, "QualifierName").filter_map(mesh).collect(),
                })
            }));
    }
    Some(e)
}
pub(super) type ArticleRow = (Option<String>, Option<Evidence>);

pub(super) fn parse(body: &[u8], at: u64) -> Result<Vec<ArticleRow>, Problem> {
    let xml = std::str::from_utf8(body).map_err(|_| Problem::InvalidResponse)?;
    let doc = Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(|_| Problem::InvalidResponse)?;
    let root = doc.root_element();
    if !root.has_tag_name("PubmedArticleSet") {
        return Err(Problem::InvalidResponse);
    }
    for node in root.descendants().filter(Node::is_element) {
        match node.tag_name().name().to_ascii_lowercase().as_str() {
            "error" | "errorlist" => return Err(Problem::EntrezError),
            "warning" | "warninglist" => return Err(Problem::EntrezWarning),
            _ => (),
        }
    }
    Ok(root
        .children()
        .filter(Node::is_element)
        .map(|node| {
            if !node.has_tag_name("PubmedArticle") {
                return (None, None);
            }
            let key = child(node, "MedlineCitation").and_then(|n| field(n, "PMID"));
            (key, article(node, at))
        })
        .collect())
}
