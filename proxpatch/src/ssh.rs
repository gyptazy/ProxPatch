//! The only operation that is not available through the PVE API: running the
//! actual package upgrade. It is executed as root via SSH on the target node.

use std::process::Command;

use anyhow::{bail, Context, Result};
use log::debug;

const DIST_UPGRADE: &str = "DEBIAN_FRONTEND=noninteractive apt-get -y \
    -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold dist-upgrade";

/// Runs `apt-get -y dist-upgrade` on `ip` and blocks until it has finished.
pub fn dist_upgrade(ip: &str) -> Result<()> {
    let output = Command::new("ssh")
        .args([
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=no",
            "-o",
            "UserKnownHostsFile=/dev/null",
            "-o",
            "LogLevel=ERROR",
            "-o",
            "ConnectTimeout=15",
            "-o",
            "ServerAliveInterval=30",
            &format!("root@{ip}"),
            DIST_UPGRADE,
        ])
        .output()
        .context("failed to execute ssh")?;

    for line in String::from_utf8_lossy(&output.stdout).lines() {
        debug!("[{ip}] {line}");
    }
    if !output.status.success() {
        bail!(
            "dist-upgrade on {ip} failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}
