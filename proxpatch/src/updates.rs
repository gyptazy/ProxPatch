//! Package updates: refreshing and listing via the API, upgrading via SSH.

use anyhow::Result;
use std::fmt;
use std::time::Duration;

use crate::models::AptPackage;
use crate::pve;
use crate::ssh::Ssh;

/// Marker file that flags a pending reboot. It lives on tmpfs and is
/// therefore removed by the reboot itself.
const REBOOT_MARKER: &str = "/var/run/reboot-required";

/// Runs `apt-get update` on the node (as API worker task).
pub fn refresh(node: &str) -> Result<()> {
    pve::create_and_wait(&format!("/nodes/{node}/apt/update"), &[], Duration::from_secs(600))
}

/// Lists the packages that would be upgraded on the node.
pub fn pending(node: &str) -> Result<Vec<AptPackage>> {
    pve::get(&format!("/nodes/{node}/apt/update"))
}

/// Pending packages that require a reboot (kernel, glibc, ...), matched by name prefix.
pub fn reboot_relevant<'a>(pending: &'a [AptPackage], prefixes: &[String]) -> Vec<&'a str> {
    pending
        .iter()
        .map(|p| p.package.as_str())
        .filter(|name| prefixes.iter().any(|prefix| name.starts_with(prefix.as_str())))
        .collect()
}

/// Runs a non-interactive `apt-get dist-upgrade` on the node. When `mark_reboot`
/// is set, the reboot marker is created afterwards so that the reboot requirement
/// survives an interrupted run.
pub fn upgrade(ssh: &Ssh, host: &str, mark_reboot: bool) -> Result<()> {
    let sudo = ssh.sudo();
    let mut script = format!(
        "{sudo}DEBIAN_FRONTEND=noninteractive apt-get -y \
         -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold dist-upgrade"
    );
    if mark_reboot {
        script.push_str(&format!(" && {sudo}touch {REBOOT_MARKER}"));
    }
    ssh.run(host, &script)?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RebootReason {
    /// Reboot-relevant packages are about to be installed (dry-run only).
    PendingPackages(Vec<String>),
    /// `/var/run/reboot-required` exists.
    MarkerFile,
    /// A newer (or pinned) kernel is installed than the one running.
    Kernel { running: String, expected: String },
}

impl fmt::Display for RebootReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RebootReason::PendingPackages(p) => write!(f, "pending updates of {}", p.join(", ")),
            RebootReason::MarkerFile => write!(f, "{REBOOT_MARKER} is present"),
            RebootReason::Kernel { running, expected } => {
                write!(f, "running kernel {running}, but {expected} is installed")
            }
        }
    }
}

/// Checks the reboot marker and compares the running kernel with the newest
/// installed one (or the kernel pinned via `proxmox-boot-tool kernel pin`).
pub fn reboot_required(ssh: &Ssh, host: &str) -> Result<Option<RebootReason>> {
    let script = format!(
        "if [ -e {REBOOT_MARKER} ]; then echo marker; exit 0; fi; \
         if [ -s /etc/kernel/proxmox-boot-pin ]; then expected=$(cat /etc/kernel/proxmox-boot-pin); \
         else expected=$(ls -1 /boot 2>/dev/null | sed -n 's/^vmlinuz-//p' | sort -V | tail -n 1); fi; \
         echo kernel $(uname -r) $expected"
    );
    Ok(parse_reboot_check(&ssh.run(host, &script)?))
}

fn parse_reboot_check(output: &str) -> Option<RebootReason> {
    let mut words = output.split_whitespace();
    match words.next() {
        Some("marker") => Some(RebootReason::MarkerFile),
        Some("kernel") => match (words.next(), words.next()) {
            (Some(running), Some(expected)) if running != expected => Some(RebootReason::Kernel {
                running: running.to_string(),
                expected: expected.to_string(),
            }),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(name: &str) -> AptPackage {
        AptPackage {
            package: name.into(),
            version: "2".into(),
            old_version: "1".into(),
        }
    }

    #[test]
    fn detects_reboot_relevant_packages() {
        let prefixes = crate::config::Config::default().reboot_packages;
        let pending = vec![
            pkg("proxmox-kernel-6.8"),
            pkg("pve-manager"),
            pkg("libc6"),
            pkg("libcurl4"),
            pkg("proxmox-default-kernel"),
        ];
        assert_eq!(
            reboot_relevant(&pending, &prefixes),
            vec!["proxmox-kernel-6.8", "libc6", "proxmox-default-kernel"]
        );
        assert!(reboot_relevant(&[pkg("pve-manager")], &prefixes).is_empty());
    }

    #[test]
    fn parses_reboot_check_output() {
        assert_eq!(parse_reboot_check("marker\n"), Some(RebootReason::MarkerFile));
        assert_eq!(parse_reboot_check("kernel 6.8.12-4-pve 6.8.12-4-pve\n"), None);
        assert_eq!(
            parse_reboot_check("kernel 6.8.12-4-pve 6.8.12-5-pve\n"),
            Some(RebootReason::Kernel {
                running: "6.8.12-4-pve".into(),
                expected: "6.8.12-5-pve".into()
            })
        );
        // No kernel found in /boot: nothing to compare.
        assert_eq!(parse_reboot_check("kernel 6.8.12-4-pve\n"), None);
    }
}
