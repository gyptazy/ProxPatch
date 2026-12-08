use anyhow::{Context, Result};
use log::{debug, info, warn};
use serde::Deserialize;
use std::fs;
use std::path::Path;
use std::time::Duration;

pub const DEFAULT_CONFIG_PATH: &str = "/etc/proxpatch/proxpatch.yaml";

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// User for SSH connections to the nodes. Non-root users need passwordless sudo.
    pub ssh_user: String,
    /// Do not stop/start ProxLB while nodes are being rebooted.
    pub deactivate_proxlb: bool,
    /// Nodes that are never patched, rebooted or used as migration targets.
    pub excluded_nodes: Vec<String>,
    /// Hours between two patch cycles.
    pub interval_hours: u64,
    /// Package name prefixes that require a reboot when upgraded (kernel, glibc).
    pub reboot_packages: Vec<String>,
    /// Migrate non-HA guests back to their original node after the reboot.
    pub migrate_back: bool,
    /// Allow restart-migration of running non-HA containers (short downtime).
    /// If disabled, nodes with running non-HA containers are not rebooted.
    pub container_restart_migration: bool,
    /// Maximum time to wait for a node to become empty after maintenance mode.
    pub evacuation_timeout_secs: u64,
    /// Maximum time to wait for a node to come back after a reboot.
    pub reboot_timeout_secs: u64,
    /// Maximum time to wait for Ceph placement groups to become active+clean.
    pub ceph_timeout_secs: u64,
    /// File used to resume unfinished work (e.g. after this node rebooted itself).
    pub state_file: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            ssh_user: "root".into(),
            deactivate_proxlb: false,
            excluded_nodes: Vec::new(),
            interval_hours: 6,
            reboot_packages: [
                "proxmox-kernel-",
                "proxmox-default-kernel",
                "pve-kernel-",
                "linux-image-",
                "libc6",
                "libc-bin",
            ]
            .map(String::from)
            .to_vec(),
            migrate_back: true,
            container_restart_migration: false,
            evacuation_timeout_secs: 30 * 60,
            reboot_timeout_secs: 15 * 60,
            ceph_timeout_secs: 30 * 60,
            state_file: "/var/lib/proxpatch/state.json".into(),
        }
    }
}

impl Config {
    pub fn interval(&self) -> Duration {
        Duration::from_secs(self.interval_hours.max(1) * 3600)
    }
    pub fn evacuation_timeout(&self) -> Duration {
        Duration::from_secs(self.evacuation_timeout_secs)
    }
    pub fn reboot_timeout(&self) -> Duration {
        Duration::from_secs(self.reboot_timeout_secs)
    }
    pub fn ceph_timeout(&self) -> Duration {
        Duration::from_secs(self.ceph_timeout_secs)
    }
    pub fn is_excluded(&self, node: &str) -> bool {
        self.excluded_nodes.iter().any(|n| n == node)
    }
}

/// Loads the config from `path`, or from the default location when no path is given.
/// A missing file results in the default configuration.
pub fn load(path: Option<&str>) -> Result<Config> {
    let path = path.unwrap_or(DEFAULT_CONFIG_PATH);

    if !Path::new(path).is_file() {
        if path != DEFAULT_CONFIG_PATH {
            warn!("✗ Config file '{}' is not present. Using defaults.", path);
        } else {
            debug!("✓ No config file at '{}'. Using defaults.", path);
        }
        return Ok(Config::default());
    }

    let content = fs::read_to_string(path).with_context(|| format!("failed to read config '{path}'"))?;
    let config: Config = if content.trim().is_empty() {
        Config::default()
    } else {
        serde_yaml::from_str(&content).with_context(|| format!("failed to parse config '{path}'"))?
    };
    info!("✓ Loaded config from {}", path);
    debug!("! Config: {:#?}", config);
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_config_uses_defaults() {
        let cfg: Config = serde_yaml::from_str("ssh_user: proxpatch\nexcluded_nodes: [pve03]\n").unwrap();
        assert_eq!(cfg.ssh_user, "proxpatch");
        assert!(cfg.is_excluded("pve03"));
        assert!(!cfg.deactivate_proxlb);
        assert_eq!(cfg.interval_hours, 6);
        assert!(cfg.migrate_back);
    }

    #[test]
    fn rejects_unknown_keys() {
        assert!(serde_yaml::from_str::<Config>("ssh_usr: typo\n").is_err());
    }
}
