mod common;
#[allow(dead_code)]
#[path = "common/run.rs"]
mod run;
use run::RunSandbox;
use serde_json::json;
use std::{fs, path::Path};

const APP: &str = "Library/Application Support/AI4ld";
const PROJECT: &str = "Research/study/main";

fn select(s: &RunSandbox) -> String {
    let session = s.json(".", &["search", "session", "create"]);
    let session = session["session_id"].as_str().unwrap();
    ai4ld_core::provider::crossref_sample(&s.path(APP), session.parse().unwrap());
    let candidates = s.json(".", &["search", "candidates", session]);
    let id = candidates[0]["candidate_id"].as_str().unwrap();
    fs::write(s.path(APP).join("private"), "blocked").unwrap();
    let selected = s.json(PROJECT, &["search", "select", session, id]);
    let paper = selected[0]["paper_id"].as_str().unwrap();
    assert!(
        s.json(".", &["library", "show", paper, "--abstract"])["bibliography"]["abstract_text"]
            .is_null()
    );
    paper.to_owned()
}

#[test]
fn local_body_survives_source_move_and_restart_across_projects() {
    let s = RunSandbox::new();
    let paper = select(&s);
    s.json(".", &["project", "create", "replication"]);
    let mut bytes = b"%PDF-".to_vec();
    bytes.resize(1_048_576, 0xaa);
    let file = "正文.dat";
    let source = s.path(PROJECT).join(file);
    fs::write(&source, &bytes).unwrap();
    let body = s.json(
        ".",
        &[
            "-C",
            PROJECT,
            "material",
            "import",
            &paper,
            "body",
            file,
            "--version",
            "作者稿 v1",
        ],
    );
    assert_eq!(body["paper_id"], paper);
    assert_eq!(body["kind"], "body");
    assert_eq!(body["filename"], file);
    assert_eq!(body["version"], "作者稿 v1");
    assert_eq!(body["acquisition"], "import");
    assert_eq!(body["is_pdf"], true);
    assert_eq!(body["availability"], "available");
    assert!(body["source"].is_null());
    assert_ne!(body["material_id"], body["original_id"]);
    assert!(!body["material_id"].as_str().unwrap().is_empty());
    assert!(!body["original_id"].as_str().unwrap().is_empty());
    let path = Path::new(body["path"].as_str().unwrap());
    assert!(path.starts_with(s.path(APP)));
    assert_eq!(fs::read(&source).unwrap(), bytes);
    fs::rename(&source, s.path("moved")).unwrap();
    s.wait_for_exit();
    let list = s.json("Research/replication/main", &["material", "list", &paper]);
    assert_eq!(
        list,
        json!({"paper_id":paper,"has_note":false,"items":[body]})
    );
    assert_eq!(fs::read(path).unwrap(), bytes);
    assert!(!s.path(".ai4ld/exec.sock").exists());
    let receipt = s.json(".", &["material", "body", &paper]);
    let reuse = s.json(
        PROJECT,
        &[
            "material",
            "wait",
            receipt["acquisition_id"].as_str().unwrap(),
        ],
    );
    assert_eq!(reuse["reused"], true);
    assert_eq!(reuse["transfer"], "not_started");
    assert_eq!(reuse["material"], body);
    assert_eq!(s.json(".", &["material", "body", &paper, "--wait"]), body);
}

#[test]
fn supplements_use_actual_bytes_and_body_requires_only_the_pdf_prefix() {
    let s = RunSandbox::new();
    let paper = select(&s);
    let examples = [
        ("table.pdf", b"i,val\n1,2".as_slice(), false),
        ("appendix.csv", b"%PDF-", true),
        ("code.py", b"print(42)", false),
        ("notes.docx", b"PK\x03\x04notes", false),
        ("raw.zip", b"PK\x03\x04raw", false),
        ("tiny.pdf", b"%PDF", false),
    ];
    let mut expected = vec![];
    for (file, bytes, pdf) in examples {
        fs::write(s.path(file), bytes).unwrap();
        if !pdf {
            s.failure(
                ".",
                &["material", "import", &paper, "body", file],
                "invalid_body",
            );
        }
        let item = s.json(".", &["material", "import", &paper, "supplement", file]);
        assert_eq!(item["is_pdf"], pdf);
        assert_eq!(item["version"], json!(null));
        assert_eq!(item["kind"], "supplement");
        assert_eq!(fs::read(item["path"].as_str().unwrap()).unwrap(), bytes);
        expected.push(item);
    }
    let body = s.json(".", &["material", "import", &paper, "body", "appendix.csv"]);
    assert_eq!(body["is_pdf"], true);
    expected.insert(0, body);
    s.failure(
        ".",
        &["material", "import", &paper, "supplement", "."],
        "material_copy_failed",
    );
    assert_eq!(
        s.json(".", &["material", "list", &paper])["items"],
        json!(expected)
    );
}

