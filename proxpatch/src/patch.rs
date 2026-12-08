//! The rolling patch workflow: one node after another, rebooting only where needed.

use std::thread;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use log::{error, info, warn};

use crate::config::Config;
use crate::pve::{self, Node};
use crate::{ssh, state};

const APT_REFRESH_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const NODE_OFFLINE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const NODE_ONLINE_TIMEOUT: Duration = Duration::from_secs(60 * 60);
const MAINTENANCE_RETRY_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const POLL_INTERVAL: Duration = Duration::from_secs(10);
const MIN_PVE_VERSION: (u64, u64, u64) = (9, 3, 1);

pub fn run_cycle(config: &Config, dry_run: bool) -> Result<()> {
    if !dry_run {
        recover(config)?;
    }

    let mut nodes = healthy_cluster_nodes()?;
    // Patch the node we are running on last: its reboot terminates this process.
    nodes.sort_by_key(|n| n.local);

    for node in &mut nodes {
        node.version = Some(
            pve::node_version(&node.name)
                .with_context(|| format!("cannot get version of node {}", node.name))?,
        );
    }
    check_versions(&nodes)?;
    for node in &nodes {
        info!(
            "Node {}: ip={}, version={}, reboot_required={}",
            node.name,
            node.ip.as_deref().unwrap_or("-"),
            node.version.as_deref().unwrap_or("-"),
            node.reboot_required
        );
    }

    info!(
        "Starting patch cycle for nodes: {}",
        nodes.iter().map(|n| n.name.as_str()).collect::<Vec<_>>().join(", ")
    );

    for node in &mut nodes {
        // Never touch the next node unless the whole cluster is back in shape.
        healthy_cluster_nodes()?;
        patch_node(node, config, dry_run).with_context(|| format!("node {}", node.name))?;
    }
    Ok(())
}

/// Fails unless every node runs at least `MIN_PVE_VERSION`.
fn check_versions(nodes: &[Node]) -> Result<()> {
    let outdated: Vec<String> = nodes
        .iter()
        .filter_map(|n| {
            let version = n.version.as_deref().unwrap_or("unknown");
            match pve::parse_version(version) {
                Some(v) if v >= MIN_PVE_VERSION => None,
                _ => Some(format!("{} ({version})", n.name)),
            }
        })
        .collect();
    if outdated.is_empty() {
        return Ok(());
    }
    let (major, minor, patch) = MIN_PVE_VERSION;
    error!(
        "proxpatch requires at least Proxmox VE {major}.{minor} ({major}.{minor}.{patch}) on all nodes; outdated: {}",
        outdated.join(", ")
    );
    bail!("unsupported Proxmox VE version on: {}", outdated.join(", "));
}

/// Disables maintenance mode on a node a previous run left in maintenance,
/// typically the local node after it rebooted itself.
fn recover(config: &Config) -> Result<()> {
    let Some(state) = state::load()? else {
        return Ok(());
    };
    let node = state.maintenance_node;
    info!("Found unfinished maintenance of node {node}, waiting for it to be online");
    if !wait_node_online(&node, true, NODE_ONLINE_TIMEOUT)? {
        bail!("node {node} is still offline after {}s", NODE_ONLINE_TIMEOUT.as_secs());
    }
    disable_maintenance(&node, config)?;
    state::clear()
}

/// Returns all cluster nodes, failing unless the cluster is quorate and every node is online.
fn healthy_cluster_nodes() -> Result<Vec<Node>> {
    let status = pve::cluster_status()?;
    if !status.quorate {
        bail!("cluster is not quorate");
    }
    let offline: Vec<_> = status.nodes.iter().filter(|n| !n.online).map(|n| n.name.as_str()).collect();
    if !offline.is_empty() {
        bail!("nodes offline: {}", offline.join(", "));
    }
    Ok(status.nodes)
}

