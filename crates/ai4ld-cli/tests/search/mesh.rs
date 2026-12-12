use super::*;

fn base(session: &str) -> [&str; 7] {
    [
        "search",
        "concept",
        session,
        "--provider",
        "mesh",
        "--vocabulary",
        "descriptor",
    ]
}

#[test]
fn mesh_guide_validation_and_ipc_cancellation() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let help = String::from_utf8(s.cli(".", &["search", "concept", "--help"]).stdout).unwrap();
    let guide = s.json(".", &["search", "guide"]);
    let entry = guide
        .as_array()
        .unwrap()
        .iter()
        .find(|g| {
            g["kind"] == "concept" && g["provider"] == "mesh" && g["vocabulary"] == "descriptor"
        })
        .unwrap();
    for word in ["MeSH", "D001249", "50", "PubMed"] {
        assert!(help.contains(word) && entry.to_string().contains(word));
    }
    for (p, v) in [
        ("mesh", "keyword"),
        ("openalex", "descriptor"),
        ("pubmed", "descriptor"),
    ] {
        s.expect_exit(
            ".",
            &[
                "search",
                "concept",
                session,
                "--provider",
                p,
                "--vocabulary",
                v,
                "--prefix",
                "pain",
            ],
            2,
        );
    }
    for bad in [
        "Q000097",
        "M0001885",
        "D123",
        "D0000000",
        "http://id.nlm.nih.gov/mesh/D001249.json",
        "https://openalex.org/D001249",
        "https://id.nlm.nih.gov/mesh/D001249?key=x",
    ] {
        s.failure(
            ".",
            &[base(session).as_slice(), &["--id", bad]].concat(),
            "invalid_query",
        );
    }
    s.failure(
        ".",
        &[
            base(session).as_slice(),
            &["--prefix", "pain", "--limit", "51"],
        ]
        .concat(),
        "invalid_query",
    );
    assert_eq!(s.json(".", &["search", "history", session]), json!([]));
    assert!(!s.path(".ai4ld/exec.sock").exists());
    hold_for_cancel(&s);
    let queued = s.json(
        ".",
        &[
            base(session).as_slice(),
            &["--prefix", "pain", "--background"],
        ]
        .concat(),
    );
    let id = queued["search_id"].as_str().unwrap();
    s.json(".", &["search", "cancel", id]);
    let done = s.json(".", &["search", "wait", id]);
    assert_eq!(done["state"], "cancelled");
    assert_eq!(done["first_problem"], json!({"transport":"cancelled"}));
}

