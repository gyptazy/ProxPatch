//! ProxLB would counteract the evacuation by rebalancing guests, so it is
//! stopped while ProxPatch reboots nodes.

use anyhow::{bail, Result};
use log::{debug, info};
use std::process::Command;

fn systemctl(args: &[&str]) -> Result<bool> {
    Ok(Command::new("systemctl").args(args).output()?.status.success())
}

/// Whether ProxLB is installed and currently running.
pub fn is_running() -> bool {
    let installed = Command::new("dpkg")
        .args(["-s", "proxlb"])
        .output()
        .is_ok_and(|o| o.status.success());
    let running = installed && systemctl(&["is-active", "--quiet", "proxlb.service"]).unwrap_or(false);
    debug!("✓ ProxLB installed: {}, running: {}", installed, running);
    running
}

pub fn set_running(run: bool) -> Result<()> {
    let action = if run { "start" } else { "stop" };
    if !systemctl(&[action, "proxlb.service"])? {
        bail!("systemctl {action} proxlb.service failed");
    }
    info!("✓ ProxLB {}", if run { "started" } else { "stopped" });
    Ok(())
}
