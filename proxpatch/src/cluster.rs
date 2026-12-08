//! Cluster discovery and health checks via the local Proxmox API.

use anyhow::{bail, Result};
use log::debug;
use std::collections::BTreeSet;

use crate::models::{ClusterResource, ClusterStatusEntry, HaManagerStatus};
use crate::pve;

#[derive(Debug, Clone)]
pub struct Node {
    pub name: String,
    pub ip: Option<String>,
    pub online: bool,
    /// The node ProxPatch is running on.
    pub local: bool,
}

impl Node {
    /// Address used for SSH connections.
    pub fn ssh_target(&self) -> &str {
        self.ip.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GuestKind {
    Qemu,
    Lxc,
}

impl GuestKind {
    pub fn api_path(self) -> &'static str {
        match self {
            GuestKind::Qemu => "qemu",
            GuestKind::Lxc => "lxc",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Guest {
    pub vmid: u64,
    pub kind: GuestKind,
    pub name: String,
    pub node: String,
    pub running: bool,
    pub maxmem: u64,
    /// Managed by HA and therefore moved by the HA stack in maintenance mode.
    pub ha_managed: bool,
}

/// All cluster members from `/cluster/status`, sorted by name.
pub fn nodes() -> Result<Vec<Node>> {
    let entries: Vec<ClusterStatusEntry> = pve::get("/cluster/status")?;
    let mut nodes: Vec<Node> = entries
        .into_iter()
        .filter(|e| e.kind == "node")
        .filter_map(|e| {
            Some(Node {
                name: e.name?,
                ip: e.ip,
                online: e.online,
                local: e.local,
            })
        })
        .collect();
    nodes.sort_by(|a, b| a.name.cmp(&b.name));
    if nodes.is_empty() {
        bail!("no nodes found in /cluster/status");
    }
    Ok(nodes)
}

/// Whether the cluster has quorum. A standalone node is always quorate.
pub fn is_quorate() -> Result<bool> {
    let entries: Vec<ClusterStatusEntry> = pve::get("/cluster/status")?;
    Ok(entries.iter().find(|e| e.kind == "cluster").is_none_or(|c| c.quorate))
}

pub fn node_resources() -> Result<Vec<ClusterResource>> {
    pve::get_with("/cluster/resources", &[("type", "node")])
}

pub fn node_resource(node: &str) -> Result<ClusterResource> {
    node_resources()?
        .into_iter()
        .find(|r| r.node.as_deref() == Some(node))
        .ok_or_else(|| anyhow::anyhow!("node {node} not found in /cluster/resources"))
}

/// All VMs and containers in the cluster (templates are skipped).
pub fn guests() -> Result<Vec<Guest>> {
    let resources: Vec<ClusterResource> = pve::get_with("/cluster/resources", &[("type", "vm")])?;
    Ok(resources
        .into_iter()
        .filter(|r| !r.template)
        .filter_map(|r| {
            let kind = match r.kind.as_str() {
                "qemu" => GuestKind::Qemu,
                "lxc" => GuestKind::Lxc,
                _ => return None,
            };
            Some(Guest {
                vmid: r.vmid?,
                kind,
                name: r.name.unwrap_or_default(),
                node: r.node?,
                running: r.status.as_deref() == Some("running"),
                maxmem: r.maxmem,
                // HA resources in state "ignored" are not touched by the HA stack.
                ha_managed: r.hastate.as_deref().is_some_and(|s| s != "ignored"),
            })
        })
        .collect())
}

/// Nodes the HA manager currently reports in maintenance mode.
pub fn maintenance_nodes() -> Result<BTreeSet<String>> {
    let status: HaManagerStatus = pve::get("/cluster/ha/status/manager_status")?;
    Ok(status
        .manager_status
        .node_status
        .into_iter()
        .filter(|(_, s)| s == "maintenance")
        .map(|(n, _)| n)
        .collect())
}

/// Checks that the cluster can safely lose one node: quorum, every member online,
/// and no other node in maintenance mode.
pub fn ensure_healthy(ignore_maintenance_of: Option<&str>) -> Result<()> {
    if !is_quorate()? {
        bail!("cluster is not quorate");
    }

    let offline: Vec<String> = nodes()?.into_iter().filter(|n| !n.online).map(|n| n.name).collect();
    if !offline.is_empty() {
        bail!("cluster nodes offline: {}", offline.join(", "));
    }

    let not_ready: Vec<String> = node_resources()?
        .into_iter()
        .filter(|r| r.status.as_deref() != Some("online"))
        .filter_map(|r| r.node)
        .collect();
    if !not_ready.is_empty() {
        bail!("cluster nodes not reporting online: {}", not_ready.join(", "));
    }

    let maintenance: Vec<String> = maintenance_nodes()?
        .into_iter()
        .filter(|n| Some(n.as_str()) != ignore_maintenance_of)
        .collect();
    if !maintenance.is_empty() {
        bail!("nodes already in maintenance mode: {}", maintenance.join(", "));
    }

    debug!("✓ Cluster is healthy");
    Ok(())
}

/// Whether the node is online, its API answers and the cluster is quorate.
pub fn node_ready(node: &str) -> Result<bool> {
    let online = node_resource(node)?.status.as_deref() == Some("online");
    Ok(online && is_quorate()? && pve::get::<serde_json::Value>(&format!("/nodes/{node}/version")).is_ok())
}
