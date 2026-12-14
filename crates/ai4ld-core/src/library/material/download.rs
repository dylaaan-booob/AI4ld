//! Anonymous transfers never share the literature profile or Provider clients.
use super::*;
use crate::access::url::{public_http, public_ip};
use reqwest::{Response, Url, header};
use std::{
    io::Write,
    net::{IpAddr, SocketAddr},
    time::Duration,
};

fn failure(kind: ErrorKind, message: &str) -> Error {
    Error {
        kind,
        message: message.into(),
        path: None,
        cause: None,
        run_id: None,
        search_id: None,
        completion_id: None,
    }
}

fn invalid() -> Error {
    failure(
        ErrorKind::InvalidSupplementTarget,
        "仅允许指定公网 HTTP(S) 附件，禁止网址凭据和 HTTPS 降级",
    )
}

fn transport() -> Error {
    failure(
        ErrorKind::MaterialDownloadFailed,
        "公开附件请求失败或响应不完整",
    )
}

fn checked(raw: &str) -> Result<Url> {
    if raw.len() > 8192 {
        return Err(invalid());
    }
    let mut url = public_http(raw, false).ok_or_else(invalid)?;
    url.set_fragment(None);
    Ok(url)
}

impl Library {
    pub(crate) fn execute_download(
        &self,
        id: Uuid,
        target: Target,
        raw: String,
        accepted: impl FnOnce(),
    ) -> Result<Report<Material>> {
        let url = checked(&raw)?;
        // Reject Body before accepting work. The acquisition transaction below
        // rechecks the exact original, whose material kind cannot change.
        let db = self
            .reader()?
            .ok_or_else(|| self.missing_paper(target.paper_id()))?;
        if self.check_target(&db, target)?.0 != Kind::Supplement {
            return Err(invalid());
        }
        self.execute_acquisition(id, target, accepted, |db, task| {
            self.download_supplement(url, db, task)
        })
    }

    fn download_supplement(
        &self,
        url: Url,
        db: &mut Connection,
        task: &mut Acquisition,
    ) -> Result<Report<Material>> {
        let output = self.private_output(task.paper_id)?;
        let write_error =
            |e| Error::new(ErrorKind::MaterialCopyFailed, "无法写入附件", &output.path).because(e);
        let (mut writer, identity) = output.create().map_err(write_error)?;
        let id = task.acquisition_id;
        let received = tokio::runtime::Handle::current().block_on(async {
            let cancel = async {
                while !self.cancel_requested(db, id)? {
                    tokio::time::sleep(CHECKPOINT).await;
                }
                Err(failure(ErrorKind::MaterialCancelled, "材料获取已取消"))
            };
            let progress = |status: &Acquisition| self.save_acquisition(db, status);
            tokio::select! {
                // Give an already complete response priority over late cancellation.
                biased;
                result = receive(url, task, &mut writer, progress) => result,
                cancelled = cancel => cancelled,
            }
        });
        task.transfer = match &received {
            Ok(_) => Transfer::Completed,
            Err(error) if error.kind == ErrorKind::MaterialCancelled => Transfer::Cancelled,
            Err(_) => Transfer::Failed,
        };
        let received = received.and_then(|item| {
            writer.sync_all().map_err(write_error)?;
            Ok(item)
        });
        let closed = close_writer(writer).map_err(write_error);
        task.writer_closed = closed.is_ok();
        let (url, prefix) = closed
            .and(received)
            .map_err(|error| cleanup_error(error, output.clean(identity)))?;
        if blocked_page(&prefix) {
            let problem = failure(
                ErrorKind::MaterialDownloadFailed,
                "收到登录、验证或错误页面，未关联附件",
            );
            return Err(cleanup_error(problem, output.clean(identity)));
        }
        let is_pdf = prefix.starts_with(b"%PDF-");
        let item = Material {
            paper_id: task.paper_id,
            material_id: task.material_id,
            original_id: output.id,
            kind: Kind::Supplement,
            filename: filename(&url, is_pdf),
            version: None,
            is_pdf,
            acquisition: "download".into(),
            source: Some(format!("{}/", url.origin().ascii_serialization())),
            availability: Availability::Missing,
            path: None,
        };
        self.publish_original(db, task, output, identity, item)
    }
}

// Never retain a remote name, which can itself carry a temporary grant. A
// familiar suffix helps macOS open the file. It never determines acceptance.
fn filename(url: &Url, pdf: bool) -> String {
    if pdf {
        return "supplement.pdf".into();
    }
    let ext = Path::new(url.path())
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "csv" | "tsv" | "json" | "jsonl" | "txt" | "html" | "htm" | "xml" | "zip" | "gz"
        | "tar" | "xlsx" | "xls" | "docx" | "doc" | "pptx" | "ppt" | "png" | "jpg" | "tiff"
        | "mp4" => format!("supplement.{ext}"),
        _ => "supplement".into(),
    }
}

const CHECKPOINT: Duration = Duration::from_millis(50);
const TIMEOUT: Duration = Duration::from_secs(10);

async fn addresses(host: &str, port: u16) -> Result<Vec<SocketAddr>> {
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    #[cfg(feature = "test-support")]
    if let Some((_, _, resolve)) = SAMPLE.get() {
        return Ok(resolve(host)
            .into_iter()
            .map(|ip| SocketAddr::new(ip, port))
            .collect());
    }
    Ok(tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| transport())?
        .collect())
}