#[test]
fn concurrent_imports_choose_one_body_and_retain_each_supplement() {
    use std::thread;
    let s = RunSandbox::new();
    let paper = select(&s);
    fs::write(s.path("source"), b"%PDF-01").unwrap();
    let import = |kind| {
        s.command(env!("CARGO_BIN_EXE_ai4ld"), ".")
            .args(["material", "import", &paper, kind, "source"])
            .output()
            .unwrap()
    };
    let (a, b, c, d) = thread::scope(|scope| {
        let a = scope.spawn(|| import("body"));
        let b = scope.spawn(|| import("supplement"));
        let c = scope.spawn(|| import("supplement"));
        (
            import("body"),
            a.join().unwrap(),
            b.join().unwrap(),
            c.join().unwrap(),
        )
    });
    let (winner, loser) = if a.status.success() { (a, b) } else { (b, a) };
    assert!(winner.status.success() && c.status.success() && d.status.success());
    assert_eq!(loser.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&loser.stderr).unwrap();
    assert!(
        matches!(
            error["code"].as_str(),
            Some("body_exists" | "material_busy")
        ),
        "{error}"
    );
    s.failure(
        ".",
        &["material", "import", &paper, "body", "source"],
        "body_exists",
    );
    let items = s.json(".", &["material", "list", &paper]);
    let items = items["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(
        items[0],
        serde_json::from_slice::<serde_json::Value>(&winner.stdout).unwrap()
    );
    assert_ne!(items[1]["material_id"], items[2]["material_id"]);
    assert_ne!(items[1]["path"], items[2]["path"]);
    assert!(
        items
            .iter()
            .all(|i| fs::read(i["path"].as_str().unwrap()).unwrap() == b"%PDF-01")
    );
}

#[test]
fn deletion_requires_new_authorization_and_preserves_foreign_files() {
    let s = RunSandbox::new();
    let paper = select(&s);
    let preview = || s.json(".", &["library", "delete-preview", &paper]);
    let previous = preview();
    fs::write(s.path("data"), b"%PDF-01").unwrap();
    let body = s.json(".", &["material", "import", &paper, "body", "data"]);
    let extra = s.json(".", &["material", "import", &paper, "supplement", "data"]);
    let path = Path::new(body["path"].as_str().unwrap());
    let other = Path::new(extra["path"].as_str().unwrap());
    s.expect_exit(
        ".",
        &[
            "library",
            "delete",
            &paper,
            "--authorized-revision",
            previous["revision"].as_str().unwrap(),
        ],
        4,
    );
    let reviewed = preview();
    assert_eq!(reviewed["materials"], json!([body, extra]));
    fs::rename(other, s.path("displaced")).unwrap();
    fs::write(other, "unrelated").unwrap();
    let list = s.json(".", &["material", "list", &paper]);
    assert_eq!(list["items"][1]["availability"], "changed");
    assert!(list["items"][1]["path"].is_null());
    let result = s.cli(
        ".",
        &[
            "library",
            "delete",
            &paper,
            "--authorized-revision",
            reviewed["revision"].as_str().unwrap(),
        ],
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&result.stderr).unwrap()["code"],
        "material_cleanup_failed"
    );
    assert!(!path.exists());
    assert_eq!(fs::read(other).unwrap(), b"unrelated");
    assert_eq!(fs::read(s.path("data")).unwrap(), b"%PDF-01");
    s.failure(".", &["material", "list", &paper], "paper_not_found");
}

