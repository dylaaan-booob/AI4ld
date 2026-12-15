pub mod credentials;
pub(crate) mod gokb;
pub use gokb::Discovery;
mod mapping;
pub(crate) mod observation;
pub mod prepare;
pub use mapping::*;
pub(crate) mod url;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
pub use url::display_address;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Institution {
    pub name: String,
    pub name_en: String,
    pub idp_entity_id: String,
}

pub static INSTITUTIONS: LazyLock<Vec<Institution>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("institutions.json")).expect("bundled CARSI institutions")
});

pub fn institutions(query: &str) -> Vec<&'static Institution> {
    let query = query.trim().to_lowercase();
    INSTITUTIONS
        .iter()
        .filter(|i| {
            i.name.to_lowercase().contains(&query)
                || i.name_en.to_lowercase().contains(&query)
                || i.idp_entity_id.to_lowercase().contains(&query)
        })
        .collect()
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Product {
    pub production: String,
    pub product_name: String,
    /// Directory evidence only. May be a bare host.
    pub url: String,
    pub wayfless_url_template: Option<String>,
    pub unavailable_reason: Option<String>,
}

pub static PRODUCTS: LazyLock<Vec<Product>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("products.json")).expect("bundled CARSI products")
});

pub fn products(query: &str) -> Vec<&'static Product> {
    let query = query.trim().to_lowercase();
    PRODUCTS
        .iter()
        .filter(|p| {
            p.production.to_lowercase().contains(&query)
                || p.product_name.to_lowercase().contains(&query)
        })
        .collect()
}

