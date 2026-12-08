//! The rolling patch workflow.
//!
//! For every node (the local node last, because it reboots itself):
//!  1. refresh the package index and list pending updates via the API
//!  2. run `apt-get dist-upgrade` via SSH
//!  3. check whether a reboot is required (kernel/glibc update, marker file, kernel mismatch)
//!  4. verify cluster health (quorum, all nodes online, Ceph PGs clean)
//!  5. enable maintenance mode; HA guests are moved by the HA stack,
//!     non-HA guests are live-migrated by ProxPatch
//!  6. wait until the node runs no guests and no migration task is active
//!  7. set Ceph `noout` and reboot the node via the API
//!  8. wait for the node to rejoin the cluster
//!  9. unset `noout`, disable maintenance mode, migrate guests back
//!
//! Failures before the reboot are rolled back and the node is skipped.
//! Failures after the reboot abort the cycle; the state file makes sure the
//! next cycle finishes the work before touching another node.

use anyhow::{Context, Result};
use log::{debug, error, info, warn};
use std::fmt;
use std::time::Duration;

use crate::ceph;
use crate::cluster::{self, Node};
use crate::config::Config;
use crate::evacuate;
use crate::maintenance;
use crate::proxlb;
use crate::pve;
use crate::ssh::Ssh;
use crate::state::{ActiveNode, State};
use crate::updates::{self, RebootReason};
use crate::util::wait_until;

enum Outcome {
    UpToDate,
    Upgraded,
    Rebooted,
    WouldReboot,
    Skipped(String),
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Outcome::UpToDate => write!(f, "up-to-date"),
            Outcome::Upgraded => write!(f, "upgraded, no reboot required"),
            Outcome::Rebooted => write!(f, "upgraded and rebooted"),
            Outcome::WouldReboot => write!(f, "[dry-run] would be upgraded and rebooted"),
            Outcome::Skipped(reason) => write!(f, "skipped: {reason}"),
        }
    }
}

/// Runs one patch cycle over the whole cluster.
pub fn run_cycle(cfg: &Config, dry_run: bool) -> Result<()> {
    let mut workflow = Workflow {
        cfg,
        ssh: Ssh::new(&cfg.ssh_user),
        dry_run,
        ceph: ceph::is_configured(),
        state: State::load(&cfg.state_file),
    };
    let result = workflow.run();
    workflow.restore_proxlb();
    result
}

/// Whether a node is still out of service from a previous cycle.
pub fn has_unfinished_work(cfg: &Config) -> bool {
    State::load(&cfg.state_file).active.is_some()
}

struct Workflow<'a> {
    cfg: &'a Config,
    ssh: Ssh,
    dry_run: bool,
    ceph: bool,
    state: State,
}

