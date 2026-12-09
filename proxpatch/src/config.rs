use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;

pub const DEFAULT_CONFIG_PATH: &str = "/etc/proxpatch/proxpatch.yaml";

/// Runtime configuration. Every value is optional in the YAML file.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Seconds to sleep between two patch cycles.
    pub sleep_wait_time: u64,
    /// Seconds to wait for HA guests to be migrated away after enabling maintenance mode.
    pub migration_wait_time: u64,
    /// Set the Ceph `noout` flag for a node during its maintenance.
    pub ceph_support: bool,
    /// Patch the cluster even if some nodes are offline (offline nodes are skipped).
    pub ignore_all_nodes_online: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            sleep_wait_time: 12 * 60 * 60,
            migration_wait_time: 60 * 60,
            ceph_support: true,
            ignore_all_nodes_online: false,
        }
    }
}

impl Config {
    /// Loads the config file, falling back to defaults if it does not exist.
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(content) if content.trim().is_empty() => Ok(Self::default()),
            Ok(content) => serde_yaml::from_str(&content)
                .with_context(|| format!("invalid YAML in {}", path.display())),
            Err(err) if err.kind() == ErrorKind::NotFound => {
                log::info!("No config file at {}, using defaults", path.display());
                Ok(Self::default())
            }
            Err(err) => Err(err).with_context(|| format!("cannot read {}", path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_yaml_keeps_defaults() {
        let config: Config = serde_yaml::from_str("sleep_wait_time: 60\n").unwrap();
        assert_eq!(config.sleep_wait_time, 60);
        assert_eq!(config.migration_wait_time, 3600);
        assert!(config.ceph_support);
        assert!(!config.ignore_all_nodes_online);
    }

    #[test]
    fn ceph_support_can_be_disabled() {
        let config: Config = serde_yaml::from_str("ceph_support: False\n").unwrap();
        assert!(!config.ceph_support);
    }
}
