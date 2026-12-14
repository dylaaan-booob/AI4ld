//! One transfer owns a private path until the execution service acknowledges
//! its native terminal state. Only response metadata crosses the socket.
use super::{BrowserClient, BrowserCommand, BrowserReply};
use serde::{Deserialize, Serialize};
use std::{io, path::PathBuf};
pub use uuid::Uuid;

#[derive(Serialize, Deserialize)]
pub enum Command {
    Start(TransferRequest),
    Poll(Uuid),
    Cancel(Uuid),
    Release(Uuid),
}

#[derive(Serialize, Deserialize)]
pub struct TransferRequest {
    pub id: Uuid,
    pub path: PathBuf,
    pub source: Source,
}

#[derive(Serialize, Deserialize)]
pub enum Source {
    Get(Get),
    Native(super::task::Native),
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Get {
    pub url: String,
    pub referer: Option<String>,
    pub headers: Vec<(String, String)>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub bytes: u64,
    pub total: Option<u64>,
    pub outcome: Option<Outcome>,
    pub redirects: Vec<Response>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Outcome {
    pub status: Status,
    pub file: Option<(u64, u64)>,
    pub writer_closed: bool,
    pub response: Option<Response>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    Completed,
    Cancelled,
    Failed,
    WriteFailed,
    Unconfirmed,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Response {
    pub url: String,
    pub status: i32,
    pub headers: Vec<(String, String)>,
    pub cached: bool,
}

impl BrowserClient {
    pub(crate) async fn transfer(&self, action: Command) -> io::Result<Snapshot> {
        match self.execute(BrowserCommand::Transfer(action)).await? {
            BrowserReply::Transfer(reply) => Ok(reply),
            _ => Err(io::Error::other("材料传输回执类型不符")),
        }
    }
}
