use super::*;
use crate::{
    browser::{
        BrowserClient,
        transfer::{Command, Outcome, Response, Source, Status, TransferRequest},
    },
    library::completion::web::Article,
};
use std::time::Duration;

#[derive(Serialize, Deserialize)]
pub struct BodyDownload {
    pub paper_id: Uuid,
    pub article: Article,
    pub source: Source,
    /// Only a version established by the candidate provider. The current
    /// bibliography alone says nothing about the version of this file.
    pub version: Option<String>,
}

pub struct CurrentResponse<'a> {
    pub response: &'a Response,
    pub redirects: &'a [Response],
    pub file: &'a mut File,
}

impl BodyDownload {
    pub(crate) fn target(&self) -> Target {
        Target::New {
            paper_id: self.paper_id,
            kind: Kind::Body,
        }
    }
}

impl Library {
    /// Called on the execution service's blocking worker. Consume the actual
    /// response while its private output is pinned. Never persist its URL.
    pub fn download_body(
        &self,
        id: Uuid,
        request: BodyDownload,
        inspect: impl FnMut(CurrentResponse<'_>),
    ) -> Result<Report<Material>> {
        self.execute_body(id, request, || {}, inspect)
    }

    pub(crate) fn execute_body(
        &self,
        id: Uuid,
        request: BodyDownload,
        accepted: impl FnOnce(),
        mut inspect: impl FnMut(CurrentResponse<'_>),
    ) -> Result<Report<Material>> {
        self.execute_acquisition(id, request.target(), accepted, |db, task| {
            task.article = Some(Box::new(request.article));
            self.check_article(db, task)?;
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| Error::io(&self.path, e))?;
            let host = runtime
                .block_on(BrowserClient::connect())
                .map_err(|_| Error::new(ErrorKind::Runtime, "桌面宿主不可用", &self.path))?;
            let output = self.private_output(task.paper_id)?;
            // The host can distinguish a slow owner from a dead one even
            // when the owner never acknowledges the terminal result.
            output.staging.try_lock().map_err(|e| {
                cleanup_error(Error::io(&output.path, e.into()), output.clean_directory())
            })?;
            let result =
                runtime.block_on(self.receive_body(db, task, &host, &output, request.source));
            let (outcome, redirects) = match result {
                Ok(outcome) => outcome,
                Err(error) => {
                    task.transfer = Transfer::Unconfirmed;
                    return Err(error);
                }
            };
            task.writer_closed = outcome.writer_closed;
            task.transfer = match outcome.status {
                Status::Completed => Transfer::Completed,
                Status::Cancelled => Transfer::Cancelled,
                Status::Failed | Status::WriteFailed => Transfer::Failed,
                Status::Unconfirmed => Transfer::Unconfirmed,
            };
            let identity = outcome.file.map(|(device, inode)| Identity {
                device: device as i64,
                inode: inode as i64,
            });
            let verified = (|| {
                let failed = |kind, message| Error::new(kind, message, &self.path);
                match outcome.status {
                    Status::Completed if outcome.writer_closed => {}
                    Status::Cancelled => {
                        return Err(failed(ErrorKind::MaterialCancelled, "材料获取已取消"));
                    }
                    Status::Failed => return Err(failed(ErrorKind::InvalidBody, "正文传输失败")),
                    Status::Unconfirmed => {
                        return Err(failed(ErrorKind::Runtime, "无法确认正文传输终态"));
                    }
                    _ => return Err(failed(ErrorKind::MaterialCopyFailed, "正文写入或关闭失败")),
                }
                let (Some(identity), Some(response)) = (identity, outcome.response) else {
                    return Err(failed(ErrorKind::InvalidBody, "缺少正文响应或文件归属"));
                };
                let mut file = File::options()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK)
                    .open(&output.path)
                    .map_err(|e| Error::io(&output.path, e))?;
                let meta = file.metadata().map_err(|e| Error::io(&output.path, e))?;
                if !meta.is_file() || Identity::of(&meta) != identity || meta.len() != task.bytes {
                    return Err(failed(
                        ErrorKind::MaterialPublicationFailed,
                        "正文输出身份或长度已改变",
                    ));
                }
                use std::os::unix::fs::FileExt;
                let mut prefix = [0; 5];
                if !(200..300).contains(&response.status)
                    || file.read_exact_at(&mut prefix, 0).is_err()
                    || &prefix != b"%PDF-"
                {
                    inspect(CurrentResponse {
                        response: &response,
                        redirects: &redirects,
                        file: &mut file,
                    });
                    return Err(failed(ErrorKind::InvalidBody, "响应不是可用的正文 PDF"));
                }
                if response.status == 206
                    && response.headers.iter().any(|(name, value)| {
                        name.eq_ignore_ascii_case("content-range")
                            && strict_subrange(value) == Some(true)
                    })
                {
                    return Err(failed(ErrorKind::InvalidBody, "仅收到正文的一部分"));
                }
                let source = reqwest::Url::parse(&response.url)
                    .ok()
                    .filter(|u| matches!(u.scheme(), "http" | "https"))
                    .map(|u| u.origin().ascii_serialization());
                Ok((identity, source))
            })();
            let (identity, source) = match verified {
                Ok(accepted) => accepted,
                Err(error) if task.transfer == Transfer::Unconfirmed => return Err(error),
                Err(error) => {
                    return Err(cleanup_error(
                        error,
                        match identity {
                            Some(id) => output.clean(id),
                            None => output.clean_directory(),
                        },
                    ));
                }
            };
            let item = Material {
                paper_id: task.paper_id,
                material_id: task.material_id,
                original_id: output.id,
                kind: Kind::Body,
                filename: "body.pdf".into(),
                version: request.version,
                is_pdf: true,
                acquisition: "download".into(),
                source,
                availability: Availability::Missing,
                path: None,
            };
            self.publish_original(db, task, output, identity, item)
        })
    }