#[test]
fn separate_papers_keep_independent_originals_and_notes_when_one_copy_is_missing() {
    use ai4ld_core::library::{Admission, Library, Publication};
    use std::os::unix::fs::MetadataExt;
    let s = RunSandbox::new();
    let first = select(&s);
    let Admission::Created(other) = Library::in_app_dir(&s.path(APP))
        .admit(Publication {
            title: Some("Other"),
            doi: Some("10.1234/other"),
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let second = other.paper_id.to_string();
    fs::write(s.path("sample.pdf"), b"%PDF-").unwrap();
    let import = |paper: &str| s.json(".", &["material", "import", paper, "body", "sample.pdf"]);
    let a = import(&first);
    let b = import(&second);
    let p = Path::new(a["path"].as_str().unwrap());
    let q = Path::new(b["path"].as_str().unwrap());
    assert_ne!(
        fs::metadata(p).unwrap().ino(),
        fs::metadata(q).unwrap().ino()
    );
    let base = s.json(".", &["library", "note", "read", &first, "--base"]);
    fs::write(s.path("base"), base.to_string()).unwrap();
    fs::write(s.path("note"), "Reading").unwrap();
    s.json(
        ".",
        &[
            "library",
            "note",
            "save",
            &first,
            "--base",
            "base",
            "--proposed",
            "note",
        ],
    );
    fs::remove_file(p).unwrap();
    let list = s.json(PROJECT, &["material", "list", &first]);
    assert_eq!(list["has_note"], true);
    assert_eq!(list["items"][0]["availability"], "missing");
    assert_eq!(list["items"][0]["original_id"], a["original_id"]);
    assert_eq!(list["items"][0]["path"], json!(null));
    assert_eq!(
        s.cli(PROJECT, &["library", "note", "read", &first]).stdout,
        b"Reading"
    );
    assert_eq!(
        s.json(".", &["material", "list", &second])["items"],
        json!([b])
    );
    assert_eq!(fs::read(q).unwrap(), b"%PDF-");
    s.failure(
        ".",
        &["material", "import", &first, "body", "sample.pdf"],
        "body_exists",
    );
    s.failure(
        ".",
        &["-C", "absent", "material", "list", &first],
        "invalid_directory",
    );
}

#[test]
fn background_receipt_wait_and_restart_identify_the_same_import() {
    let s = RunSandbox::new();
    let paper = select(&s);
    fs::write(s.path("source"), b"%PDF-01").unwrap();
    let receipt = s.json(
        ".",
        &[
            "material",
            "import",
            &paper,
            "body",
            "source",
            "--background",
        ],
    );
    let id = receipt["acquisition_id"].as_str().unwrap();
    let result = s.json(PROJECT, &["material", "wait", id]);
    assert_eq!(result["state"], "succeeded");
    assert_eq!(result["transfer"], "completed");
    assert_eq!(result["writer_closed"], true);
    assert_eq!(result["bytes"], 7);
    assert_eq!(result["total"], 7);
    assert_eq!(
        result["material"],
        s.json(".", &["material", "list", &paper])["items"][0]
    );
    s.wait_for_exit();
    assert_eq!(s.json(".", &["material", "status", id]), result);
    assert!(!s.path(".ai4ld/exec.sock").exists());
}

#[test]
fn cancellation_before_and_after_the_last_bytes_waits_for_the_writer() {
    use ai4ld_core::library::{
        Library,
        material::{Import, Kind, Target},
    };
    let s = RunSandbox::new();
    let paper = select(&s);
    let lib = Library::in_app_dir(&s.path(APP));
    let file = s.path("source");
    fs::write(&file, b"%PDF-12").unwrap();
    for late in [false, true] {
        let mut id = String::new();
        let result = lib.import_material(
            Import {
                target: Target::New {
                    paper_id: paper.parse().unwrap(),
                    kind: Kind::Body,
                },
                file: file.clone(),
                version: None,
            },
            |n, total| {
                if late != (n == total) {
                    return;
                }
                let preview = s.json(".", &["library", "delete-preview", &paper]);
                id = preview["acquisitions"][0]["acquisition_id"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                assert_eq!(s.json(".", &["material", "cancel", &id])["accepted"], true);
                let pending = s.json(PROJECT, &["material", "status", &id]);
                assert_eq!(pending["cancel_requested"], true);
                assert_eq!(pending["settled"], false);
                assert_eq!(pending["writer_closed"], false);
                assert_eq!(pending["bytes"], n);
                assert!(pending["material"].is_null());
            },
        );
        let done = s.json(".", &["material", "wait", &id]);
        assert_eq!(done["writer_closed"], true);
        assert_eq!(done["settled"], true);
        assert_eq!(done["cancel_requested"], true);
        assert_eq!(s.json(".", &["material", "cancel", &id])["accepted"], false);
        if late {
            assert_eq!(done["state"], "succeeded");
            assert_eq!(done["material"], json!(result.unwrap().value));
        } else {
            assert!(result.is_err());
            assert_eq!(done["state"], "cancelled");
            assert_eq!(done["transfer"], "cancelled");
            assert_eq!(done["bytes"], 5);
            assert_eq!(
                s.json(".", &["material", "list", &paper])["items"],
                json!([])
            );
        }
    }
}

#[allow(dead_code)]
#[path = "common/network.rs"]
mod network;
#[allow(dead_code)]
#[path = "common/providers.rs"]
mod providers;

#[test]
fn missing_import_receipt_does_not_repeat_the_copy() {
    let s = RunSandbox::new();
    let paper = select(&s);
    s.wait_for_exit();
    fs::write(s.path("data"), "supplement").unwrap();
    let mut runtime = network::service(&s);
    let (client, incoming) = network::intercept(
        &s,
        &[
            "material",
            "import",
            &paper,
            "supplement",
            "data",
            "--background",
        ],
        || {},
    );
    drop(incoming);
    let output = client.wait_with_output().unwrap();
    assert!(runtime.wait().unwrap().success());
    assert!(output.status.success(), "{output:?}");
    let receipt: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let task = s.json(
        ".",
        &[
            "material",
            "wait",
            receipt["acquisition_id"].as_str().unwrap(),
        ],
    );
    assert_eq!(task["delivery"], "accepted");
    assert_eq!(
        s.json(".", &["material", "list", &paper])["items"],
        json!([task["material"]])
    );
}

#[test]
fn blocked_delivery_records_the_failure_without_reserving_the_body() {
    use std::os::unix::fs::PermissionsExt;
    let s = RunSandbox::new();
    let paper = select(&s);
    s.wait_for_exit();
    fs::write(s.path("source"), b"%PDF-").unwrap();
    let runtime = s.path(".ai4ld");
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o755)).unwrap();
    let failure = s.failure(
        ".",
        &[
            "material",
            "import",
            &paper,
            "body",
            "source",
            "--background",
        ],
        "runtime_error",
    );
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
    let id = failure["acquisition_id"].as_str().unwrap();
    let blocked = s.json(".", &["material", "status", id]);
    assert_eq!(blocked["delivery"], "blocked");
    assert_eq!(blocked["state"], "failed");
    assert_eq!(blocked["transfer"], "not_started");
    assert!(blocked["material"].is_null());
    assert_eq!(
        s.json(".", &["library", "delete-preview", &paper])["acquisitions"],
        json!([])
    );
    assert_eq!(
        s.json(".", &["material", "import", &paper, "body", "source"])["kind"],
        "body"
    );
}

#[test]
fn executor_lost_after_acceptance_releases_the_target_without_replaying() {
    use std::io::Write;
    let s = RunSandbox::new();
    let paper = select(&s);
    s.wait_for_exit();
    let mut source = fs::File::create(s.path("source")).unwrap();
    source.write_all(b"%PDF-").unwrap();
    source.set_len(512 << 20).unwrap();
    let mut runtime = network::service(&s);
    let receipt = s.json(
        ".",
        &[
            "material",
            "import",
            &paper,
            "body",
            "source",
            "--background",
        ],
    );
    let id = receipt["acquisition_id"].as_str().unwrap();
    let running = s.json(".", &["material", "status", id]);
    runtime.kill().unwrap();
    runtime.wait().unwrap();
    let mut successor = network::service(&s);
    let observed = s.json(".", &["material", "status", id]);
    assert!(successor.wait().unwrap().success());
    assert_eq!(running["state"], "running");
    assert_eq!(observed["state"], "unconfirmed");
    assert_eq!(observed["transfer"], "unconfirmed");
    assert_eq!(observed["delivery"], "accepted");
    assert_eq!(observed["settled"], true);
    assert!(observed["material"].is_null());
    assert_eq!(s.json(".", &["material", "wait", id]), observed);
    assert_eq!(
        s.json(".", &["material", "list", &paper])["items"],
        json!([])
    );
    source.set_len(5).unwrap();
    assert_eq!(
        s.json(".", &["material", "import", &paper, "body", "source"])["kind"],
        "body"
    );
}

#[test]
fn interrupted_wait_shows_progress_and_leaves_the_acquisition_running() {
    use ai4ld_core::library::{
        Library,
        material::{Import, Kind, Target},
    };
    let s = RunSandbox::new();
    let paper = select(&s);
    let lib = Library::in_app_dir(&s.path(APP));
    let file = s.path("source");
    fs::write(&file, b"%PDF-def").unwrap();
    let mut id = String::new();
    let result = lib
        .import_material(
            Import {
                target: Target::New {
                    paper_id: paper.parse().unwrap(),
                    kind: Kind::Body,
                },
                file,
                version: None,
            },
            |n, total| {
                if n == total {
                    return;
                }
                id = lib
                    .delete_preview(paper.parse().unwrap())
                    .unwrap()
                    .acquisitions[0]
                    .acquisition_id
                    .to_string();
                let mut waiter = network::child(&s, &["material", "wait", &id, "--progress"]);
                run::until(|| waiter.has_diagnostic() || waiter.try_wait().unwrap().is_some());
                if waiter.try_wait().unwrap().is_none() {
                    s.command("/bin/kill", ".")
                        .args(["-INT", &waiter.id().to_string()])
                        .status()
                        .unwrap();
                }
                let output = waiter.wait_with_output().unwrap();
                assert_eq!(output.status.code(), Some(1), "{output:?}");
                let rows: Vec<serde_json::Value> =
                    serde_json::Deserializer::from_slice(&output.stderr)
                        .into_iter()
                        .collect::<Result<_, _>>()
                        .unwrap();
                assert!(output.stdout.is_empty());
                assert_eq!(rows[0]["acquisition_id"], id);
                assert_eq!(rows[0]["bytes"], n);
                assert_eq!(rows[0]["total"], total);
                assert_eq!(rows[1]["code"], "acquisition_interrupted");
                assert_eq!(rows[1]["acquisition_id"], id);
                assert_eq!(
                    s.json(".", &["material", "status", &id])["cancel_requested"],
                    false
                );
            },
        )
        .unwrap();
    assert_eq!(
        s.json(".", &["material", "wait", &id])["material"],
        json!(result.value)
    );
}

fn original(item: &serde_json::Value) -> [&str; 3] {
    ["paper_id", "material_id", "original_id"].map(|field| item[field].as_str().unwrap())
}

#[test]
fn remove_only_the_selected_supplement_and_invalidate_the_paper_preview() {
    let s = RunSandbox::new();
    let paper = select(&s);
    let base = s.json(".", &["library", "note", "read", &paper, "--base"]);
    fs::write(s.path("base"), base.to_string()).unwrap();
    fs::write(s.path("note"), "Observations").unwrap();
    s.json(
        ".",
        &[
            "library",
            "note",
            "save",
            &paper,
            "--base",
            "base",
            "--proposed",
            "note",
        ],
    );
    fs::write(s.path("body.pdf"), b"%PDF-1.7").unwrap();
    fs::write(s.path("data.csv"), b"n,value\n1,2").unwrap();
    let body = s.json(".", &["material", "import", &paper, "body", "body.pdf"]);
    let supplement = || {
        s.json(
            ".",
            &["material", "import", &paper, "supplement", "data.csv"],
        )
    };
    let first = supplement();
    let second = supplement();
    let preview = s.json(".", &["library", "delete-preview", &paper]);
    let [id, material, current] = original(&first);
    let remove = ["material", "remove", id, material, current];
    let removed = s.json(".", &remove);
    assert_eq!(
        removed,
        json!({"paper_id": id, "material_id":material, "original_id":current})
    );
    assert!(!Path::new(first["path"].as_str().unwrap()).exists());
    s.failure(".", &remove, "stale_original");
    s.expect_exit(
        ".",
        &[
            "library",
            "delete",
            &paper,
            "--authorized-revision",
            preview["revision"].as_str().unwrap(),
        ],
        4,
    );
    let list = s.json(".", &["material", "list", &paper]);
    assert_eq!(list["items"], json!([body, second]));
    assert_eq!(
        fs::read(body["path"].as_str().unwrap()).unwrap(),
        b"%PDF-1.7"
    );
    assert_eq!(
        fs::read(second["path"].as_str().unwrap()).unwrap(),
        b"n,value\n1,2"
    );
    assert_eq!(fs::read(s.path("data.csv")).unwrap(), b"n,value\n1,2");
    assert_eq!(
        s.cli(".", &["library", "note", "read", &paper]).stdout,
        b"Observations"
    );
}

#[test]
fn changed_or_inaccessible_original_keeps_its_association_and_files() {
    use std::os::unix::fs::PermissionsExt;
    let s = RunSandbox::new();
    let paper = select(&s);
    fs::write(s.path("data"), b"own").unwrap();
    let item = s.json(".", &["material", "import", &paper, "supplement", "data"]);
    let [id, material, current] = original(&item);
    let path = Path::new(item["path"].as_str().unwrap());
    let check = |availability: &str, error: &str| {
        let observed = || s.json(".", &["material", "list", id])["items"][0].clone();
        let before = observed();
        assert_eq!(before["availability"], availability);
        assert_eq!(before["original_id"], current);
        assert!(before["path"].is_null());
        for action in ["open", "locate", "remove"] {
            s.failure(".", &["material", action, id, material, current], error);
        }
        for action in ["repair", "replace"] {
            s.failure(
                ".",
                &["material", action, id, material, current, "data"],
                error,
            );
        }
        assert_eq!(observed(), before);
    };
    fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
    check("inaccessible", "original_inaccessible");
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::rename(path, s.path("displaced")).unwrap();
    fs::write(path, b"foreign").unwrap();
    check("changed", "original_changed");
    assert_eq!(fs::read(path).unwrap(), b"foreign");
    assert_eq!(fs::read(s.path("displaced")).unwrap(), b"own");
    fs::remove_file(path).unwrap();
    for action in ["open", "locate"] {
        s.failure(
            ".",
            &["material", action, id, material, current],
            "original_missing",
        );
    }
    s.json(".", &["material", "remove", id, material, current]);
    assert_eq!(s.json(".", &["material", "list", id])["items"], json!([]));
}

#[test]
fn replace_a_body_at_a_fresh_path_and_reject_old_requests() {
    let s = RunSandbox::new();
    let paper = select(&s);
    let pdf = include_bytes!("material/manuscript.pdf");
    fs::write(s.path("first.pdf"), pdf).unwrap();
    let old = s.json(
        ".",
        &[
            "material",
            "import",
            &paper,
            "body",
            "first.pdf",
            "--version",
            "v1",
        ],
    );
    let [id, material, current] = original(&old);
    let path = Path::new(old["path"].as_str().unwrap());
    let updated = String::from_utf8_lossy(pdf).replace("Material 170", "Material 171");
    fs::write(s.path("next.pdf"), updated.as_bytes()).unwrap();
    let preview = s.json(".", &["library", "delete-preview", &paper]);
    let replace = [
        "material",
        "replace",
        id,
        material,
        current,
        "next.pdf",
        "--version",
        "v2",
    ];
    let new = s.json(".", &replace);
    assert_eq!(new["material_id"], material);
    assert_ne!(new["original_id"], current);
    assert_ne!(new["path"], old["path"]);
    assert_eq!(new["version"], "v2");
    assert_eq!(new["acquisition"], "import");
    assert!(new["source"].is_null());
    assert!(!path.exists());
    assert_eq!(fs::read(s.path("first.pdf")).unwrap(), pdf);
    assert_eq!(fs::read(s.path("next.pdf")).unwrap(), updated.as_bytes());
    assert_eq!(
        fs::read(new["path"].as_str().unwrap()).unwrap(),
        updated.as_bytes()
    );
    s.expect_exit(
        ".",
        &[
            "library",
            "delete",
            id,
            "--authorized-revision",
            preview["revision"].as_str().unwrap(),
        ],
        4,
    );
    s.failure(".", &replace, "stale_original");
    for action in ["open", "locate", "remove"] {
        s.failure(
            ".",
            &["material", action, id, material, current],
            "stale_original",
        );
    }
    assert_eq!(
        s.json(".", &["material", "list", id])["items"],
        json!([new])
    );
}

#[test]
fn repair_only_a_missing_supplement_without_losing_the_previous_receipt() {
    let s = RunSandbox::new();
    let paper = select(&s);
    fs::write(s.path("old.csv"), b"old").unwrap();
    fs::write(s.path("new.csv"), b"new").unwrap();
    let ticket = s.json(
        ".",
        &[
            "material",
            "import",
            &paper,
            "supplement",
            "old.csv",
            "--version",
            "v1",
            "--background",
        ],
    );
    let task_id = ticket["acquisition_id"].as_str().unwrap();
    let previous = s.json(".", &["material", "wait", task_id]);
    let old = &previous["material"];
    let [id, material, current] = original(old);
    let path = Path::new(old["path"].as_str().unwrap());
    let repair = [
        "material",
        "repair",
        id,
        material,
        current,
        "new.csv",
        "--background",
    ];
    s.failure(".", &repair, "original_present");
    fs::remove_file(path).unwrap();
    let missing = &s.json(".", &["material", "list", id])["items"][0];
    assert_eq!(missing["version"], "v1");
    assert_eq!(missing["availability"], "missing");
    s.failure(
        ".",
        &["material", "replace", id, material, current, "new.csv"],
        "original_missing",
    );
    let receipt = s.json(".", &repair);
    let completed = s.json(
        ".",
        &[
            "material",
            "wait",
            receipt["acquisition_id"].as_str().unwrap(),
        ],
    );
    let new = &completed["material"];
    assert_eq!(new["material_id"], material);
    assert_ne!(new["original_id"], current);
    assert_eq!(new["filename"], "new.csv");
    assert_eq!(new["acquisition"], "import");
    assert!(new["version"].is_null() && new["source"].is_null());
    assert_eq!(fs::read(new["path"].as_str().unwrap()).unwrap(), b"new");
    assert!(!path.exists());
    assert_eq!(s.json(".", &["material", "status", task_id]), previous);
    s.failure(".", &repair, "stale_original");
    assert_eq!(
        s.json(".", &["material", "list", id])["items"],
        json!([new])
    );
}

#[test]
fn while_replacing_one_supplement_keep_it_readable_and_block_only_its_writers_until_settled() {
    use ai4ld_core::{
        ErrorKind,
        library::{
            Library,
            material::{Import, Original, Target},
        },
    };
    let s = RunSandbox::new();
    let paper = select(&s);
    let lib = Library::in_app_dir(&s.path(APP));
    fs::write(s.path("old"), b"old").unwrap();
    fs::write(s.path("new"), b"new data").unwrap();
    let supplement = || s.json(".", &["material", "import", &paper, "supplement", "old"]);
    let item = supplement();
    let independent = supplement();
    let [id, material, current] = original(&item);
    let target = Original {
        paper_id: id.parse().unwrap(),
        material_id: material.parse().unwrap(),
        original_id: current.parse().unwrap(),
    };
    let replace = ["material", "replace", id, material, current, "new"];
    let remove = ["material", "remove", id, material, current];
    let mut cancelled = None;
    let res = lib.import_material(
        Import {
            target: Target::Replace(target),
            file: s.path("new"),
            version: None,
        },
        |written, total| {
            if written >= total {
                return;
            }
            let preview = s.json(".", &["library", "delete-preview", id]);
            let busy = preview["acquisitions"][0]["acquisition_id"]
                .as_str()
                .unwrap();
            assert_eq!(preview["acquisitions"][0]["material_id"], material);
            assert_eq!(preview["materials"][0], item);
            assert_eq!(fs::read(item["path"].as_str().unwrap()).unwrap(), b"old");
            assert_eq!(s.failure(".", &replace, "material_busy")["cause"], busy);
            assert_eq!(s.failure(".", &remove, "material_busy")["cause"], busy);
            let [p, m, o] = original(&independent);
            s.json(".", &["material", "replace", p, m, o, "new"]);
            assert_eq!(s.json(".", &["material", "cancel", busy])["accepted"], true);
            s.failure(".", &remove, "material_busy");
            cancelled = Some(busy.to_owned());
        },
    );
    assert_eq!(res.unwrap_err().kind, ErrorKind::MaterialCancelled);
    let done = s.json(".", &["material", "wait", &cancelled.unwrap()]);
    assert_eq!(done["state"], "cancelled");
    assert_eq!(done["settled"], true);
    let list = s.json(".", &["material", "list", id]);
    assert_eq!(list["items"][0], item);
    assert_eq!(fs::read(item["path"].as_str().unwrap()).unwrap(), b"old");
    assert_eq!(
        fs::read(list["items"][1]["path"].as_str().unwrap()).unwrap(),
        b"new data"
    );
    s.json(".", &remove);
}

#[test]
fn blocked_replacement_delivery_reports_the_observed_original_without_claiming_it() {
    use std::os::unix::fs::PermissionsExt;
    let s = RunSandbox::new();
    let paper = select(&s);
    fs::write(s.path("a.csv"), b"old").unwrap();
    fs::write(s.path("b.csv"), b"new").unwrap();
    let old = s.json(".", &["material", "import", &paper, "supplement", "a.csv"]);
    let [id, material, current] = original(&old);
    s.wait_for_exit();
    let runtime = s.path(".ai4ld");
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o755)).unwrap();
    let failure = s.failure(
        ".",
        &[
            "material",
            "replace",
            id,
            material,
            current,
            "b.csv",
            "--background",
        ],
        "runtime_error",
    );
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
    let blocked = s.json(
        ".",
        &[
            "material",
            "status",
            failure["acquisition_id"].as_str().unwrap(),
        ],
    );
    assert_eq!(blocked["delivery"], "blocked");
    assert_eq!(blocked["material_id"], material);
    assert_eq!(blocked["target"]["replace"]["original_id"], current);
    assert_eq!(blocked["kind"], "supplement");
    assert!(blocked["material"].is_null());
    assert_eq!(
        s.json(".", &["material", "list", id])["items"],
        json!([old])
    );
    s.json(".", &["material", "remove", id, material, current]);
}

