use super::{AccessService, Entry, settings};
use crate::access::{PRODUCTS, Product};
use base64::prelude::*;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use reqwest::Url;
use std::sync::LazyLock;

// Allfold carsi_entry.py at 336f47f2: quote components, not form fields.
fn encode(value: &str) -> String {
    const ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    utf8_percent_encode(value, ESCAPE).to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortalReason {
    Explicit,
    Wos,
    NoTemplate,
    MissingParameter,
    Initiator,
    WrongHost,
    Refused(u16),
}

pub(super) enum VisitError {
    Portal(PortalReason),
    Stopped(super::SchoolStop),
    Failed(String),
}

impl From<&str> for VisitError {
    fn from(message: &str) -> Self {
        Self::Failed(message.into())
    }
}

impl From<String> for VisitError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl VisitError {
    pub(super) fn message(self) -> String {
        use PortalReason::*;
        match self {
            Self::Failed(message) => message,
            Self::Stopped(reason) => reason.code().into(),
            Self::Portal(reason) => {
                let reason = match reason {
                    Explicit => return "本次指定 CARSI 门户".into(),
                    Wos => return "Web of Science 使用 CARSI 门户".into(),
                    NoTemplate => "产品无 WAYFless 模板".into(),
                    MissingParameter => "缺少 WAYFless 参数".into(),
                    Initiator => "未离开 WAYFless 发起页".into(),
                    WrongHost => "目标主机与服务不符".into(),
                    Refused(status) => format!("同源 WAYFless 入口 HTTP {status}"),
                };
                format!("{reason}，已转入 Portal")
            }
        }
    }
}

fn host(url: &Url) -> Option<&str> {
    let name = url.host_str()?.trim_end_matches('.');
    Some(name.strip_prefix("www.").unwrap_or(name))
}

pub(super) struct Route {
    pub address: Url,
    pub idp: String,
    pub portal: Option<PortalReason>,
    pub directory_origin: Option<String>,
    pub wos: bool,
    hosts: Vec<String>,
}

impl Route {
    // Collect only literal destinations before substituting the IdP. Directory
    // addresses without a scheme contribute host evidence, never navigation.
    fn new(
        product: &Product,
        idp: String,
        entry: &Entry,
        portal: Option<PortalReason>,
    ) -> Result<Self, VisitError> {
        use PortalReason::*;
        let Entry::Carsi {
            gale_location_id,
            product_tenant_id,
            institution_resource_url,
            ..
        } = entry
        else {
            unreachable!()
        };
        // WoS enters through the purchased resource. Its catalog template is
        // retained as source data, not an alternative login or landing host.
        let wos = product.production == "Web of Science";
        let portal = portal.or(wos.then_some(Wos));
        let template = if wos {
            ""
        } else {
            product.wayfless_url_template.as_deref().unwrap_or_default()
        };
        if portal.is_none() && template.is_empty() {
            return Err(VisitError::Portal(NoTemplate));
        }
        let mut address = template.replace("{idp_entity_id}", &encode(&idp));
        for (name, value) in [
            ("{gale_location_id}", gale_location_id),
            ("{institution_resource_url}", institution_resource_url),
        ] {
            if let Some(value) = value {
                address = address.replace(name, &encode(value));
            }
        }
        if let Some(value) = product_tenant_id {
            address = address.replace("{product_tenant_id}", &encode(&encode(value)));
        }
        if address.contains("{statista_auth_target}") {
            let target = format!(
                "https://shibboleth.statista.com/index.php?idp={}",
                encode(&BASE64_STANDARD.encode(&idp))
            );
            address = address.replace("{statista_auth_target}", &encode(&target));
        }
        if portal.is_some() {
            // Preselect the configured institution only for the Portal entry.
            // The return from /wxds must go to the directory, never back here.
            address = format!(
                "https://ds.carsi.edu.cn/Shibboleth.sso/Login?entityID={}&target={}",
                encode(&idp),
                encode("https://ds.carsi.edu.cn/wxds")
            );
        }
        if address.contains('{') {
            return Err(VisitError::Portal(MissingParameter));
        }
        let address = Url::parse(&address).map_err(|_| "无效的 WAYFless 入口")?;
        static LITERAL: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"https?://[a-zA-Z0-9.-]+").unwrap());
        let decoded = percent_decode_str(template).decode_utf8_lossy();
        let decoded = percent_decode_str(&decoded).decode_utf8_lossy();
        let directory = if product.url.contains("://") {
            product.url.clone()
        } else {
            format!("https://{}", product.url)
        };
        let hosts = LITERAL
            .find_iter(&decoded)
            .map(|m| m.as_str())
            .chain([directory.as_str()])
            .chain(institution_resource_url.as_deref())
            .filter_map(|value| Url::parse(value).ok())
            .filter_map(|url| host(&url).map(str::to_owned))
            .collect();
        #[cfg(feature = "test-support")]
        let (address, hosts) = loopback(address, hosts)?;
        // A bare directory hostname provides landing evidence, not an origin.
        let directory_origin = Url::parse(product.url.trim())
            .ok()
            .filter(|u| {
                matches!(u.scheme(), "https" | "http")
                    && u.username().is_empty()
                    && u.password().is_none()
            })
            .map(|u| u.origin().ascii_serialization());
        Ok(Self {
            address,
            directory_origin,
            wos,
            hosts,
            idp,
            portal,
        })
    }

    pub fn initiator(&self, url: &Url) -> bool {
        url.origin() == self.address.origin()
            && url.path() == self.address.path()
            && url.query_pairs().any(|(key, _)| {
                matches!(
                    key.to_ascii_lowercase().as_str(),
                    "auth"
                        | "eid"
                        | "entity"
                        | "entityid"
                        | "idp"
                        | "partneridpid"
                        | "state"
                        | "targeturl"
                )
            })
    }

    pub fn landing(&self, url: &Url) -> Result<(), VisitError> {
        if self.wos && !crate::provider::wos::query::is_service_origin(url) {
            return Err("未到达 Web of Science 服务站点".into());
        }
        let actual = host(url).ok_or("无法确认目标主机")?;
        if !self.hosts.iter().any(|name| name == actual) {
            return Err(VisitError::Portal(PortalReason::WrongHost));
        }
        Ok(())
    }
}

