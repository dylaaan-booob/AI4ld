use super::*;
use run::process::Process;
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};

#[test]
#[ignore = "controlled execution service started by supplement samples"]
fn download_worker() {
    assert!(Path::new("wire").exists());
    ai4ld_core::library::material::serve_download_sample(
        "wire".into(),
        fs::read("cert.pem").ok(),
        |host| {
            if host == "internal.example" {
                vec!["8.8.4.4".parse().unwrap(), "127.0.0.1".parse().unwrap()]
            } else {
                vec!["8.8.4.4".parse().unwrap()]
            }
        },
    )
    .unwrap();
}

struct Endpoint {
    service: Process,
    listener: UnixListener,
}

impl Endpoint {
    fn start(s: &RunSandbox) -> Self {
        Self::launch(
            s,
            s.command(std::env::current_exe().unwrap().to_str().unwrap(), "."),
        )
    }

    fn start_limited(s: &RunSandbox) -> Self {
        // Limit file sizes only in the dedicated worker. Ignore SIGXFSZ so
        // the writer receives an ordinary I/O error after making progress.
        let mut cmd = s.command("/bin/sh", ".");
        cmd.args([
            "-c",
            r#"ulimit -f 4096 && trap '' XFSZ && exec "$@""#,
            "worker",
        ])
        .arg(std::env::current_exe().unwrap());
        Self::launch(s, cmd)
    }

    fn launch(s: &RunSandbox, mut cmd: std::process::Command) -> Self {
        s.wait_for_exit();
        let listener = UnixListener::bind(s.path("wire")).unwrap();
        let service =
            Process::spawn(cmd.args(["--ignored", "--exact", "download::download_worker"]));
        run::until(|| s.path(".ai4ld/exec.sock").exists());
        Self { service, listener }
    }

    fn get(&mut self, host: &str, target: &str) -> UnixStream {
        let stream = self.service.accept(&self.listener);
        let mut reader = BufReader::new(&stream).lines();
        assert_eq!(
            reader.next().unwrap().unwrap(),
            format!("GET {target} HTTP/1.1")
        );
        let mut headers = Vec::new();
        for line in reader {
            let line = line.unwrap();
            if line.is_empty() {
                break;
            }
            headers.push(line.to_ascii_lowercase());
        }
        assert!(headers.contains(&format!("host: {host}")), "{headers:?}");
        assert!(headers.contains(&"accept-encoding: identity".to_owned()));
        assert!(
            !headers.iter().any(|h| [
                "cookie:",
                "authorization:",
                "referer:",
                "proxy-authorization:"
            ]
            .iter()
            .any(|name| h.starts_with(name))),
            "{headers:?}"
        );
        stream
    }

