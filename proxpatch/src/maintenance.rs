use anyhow::{bail, Context, Result};
use log::{debug, info};
use std::process::Command;

use crate::pve;

/// Enables or disables the node maintenance mode.
///
/// Uses `PUT /nodes/{node}/maintenance` and falls back to
/// `ha-manager crm-command node-maintenance` on releases without that endpoint.
pub fn set(node: &str, enable: bool) -> Result<()> {
    let mode = if enable { "enable" } else { "disable" };

    if let Err(api_err) = pve::set(&format!("/nodes/{node}/maintenance"), &[("maintenance-mode", mode)]) {
        debug!("! Maintenance API unavailable ({:#}), falling back to ha-manager", api_err);
        let output = Command::new("ha-manager")
            .args(["crm-command", "node-maintenance", mode, node])
            .output()
            .context("failed to execute ha-manager")?;
        if !output.status.success() {
            bail!(
                "unable to {} maintenance mode on {}: {:#}; ha-manager: {}",
                mode,
                node,
                api_err,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
    }

    if enable {
        info!("✓ Node {} is now in maintenance mode", node);
    } else {
        info!("✓ Maintenance mode disabled on node {}", node);
    }
    Ok(())
}
