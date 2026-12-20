//! Windows adapter boundary.
//!
//! The first slice intentionally provides contract-safe placeholders. Real
//! registry/PATH, ConPTY, and process probing code belongs here and must stay
//! behind the `RuntimeProvider`, `UserPathStore`, and `ProcessProbe` ports.

pub mod catalog;
#[cfg(windows)]
pub mod client_update;
#[cfg(windows)]
mod composer;
pub mod conpty;
#[cfg(windows)]
pub mod console;
pub mod install;
pub mod lock;
pub mod mysql;
pub mod node;
pub mod path;
pub mod php;
#[cfg(windows)]
pub mod php_extension_catalog;
#[cfg(windows)]
pub mod php_extension_probe;
#[cfg(windows)]
pub mod php_extensions;
#[cfg(windows)]
pub mod php_files;
#[cfg(windows)]
pub mod php_ini;
#[cfg(windows)]
mod php_processes;
#[cfg(windows)]
pub mod php_releases;
#[cfg(windows)]
pub mod php_server;
#[cfg(windows)]
pub mod php_upgrade;
pub mod python;
pub mod shim;
#[cfg(windows)]
pub mod site_project;
#[cfg(windows)]
pub mod site_requirements;
pub mod store;
#[cfg(windows)]
pub mod web_actions;
#[cfg(windows)]
pub mod web_diagnostics;

pub use path::{
    merge_app_owned_entry, path_hash, validate_local_windows_path, WindowsUserPathStore,
};
pub use shim::{run_php_shim_if_invoked, ShimActivation, ShimManager, ShimTarget, PHP_SHIM_NAME};
pub use store::JsonEnvironmentStore;

pub use catalog::{
    create_php_install_spec, embedded_php_catalog, list_php_artifacts, parse_php_catalog,
    CatalogError, PhpArtifactSummary, PhpCatalogArtifact, PhpCatalogDocument,
    EMBEDDED_PHP_CATALOG_JSON,
};
pub use mysql::WindowsMysqlProvider;
pub use node::WindowsNodeProvider;
pub use php::WindowsPhpProvider;
pub use python::WindowsPythonProvider;
#[cfg(windows)]
pub use store::SqliteEnvironmentStore;

#[cfg(test)]
mod tests {
    use super::*;
    use cxszn_menv_domain::{RuntimeFamily, RuntimeRecord};
    use cxszn_menv_ports::{RuntimeProvider, ScanRequest};

    #[test]
    fn provider_is_php_only() {
        let provider = WindowsPhpProvider;
        assert_eq!(provider.family(), RuntimeFamily::Php);
        assert_eq!(
            provider
                .scan(&ScanRequest {
                    family: Some(RuntimeFamily::Node),
                    include_common_locations: false
                })
                .unwrap(),
            Vec::<RuntimeRecord>::new()
        );
    }

    #[test]
    fn node_provider_is_node_only() {
        let provider = WindowsNodeProvider;
        assert_eq!(provider.family(), RuntimeFamily::Node);
        assert_eq!(
            provider
                .scan(&ScanRequest {
                    family: Some(RuntimeFamily::Php),
                    include_common_locations: false
                })
                .unwrap(),
            Vec::<RuntimeRecord>::new()
        );
    }

    #[test]
    fn python_provider_is_python_only() {
        let provider = WindowsPythonProvider;
        assert_eq!(provider.family(), RuntimeFamily::Python);
        assert_eq!(
            provider
                .scan(&ScanRequest {
                    family: Some(RuntimeFamily::Php),
                    include_common_locations: false
                })
                .unwrap(),
            Vec::<RuntimeRecord>::new()
        );
    }

    #[test]
    fn mysql_provider_is_mysql_only() {
        let provider = WindowsMysqlProvider;
        assert_eq!(provider.family(), RuntimeFamily::Mysql);
        assert_eq!(
            provider
                .scan(&ScanRequest {
                    family: Some(RuntimeFamily::Php),
                    include_common_locations: false
                })
                .unwrap(),
            Vec::<RuntimeRecord>::new()
        );
    }
}