    fn finish(mut self) {
        assert!(self.service.wait().unwrap().success());
        self.listener.set_nonblocking(true).unwrap();
        assert_eq!(
            self.listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}

fn submit(s: &RunSandbox, paper: &str, url: &str) -> String {
    s.json(PROJECT, &["material", "download", paper, url])["acquisition_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn wait(s: &RunSandbox, id: &str) -> Value {
    s.json(".", &["material", "wait", id])
}

#[test]
fn anonymous_download_persists_bytes_and_origin_across_restart() {
    let s = RunSandbox::new();
    let paper = select(&s);
    let mut endpoint = Endpoint::start(&s);
    let id = submit(
        &s,
        &paper,
        "http://papers.example/token/transient-grant/data.json?sig=ephemeral#fragment",
    );
    let mut stream = endpoint.get(
        "papers.example",
        "/token/transient-grant/data.json?sig=ephemeral",
    );
    let bytes = br#"{"data":[1,2],"error":0.03}"#;
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nSet-Cookie: sid=confidential\r\n\r\n",
        bytes.len()
    )
    .unwrap();
    stream.write_all(bytes).unwrap();
    drop(stream);
    let done = wait(&s, &id);
    assert_eq!(done["state"], "succeeded", "{done}");
    assert_eq!(done["transfer"], "completed");
    assert_eq!(done["writer_closed"], true);
    assert_eq!(done["total"], bytes.len());
    let item = &done["material"];
    assert_eq!(item["acquisition"], "download");
    assert_eq!(item["kind"], "supplement");
    assert_eq!(item["source"], "http://papers.example/");
    assert_eq!(item["is_pdf"], false);
    assert_eq!(item["filename"], "supplement.json");
    assert!(item["version"].is_null());
    endpoint.finish();
    assert_eq!(s.json(".", &["material", "status", &id]), done);
    assert_eq!(
        s.json(".", &["material", "list", &paper])["items"],
        json!([item])
    );
    assert_eq!(fs::read(item["path"].as_str().unwrap()).unwrap(), bytes);
    for secret in ["transient-grant", "ephemeral", "confidential"] {
        assert!(!done.to_string().contains(secret));
        for file in fs::read_dir(s.path(APP))
            .unwrap()
            .flatten()
            .filter(|f| f.path().is_file())
        {
            assert!(
                !fs::read(file.path())
                    .unwrap()
                    .windows(secret.len())
                    .any(|w| w == secret.as_bytes())
            );
        }
    }
}

fn redirect(mut stream: UnixStream, location: &str) {
    write!(stream, "HTTP/1.1 302 Found\r\nLocation: {location}\r\nSet-Cookie: sid=discard\r\nContent-Length: 0\r\n\r\n").unwrap();
}

#[test]
fn unicode_attachment_url_is_checked_after_normalization_without_a_byte_cutoff() {
    let s = RunSandbox::new();
    let paper = select(&s);
    let mut endpoint = Endpoint::start(&s);
    let url = format!("http://papers.example/{}.csv", "测".repeat(2800));
    let id = submit(&s, &paper, &url);
    let path = format!("/{}.csv", "%E6%B5%8B".repeat(2800));
    reply(endpoint.get("papers.example", &path), b"name,value");
    assert_eq!(wait(&s, &id)["state"], "succeeded");
    endpoint.finish();
}

#[test]
fn each_redirect_is_anonymous_and_rechecked_before_the_next_get() {
    let s = RunSandbox::new();
    let paper = select(&s);
    let mut endpoint = Endpoint::start(&s);
    let start = "http://papers.example/entry";
    let id = submit(&s, &paper, start);
    redirect(endpoint.get("papers.example", "/entry"), "/article");
    redirect(
        endpoint.get("papers.example", "/article"),
        "http://cdn.example/actual?token=ephemeral",
    );
    let mut stream = endpoint.get("cdn.example", "/actual?token=ephemeral");
    stream.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n%P\r\n6\r\nDF-1.7\r\n0\r\n\r\n").unwrap();
    drop(stream);
    let done = wait(&s, &id);
    assert_eq!(done["state"], "succeeded", "{done}");
    assert_eq!(done["material"]["source"], "http://cdn.example/");
    assert!(done["total"].is_null());
    assert_eq!(done["material"]["is_pdf"], true);
    assert_eq!(
        fs::read(done["material"]["path"].as_str().unwrap()).unwrap(),
        b"%PDF-1.7"
    );
    for destination in [
        "http://internal.example/path",
        "http://127.0.0.1/",
        "http://user:private@cdn.example/",
        "file:///tmp/file",
    ] {
        let id = submit(&s, &paper, start);
        redirect(endpoint.get("papers.example", "/entry"), destination);
        let failed = wait(&s, &id);
        assert_eq!(
            failed["error"]["kind"], "invalid_supplement_target",
            "{failed}"
        );
        assert!(!failed.to_string().contains("private"));
    }
    endpoint.finish();
    assert_eq!(
        s.json(".", &["material", "list", &paper])["items"],
        json!([done["material"]])
    );
}

fn reply(mut stream: UnixStream, bytes: &[u8]) {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
        bytes.len()
    )
    .unwrap();
    stream.write_all(bytes).unwrap();
}

fn change(s: &RunSandbox, item: &Value, action: &str) -> Process {
    let [paper, material, current] = original(item);
    network::child(
        s,
        &[
            "material",
            "download",
            paper,
            "http://papers.example/download.pdf?sig=transient-grant",
            action,
            material,
            current,
            "--wait",
        ],
    )
}

#[test]
fn large_datasets_and_appendix_with_an_optional_login_keep_all_bytes() {
    let s = RunSandbox::new();
    let paper = select(&s);
    let mut endpoint = Endpoint::start(&s);
    let padding = "x".repeat(1_000_000);
    for appendix in [
        format!("<title>Appendix</title><form><input type=password><button>Sign in</button></form>
                 <script>/*{padding}*/</script><main><h1>Appendix A</h1><table><tr><td>42</td></tr></table></main>").into_bytes(),
        format!(r#"{{"observations":"{padding}","error":0.03}}"#).into_bytes(),
        format!(r#"{{"error":"Access denied","results":"{padding}"}}"#).into_bytes(),
        format!(r#"{{"error":"{padding}","samples":[42]}}"#).into_bytes(),
        format!("<title>Sign in{padding} statistics</title><main>42</main>").into_bytes(),
        format!("<h1>Access denied <span>statistics</span></h1><form><input type=password><button>Sign in</button></form><table><tr><td>{padding}</td></tr></table>").into_bytes(),
        format!("<main><h1>Appendix</h1><img src='data:image/png;base64,{}'></main><form><input type=password><button>Sign in</button></form>", "a".repeat(5_200_000)).into_bytes(),
        br#"{"status":403,"error":"calibration","rows":[1,2]}"#.to_vec(),
        b"<header><form><label>Password<input type=password></label><button>Sign in</button></form></header><p>Appendix A: 42</p>".to_vec(),
        vec![0xff; 1_000_000],
    ] {
        let id = submit(&s, &paper, "http://papers.example/appendix");
        reply(endpoint.get("papers.example", "/appendix"), &appendix);
        let result = wait(&s, &id);
        assert_eq!(result["state"], "succeeded", "{result}");
        assert_eq!(
            fs::read(result["material"]["path"].as_str().unwrap()).unwrap(),
            appendix
        );
    }
    endpoint.finish();
}

#[test]
fn replace_only_after_complete_attachment_then_repair_by_identity() {
    let s = RunSandbox::new();
    let paper = select(&s);
    fs::write(s.path("before"), b"existing data").unwrap();
    let old = s.json(".", &["material", "import", &paper, "supplement", "before"]);
    let mut endpoint = Endpoint::start(&s);
    let get = |ep: &mut Endpoint| ep.get("papers.example", "/download.pdf?sig=transient-grant");
    let denied = |length: usize| {
        let mut page = r#"{"status":401,"error":"Authentication required","detail":""#.to_owned();
        page.push_str(&"x".repeat(length - page.len() - 2));
        page.push_str(r#""}"#);
        page
    };
    for wrong in [
        "<table><tr><td><form><input type=password><button>Sign in</button></form></td></tr></table>",
        "<main><img src=logo.png><p>Sign in to view this article</p><form><input type=password><button>Sign in</button></form></main>",
        "<main><header><h1>Access denied</h1></header><p>Please use your institution.</p></main>",
        "<form><h1>Sign in</h1><input type=password></form>",
        "<form><label>Password <input type=password></label><button>Sign in</button></form>",
        &denied(65_535),
        &denied(65_536),
        &denied(65_537),
        r#"{"status":401,"error":"Authentication required","data":[1]}"#,
        &format!(
            r#"{{"status":401,"error":"Authentication required","detail":{}0{}}}"#,
            "[".repeat(256),
            "]".repeat(256)
        ),
        &format!(
            r#"{{"{}":1,"st\u0061tus":401,"error":"Authentication required"}}"#,
            "x".repeat(1_000_000)
        ),
        "<main><h1>Access <strong>denied</strong></h1></main>",
        "<title>Sign&#32;in</title><form><input type=password></form>",
        "<main><p>Welcome back</p><form><input type=password><button>Sign in</button></form></main>",
        &format!("<title>{}Verify you are human</title>", " ".repeat(100_000)),
        "<main><h1>Access denied</h1><p>Please use your institution.</p></main>",
        &format!(
            r#"{{"detail":"{}","status":401,"error":{{"message":"Authentication required"}}}}"#,
            "x".repeat(100_000)
        ),
        &format!(
            "<script>{}</script><form><input type=password><button>Sign in</button></form>",
            " ".repeat(100_000)
        ),
        &format!(
            "<style>{}</style><title>Verify you are human</title>",
            " ".repeat(100_000)
        ),
        "<html><title>Sign in</title><form><input type=password></form></html>",
        "<form><input type=password><button>Log in</button></form>",
        "<main><div><form><input type=password><button>Sign in</button></form></div></main>",
        r#"<main><p>Sign in to access this file</p><form action="/login"><input type=password><button>Sign in</button></form></main>"#,
        r#"<main><div>Sign in to access this file<form action="/login"><input type=password><button>Sign in</button></form></div></main>"#,
        r#"<html><title>Sign in to access this file</title><body><div><form action="/login"><input type=password><button>Sign in</button></form></div></body></html>"#,
        "<html><title>Verify you are human</title></html>",
        "<html><h1>404 Not Found</h1></html>",
        r#"{"status":403,"error":"Forbidden"}"#,
        r#"{"status":401,"error":{"message":"Authentication required","code":401}}"#,
        r#"{"error":"Access denied"}"#,
    ] {
        let cli = change(&s, &old, "--replace");
        reply(get(&mut endpoint), wrong.as_bytes());
        let error = common::Sandbox::failure_output(
            cli.wait_with_output().unwrap(),
            "material_download_failed",
        );
        assert!(!error.to_string().contains("transient-grant"));
        let done = wait(&s, error["acquisition_id"].as_str().unwrap());
        assert_eq!(done["bytes"], wrong.len());
        assert!(done["material"].is_null());
        assert_eq!(
            s.json(".", &["material", "list", &paper])["items"],
            json!([old])
        );
        assert_eq!(
            fs::read(old["path"].as_str().unwrap()).unwrap(),
            b"existing data"
        );
    }
    let cli = change(&s, &old, "--replace");
    let appendix = "<html><title>Appendix: login error rates</title><body><nav><form><input type=password><button>Log in</button></form></nav><main>Log in, password and access denied rates</main></body></html>";
    reply(get(&mut endpoint), appendix.as_bytes());
    let result = cli.wait_with_output().unwrap();
    assert!(result.status.success(), "{result:?}");
    let new: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(new["material_id"], old["material_id"]);
    assert_ne!(new["original_id"], old["original_id"]);
    assert_eq!(new["is_pdf"], false);
    assert!(!Path::new(old["path"].as_str().unwrap()).exists());
    let path = new["path"].as_str().unwrap();
    assert_eq!(fs::read(path).unwrap(), appendix.as_bytes());
    fs::remove_file(path).unwrap();
    let cli = change(&s, &new, "--repair");
    reply(get(&mut endpoint), b"new bytes");
    let result = cli.wait_with_output().unwrap();
    assert!(result.status.success(), "{result:?}");
    let repaired: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(repaired["material_id"], new["material_id"]);
    assert_ne!(repaired["original_id"], new["original_id"]);
    assert_eq!(
        fs::read(repaired["path"].as_str().unwrap()).unwrap(),
        b"new bytes"
    );
    endpoint.finish();
    assert_eq!(
        s.json(".", &["material", "list", &paper])["items"],
        json!([repaired])
    );
}

#[test]
fn cancel_stalled_replacement_without_blocking_parallel_download_or_promotion() {
    use ai4ld_core::library::*;
    let s = RunSandbox::new();
    let lib = Library::in_app_dir(&s.path(APP));
    let Admission::Created(preprint) = lib
        .admit(Publication {
            title: Some("Working paper"),
            preprint: Some(NativePreprint::Arxiv("2401.10001v2")),
            doi: Some("10.48550/arXiv.2401.10001"),
            published_dois: &["10.1234/published"],
            ..Default::default()
        })
        .unwrap()
    else {
        panic!()
    };
    let id = preprint.paper_id;
    let paper = id.to_string();
    fs::write(s.path("old.csv"), "old").unwrap();
    let old = s.json(
        ".",
        &["material", "import", &paper, "supplement", "old.csv"],
    );
    let [_, material, current] = original(&old);
    let mut endpoint = Endpoint::start(&s);
    let slow = s.json(
        ".",
        &[
            "material",
            "download",
            &paper,
            "http://data.example/slow",
            "--replace",
            material,
            current,
        ],
    );
    let slow = slow["acquisition_id"].as_str().unwrap();
    let mut stalled = endpoint.get("data.example", "/slow");
    stalled
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\npartial")
        .unwrap();
    let pending = || s.json(".", &["material", "status", slow]);
    run::until(|| {
        let snapshot = pending();
        assert_eq!(snapshot["state"], "running", "{snapshot}");
        snapshot["bytes"] == 7
    });
    assert_eq!(pending()["total"], 1_000_000);
    assert_eq!(pending()["writer_closed"], false);
    let other = submit(&s, &paper, "http://data.example/other");
    let other_stream = endpoint.get("data.example", "/other");
    lib.save_note(id, &lib.read_note(id).unwrap(), "v2 notes")
        .unwrap();
    assert!(matches!(
        lib.complete(
            id,
            Publication {
                title: Some("Journal article"),
                doi: Some("10.1234/Published"),
                metadata: Metadata {
                    publication_type: Some(PublicationType::Journal),
                    ..Default::default()
                },
                ..Default::default()
            }
        )
        .unwrap(),
        Admission::Promoted { .. }
    ));
    reply(other_stream, b"full dataset");
    let done = wait(&s, &other);
    assert_eq!(done["state"], "succeeded", "{done}");
    assert_ne!(done["material_id"], material);
    assert_eq!(pending()["state"], "running");
    assert_eq!(s.json(".", &["material", "cancel", slow])["accepted"], true);
    let cancelled = wait(&s, slow);
    assert_eq!(cancelled["state"], "cancelled", "{cancelled}");
    assert_eq!(cancelled["transfer"], "cancelled");
    assert_eq!(cancelled["writer_closed"], true);
    assert_eq!(cancelled["settled"], true);
    endpoint.finish();
    let list = s.json(".", &["material", "list", &paper]);
    assert_eq!(list["items"], json!([old, done["material"]]));
    assert_eq!(
        s.cli(".", &["library", "note", "read", &paper]).stdout,
        b"v2 notes"
    );
    assert_eq!(fs::read(old["path"].as_str().unwrap()).unwrap(), b"old");
    assert_eq!(
        fs::read(done["material"]["path"].as_str().unwrap()).unwrap(),
        b"full dataset"
    );
}

fn documents(s: &RunSandbox) -> Vec<std::path::PathBuf> {
    fn walk(root: &Path, files: &mut Vec<std::path::PathBuf>) {
        for f in fs::read_dir(root).unwrap() {
            let path = f.unwrap().path();
            if path.is_dir() {
                walk(&path, files)
            } else {
                files.push(path)
            }
        }
    }
    let mut files = vec![];
    walk(&s.path(APP).join("Documents"), &mut files);
    files.sort();
    files
}

#[test]
fn incomplete_or_encoded_download_leaves_only_the_existing_original() {
    let s = RunSandbox::new();
    let paper = select(&s);
    fs::write(s.path("current"), b"old").unwrap();
    let old = s.json(
        ".",
        &["material", "import", &paper, "supplement", "current"],
    );
    let before = documents(&s);
    let mut endpoint = Endpoint::start(&s);
    for response in [
        "200 OK\r\nContent-Length: 1000\r\n\r\n%PDF-short",
        "200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n%PDF-\r\n",
        "206 Partial Content\r\nContent-Range: bytes 0-4/100\r\nContent-Length: 5\r\n\r\n%PDF-",
        "200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 4\r\n\r\ndata",
    ] {
        let cli = change(&s, &old, "--replace");
        let mut stream = endpoint.get("papers.example", "/download.pdf?sig=transient-grant");
        write!(stream, "HTTP/1.1 {response}").unwrap();
        drop(stream);
        let error = common::Sandbox::failure_output(
            cli.wait_with_output().unwrap(),
            "material_download_failed",
        );
        let task = wait(&s, error["acquisition_id"].as_str().unwrap());
        assert_eq!(task["transfer"], "failed");
        assert_eq!(task["writer_closed"], true);
        assert_eq!(documents(&s), before);
        assert_eq!(
            s.json(".", &["material", "list", &paper])["items"],
            json!([old])
        );
    }
    endpoint.finish();
    assert_eq!(fs::read(old["path"].as_str().unwrap()).unwrap(), b"old");
}

#[test]
fn write_and_association_failures_retire_no_existing_original() {
    let s = RunSandbox::new();
    let paper = select(&s);
    fs::write(s.path("old"), b"previous").unwrap();
    let old = s.json(".", &["material", "import", &paper, "supplement", "old"]);
    let before = documents(&s);
    let mut endpoint = Endpoint::start_limited(&s);
    let cli = change(&s, &old, "--replace");
    let mut stream = endpoint.get("papers.example", "/download.pdf?sig=transient-grant");
    stream
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8388608\r\n\r\n")
        .unwrap();
    let _ = stream.write_all(&vec![b'x'; 8 << 20]);
    drop(stream);
    let error =
        common::Sandbox::failure_output(cli.wait_with_output().unwrap(), "material_copy_failed");
    let done = wait(&s, error["acquisition_id"].as_str().unwrap());
    assert!(done["bytes"].as_u64().unwrap() > 0);
    assert_eq!(done["writer_closed"], true);
    assert_eq!(documents(&s), before);
    let cli = change(&s, &old, "--replace");
    let stream = endpoint.get("papers.example", "/download.pdf?sig=transient-grant");
    let fault = s.command("/usr/bin/sqlite3", ".")
        .arg(s.path(APP).join("library.sqlite"))
        .arg("CREATE TRIGGER deny_update BEFORE UPDATE ON materials BEGIN SELECT RAISE(ABORT, 'association failed'); END;")
        .output().unwrap();
    assert!(fault.status.success(), "{fault:?}");
    reply(stream, b"complete");
    let error = common::Sandbox::failure_output(
        cli.wait_with_output().unwrap(),
        "material_association_failed",
    );
    let done = wait(&s, error["acquisition_id"].as_str().unwrap());
    assert_eq!(done["transfer"], "completed");
    assert_eq!(done["writer_closed"], true);
    endpoint.finish();
    assert_eq!(documents(&s), before);
    assert_eq!(
        s.json(".", &["material", "list", &paper])["items"],
        json!([old])
    );
    assert_eq!(
        fs::read(old["path"].as_str().unwrap()).unwrap(),
        b"previous"
    );
}

#[test]
fn https_redirect_cannot_continue_over_http() {
    let s = RunSandbox::new();
    let paper = select(&s);
    s.wait_for_exit();
    // A disposable certificate trusted only by this isolated worker.
    let config = "[req]
distinguished_name=dn
prompt=no
x509_extensions=ext
[dn]
CN=papers.example
[ext]
subjectAltName=DNS:papers.example
extendedKeyUsage=serverAuth
";
    fs::write(s.path("ssl.cnf"), config).unwrap();
    let cert = s
        .command("/usr/bin/openssl", ".")
        .args([
            "req", "-new", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-sha256",
            "-config", "ssl.cnf", "-keyout", "key.pem", "-out", "cert.pem",
        ])
        .output()
        .unwrap();
    assert!(cert.status.success(), "{cert:?}");
    let server = r#"
import socket, ssl
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain("cert.pem", "key.pem")
with socket.socket(socket.AF_UNIX) as listener:
    listener.bind("wire")
    listener.listen()
    with context.wrap_socket(listener.accept()[0], server_side=True) as client:
        request = client.makefile("rb")
        assert request.readline() == b"GET /start HTTP/1.1\r\n"
        while True:
            line = request.readline()
            assert line
            if line == b"\r\n": break
        client.sendall(b"HTTP/1.1 302 Found\r\nLocation: http://papers.example/plain\r\nContent-Length: 0\r\n\r\n")
    listener.settimeout(1)
    try: listener.accept()
    except socket.timeout: pass
    else: raise AssertionError("downgraded connection")
"#;
    let tls = Process::spawn(s.command("python3", ".").args(["-c", server]));
    run::until(|| s.path("wire").exists());
    let mut service = Process::spawn(
        s.command(std::env::current_exe().unwrap().to_str().unwrap(), ".")
            .args(["--ignored", "--exact", "download::download_worker"]),
    );
    run::until(|| s.path(".ai4ld/exec.sock").exists());
    let done = wait(&s, &submit(&s, &paper, "https://papers.example/start"));
    let result = tls.wait_with_output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(done["error"]["kind"], "invalid_supplement_target", "{done}");
    assert!(service.wait().unwrap().success());
}