impl Workflow<'_> {
    fn save(&self) -> Result<()> {
        if self.dry_run {
            return Ok(());
        }
        self.state.save(&self.cfg.state_file)
    }

    fn active(&mut self) -> &mut ActiveNode {
        self.state.active.as_mut().expect("no active node")
    }

    fn run(&mut self) -> Result<()> {
        if self.dry_run {
            info!("→ Dry-run: no changes will be made");
        }
        if let Some(active) = &self.state.active {
            if self.dry_run {
                warn!("! Node {} is still being processed by a previous run", active.node);
            }
        }
        if !self.dry_run {
            self.recover().context("unable to finish work from a previous run")?;
        }

        if !cluster::is_quorate()? {
            anyhow::bail!("cluster is not quorate");
        }

        let mut nodes = cluster::nodes()?;
        // The local node goes last: rebooting it ends this process.
        nodes.sort_by_key(|n| n.local);
        debug!("✓ Processing order: {:?}", nodes.iter().map(|n| &n.name).collect::<Vec<_>>());

        let mut summary = Vec::new();
        for node in &nodes {
            let outcome = if self.cfg.is_excluded(&node.name) {
                info!("→ Skipping excluded node {}", node.name);
                continue;
            } else if !node.online {
                warn!("✗ Node {} is offline", node.name);
                Outcome::Skipped("node offline".into())
            } else {
                self.patch_node(node)?
            };
            summary.push((node.name.clone(), outcome));
        }

        info!("━━━ Patch cycle summary ━━━");
        for (node, outcome) in &summary {
            info!("  {}: {}", node, outcome);
        }
        Ok(())
    }

    /// Patches a single node. `Err` means the cluster is in a state where
    /// the cycle must not continue.
    fn patch_node(&mut self, node: &Node) -> Result<Outcome> {
        info!("━━━ Node {} ━━━", node.name);

        let (upgraded, reason) = match self.update(node) {
            Ok(v) => v,
            Err(e) => {
                error!("✗ Updating {} failed: {:#}", node.name, e);
                return Ok(Outcome::Skipped(format!("update failed: {e:#}")));
            }
        };

        let Some(reason) = reason else {
            info!("✓ Node {} does not require a reboot", node.name);
            return Ok(if upgraded { Outcome::Upgraded } else { Outcome::UpToDate });
        };

        info!("! Node {} requires a reboot: {}", node.name, reason);

        // Make sure the node can be emptied before anything is changed.
        let plan = match evacuate::plan_unmanaged(self.cfg, &node.name) {
            Ok(plan) => plan,
            Err(e) => {
                error!("✗ Not rebooting {}: {:#}", node.name, e);
                return Ok(Outcome::Skipped(format!("{e:#}")));
            }
        };

        if self.dry_run {
            for m in &plan {
                info!("→ [dry-run] Would migrate {} {} to {}", m.kind.api_path(), m.vmid, m.to);
            }
            info!("→ [dry-run] Would enable maintenance mode, evacuate and reboot {}", node.name);
            return Ok(Outcome::WouldReboot);
        }

        if let Err(e) = self.prepare_reboot(node).and_then(|_| self.issue_reboot(node)) {
            error!("✗ Not rebooting {}: {:#}", node.name, e);
            self.rollback();
            return Ok(Outcome::Skipped(format!("{e:#}")));
        }

        let uptime_before = self.active().uptime_before;
        self.wait_back(&node.name, uptime_before)?;
        self.finish()?;
        Ok(Outcome::Rebooted)
    }

    /// Steps 1–3: returns whether packages were upgraded and why a reboot is needed.
    fn update(&mut self, node: &Node) -> Result<(bool, Option<RebootReason>)> {
        let name = &node.name;

        if !self.dry_run {
            debug!("→ Refreshing package index on {}", name);
            updates::refresh(name).context("refreshing package index")?;
        }

        let pending = updates::pending(name).context("listing pending updates")?;
        let critical: Vec<String> = updates::reboot_relevant(&pending, &self.cfg.reboot_packages)
            .into_iter()
            .map(String::from)
            .collect();

        let mut upgraded = false;
        if pending.is_empty() {
            info!("✓ No pending updates on {}", name);
        } else {
            info!("→ {} pending updates on {}", pending.len(), name);
            for p in &pending {
                debug!("  • {} {} → {}", p.package, p.old_version, p.version);
            }
            if self.dry_run {
                info!("→ [dry-run] Would run dist-upgrade on {}", name);
                if !critical.is_empty() {
                    return Ok((false, Some(RebootReason::PendingPackages(critical))));
                }
            } else {
                info!("→ Running dist-upgrade on {}", name);
                updates::upgrade(&self.ssh, node.ssh_target(), !critical.is_empty()).context("dist-upgrade")?;
                info!("✓ Upgraded {} packages on {}", pending.len(), name);
                upgraded = true;
            }
        }

        let reason = updates::reboot_required(&self.ssh, node.ssh_target()).context("checking reboot requirement")?;
        if let Some(RebootReason::Kernel { expected, .. }) = &reason {
            if self.state.kernel_mismatch_ignored.get(name) == Some(expected) {
                debug!("! Ignoring known kernel mismatch on {} (expected {})", name, expected);
                return Ok((upgraded, None));
            }
        }
        Ok((upgraded, reason))
    }

    /// Steps 4–7 up to the reboot. Everything done here can be rolled back.
    fn prepare_reboot(&mut self, node: &Node) -> Result<()> {
        let name = &node.name;
        let cfg = self.cfg;

        cluster::ensure_healthy(None).context("cluster health check")?;
        if self.ceph {
            ceph::wait_clean(cfg.ceph_timeout())?;
        }
        self.stop_proxlb()?;

        self.state.active = Some(ActiveNode {
            node: name.clone(),
            uptime_before: cluster::node_resource(name)?.uptime,
            maintenance: false,
            rebooting: false,
            evacuated: Vec::new(),
        });
        self.save()?;

        info!("→ Enabling maintenance mode on {}", name);
        maintenance::set(name, true)?;
        self.active().maintenance = true;
        self.save()?;

        let state_file = &cfg.state_file;
        let state = &mut self.state;
        evacuate::migrate_unmanaged(cfg, name, |m| {
            state.active.as_mut().expect("no active node").evacuated.push(m.clone());
            state.save(state_file)
        })?;
        evacuate::wait_empty(name, cfg.evacuation_timeout())?;

        if self.ceph {
            ceph::set_noout(true)?;
            self.state.ceph_noout = true;
            self.save()?;
        }
        Ok(())
    }

    fn issue_reboot(&mut self, node: &Node) -> Result<()> {
        self.active().rebooting = true;
        self.save()?;

        if node.local {
            info!(
                "→ Rebooting local node {}. ProxPatch finishes the remaining steps once it is back.",
                node.name
            );
        } else {
            info!("→ Rebooting node {}", node.name);
        }

        if let Err(e) = pve::create(&format!("/nodes/{}/status", node.name), &[("command", "reboot")]) {
            self.active().rebooting = false;
            self.save()?;
            return Err(e);
        }
        Ok(())
    }

    /// Step 8: waits until the node went down and is back in the cluster.
    fn wait_back(&self, name: &str, uptime_before: u64) -> Result<()> {
        info!("→ Waiting for node {} to come back", name);
        let mut went_down = false;
        wait_until(&format!("node {name} to come back"), self.cfg.reboot_timeout(), Duration::from_secs(10), || {
            let res = cluster::node_resource(name)?;
            let online = res.status.as_deref() == Some("online");
            if !online || (res.uptime > 0 && res.uptime < uptime_before) {
                went_down = true;
            }
            Ok(went_down && cluster::node_ready(name)?)
        })?;
        info!("✓ Node {} is back online", name);
        Ok(())
    }

    /// Step 9: brings the rebooted node back into service.
    fn finish(&mut self) -> Result<()> {
        let active = self.state.active.clone().expect("no active node");
        let name = &active.node;

        if self.state.ceph_noout {
            ceph::set_noout(false)?;
            self.state.ceph_noout = false;
            self.save()?;
        }

        if active.maintenance {
            maintenance::set(name, false)?;
            self.active().maintenance = false;
            self.save()?;
        }

        if self.ceph {
            ceph::wait_clean(self.cfg.ceph_timeout())?;
        }

        if self.cfg.migrate_back {
            evacuate::migrate_back(&active.evacuated, self.cfg.evacuation_timeout());
        }

        self.check_kernel_after_reboot(name);

        self.state.active = None;
        self.save()?;
        info!("✓ Node {} is patched and back in service", name);
        Ok(())
    }

    /// Detects nodes that still don't boot the expected kernel after a reboot
    /// (e.g. broken boot loader config) and stops rebooting them for it.
    fn check_kernel_after_reboot(&mut self, name: &str) {
        let target = cluster::nodes()
            .ok()
            .and_then(|nodes| nodes.into_iter().find(|n| n.name == name))
            .map(|n| n.ssh_target().to_string())
            .unwrap_or_else(|| name.to_string());

        match updates::reboot_required(&self.ssh, &target) {
            Ok(Some(RebootReason::Kernel { running, expected })) => {
                warn!(
                    "✗ Node {} still runs kernel {} after reboot instead of {}. \
                     Check the boot configuration; ProxPatch won't reboot it again for this kernel.",
                    name, running, expected
                );
                self.state.kernel_mismatch_ignored.insert(name.to_string(), expected);
            }
            Ok(Some(reason)) => warn!("✗ Node {} still requires a reboot: {}", name, reason),
            Ok(None) => {
                self.state.kernel_mismatch_ignored.remove(name);
            }
            Err(e) => warn!("✗ Unable to verify kernel on {}: {:#}", name, e),
        }
    }

    /// Undoes `prepare_reboot` after a failure before the reboot was issued.
    fn rollback(&mut self) {
        let Some(active) = self.state.active.clone() else {
            return;
        };
        warn!("→ Rolling back changes on {}", active.node);

        if self.state.ceph_noout && ceph::unset_noout_logged() {
            self.state.ceph_noout = false;
        }
        if active.maintenance {
            if let Err(e) = maintenance::set(&active.node, false) {
                error!("✗ Unable to disable maintenance mode on {}: {:#}", active.node, e);
                // Keep the state so the next cycle retries.
                let _ = self.save();
                return;
            }
        }
        if self.cfg.migrate_back {
            evacuate::migrate_back(&active.evacuated, self.cfg.evacuation_timeout());
        }

        self.state.active = None;
        if let Err(e) = self.save() {
            error!("✗ Unable to save state: {:#}", e);
        }
    }

    /// Finishes work left over by an interrupted run, most notably after
    /// ProxPatch rebooted the node it runs on.
    fn recover(&mut self) -> Result<()> {
        let Some(active) = self.state.active.clone() else {
            if self.state.ceph_noout && ceph::unset_noout_logged() {
                self.state.ceph_noout = false;
                self.save()?;
            }
            return Ok(());
        };

        info!("→ Resuming unfinished work on node {} from a previous run", active.node);
        if active.rebooting {
            self.wait_back(&active.node, active.uptime_before)?;
            self.finish()
        } else {
            self.rollback();
            Ok(())
        }
    }

    fn stop_proxlb(&mut self) -> Result<()> {
        if self.cfg.deactivate_proxlb || self.state.proxlb_stopped || !proxlb::is_running() {
            return Ok(());
        }
        info!("→ Stopping ProxLB while nodes are rebooted");
        proxlb::set_running(false)?;
        self.state.proxlb_stopped = true;
        self.save()
    }

    fn restore_proxlb(&mut self) {
        // Keep ProxLB stopped while a node is still out of service.
        if !self.state.proxlb_stopped || self.state.active.is_some() {
            return;
        }
        match proxlb::set_running(true) {
            Ok(()) => {
                self.state.proxlb_stopped = false;
                if let Err(e) = self.save() {
                    error!("✗ Unable to save state: {:#}", e);
                }
            }
            Err(e) => error!("✗ Unable to start ProxLB again: {:#}", e),
        }
    }
}
