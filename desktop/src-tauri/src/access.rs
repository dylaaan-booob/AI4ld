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
pub async fn access_resolve(paper: String) -> Result<Vec<access::RecordAccess>, String> {
    access::resolve(&paper).map_err(|error| error.message)
}