#[test]
fn download_rejects_non_public_targets_and_body_without_disclosing_urls() {
    let s = RunSandbox::new();
    let paper = select(&s);
    let syntax = s.expect_exit(
        ".",
        &[
            "material",
            "-C",
            ".",
            "download",
            "https://papers.example/?sig=ephemeral",
        ],
        2,
    );
    assert!(!String::from_utf8_lossy(&syntax.stderr).contains("ephemeral"));
    for url in [
        "file:///tmp/private",
        "http://localhost/data",
        "http://127.1/data",
        "https://[::ffff:8.8.8.8]/",
        "https://user:private@publisher.example/",
        "https:user:private@publisher.example/?next=https://papers.example",
        "http://10.12.34.56/data?token=private",
    ] {
        let error = s.failure(
            ".",
            &["material", "download", &paper, url],
            "invalid_supplement_target",
        );
        assert!(!error.to_string().contains("private"));
    }
    fs::write(s.path("body"), b"%PDF-data").unwrap();
    let body = s.json(".", &["material", "import", &paper, "body", "body"]);
    let [id, material, current] = original(&body);
    s.failure(
        ".",
        &[
            "material",
            "download",
            id,
            "https://publisher.example/data",
            "--replace",
            material,
            current,
        ],
        "invalid_supplement_target",
    );
    assert_eq!(
        s.json(".", &["material", "list", id])["items"],
        json!([body])
    );
}

