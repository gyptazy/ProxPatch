//! Moving guests off a node before it reboots.
//!
//! HA-managed guests are moved by the HA stack once the node is in maintenance
//! mode. Guests that are not HA-managed are live-migrated by ProxPatch to the
//! node with the most free memory.

use anyhow::{bail, Result};
use log::{info, warn};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

use crate::cluster::{self, Guest, GuestKind};
use crate::config::Config;
use crate::models::TaskEntry;
use crate::pve;
use crate::util::wait_until;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Migration {
    pub vmid: u64,
    pub kind: GuestKind,
    pub from: String,
    pub to: String,
}

/// Assigns each guest to the target with the most free memory that can hold it.
/// `free` maps candidate target nodes to their free memory in bytes.
pub fn plan(node: &str, guests: &[&Guest], mut free: BTreeMap<String, i64>) -> Result<Vec<Migration>> {
    let mut guests = guests.to_vec();
    // Place big guests first; they are the hardest to fit.
    guests.sort_by(|a, b| b.maxmem.cmp(&a.maxmem).then(a.vmid.cmp(&b.vmid)));

    let mut plans = Vec::new();
    let mut unplaceable = Vec::new();

    for guest in guests {
        let need = guest.maxmem as i64;
        let target = free
            .iter()
            .filter(|(_, f)| **f >= need)
            .max_by(|(an, af), (bn, bf)| af.cmp(bf).then(bn.cmp(an)))
            .map(|(n, _)| n.clone());

        match target {
            Some(target) => {
                *free.get_mut(&target).unwrap() -= need;
                plans.push(Migration {
                    vmid: guest.vmid,
                    kind: guest.kind,
                    from: node.to_string(),
                    to: target,
                });
            }
            None => unplaceable.push(guest.vmid.to_string()),
        }
    }

    if !unplaceable.is_empty() {
        bail!("not enough free memory on other nodes for guests {}", unplaceable.join(", "));
    }
    Ok(plans)
}

pub fn migrate(m: &Migration, timeout: Duration) -> Result<()> {
    info!("→ Migrating {} {} from {} to {}", m.kind.api_path(), m.vmid, m.from, m.to);
    let path = format!("/nodes/{}/{}/{}/migrate", m.from, m.kind.api_path(), m.vmid);
    let args: &[(&str, &str)] = match m.kind {
        GuestKind::Qemu => &[("target", &m.to), ("online", "1"), ("with-local-disks", "1")],
        GuestKind::Lxc => &[("target", &m.to), ("restart", "1")],
    };
    pve::create_and_wait(&path, args, timeout)?;
    info!("✓ Migrated {} {} to {}", m.kind.api_path(), m.vmid, m.to);
    Ok(())
}

/// Plans the migration of all running non-HA guests away from `node`.
/// Also used as preflight check before the node is touched.
pub fn plan_unmanaged(cfg: &Config, node: &str) -> Result<Vec<Migration>> {
    let guests = cluster::guests()?;
    let unmanaged: Vec<&Guest> = guests
        .iter()
        .filter(|g| g.node == node && g.running && !g.ha_managed)
        .collect();

    if unmanaged.is_empty() {
        return Ok(Vec::new());
    }

    let containers: Vec<String> = unmanaged
        .iter()
        .filter(|g| g.kind == GuestKind::Lxc)
        .map(|g| g.vmid.to_string())
        .collect();
    if !containers.is_empty() && !cfg.container_restart_migration {
        bail!(
            "running non-HA containers ({}) cannot be live-migrated; \
             enable 'container_restart_migration' or add them to HA",
            containers.join(", ")
        );
    }

    let maintenance = cluster::maintenance_nodes().unwrap_or_default();
    let free: BTreeMap<String, i64> = cluster::node_resources()?
        .into_iter()
        .filter(|r| r.status.as_deref() == Some("online"))
        .filter_map(|r| Some((r.node?, r.maxmem as i64 - r.mem as i64)))
        .filter(|(n, _)| n != node && !cfg.is_excluded(n) && !maintenance.contains(n))
        .collect();

    plan(node, &unmanaged, free)
}

