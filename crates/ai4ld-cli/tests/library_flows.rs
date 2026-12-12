mod common;

use ai4ld_core::library::{
    Admission, Library, Metadata, NativePreprint, Publication, PublicationType,
};
use common::Sandbox;
use serde_json::json;
use std::{env, fs, sync::Barrier, thread};

const APP: &str = "Library/Application Support/AI4ld";
const ARXIV: &str = "2401.10001v2";
const DOI: &str = "10.1234/article";

fn draft() -> Publication<'static> {
    Publication {
        title: Some("预印本"),
        preprint: Some(NativePreprint::Arxiv(ARXIV)),
        ..Default::default()
    }
}

fn article() -> Publication<'static> {
    Publication {
        metadata: Metadata {
            publication_type: Some(PublicationType::Journal),
            ..Default::default()
        },
        title: Some("正式版"),
        doi: Some(DOI),
        ..Default::default()
    }
}

fn create(lib: &Library, record: Publication<'_>) -> String {
    let Admission::Created(paper) = lib.admit(record).unwrap() else {
        panic!("expected a new paper")
    };
    paper.paper_id.to_string()
}

fn prepare_edit<'a>(s: &Sandbox, cwd: &str, id: &'a str, text: &str) -> [&'a str; 8] {
    let base = s.json(cwd, &["library", "note", "read", id, "--base"]);
    fs::write(s.path(cwd).join("base.json"), base.to_string()).unwrap();
    fs::write(s.path(cwd).join("draft.md"), text).unwrap();
    [
        "library",
        "note",
        "save",
        id,
        "--base",
        "base.json",
        "--proposed",
        "draft.md",
    ]
}

#[test]
fn concurrent_promotion_and_note_save_preserve_both_changes() {
    const WORKER: &str = "AI4LD_PROMOTION_WORKER";
    if env::var_os(WORKER).is_some() {
        Library::in_app_dir(&env::current_dir().unwrap())
            .admit(article())
            .unwrap();
        return;
    }

    let s = Sandbox::new();
    let lib = Library::in_app_dir(&s.path(APP));
    let id = create(
        &lib,
        Publication {
            published_dois: &[DOI],
            ..draft()
        },
    );
    s.failure(".", &["library", "show", DOI], "paper_not_found");
    let initial = prepare_edit(&s, ".", &id, "原有批注");
    assert_eq!(s.json(".", &initial)["status"], "saved");
    let text = "原有批注\n\n复核了附录中的证明。\n";
    let save = prepare_edit(&s, ".", &id, text);

    let exe = env::current_exe().unwrap();
    let mut promotion = s.command(exe.to_str().unwrap(), APP);
    promotion.env(WORKER, "1").args([
        "--exact",
        "concurrent_promotion_and_note_save_preserve_both_changes",
    ]);
    let gate = Barrier::new(2);
    thread::scope(|scope| {
        scope.spawn(|| {
            gate.wait();
            let result = promotion.output().unwrap();
            assert!(result.status.success(), "{result:?}");
        });
        gate.wait();
        assert_eq!(s.json(".", &save)["status"], "saved");
    });

    let detail = s.json(".", &["library", "show", ARXIV]);
    assert_eq!(detail, s.json(".", &["library", "show", DOI]));
    assert_eq!(detail["paper_id"], id);
    assert_eq!(detail["title"], "正式版");
    assert_eq!(detail["primary_identity"], json!({"doi": DOI}));
    assert_eq!(
        s.cli(".", &["library", "note", "read", &id]).stdout,
        text.as_bytes()
    );
}

