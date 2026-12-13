use super::{BrowserClient, BrowserCommand, BrowserReply};
use serde::{Deserialize, Serialize};
use std::{io, time::Duration};
use uuid::Uuid;

// Even 4 JSON bytes per octet leaves room for metadata in a 4 MiB IPC frame.
pub const MAX_GET_BYTES: usize = 512 * 1024;

#[derive(Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct GetId(Uuid);

#[derive(Serialize, Deserialize)]
pub enum GetCommand {
    Start {
        id: GetId,
        url: String,
        limit: usize,
    },
    Poll(GetId),
    Cancel(GetId),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GetResponse {
    pub url: String,
    pub status: i32,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum GetOutcome {
    Response(GetResponse),
    Redirect { status: i32, location: String },
    TooLarge,
    Cancelled,
    Failed(String),
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GetCancellation {
    Accepted,
    AlreadyFinished,
}

#[derive(Serialize, Deserialize)]
pub enum GetReply {
    Cancellation(GetCancellation),
    Started,
    Pending,
    Complete(GetOutcome),
}

pub struct BrowserGet {
    host: BrowserClient,
    id: GetId,
}

impl BrowserClient {
    /// Start one HTTP(S) request in the literature context, stopping at
    /// redirects. The limit applies to delivered bytes, up to MAX_GET_BYTES.
    pub async fn start_get(&self, url: String, limit: usize) -> io::Result<BrowserGet> {
        let id = GetId(Uuid::new_v4());
        let start = GetCommand::Start { id, url, limit };
        match self.execute(BrowserCommand::Get(start)).await? {
            BrowserReply::Get(GetReply::Started) => Ok(BrowserGet {
                host: self.clone(),
                id,
            }),
            _ => Err(io::Error::other("桌面宿主回执类型不符")),
        }
    }
}

impl BrowserGet {
    /// Requests cancellation. Only wait() reports the native terminal state.
    pub async fn cancel(&self) -> io::Result<GetCancellation> {
        match self
            .host
            .execute(BrowserCommand::Get(GetCommand::Cancel(self.id)))
            .await?
        {
            BrowserReply::Get(GetReply::Cancellation(status)) => Ok(status),
            _ => Err(io::Error::other("桌面宿主回执类型不符")),
        }
    }

    /// Dropping a waiter leaves the native request running. Only the last
    /// 16 completed GETs are retained by the original desktop instance.
    pub async fn wait(&self) -> io::Result<GetOutcome> {
        loop {
            let result = self
                .host
                .execute(BrowserCommand::Get(GetCommand::Poll(self.id)))
                .await;
            match result.map_err(|e| io::Error::other(format!("无法确认 GET 结果：{e}")))? {
                BrowserReply::Get(GetReply::Complete(outcome)) => return Ok(outcome),
                BrowserReply::Get(GetReply::Pending) => {
                    tokio::time::sleep(Duration::from_millis(100)).await
                }
                _ => return Err(io::Error::other("桌面宿主回执类型不符")),
            }
        }
    }
}