fn patch_node(node: &mut Node, config: &Config, dry_run: bool) -> Result<()> {
    let name = node.name.clone();
    info!("[{name}] Refreshing package index");
    pve::apt_refresh(&name, APT_REFRESH_TIMEOUT)?;

    let updates = pve::apt_updates(&name)?;
    if updates.is_empty() {
        info!("[{name}] No updates available");
        return Ok(());
    }
    node.reboot_required = updates.iter().any(|p| pve::needs_reboot(p));
    info!(
        "[{name}] {} updates available (reboot required: {}): {}",
        updates.len(),
        node.reboot_required,
        updates.join(", ")
    );
    if dry_run {
        info!("[{name}] Dry run, skipping upgrade");
        return Ok(());
    }

    let ip = node.ip.as_deref().context("node has no IP address in /cluster/status")?;
    info!("[{name}] Running dist-upgrade via ssh root@{ip}");
    ssh::dist_upgrade(ip)?;
    info!("[{name}] Upgrade finished");

    if !node.reboot_required {
        return Ok(());
    }

    info!("[{name}] Enabling maintenance mode");
    state::save(&name)?;
    pve::set_maintenance(&name, true)?;
    set_osds(&name, false, config)?;

    let migration_timeout = Duration::from_secs(config.migration_wait_time);
    if !wait_evacuated(&name, migration_timeout)? {
        error!(
            "[{name}] HA guests were not migrated within {}s, not rebooting",
            config.migration_wait_time
        );
        disable_maintenance(&name, config)?;
        state::clear()?;
        bail!("evacuation timed out");
    }

    let leftover: Vec<_> = pve::guests()?
        .into_iter()
        .filter(|g| g.node == name && g.running)
        .map(|g| g.id)
        .collect();
    if !leftover.is_empty() {
        warn!("[{name}] Non-HA guests still running and affected by the reboot: {}", leftover.join(", "));
    }

    info!("[{name}] Rebooting");
    pve::reboot(&name)?;

    if node.local {
        info!("[{name}] Rebooting the local node; maintenance mode is disabled on next start");
        thread::sleep(NODE_OFFLINE_TIMEOUT);
        bail!("local node did not reboot");
    }

    if !wait_node_online(&name, false, NODE_OFFLINE_TIMEOUT)? {
        bail!("node did not go offline within {}s after reboot", NODE_OFFLINE_TIMEOUT.as_secs());
    }
    info!("[{name}] Node is offline, waiting for it to come back");
    if !wait_node_online(&name, true, NODE_ONLINE_TIMEOUT)? {
        error!(
            "[{name}] Node did not come back online within {}s, leaving it in maintenance mode",
            NODE_ONLINE_TIMEOUT.as_secs()
        );
        bail!("node did not come back online");
    }

    disable_maintenance(&name, config)?;
    state::clear()?;
    info!("[{name}] Node patched and back in service");
    Ok(())
}

/// Waits until no running HA-managed guest is left on `node`.
fn wait_evacuated(node: &str, timeout: Duration) -> Result<bool> {
    pve::wait_until(timeout, POLL_INTERVAL, || {
        let remaining = pve::guests()?
            .into_iter()
            .filter(|g| g.node == node && g.running && g.ha_managed)
            .count();
        if remaining > 0 {
            info!("[{node}] Waiting for {remaining} HA guests to migrate");
        }
        Ok(remaining == 0)
    })
}

/// Waits until `node` reports the given online state in `/cluster/status`.
/// Transient API errors (expected while the cluster reconfigures) are retried.
fn wait_node_online(node: &str, online: bool, timeout: Duration) -> Result<bool> {
    pve::wait_until(timeout, POLL_INTERVAL, || match pve::cluster_status() {
        Ok(status) => Ok(status.nodes.iter().any(|n| n.name == node && n.online == online)),
        Err(err) => {
            warn!("Cannot query cluster status: {err:#}");
            Ok(false)
        }
    })
}

/// Disables maintenance mode and marks the node's Ceph OSDs `in` again,
/// retrying while the node's services start up.
fn disable_maintenance(node: &str, config: &Config) -> Result<()> {
    retry(node, "Disabling maintenance mode", || pve::set_maintenance(node, false))?;
    info!("[{node}] Maintenance mode disabled");
    retry(node, "Marking Ceph OSDs in", || set_osds(node, true, config))
}

/// Marks all Ceph OSDs of `node` `in` or `out`. Does nothing without Ceph
/// or when `ceph_support` is disabled.
fn set_osds(node: &str, mark_in: bool, config: &Config) -> Result<()> {
    if !config.ceph_support {
        return Ok(());
    }
    let action = if mark_in { "in" } else { "out" };
    let Some(osds) = pve::ceph_osds(node)? else {
        info!("[{node}] Ceph is not installed, skipping OSD handling");
        return Ok(());
    };
    for id in osds {
        info!("[{node}] Marking Ceph OSD {id} {action}");
        pve::ceph_osd_set(node, id, mark_in)?;
    }
    Ok(())
}

/// Runs `op` until it succeeds or `MAINTENANCE_RETRY_TIMEOUT` expires.
fn retry<F>(node: &str, what: &str, mut op: F) -> Result<()>
where
    F: FnMut() -> Result<()>,
{
    let done = pve::wait_until(MAINTENANCE_RETRY_TIMEOUT, POLL_INTERVAL, || match op() {
        Ok(()) => Ok(true),
        Err(err) => {
            warn!("[{node}] {what} failed, retrying: {err:#}");
            Ok(false)
        }
    })?;
    if !done {
        bail!("{what} on {node} did not succeed within {}s", MAINTENANCE_RETRY_TIMEOUT.as_secs());
    }
    Ok(())
}