#[test]
fn late_relation_keeps_each_paper_and_its_own_note() {
    let s = Sandbox::new();
    let lib = Library::in_app_dir(&s.path(APP));
    let preprint = create(&lib, draft());
    let published = create(&lib, article());
    assert_ne!(preprint, published);
    let papers = [
        (ARXIV, &preprint, "预印本的引理需要补充条件。"),
        (DOI, &published, "正式版已补齐条件。\n"),
    ];
    for (_, id, text) in papers {
        let save = prepare_edit(&s, ".", id, text);
        assert_eq!(s.json(".", &save)["status"], "saved");
    }

    let relation = Publication {
        published_dois: &[DOI],
        ..draft()
    };
    assert!(matches!(
        lib.admit(relation).unwrap(),
        Admission::Conflict(_)
    ));

    for (key, id, text) in papers {
        assert_eq!(s.json(".", &["library", "show", key])["paper_id"], *id);
        assert_eq!(
            s.json(".", &["library", "note", "read", id, "--base"]),
            json!({"paper_id": id, "markdown": text})
        );
    }
}

#[test]
fn another_project_recovers_the_note_and_first_posting_after_promotion() {
    use ai4ld_core::library::{EventDate, EventKind, Observation, PublicationEvent};

    let s = Sandbox::new();
    let lib = Library::in_app_dir(&s.path(APP));
    s.json(".", &["project", "create", "A"]);
    let a = "Research/A/main";
    let arxiv = "2401.10001v1";
    let id = create(
        &lib,
        Publication {
            preprint: Some(NativePreprint::Arxiv(arxiv)),
            source: Some(&Observation {
                provider: "arxiv".into(),
                record_id: arxiv.into(),
                observed_at: 1710000000000,
            }),
            metadata: Metadata {
                dates: &[PublicationEvent {
                    date: EventDate::Day(2024, 1, 18),
                    raw: "2024-01-18".into(),
                    label: "published".into(),
                    kind: EventKind::Posted,
                    native: true,
                    revision: Some(1),
                    first_version: true,
                }],
                ..Default::default()
            },
            ..draft()
        },
    );
    let text = "预印本第 3 页给出了可复用的证明。\n";
    let save = prepare_edit(&s, a, &id, text);
    assert_eq!(s.json(a, &save)["status"], "saved");

    s.json(".", &["project", "create", "B"]);
    let b = "Research/B/main";
    let formal = Publication {
        has_preprints: &["10.48550/arXiv.2401.10001"],
        source: Some(&Observation {
            provider: "crossref".into(),
            record_id: DOI.into(),
            observed_at: 1750000000000,
        }),
        metadata: Metadata {
            dates: &[PublicationEvent {
                date: EventDate::Month(2025, 3),
                raw: "[2025,3]".into(),
                label: "published-print".into(),
                kind: EventKind::Published,
                native: true,
                revision: None,
                first_version: false,
            }],
            ..article().metadata
        },
        ..article()
    };
    assert!(matches!(
        lib.admit(formal).unwrap(),
        Admission::Promoted { .. }
    ));

    let detail = s.json(b, &["library", "show", arxiv]);
    assert_eq!(detail, s.json(b, &["library", "show", DOI]));
    assert_eq!(detail["paper_id"], id);
    assert_eq!(detail["title"], "正式版");
    assert_eq!(
        detail["bibliography"]["title_source"]["provider"],
        "crossref"
    );
    assert_eq!(
        s.cli(b, &["library", "note", "read", &id]).stdout,
        text.as_bytes()
    );

    let timeline = &detail["timeline"];
    assert_eq!(timeline["publication_date"], json!({"month": [2025, 3]}));
    assert_eq!(timeline["first_public"], json!({"day": [2024, 1, 18]}));
    let selected = timeline["assessments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["first_public"] == "selected")
        .unwrap();
    assert_eq!(selected["version"], json!({"arxiv":"2401.10001"}));
    assert_eq!(selected["publication_date"], "other_version");
    let index = selected["index"].as_u64().unwrap() as usize;
    let fact = &detail["preprints"][0]["bibliography"]["dates"][index];
    assert_eq!(fact["source"]["provider"], "arxiv");
    assert_eq!(fact["source"]["record_id"], arxiv);
    assert_eq!(fact["event"]["label"], "published");
    assert_eq!(fact["event"]["revision"], 1);
}
