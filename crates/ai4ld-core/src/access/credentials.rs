//! The only credential information available across desktop IPC.
use crate::{
    ErrorKind, Result,
    browser::{BrowserClient, BrowserCommand, BrowserReply},
};
use serde::{Deserialize, Serialize};

pub const XMU: &str = "https://idp.xmu.edu.cn/idp/shibboleth";

#[derive(Serialize, Deserialize)]
pub struct Status {
    pub configured: Option<bool>,
    pub available: bool,
    pub action: Option<Action>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    SaveOrSignIn,
    CheckKeychain,
    SelectXmu,
}

#[tokio::main(flavor = "current_thread")]
pub async fn status() -> Result<Status> {
    let unavailable = || {
        super::prepare::error(
            ErrorKind::Runtime,
            "无法确认厦门大学凭据状态，请在桌面设置中检查",
        )
    };
    let client = BrowserClient::connect().await.map_err(|_| unavailable())?;
    match client.execute(BrowserCommand::CredentialStatus).await {
        Ok(BrowserReply::CredentialStatus(state)) => Ok(state),
        _ => Err(unavailable()),
    }
}