use crate::{Error, ErrorKind, Result, config};
use std::path::Path;
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Entry {
    Direct {
        url: String,
    },
    Carsi {
        production: String,
        product_tenant_id: Option<String>,
        gale_location_id: Option<String>,
        institution_resource_url: Option<String>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AccessService {
    pub id: Uuid,
    pub revision: Uuid,
    pub entry: Entry,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AccessSettings {
    pub idp_entity_id: Option<String>,
    pub institution_revision: Uuid,
    pub services: Vec<AccessService>,
    #[serde(default)]
    pub mappings: Vec<Mapping>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    MapCarsi {
        production: String,
        issn: String,
        source_id: Option<String>,
        revision: Option<Uuid>,
    },
    Map {
        service_id: Uuid,
        target: MappingTarget,
        revision: Option<Uuid>,
    },
    Unmap {
        revision: Uuid,
    },
    Institution {
        idp_entity_id: Option<String>,
        revision: Uuid,
    },
    Add {
        entry: Entry,
        institution_revision: Option<Uuid>,
    },
    Update {
        id: Uuid,
        revision: Uuid,
        entry: Entry,
        institution_revision: Option<Uuid>,
    },
    Remove {
        #[serde(default)]
        unlink: Vec<Uuid>,
        id: Uuid,
        revision: Uuid,
    },
}

pub fn settings() -> Result<AccessSettings> {
    config::access_settings(None, |_| Ok(()))
}

#[tokio::main(flavor = "current_thread")]
pub async fn change(change: Change) -> Result<AccessSettings> {
    change_async(change).await
}

pub async fn change_async(change: Change) -> Result<AccessSettings> {
    use crate::browser::{BrowserClient, BrowserCommand, BrowserReply};
    if matches!(
        change,
        Change::Add { .. } | Change::Map { .. } | Change::MapCarsi { .. } | Change::Unmap { .. }
    ) {
        return config::access_settings(Some(change), |_| Ok(()));
    }
    // Do not start a browser for settings. Keep a cold host from taking
    // ownership between checking for one and publishing the new revision.
    let unavailable = || {
        prepare::error(
            ErrorKind::Runtime,
            "无法确认桌面宿主的配置变更结果，请重新读取配置",
        )
    };
    let owner = crate::local_ipc::lock_file("browser.lock")
        .map_err(|_| prepare::error(ErrorKind::Config, "无法保存访问配置，未取得宿主状态锁"))?;
    match owner.try_lock_shared() {
        Ok(()) => config::access_settings(Some(change), |_| Ok(())),
        Err(std::fs::TryLockError::WouldBlock) => {
            let client = BrowserClient::existing().await.map_err(|_| unavailable())?;
            match client.execute(BrowserCommand::ChangeAccess(change)).await {
                Ok(BrowserReply::AccessChanged(result)) => *result,
                _ => Err(unavailable()),
            }
        }
        Err(_) => Err(unavailable()),
    }
}

impl Entry {
    fn has_parameters(&self) -> bool {
        match self {
            Self::Carsi {
                product_tenant_id,
                gale_location_id,
                institution_resource_url,
                ..
            } => {
                product_tenant_id.is_some()
                    || gale_location_id.is_some()
                    || institution_resource_url.is_some()
            }
            Self::Direct { .. } => false,
        }
    }
}

impl AccessSettings {
    pub fn institution(&self) -> Option<&'static Institution> {
        let id = self.idp_entity_id.as_ref()?;
        INSTITUTIONS.iter().find(|i| i.idp_entity_id == *id)
    }

    pub(crate) fn validate(&self, path: &Path) -> Result<()> {
        if self.idp_entity_id.is_some() && self.institution().is_none() {
            return Err(Error::new(
                ErrorKind::Config,
                "请选择目录中已有的 IdP Entity ID",
                path,
            ));
        }
        let mut ids = std::collections::HashSet::new();
        for service in &self.services {
            match &service.entry {
                Entry::Direct { url } if !url::public(url) => {
                    return Err(Error::new(
                        ErrorKind::Config,
                        "需要公开且稳定的 HTTP(S) 入口，请移除凭据、临时参数和片段",
                        path,
                    ));
                }
                Entry::Carsi {
                    production,
                    product_tenant_id,
                    gale_location_id,
                    institution_resource_url,
                } => {
                    let product = PRODUCTS
                        .iter()
                        .find(|p| p.production == *production)
                        .ok_or_else(|| {
                            Error::new(ErrorKind::Config, "请选择目录中已有的 CARSI 产品", path)
                        })?;
                    if service.entry.has_parameters() && self.idp_entity_id.is_none() {
                        return Err(Error::new(
                            ErrorKind::Config,
                            "设置机构专用入口参数前请先选择机构",
                            path,
                        ));
                    }
                    let template = product.wayfless_url_template.as_deref().unwrap_or_default();
                    let public_id = |id: &str| {
                        !id.trim().is_empty()
                            && id.chars().count() <= 512
                            && id
                                .chars()
                                .all(|c| c.is_alphanumeric() || " -._~/:+".contains(c))
                            && !id.contains("://")
                    };
                    if product_tenant_id
                        .as_deref()
                        .is_some_and(|v| !template.contains("{product_tenant_id}") || !public_id(v))
                        || gale_location_id.as_deref().is_some_and(|v| {
                            !template.contains("{gale_location_id}") || !public_id(v)
                        })
                        || institution_resource_url.as_deref().is_some_and(|v| {
                            !template.contains("{institution_resource_url}") || !url::public(v)
                        })
                    {
                        return Err(Error::new(
                            ErrorKind::Config,
                            "请仅提供当前模板适用的公开机构标识或资源网址",
                            path,
                        ));
                    }
                }
                _ => {}
            }
            if !ids.insert(service.id) {
                return Err(Error::new(ErrorKind::Config, "访问服务 UUID 重复", path));
            }
        }
        self.validate_mappings(path)
    }

    pub(crate) fn carsi_service(
        &self,
        name: &str,
    ) -> std::result::Result<Option<&AccessService>, &'static str> {
        let mut matches = self
            .services
            .iter()
            .filter(|s| matches!(&s.entry, Entry::Carsi {production,..} if production == name));
        let first = matches.next();
        if matches.next().is_some() {
            return Err("该产品存在多个访问服务，请先核对服务及来源映射");
        }
        Ok(first)
    }

    fn check_product(&self, entry: &Entry, own: Option<Uuid>, path: &Path) -> Result<()> {
        if let Entry::Carsi { production, .. } = entry
            && let Some(existing) = self
                .carsi_service(production)
                .map_err(|message| Error::new(ErrorKind::AccessConflict, message, path))?
            && Some(existing.id) != own
        {
            return Err(Error::new(
                ErrorKind::AccessConflict,
                format!("该产品已有访问服务 {}，请修改原服务", existing.id),
                path,
            ));
        }
        Ok(())
    }

    pub(crate) fn apply(&mut self, change: Change, path: &Path) -> Result<()> {
        let index = |id, revision| {
            self.services
                .iter()
                .position(|s| s.id == id && s.revision == revision)
                .ok_or_else(|| {
                    Error::new(
                        ErrorKind::AccessConflict,
                        "服务已变更或不存在，请重新读取配置",
                        path,
                    )
                })
        };
        let check_school = |entry: &Entry, revision: Option<Uuid>| {
            if entry.has_parameters() && revision != Some(self.institution_revision) {
                return Err(Error::new(
                    ErrorKind::AccessConflict,
                    "请核对当前机构并提供最新机构版本",
                    path,
                ));
            }
            Ok(())
        };
        match change {
            Change::MapCarsi {
                production,
                issn,
                source_id,
                revision,
            } => {
                let service_id = self
                    .carsi_service(&production)
                    .map_err(|message| Error::new(ErrorKind::AccessConflict, message, path))?
                    .map(|s| s.id)
                    .unwrap_or_else(|| {
                        let service_id = Uuid::new_v4();
                        self.services.push(AccessService {
                            id: service_id,
                            revision: Uuid::new_v4(),
                            entry: Entry::Carsi {
                                production,
                                product_tenant_id: None,
                                gale_location_id: None,
                                institution_resource_url: None,
                            },
                        });
                        service_id
                    });
                self.map(
                    MappingTarget::Journal { issn, source_id },
                    service_id,
                    revision,
                    path,
                )?;
            }
            Change::Map {
                service_id,
                target,
                revision,
            } => self.map(target, service_id, revision, path)?,
            Change::Unmap { revision } => self.unmap(revision, path)?,
            Change::Institution {
                idp_entity_id,
                revision,
            } => {
                if revision != self.institution_revision {
                    return Err(Error::new(
                        ErrorKind::AccessConflict,
                        "机构已变更，请重新读取配置",
                        path,
                    ));
                }
                if self.idp_entity_id != idp_entity_id {
                    self.idp_entity_id = idp_entity_id;
                    self.institution_revision = Uuid::new_v4();
                    for service in &mut self.services {
                        if let Entry::Carsi {
                            gale_location_id,
                            product_tenant_id,
                            institution_resource_url,
                            ..
                        } = &mut service.entry
                        {
                            *gale_location_id = None;
                            *product_tenant_id = None;
                            *institution_resource_url = None;
                            service.revision = Uuid::new_v4();
                        }
                    }
                }
            }
            Change::Add {
                entry,
                institution_revision,
            } => {
                check_school(&entry, institution_revision)?;
                self.check_product(&entry, None, path)?;
                self.services.push(AccessService {
                    id: Uuid::new_v4(),
                    revision: Uuid::new_v4(),
                    entry,
                });
            }
            Change::Update {
                id,
                revision,
                entry,
                institution_revision,
            } => {
                check_school(&entry, institution_revision)?;
                let i = index(id, revision)?;
                self.check_product(&entry, Some(id), path)?;
                if self.services[i].entry != entry {
                    self.services[i] = AccessService {
                        id,
                        revision: Uuid::new_v4(),
                        entry,
                    };
                }
            }
            Change::Remove {
                id,
                revision,
                unlink,
            } => {
                let i = index(id, revision)?;
                self.unlink(id, unlink, path)?;
                self.services.remove(i);
            }
        }
        Ok(())
    }
}
