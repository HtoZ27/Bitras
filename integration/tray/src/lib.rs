//! Status-tray service skeleton for bitras (ksni-based).
//!
//! This crate is a **host-wired helper**, not a standalone tray
//! daemon: the host application calls [`spawn_service`] with its
//! [`TrayConfig`], owns the returned `ksni::Handle` and the async
//! runtime it is polled on, and decides the tray lifecycle
//! (spawn at startup, shutdown at exit). The skeleton exposes
//! only id/title/icon; hosts needing menus, activation handling
//! or dynamic updates extend the `ksni::Tray` implementation (or
//! drive ksni directly) -- that policy stays with the host by
//! design.

pub struct TrayConfig {
    pub id: String,
    pub title: String,
    pub icon_name: String,
}

impl Default for TrayConfig {
    fn default() -> Self {
        Self {
            id: "bitras-tray".to_string(),
            title: "Bitras".to_string(),
            icon_name: "bitras".to_string(),
        }
    }
}

impl TrayConfig {
    pub fn valid(&self) -> bool {
        !self.id.is_empty() && !self.title.is_empty() && !self.icon_name.is_empty()
    }
}

pub struct SkeletonTray {
    pub config: TrayConfig,
}

impl ksni::Tray for SkeletonTray {
    fn id(&self) -> String {
        self.config.id.clone()
    }

    fn title(&self) -> String {
        self.config.title.clone()
    }

    fn icon_name(&self) -> String {
        self.config.icon_name.clone()
    }
}

pub async fn spawn_service(config: TrayConfig) -> Result<ksni::Handle<SkeletonTray>, ksni::Error> {
    use ksni::TrayMethods as _;
    SkeletonTray { config }.spawn().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_valid() {
        assert!(TrayConfig::default().valid());
    }

    #[test]
    fn service_exposes_config() {
        use ksni::Tray as _;
        let tray = SkeletonTray {
            config: TrayConfig::default(),
        };
        assert_eq!(tray.id(), "bitras-tray");
        assert_eq!(tray.title(), "Bitras");
        assert_eq!(tray.icon_name(), "bitras");
        fn assert_send<T: Send>() {}
        assert_send::<SkeletonTray>();
    }

    #[test]
    fn invalid_rejects_empty_fields() {
        let empty = TrayConfig {
            id: String::new(),
            ..Default::default()
        };
        assert!(!empty.valid());
    }
}
