//! Ceph awareness for hyper-converged clusters: only reboot when all placement
//! groups are active+clean and set `noout` while a node is down.

use anyhow::Result;
use log::{info, warn};
use std::path::Path;
use std::time::Duration;

use crate::models::CephStatus;
use crate::pve;
use crate::util::wait_until;

pub fn is_configured() -> bool {
    Path::new("/etc/pve/ceph.conf").exists()
}

fn pgs_clean(status: &CephStatus) -> bool {
    let clean: u64 = status
        .pgmap
        .pgs_by_state
        .iter()
        .filter(|s| s.state_name == "active+clean")
        .map(|s| s.count)
        .sum();
    status.health.status != "HEALTH_ERR" && clean == status.pgmap.num_pgs
}

pub fn wait_clean(timeout: Duration) -> Result<()> {
    let mut logged = false;
    wait_until("Ceph PGs to become active+clean", timeout, Duration::from_secs(10), || {
        let status: CephStatus = pve::get("/cluster/ceph/status")?;
        let clean = pgs_clean(&status);
        if !clean && !logged {
            info!("→ Waiting for Ceph to become healthy ({})…", status.health.status);
            logged = true;
        }
        Ok(clean)
    })
}

pub fn set_noout(enable: bool) -> Result<()> {
    let value = if enable { "1" } else { "0" };
    pve::set("/cluster/ceph/flags/noout", &[("value", value)])?;
    if enable {
        info!("✓ Ceph noout flag set");
    } else {
        info!("✓ Ceph noout flag unset");
    }
    Ok(())
}

pub fn unset_noout_logged() -> bool {
    match set_noout(false) {
        Ok(()) => true,
        Err(e) => {
            warn!("✗ Unable to unset Ceph noout flag: {:#}", e);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(health: &str, num: u64, states: &[(&str, u64)]) -> CephStatus {
        serde_json::from_value(serde_json::json!({
            "health": {"status": health},
            "pgmap": {
                "num_pgs": num,
                "pgs_by_state": states.iter()
                    .map(|(s, c)| serde_json::json!({"state_name": s, "count": c}))
                    .collect::<Vec<_>>()
            }
        }))
        .unwrap()
    }

    #[test]
    fn evaluates_pg_state() {
        assert!(pgs_clean(&status("HEALTH_OK", 128, &[("active+clean", 128)])));
        assert!(pgs_clean(&status("HEALTH_WARN", 128, &[("active+clean", 128)])));
        assert!(!pgs_clean(&status("HEALTH_WARN", 128, &[("active+clean", 120), ("active+undersized+degraded", 8)])));
        assert!(!pgs_clean(&status("HEALTH_ERR", 128, &[("active+clean", 128)])));
        assert!(pgs_clean(&status("HEALTH_OK", 0, &[])));
    }
}