#[test]
fn offline_mesh_and_pubmed_have_distinct_history_and_reject_late_results_after_deletion() {
    use ai4ld_core::provider::{delayed_sample, delayed_sequence};
    let s = RunSandbox::new();
    let app = s.path("Library/Application Support/AI4ld");
    let cwd = "Research/study/main";
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let uid = session.parse().unwrap();
    // Reduced historical NLM MeSH sample. The article is synthetic.
    let query = serde_json::from_value(
        json!({"kind":"concept","vocabulary":"descriptor","target":{"id":"D012984"}}),
    )
    .unwrap();
    let descriptor=br#"{"@id":"http://id.nlm.nih.gov/mesh/D012984","label":{"@value":"Software"},"preferredTerm":"http://id.nlm.nih.gov/mesh/T038267","preferredConcept":"http://id.nlm.nih.gov/mesh/M0020123","broaderDescriptor":"http://id.nlm.nih.gov/mesh/D003205","treeNumber":"http://id.nlm.nih.gov/mesh/L01.224.900"}"#;
    let details=br#"{"descriptor":"http://id.nlm.nih.gov/mesh/D012984","terms":[{"resource":"http://id.nlm.nih.gov/mesh/T038267","label":"Software","preferred":true}],"qualifiers":[{"resource":"http://id.nlm.nih.gov/mesh/Q000145","label":"classification"}],"seealso":[]}"#;
    let concept =
        br#"{"@id":"http://id.nlm.nih.gov/mesh/M0020123","scopeNote":{"@value":"Sample scope."}}"#;
    let narrower = br#"{"head":{"vars":["descriptor","narrower"]},"results":{"bindings":[]}}"#;
    let terms = delayed_sequence(
        &app,
        uid,
        query,
        &[descriptor, details, concept],
        narrower,
        || {},
    )
    .unwrap()
    .search_id
    .to_string();
    assert_eq!(s.json(cwd, &["search", "candidates", session]), json!([]));
    assert_eq!(s.json(cwd, &["search", "results", &terms]), json!([]));
    let original = s.json(cwd, &["search", "terms", &terms]);
    assert_eq!(original[0]["scope_note"], "Sample scope.");
    assert_eq!(original[0]["qualifiers"][0]["label"], "classification");

    let expression = "\"Software\"[MeSH Terms] AND testing[ti]";
    let pubmed = serde_json::from_value(
        json!({"kind":"pubmed_keyword","search":expression,"issn":["1940-6029"]}),
    )
    .unwrap();
    let ids=br#"{"esearchresult":{"count":"1","retstart":"0","retmax":"1","idlist":["123"],"webenv":"fixture","querykey":"1"}}"#;
    let article=br#"<PubmedArticleSet><PubmedArticle><MedlineCitation><PMID>123</PMID>
        <Article><Journal><ISSN>1940-6029</ISSN><Title>Example</Title></Journal><ArticleTitle>Testing tools</ArticleTitle></Article>
        <MeshHeadingList><MeshHeading><DescriptorName UI="D012984" MajorTopicYN="Y">Software</DescriptorName></MeshHeading></MeshHeadingList>
        </MedlineCitation></PubmedArticle></PubmedArticleSet>"#;
    let papers = delayed_sequence(&app, uid, pubmed, &[ids], article, || {})
        .unwrap()
        .search_id
        .to_string();
    let history = s.json(".", &["search", "history", session]);
    assert_eq!(history.as_array().unwrap().len(), 2);
    assert_eq!(history[0]["provider"], "mesh");
    assert_eq!(history[1]["provider"], "pubmed");
    assert_eq!(
        s.json(cwd, &["search", "show", &papers])["query"]["search"],
        expression
    );
    let rows = s.json(cwd, &["search", "results", &papers]);
    let paper = s.json(
        ".",
        &["search", "result", rows[0]["result_id"].as_str().unwrap()],
    );
    let heading = &paper["evidence"]["discovery"]["mesh"][0];
    assert_eq!(heading["descriptor"]["ui"], "D012984");
    assert_eq!(heading["qualifiers"], json!([]));
    assert_eq!(s.json(".", &["search", "terms", &terms]), original);

    let prefix = serde_json::from_value(
        json!({"kind":"concept","vocabulary":"descriptor","target":{"prefix":"Softw"}}),
    )
    .unwrap();
    let late = delayed_sample(
        &app,
        uid,
        prefix,
        br#"[{"resource":"http://id.nlm.nih.gov/mesh/D012984","label":"Software"}]"#,
        || {
            s.json(cwd, &["search", "session", "delete", session]);
        },
    );
    assert!(late.is_err());
    assert_eq!(s.json(".", &["search", "session", "list"]), json!([]));
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
#[ignore = "anonymous NLM MeSH Lookup, RDF and SPARQL"]
fn online_mesh_asthma_descriptor_and_direct_children() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    let prefix = s.json(
        ".",
        &[
            base(session).as_slice(),
            &["--prefix", "Asthma", "--limit", "2"],
        ]
        .concat(),
    );
    let suggestions = s.json(
        ".",
        &["search", "terms", prefix["search_id"].as_str().unwrap()],
    );
    let chosen = suggestions
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "D001249")
        .unwrap();
    let detail = s.json(
        ".",
        &[
            base(session).as_slice(),
            &["--id", chosen["uri"].as_str().unwrap(), "--background"],
        ]
        .concat(),
    );
    let id = detail["search_id"].as_str().unwrap();
    let done = s.json(".", &["search", "wait", id]);
    let terms = s.json("Research/study/main", &["search", "terms", id]);
    let item = &terms[0];
    assert_eq!(
        done["state"], "completed",
        "{done} {:?}",
        item["incomplete_fields"]
    );
    assert_eq!(chosen["label"], item["label"]);
    assert_eq!(item["id"], "D001249");
    assert!(item["scope_note"].as_str().unwrap().contains("bronchial"));
    assert!(
        item["aliases"]
            .as_array()
            .unwrap()
            .contains(&json!("Bronchial Asthma"))
    );
    assert!(
        item["qualifiers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["label"] == "blood")
    );
    assert!(
        item["narrower"]
            .as_array()
            .unwrap()
            .contains(&json!("http://id.nlm.nih.gov/mesh/D055963"))
    );
    assert!(item["broader"][0].is_string());
    assert!(item["tree_numbers"][0].is_string());
    assert_eq!(
        s.json(".", &["search", "history", session])
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(s.json(".", &["search", "candidates", session]), json!([]));
}

#[test]
fn mesh_synchronous_cooling_is_reported_and_keeps_history_without_credentials() {
    let s = RunSandbox::new();
    let created = s.json(".", &["search", "session", "create"]);
    let session = created["session_id"].as_str().unwrap();
    fs::write(
        s.path("Library/Application Support/AI4ld/private"),
        "credentials unavailable",
    )
    .unwrap();
    network::cool_services(&s, std::time::Duration::from_secs(3600));
    let failure = s.failure(
        ".",
        &[base(session).as_slice(), &["--id", "D001249"]].concat(),
        "search_failed",
    );
    let id = failure["search_id"].as_str().unwrap();
    let summary = s.json("Research/study/main", &["search", "show", id]);
    assert_eq!(
        summary["first_problem"],
        json!({"transport":"service_limit"})
    );
    assert_eq!(summary["query"]["target"]["id"], "D001249");
    assert_eq!(s.json(".", &["search", "terms", id]), json!([]));
}
