//! Versioned, optional QuickJS bridge permissions. Unknown declarations fail closed.
use core_model::{AppError, SiteConfig};
use serde::Deserialize;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JsPermissions {
    pub network: bool,
    pub local_read: bool,
    pub local_write: bool,
    pub local_delete: bool,
    pub file_source: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    permissions: Vec<String>,
}

impl JsPermissions {
    /// Existing sites without a manifest retain the original bridge behavior.
    pub const LEGACY: Self = Self {
        network: true,
        local_read: true,
        local_write: true,
        local_delete: true,
        file_source: true,
    };

    /// Validate the explicit manifest before fetching or starting the script.
    pub fn for_site(site: &SiteConfig) -> Result<Self, AppError> {
        let Some(value) = site.ext.as_ref().and_then(|ext| ext.get("dragonfly")) else {
            return Ok(Self::LEGACY);
        };
        let reject = |message: &str| AppError::Spider {
            site_key: site.key.clone(),
            message: format!("QuickJS 插件声明不兼容：{message}"),
        };
        if !value.is_object() {
            return Err(reject("dragonfly 必须是对象"));
        }
        let manifest =
            Manifest::deserialize(value).map_err(|_| reject("检查 version 与 permissions"))?;
        if manifest.version != 1 {
            return Err(reject("仅支持版本 1"));
        }
        let mut requested = Self::default();
        for capability in manifest.permissions {
            match capability.as_str() {
                "network" => requested.network = true,
                "local.read" => requested.local_read = true,
                "local.write" => requested.local_write = true,
                "local.delete" => requested.local_delete = true,
                "source.file" => requested.file_source = true,
                _ => return Err(reject("包含未知权限")),
            }
        }
        Ok(requested)
    }

    pub(super) fn restricted_by(self, limit: Self) -> Self {
        Self {
            network: self.network && limit.network,
            local_read: self.local_read && limit.local_read,
            local_write: self.local_write && limit.local_write,
            local_delete: self.local_delete && limit.local_delete,
            file_source: self.file_source && limit.file_source,
        }
    }
}
