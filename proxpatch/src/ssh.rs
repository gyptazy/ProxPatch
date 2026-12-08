//! The only operation that is not available through the PVE API: running the
//! actual package upgrade. It is executed as root via SSH on the target node.

use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};
use log::debug;

/// Fully unattended upgrade: no debconf questions, no conffile prompts (keep
/// the local version, also for ucf-managed files), no apt-listchanges pager,
/// no needrestart dialog and waiting for a held dpkg lock instead of failing.
const DIST_UPGRADE: &str = "DEBIAN_FRONTEND=noninteractive \
    APT_LISTCHANGES_FRONTEND=none \
    NEEDRESTART_MODE=a \
    UCF_FORCE_CONFFOLD=1 \
    apt-get -y -q \
    -o Dpkg::Options::=--force-confdef \
    -o Dpkg::Options::=--force-confold \
    -o Dpkg::Use-Pty=0 \
    -o DPkg::Lock::Timeout=600 \
    dist-upgrade </dev/null";

/// Runs `apt-get -y dist-upgrade` on `ip` and blocks until it has finished.
pub fn dist_upgrade(ip: &str) -> Result<()> {
    let output = Command::new("ssh")
        .args([
            "-n",
            "-T",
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
        .stdin(Stdio::null())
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
