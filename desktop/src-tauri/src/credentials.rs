use ai4ld_core::access::{
    self,
    credentials::{Action, Status, XMU},
};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

mod keychain;
use keychain::Keychain;

static STORE: std::sync::LazyLock<Mutex<Keychain>> = std::sync::LazyLock::new(|| {
    #[cfg(not(feature = "desktop-test"))]
    let vault = Keychain::System("org.ai4ld.desktop.xmu".into());
    #[cfg(feature = "desktop-test")]
    let vault = match std::env::var("AI4LD_KEYCHAIN_SAMPLE") {
        Ok(id) if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Keychain::System(format!("org.ai4ld.review.{id}"))
        }
        _ => Keychain::Mock(None),
    };
    Mutex::new(vault)
});

#[derive(Serialize, Deserialize)]
pub struct Credentials {
    username: String,
    password: String,
}

impl Credentials {
    fn valid(&self) -> bool {
        !self.username.trim().is_empty() && !self.password.is_empty()
    }
}

fn read(store: &Keychain) -> Result<Option<Credentials>, &'static str> {
    store
        .read()?
        .map(|bytes| {
            serde_json::from_slice::<Credentials>(&bytes)
                .ok()
                .filter(Credentials::valid)
                .ok_or("系统钥匙串中的凭据不可用，请重新保存")
        })
        .transpose()
}

pub fn status() -> Status {
    let configured = read(&STORE.lock().unwrap())
        .ok()
        .map(|value| value.is_some());
    let selected = access::settings().is_ok_and(|s| s.idp_entity_id.as_deref() == Some(XMU));
    let action = match configured {
        None => Some(Action::CheckKeychain),
        _ if !selected => Some(Action::SelectXmu),
        Some(false) => Some(Action::SaveOrSignIn),
        Some(true) => None,
    };
    Status {
        configured,
        available: action.is_none(),
        action,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edit {
    Save(Credentials),
    Delete,
}

// Only registered in the privileged Tauri window. Local BrowserCommand has
// no equivalent mutation or field through which secrets can be returned.
#[tauri::command]
pub async fn xmu_credentials(
    edit: Option<Edit>,
    session: tauri::State<'_, access::prepare::Session>,
) -> Result<bool, &'static str> {
    if cfg!(all(
        feature = "platform-review",
        not(feature = "desktop-test")
    )) && edit.is_some()
    {
        return Err("验收环境仅可使用已保存的机构凭据，请在日常应用中管理");
    }
    let (saved, drained) = {
        let mut store = STORE.lock().unwrap();
        let saved = match edit {
            None => return Ok(read(&store)?.is_some()),
            Some(Edit::Delete) => {
                store.write(None)?;
                false
            }
            Some(Edit::Save(value)) => {
                if !value.valid() {
                    return Err("请填写厦门大学账号和密码");
                }
                store.write(Some(
                    serde_json::to_vec(&value).map_err(|_| "无法保存凭据")?,
                ))?;
                true
            }
        };
        (saved, session.credentials_changed())
    };
    drained.await;
    Ok(saved)
}

pub fn dispatch(
    app: &tauri::AppHandle,
    action: access::prepare::Authorization,
) -> Option<ai4ld_core::browser::task::PageOperation> {
    use ai4ld_core::browser::task::TaskReply;
    use tauri::Manager;
    let secret = if action.login() {
        Some(read(&STORE.lock().unwrap()).ok()??)
    } else {
        None
    };
    let handle = app.clone();
    app.run_on_main_thread_blocking(move || {
        let _guard = STORE.try_lock().ok()?;
        let session = handle.state::<access::prepare::Session>();
        let command = action.command(
            &session,
            secret
                .as_ref()
                .map(|c| (c.username.as_str(), c.password.as_str())),
        )?;
        match crate::BrowserSession::task(&handle, command).ok()? {
            TaskReply::Accepted(op) => Some(op),
            _ => None,
        }
    })
    .ok()
    .flatten()
}