    pub(super) fn check_article(&self, db: &Connection, task: &Acquisition) -> Result<()> {
        let Some(expected) = task.article.as_ref() else {
            return Ok(());
        };
        let paper = crate::library::read_paper(db, task.paper_id).map_err(|e| self.problem(e))?;
        let current = Article::current(&paper);
        // A DOI may be learned later for the same native release. Neither a
        // changed article address nor a new note selects a new publication.
        let same_revision = match (&expected.revision, &current.revision) {
            (None, None) => true,
            (Some(old), Some(new)) => {
                old.record == new.record
                    && old.version == new.version
                    && !matches!((&old.doi,&new.doi),(Some(a),Some(b)) if a!=b)
            }
            _ => false,
        };
        if current.version != expected.version
            || current.preprint != expected.preprint
            || !same_revision
        {
            return Err(Error::new(
                ErrorKind::MaterialAssociationFailed,
                "正文对应的出版记录或修订已过期",
                &self.path,
            ));
        }
        Ok(())
    }

    async fn receive_body(
        &self,
        db: &Connection,
        task: &mut Acquisition,
        host: &BrowserClient,
        output: &PrivateOutput,
        source: Source,
    ) -> Result<(Outcome, Vec<Response>)> {
        let id = output.id;
        let mut cmd = Command::Start(TransferRequest {
            id,
            path: output.path.clone(),
            source,
        });
        let mut cancelled = false;
        loop {
            let snapshot = host.transfer(cmd).await.map_err(|_| {
                Error::new(
                    ErrorKind::Runtime,
                    "无法确认桌面宿主的正文传输结果，保留现场",
                    &self.path,
                )
            })?;
            if (task.bytes, task.total) != (snapshot.bytes, snapshot.total) {
                task.bytes = snapshot.bytes;
                task.total = snapshot.total;
                self.save_acquisition(db, task)?;
            }
            if let Some(outcome) = snapshot.outcome {
                let _ = host.transfer(Command::Release(id)).await;
                return Ok((outcome, snapshot.redirects));
            }
            if !cancelled && self.cancel_requested(db, task.acquisition_id)? {
                cancelled = true;
                cmd = Command::Cancel(id);
            } else {
                tokio::time::sleep(Duration::from_millis(75)).await;
                cmd = Command::Poll(id);
            }
        }
    }
}

// Only a well-formed single range that positively identifies an incomplete
// representation rules out the response. This is not a range assembler.
fn strict_subrange(value: &str) -> Option<bool> {
    let (unit, range) = value.trim().split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (bounds, total) = range.split_once('/')?;
    let (start, end) = bounds.split_once('-')?;
    let number = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| s.parse::<u64>().ok())
            .flatten()
    };
    let (start, end, total) = (number(start)?, number(end)?, number(total)?);
    Some(start <= end && end < total && (start > 0 || end + 1 < total))
}