#[path = "material/download.rs"]
mod download;

#[test]
fn body_requires_the_observed_original_and_never_repairs_implicitly() {
    use std::os::unix::fs::PermissionsExt;
    let s = RunSandbox::new();
    let paper = select(&s);
    fs::write(s.path("source"), b"%PDF-local").unwrap();
    let import = |kind| s.json(".", &["material", "import", &paper, kind, "source"]);
    let supplement = import("supplement");
    let body = import("body");
    let [id, material, current] = original(&body);
    let [_, extra, other] = original(&supplement);
    for (m, o) in [(material, other), (extra, other)] {
        s.failure(
            ".",
            &["material", "body", id, "--replace", m, o],
            "stale_original",
        );
    }
    s.failure(
        ".",
        &["material", "body", id, "--repair", material, current],
        "original_present",
    );
    let path = Path::new(body["path"].as_str().unwrap());
    let check = |error| {
        s.failure(".", &["material", "body", id], error);
        s.failure(
            ".",
            &["material", "body", id, "--replace", material, current],
            error,
        );
    };
    fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
    check("original_inaccessible");
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::rename(path, s.path("original")).unwrap();
    fs::write(path, b"foreign").unwrap();
    check("original_changed");
    assert_eq!(fs::read(path).unwrap(), b"foreign");
    fs::remove_file(path).unwrap();
    check("original_missing");
    let items = &s.json(".", &["material", "list", id])["items"];
    assert_eq!(items[0]["original_id"], current);
    assert_eq!(items[0]["availability"], "missing");
    assert_eq!(items[1], supplement);
}

#[test]
fn missing_body_receipt_returns_the_accepted_reuse_by_id() {
    let s = RunSandbox::new();
    let paper = select(&s);
    fs::write(s.path("source"), b"%PDF-local").unwrap();
    let body = s.json(
        ".",
        &[
            "material",
            "import",
            &paper,
            "body",
            "source",
            "--version",
            "publishedVersion",
        ],
    );
    assert!(body["version_evidence"].is_null());
    s.wait_for_exit();
    let mut runtime = network::service(&s);
    let (client, incoming) = network::intercept(&s, &["material", "body", &paper], || {});
    drop(incoming);
    let output = client.wait_with_output().unwrap();
    assert!(runtime.wait().unwrap().success());
    assert!(output.status.success(), "{output:?}");
    let receipt: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let task = s.json(
        ".",
        &[
            "material",
            "status",
            receipt["acquisition_id"].as_str().unwrap(),
        ],
    );
    assert_eq!(task["delivery"], "accepted");
    assert_eq!(task["material"], body);
    assert_eq!(task["reused"], true);
    assert_eq!(task["attempts"], json!([]));
}