async fn request(url: Url) -> Result<Response> {
    let host = url.host_str().ok_or_else(invalid)?;
    let addrs = addresses(host, url.port_or_known_default().ok_or_else(invalid)?).await?;
    if addrs.is_empty() || !addrs.iter().all(|addr| public_ip(addr.ip())) {
        return Err(invalid());
    }
    // One fresh client per hop. Keep the original Host and TLS server name,
    // pin DNS answers and prevent redirects, retries and proxy lookups.
    let client = reqwest::Client::builder()
        .no_proxy()
        .no_gzip()
        .no_brotli()
        .no_zstd()
        .no_deflate()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .read_timeout(TIMEOUT)
        .resolve_to_addrs(host, &addrs);
    #[cfg(feature = "test-support")]
    let client = match SAMPLE.get() {
        Some((path, certificate, _)) => client
            .unix_socket(path.clone())
            .tls_certs_merge(certificate.clone()),
        None => client,
    };
    client
        .build()
        .map_err(|_| transport())?
        .get(url)
        .header(header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(|_| transport())
}

async fn follow(mut url: Url) -> Result<Response> {
    let mut seen = std::collections::HashSet::new();
    for _ in 0..=8 {
        if !seen.insert(url.clone()) {
            return Err(transport());
        }
        let response = tokio::time::timeout(TIMEOUT, request(url.clone()))
            .await
            .map_err(|_| transport())??;
        if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            return Ok(response);
        }
        let location = response
            .headers()
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(transport)?;
        if location
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        {
            return Err(invalid());
        }
        let next = url.join(location).map_err(|_| invalid())?;
        if url.scheme() == "https" && next.scheme() != "https" {
            return Err(invalid());
        }
        url = checked(next.as_str())?;
    }
    Err(transport())
}

async fn receive(
    url: Url,
    task: &mut Acquisition,
    writer: &mut File,
    progress: impl Fn(&Acquisition) -> Result<()>,
) -> Result<(Url, Vec<u8>)> {
    let mut response = follow(url).await?;
    if response.status() != reqwest::StatusCode::OK
        || response
            .headers()
            .get_all(header::CONTENT_ENCODING)
            .iter()
            .any(|v| !v.as_bytes().eq_ignore_ascii_case(b"identity"))
        || response
            .headers()
            .get_all(header::TRANSFER_ENCODING)
            .iter()
            .any(|v| !v.as_bytes().eq_ignore_ascii_case(b"chunked"))
    {
        return Err(transport());
    }
    task.total = response.content_length();
    let mut prefix = vec![];
    let mut last = None;
    while let Some(bytes) = response.chunk().await.map_err(|_| transport())? {
        prefix.extend_from_slice(&bytes[..bytes.len().min(64 * 1024 - prefix.len())]);
        writer
            .write_all(&bytes)
            .map_err(|e| failure(ErrorKind::MaterialCopyFailed, "无法写入附件").because(e))?;
        task.bytes += bytes.len() as u64;
        if last.is_none_or(|t: std::time::Instant| t.elapsed() >= CHECKPOINT) {
            progress(task)?;
            last = Some(std::time::Instant::now());
        }
    }
    if task.bytes == 0 || task.total.is_some_and(|n| n != task.bytes) {
        return Err(transport());
    }
    Ok((response.url().clone(), prefix))
}

#[cfg(feature = "test-support")]
type Sample = (
    PathBuf,
    Option<reqwest::Certificate>,
    fn(&str) -> Vec<IpAddr>,
);
#[cfg(feature = "test-support")]
static SAMPLE: std::sync::OnceLock<Sample> = std::sync::OnceLock::new();

#[cfg(feature = "test-support")]
pub fn serve_download_sample(
    path: PathBuf,
    certificate: Option<Vec<u8>>,
    resolve: fn(&str) -> Vec<IpAddr>,
) -> io::Result<()> {
    let certificate = certificate.map(|pem| reqwest::Certificate::from_pem(&pem).unwrap());
    assert!(SAMPLE.set((path, certificate, resolve)).is_ok());
    crate::run::serve()
}

// As in access/landing.js, require an explicit obstacle. An optional account
// form, an article mentioning login, or a JSON measurement named error is fine.
fn blocked_page(prefix: &[u8]) -> bool {
    use scraper::{Html, Selector};
    use std::sync::LazyLock;
    let prefix = prefix
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(prefix)
        .trim_ascii_start();
    static OBSTACLE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"^(?:(?:error )?[45][0-9]{2}[ :-]*)?(?:sign in|log in|login|authentication required|",
            r"verify (?:your identity|you are human|that you are human)|are you a robot|just a moment|",
            r"access denied|forbidden|unauthorized|(?:page )?not found|internal server error|service unavailable|",
            r"安全验证|登录|统一身份认证|访问被拒绝|人机验证)[.!?？… ]*(?:[|-] .+)?$"
        )).unwrap()
    });
    let obstacle = |text: &str| OBSTACLE.is_match(&text.trim().to_lowercase());
    if prefix.starts_with(b"{") {
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(prefix) else {
            return false;
        };
        return value["error"].as_str().is_some_and(|message| {
            matches!(value["status"].as_u64(), Some(400..=599))
                || (value.as_object().is_some_and(|fields| fields.len() == 1) && obstacle(message))
        });
    }
    if !prefix.starts_with(b"<") {
        return false;
    }
    let html = Html::parse_document(&String::from_utf8_lossy(prefix));
    let headings = Selector::parse("title, h1").unwrap();
    if html
        .select(&headings)
        .any(|e| obstacle(&e.text().collect::<String>()))
    {
        return true;
    }
    let forms = Selector::parse("body > form, main > form").unwrap();
    let password = Selector::parse("input[type=password]").unwrap();
    let submit = Selector::parse("button, input[type=submit]").unwrap();
    html.select(&forms).any(|form| {
        form.select(&password).next().is_some()
            && form.select(&submit).any(|button| {
                button.attr("value").is_some_and(obstacle)
                    || obstacle(&button.text().collect::<String>())
            })
    })
}
