//! Persistent state that lets ProxPatch finish interrupted work.
//!
//! The most important case is the node ProxPatch runs on: it is patched last and
//! reboots itself. After the reboot, systemd starts ProxPatch again, which reads
//! this file, disables maintenance mode, unsets Ceph `noout` and migrates guests back.

use anyhow::{Context, Result};
use log::warn;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::evacuate::Migration;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Node currently taken out of service by ProxPatch.
    pub active: Option<ActiveNode>,
    /// ProxPatch set the Ceph `noout` flag.
    pub ceph_noout: bool,
    /// ProxPatch stopped ProxLB and has to start it again.
    pub proxlb_stopped: bool,
    /// Kernel mismatches that persisted after a reboot (node → expected kernel).
    /// They are not reported as reboot reason again to avoid reboot loops.
    pub kernel_mismatch_ignored: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveNode {
    pub node: String,
    /// Uptime before the reboot, used to detect that the node actually rebooted.
    pub uptime_before: u64,
    pub maintenance: bool,
    pub rebooting: bool,
    /// Non-HA guests ProxPatch moved away from the node.
    pub evacuated: Vec<Migration>,
}

impl State {
    pub fn load(path: &str) -> Self {
        match fs::read_to_string(path) {
            Ok(content) => serde_json::from_str(&content).unwrap_or_else(|e| {
                warn!("✗ Ignoring unreadable state file {}: {}", path, e);
                State::default()
            }),
            Err(_) => State::default(),
        }
    }

    pub fn save(&self, path: &str) -> Result<()> {
        if let Some(dir) = Path::new(path).parent() {
            fs::create_dir_all(dir).with_context(|| format!("failed to create {}", dir.display()))?;
        }
        let tmp = format!("{path}.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?).with_context(|| format!("failed to write {tmp}"))?;
        fs::rename(&tmp, path).with_context(|| format!("failed to write {path}"))?;
        Ok(())
    }
}
