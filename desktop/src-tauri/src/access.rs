use ai4ld_core::access::{
    self, AccessSettings, Change, INSTITUTIONS, Institution, PRODUCTS, Product,
};

#[tauri::command]
pub fn access_catalog() -> (&'static [Institution], &'static [Product]) {
    (&INSTITUTIONS, &PRODUCTS)
}

#[tauri::command]
pub async fn access_settings(change: Option<Change>) -> Result<AccessSettings, String> {
    match change {
        Some(change) => access::change_async(change).await,
        None => access::settings(),
    }
    .map_err(|error| error.message)
}

#[tauri::command]
pub async fn access_service(
    request: access::prepare::Request,
) -> Result<access::prepare::Status, String> {
    request.run(|_| {}).await.map_err(|error| error.message)
}

#[tauri::command]
pub fn access_batches(session: tauri::State<'_, access::prepare::Session>) -> Vec<String> {
    session.batch_ids()
}

#[tauri::command]
pub async fn access_batch(
    request: access::prepare::batch::Command,
) -> Result<access::prepare::batch::Report, String> {
    request
        .run(false, |_, _| {})
        .await
        .map_err(|error| error.message)
}

#[tauri::command]
pub async fn access_resolve(paper: String) -> Result<Vec<access::RecordAccess>, String> {
    access::resolve(&paper).map_err(|error| error.message)
}

use ai4ld_core::provider::CancellationToken;
use std::sync::Mutex;

// The settings panel has one active lookup. An obsolete panel can only
// withdraw its own request, independently of CLI subscribers.
static DISCOVERY: Mutex<Option<(String, CancellationToken)>> = Mutex::new(None);

#[tauri::command]
pub fn cancel_discovery(request: String) {
    let mut current = DISCOVERY.lock().unwrap();
    if let Some((id, token)) = current.as_ref()
        && *id == request
    {
        token.cancel();
        current.take();
    }
}

#[tauri::command]
pub async fn access_discover(
    request: String,
    issn: String,
    source_id: Option<String>,
) -> Result<access::Discovery, String> {
    let token = CancellationToken::new();
    if let Some((_, old)) = DISCOVERY
        .lock()
        .unwrap()
        .replace((request.clone(), token.clone()))
    {
        old.cancel();
    }
    let result =
        ai4ld_core::run::discover_until(&issn, source_id.as_deref(), token.cancelled()).await;
    cancel_discovery(request);
    result.map_err(|error| error.message)
}
