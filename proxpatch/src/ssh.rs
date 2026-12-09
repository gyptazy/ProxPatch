//! Operations that are not available through the PVE API: running the actual
//! package upgrade and setting Ceph flags. They are executed as root via SSH on
//! the target node.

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

/// Printed instead of running the Ceph command when Ceph is not set up on the node.
const NO_CEPH: &str = "proxpatch: ceph not configured";

/// Sets (`enable`) or unsets the Ceph `noout` flag for the CRUSH host `node`.
/// Returns `false` without doing anything if Ceph is not set up on the node.
pub fn ceph_noout(ip: &str, node: &str, enable: bool) -> Result<bool> {
    let action = if enable { "set-group" } else { "unset-group" };
    let script = format!(
        "if ! command -v ceph >/dev/null 2>&1 || ! test -e /etc/pve/ceph.conf; then \
         echo '{NO_CEPH}'; exit 0; fi; ceph osd {action} noout {node}"
    );
    let stdout = run(ip, &format!("ceph osd {action}"), &script)?;
    Ok(!stdout.contains(NO_CEPH))
}

/// Runs `apt-get -y dist-upgrade` on `ip` and blocks until it has finished.
pub fn dist_upgrade(ip: &str) -> Result<()> {
    run(ip, "dist-upgrade", DIST_UPGRADE).map(drop)
}

/// Runs `command` as root on `ip`, logging and returning its output; fails on a
/// non-zero exit. `what` names the command in error messages.
fn run(ip: &str, what: &str, command: &str) -> Result<String> {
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
            command,
        ])
        .stdin(Stdio::null())
        .output()
        .context("failed to execute ssh")?;

    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    for line in stdout.lines() {
        debug!("[{ip}] {line}");
    }
    if !output.status.success() {
        bail!(
            "{what} on {ip} failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(stdout)
}
