//! Response types of the Proxmox VE API endpoints used by ProxPatch.
//! Only the fields ProxPatch needs are modelled; everything else is ignored.

use serde::{Deserialize, Deserializer};
use std::collections::BTreeMap;

/// The API returns booleans as 0/1 integers.
fn int_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum IntOrBool {
        Int(i64),
        Bool(bool),
    }
    Ok(match Option::<IntOrBool>::deserialize(d)? {
        Some(IntOrBool::Int(i)) => i != 0,
        Some(IntOrBool::Bool(b)) => b,
        None => false,
    })
}

/// Entry of `GET /cluster/status`.
#[derive(Debug, Deserialize)]
pub struct ClusterStatusEntry {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: Option<String>,
    pub ip: Option<String>,
    #[serde(default, deserialize_with = "int_bool")]
    pub online: bool,
    #[serde(default, deserialize_with = "int_bool")]
    pub local: bool,
    #[serde(default, deserialize_with = "int_bool")]
    pub quorate: bool,
}

/// Entry of `GET /cluster/resources` (types `node`, `qemu` and `lxc`).
#[derive(Debug, Deserialize)]
pub struct ClusterResource {
    #[serde(rename = "type")]
    pub kind: String,
    pub node: Option<String>,
    pub status: Option<String>,
    pub vmid: Option<u64>,
    pub name: Option<String>,
    #[serde(default)]
    pub mem: u64,
    #[serde(default)]
    pub maxmem: u64,
    #[serde(default)]
    pub uptime: u64,
    #[serde(default, deserialize_with = "int_bool")]
    pub template: bool,
    /// Only present for HA-managed guests.
    pub hastate: Option<String>,
}

/// Entry of `GET /nodes/{node}/apt/update`.
#[derive(Debug, Deserialize)]
pub struct AptPackage {
    #[serde(rename = "Package")]
    pub package: String,
    #[serde(rename = "Version", default)]
    pub version: String,
    #[serde(rename = "OldVersion", default)]
    pub old_version: String,
}

/// Entry of `GET /nodes/{node}/tasks`.
#[derive(Debug, Deserialize)]
pub struct TaskEntry {
    #[serde(rename = "type")]
    pub kind: String,
}

/// `GET /cluster/ha/status/manager_status`.
#[derive(Debug, Default, Deserialize)]
pub struct HaManagerStatus {
    #[serde(default)]
    pub manager_status: HaManager,
}

#[derive(Debug, Default, Deserialize)]
pub struct HaManager {
    #[serde(default)]
    pub node_status: BTreeMap<String, String>,
}

/// `GET /cluster/ceph/status` (the regular `ceph status` JSON).
#[derive(Debug, Deserialize)]
pub struct CephStatus {
    pub health: CephHealth,
    pub pgmap: CephPgMap,
}

#[derive(Debug, Deserialize)]
pub struct CephHealth {
    pub status: String,
}

#[derive(Debug, Deserialize)]
pub struct CephPgMap {
    #[serde(default)]
    pub num_pgs: u64,
    #[serde(default)]
    pub pgs_by_state: Vec<CephPgState>,
}

#[derive(Debug, Deserialize)]
pub struct CephPgState {
    pub state_name: String,
    pub count: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cluster_status() {
        let json = r#"[
            {"type":"cluster","id":"cluster","name":"lab","nodes":3,"quorate":1,"version":5},
            {"type":"node","id":"node/pve01","name":"pve01","ip":"10.0.0.1","local":1,"online":1,"nodeid":1,"level":""},
            {"type":"node","id":"node/pve02","name":"pve02","ip":"10.0.0.2","local":0,"online":0,"nodeid":2,"level":""}
        ]"#;
        let entries: Vec<ClusterStatusEntry> = serde_json::from_str(json).unwrap();
        assert!(entries[0].quorate);
        assert!(entries[1].local && entries[1].online);
        assert!(!entries[2].local && !entries[2].online);
    }

    #[test]
    fn parses_cluster_resources() {
        let json = r#"[
            {"id":"qemu/100","type":"qemu","node":"pve01","vmid":100,"status":"running","mem":1024,"maxmem":4096,"template":0,"hastate":"started"},
            {"id":"lxc/101","type":"lxc","node":"pve01","vmid":101,"status":"stopped","maxmem":512},
            {"id":"node/pve01","type":"node","node":"pve01","status":"online","mem":10,"maxmem":100,"uptime":1234},
            {"id":"storage/pve01/local","type":"storage","node":"pve01","status":"available"}
        ]"#;
        let res: Vec<ClusterResource> = serde_json::from_str(json).unwrap();
        assert_eq!(res[0].hastate.as_deref(), Some("started"));
        assert_eq!(res[1].mem, 0);
        assert_eq!(res[2].uptime, 1234);
        assert_eq!(res[3].kind, "storage");
    }

    #[test]
    fn parses_ceph_status() {
        let json = r#"{"health":{"status":"HEALTH_WARN","checks":{}},
            "pgmap":{"num_pgs":129,"pgs_by_state":[{"state_name":"active+clean","count":129}]}}"#;
        let st: CephStatus = serde_json::from_str(json).unwrap();
        assert_eq!(st.pgmap.num_pgs, 129);
        assert_eq!(st.health.status, "HEALTH_WARN");
    }
}