pub(super) fn route(
    service: &AccessService,
    portal: Option<PortalReason>,
) -> Result<Route, VisitError> {
    let Entry::Carsi { production, .. } = &service.entry else {
        unreachable!()
    };
    let product = PRODUCTS
        .iter()
        .find(|p| p.production == *production)
        .ok_or("服务配置已变更")?;
    let settings = settings().map_err(|_| "服务配置已变更")?;
    if !settings.services.contains(service) {
        return Err("服务配置已变更".into());
    }
    if let Some(reason) = &product.unavailable_reason {
        return Err(reason.clone().into());
    }
    let idp = settings.idp_entity_id.ok_or("请先选择机构")?;
    match Route::new(product, idp.clone(), &service.entry, portal) {
        Err(VisitError::Portal(reason)) => Route::new(product, idp, &service.entry, Some(reason)),
        result => result,
    }
}

#[cfg(feature = "test-support")]
fn loopback(url: Url, mut hosts: Vec<String>) -> Result<(Url, Vec<String>), String> {
    let mut fixture = std::env::var("AI4LD_TEST_URL")
        .ok()
        .and_then(|s| Url::parse(&s).ok())
        .filter(|u| {
            u.scheme() == "http"
                && u.host_str() == Some("127.0.0.1")
                && u.port().is_some()
                && u.path() == "/wayfless"
        })
        .ok_or("环回样本未就绪")?;
    fixture.set_path(url.path());
    fixture.set_query(url.query());
    // The fixture serves declared product domains on localhost, while
    // the entry and negative controls stay on the numeric loopback host.
    let aliases = std::env::var("AI4LD_TEST_CARSI_TARGETS").unwrap_or_default();
    for name in &mut hosts {
        if aliases.split(',').any(|alias| alias == name) {
            *name = "localhost".into();
        }
    }
    Ok((fixture, hosts))
}