/// Migrates all running non-HA guests away from `node`. `on_migrated` is called
/// after each successful migration so the caller can persist it.
pub fn migrate_unmanaged<F>(cfg: &Config, node: &str, mut on_migrated: F) -> Result<()>
where
    F: FnMut(&Migration) -> Result<()>,
{
    for m in plan_unmanaged(cfg, node)? {
        migrate(&m, cfg.evacuation_timeout())?;
        on_migrated(&m)?;
    }
    Ok(())
}

/// Waits until no guest is running on `node` and no migration task is active.
pub fn wait_empty(node: &str, timeout: Duration) -> Result<()> {
    let mut last_remaining = String::new();
    wait_until(&format!("node {node} to be evacuated"), timeout, Duration::from_secs(5), || {
        let remaining: Vec<String> = cluster::guests()?
            .into_iter()
            .filter(|g| g.node == node && g.running)
            .map(|g| format!("{} ({})", g.vmid, g.name))
            .collect();
        let tasks: Vec<TaskEntry> = pve::get_with(&format!("/nodes/{node}/tasks"), &[("source", "active")])?;
        let migrating = tasks.iter().any(|t| t.kind.contains("migrate"));

        let summary = remaining.join(", ");
        if !remaining.is_empty() && summary != last_remaining {
            info!("→ Waiting for guests to leave {}: {}", node, summary);
            last_remaining = summary;
        }
        Ok(remaining.is_empty() && !migrating)
    })?;
    info!("✓ Node {} is evacuated", node);
    Ok(())
}

/// Moves guests back to the node they were evacuated from. Failures are logged only.
pub fn migrate_back(migrations: &[Migration], timeout: Duration) {
    if migrations.is_empty() {
        return;
    }
    let guests = match cluster::guests() {
        Ok(g) => g,
        Err(e) => {
            warn!("✗ Unable to migrate guests back: {:#}", e);
            return;
        }
    };

    for m in migrations {
        let still_there = guests
            .iter()
            .any(|g| g.vmid == m.vmid && g.node == m.to && g.running && !g.ha_managed);
        if !still_there {
            continue;
        }
        let back = Migration {
            vmid: m.vmid,
            kind: m.kind,
            from: m.to.clone(),
            to: m.from.clone(),
        };
        if let Err(e) = migrate(&back, timeout) {
            warn!("✗ Unable to migrate {} back to {}: {:#}", m.vmid, m.from, e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    fn guest(vmid: u64, mem_gib: u64) -> Guest {
        Guest {
            vmid,
            kind: GuestKind::Qemu,
            name: format!("vm{vmid}"),
            node: "pve01".into(),
            running: true,
            maxmem: mem_gib * GIB,
            ha_managed: false,
        }
    }

    fn free(nodes: &[(&str, u64)]) -> BTreeMap<String, i64> {
        nodes.iter().map(|(n, f)| (n.to_string(), (f * GIB) as i64)).collect()
    }

    #[test]
    fn spreads_guests_by_free_memory() {
        let (a, b, c) = (guest(100, 8), guest(101, 4), guest(102, 4));
        let plans = plan("pve01", &[&a, &b, &c], free(&[("pve02", 10), ("pve03", 9)])).unwrap();
        let targets: BTreeMap<u64, String> = plans.into_iter().map(|m| (m.vmid, m.to)).collect();
        assert_eq!(targets[&100], "pve02");
        assert_eq!(targets[&101], "pve03");
        assert_eq!(targets[&102], "pve03");
    }

    #[test]
    fn fails_when_guest_does_not_fit() {
        let a = guest(100, 16);
        let err = plan("pve01", &[&a], free(&[("pve02", 8)])).unwrap_err();
        assert!(err.to_string().contains("100"));
    }

    #[test]
    fn fails_without_targets() {
        let a = guest(100, 1);
        assert!(plan("pve01", &[&a], BTreeMap::new()).is_err());
        assert!(plan("pve01", &[], BTreeMap::new()).unwrap().is_empty());
    }
}
