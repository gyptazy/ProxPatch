//! Thin wrapper around the PVE API, accessed through `pvesh` on the local node.
//! `pvesh` runs as root and transparently proxies `/nodes/{node}/...` calls to
//! other cluster members, so no API credentials are required.

use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct Node {
    pub name: String,
    pub ip: Option<String>,
    pub online: bool,
    pub local: bool,
    pub version: Option<String>,
    pub reboot_required: bool,
}

#[derive(Debug)]
pub struct ClusterStatus {
    pub quorate: bool,
    pub nodes: Vec<Node>,
}

/// A guest (VM or CT) as reported by `/cluster/resources`.
#[derive(Debug)]
pub struct Guest {
    pub id: String,
    pub node: String,
    pub running: bool,
    pub ha_managed: bool,
}

fn pvesh(method: &str, path: &str, params: &[(&str, &str)]) -> Result<Value> {
    let mut cmd = Command::new("pvesh");
    cmd.args([method, path, "--output-format", "json"]);
    for (key, value) in params {
        cmd.arg(format!("--{key}")).arg(value);
    }
    let output = cmd
        .output()
        .with_context(|| format!("failed to execute pvesh {method} {path}"))?;
    if !output.status.success() {
        bail!(
            "pvesh {method} {path} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if stdout.trim().is_empty() {
        return Ok(Value::Null);
    }
    // Calls that spawn a worker task run it in the foreground and print the
    // task log before the JSON result, so fall back to the raw output.
    Ok(serde_json::from_str(&stdout).unwrap_or_else(|_| Value::String(stdout.into_owned())))
}

/// Extracts the task id from pvesh output, which may include the task log.
fn extract_upid(output: &Value) -> Option<String> {
    let text = output.as_str()?;
    let start = text.rfind("UPID:")?;
    let upid: String = text[start..]
        .chars()
        .take_while(|c| *c != '"' && !c.is_whitespace())
        .collect();
    Some(upid)
}

/// PVE returns booleans as 0/1 integers in most places; accept both forms.
fn flag(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        Value::String(s) => s == "1" || s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn str_field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

pub fn cluster_status() -> Result<ClusterStatus> {
    let entries = pvesh("get", "/cluster/status", &[])?;
    let entries = entries.as_array().context("unexpected /cluster/status format")?;
    Ok(parse_cluster_status(entries))
}

fn parse_cluster_status(entries: &[Value]) -> ClusterStatus {
    // A standalone node has no "cluster" entry; it is trivially quorate.
    let mut quorate = true;
    let mut nodes = Vec::new();
    for entry in entries {
        match entry.get("type").and_then(Value::as_str) {
            Some("cluster") => quorate = flag(&entry["quorate"]),
            Some("node") => nodes.push(Node {
                name: str_field(entry, "name").unwrap_or_default(),
                ip: str_field(entry, "ip"),
                online: flag(&entry["online"]),
                local: flag(&entry["local"]),
                version: None,
                reboot_required: false,
            }),
            _ => {}
        }
    }
    ClusterStatus { quorate, nodes }
}

/// Returns the Proxmox VE version of `node`, e.g. "9.3.1".
pub fn node_version(node: &str) -> Result<String> {
    let info = pvesh("get", &format!("/nodes/{node}/version"), &[])?;
    str_field(&info, "version").context("version response has no 'version' field")
}

/// Parses "major.minor.patch" (trailing suffixes such as "~beta" are ignored).
pub fn parse_version(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.').map(|part| {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<u64>().ok()
    });
    let major = parts.next()??;
    let minor = parts.next().flatten().unwrap_or(0);
    let patch = parts.next().flatten().unwrap_or(0);
    Some((major, minor, patch))
}

/// Refreshes the package index on `node` and waits for the task to finish.
pub fn apt_refresh(node: &str, timeout: Duration) -> Result<()> {
    let output = pvesh("create", &format!("/nodes/{node}/apt/update"), &[])?;
    let upid = extract_upid(&output).context("apt update did not return a task id")?;
    wait_task(node, &upid, timeout)
}

/// Returns the names of all packages that have an update pending on `node`.
pub fn apt_updates(node: &str) -> Result<Vec<String>> {
    let list = pvesh("get", &format!("/nodes/{node}/apt/update"), &[])?;
    let list = list.as_array().context("unexpected apt update list format")?;
    Ok(list.iter().filter_map(|p| str_field(p, "Package")).collect())
}

/// Packages whose update only becomes effective after a reboot.
pub fn needs_reboot(package: &str) -> bool {
    const PREFIXES: &[&str] = &["proxmox-kernel-", "pve-kernel-", "linux-image-"];
    const NAMES: &[&str] = &["proxmox-default-kernel", "libc6", "libc-bin"];
    NAMES.contains(&package) || PREFIXES.iter().any(|p| package.starts_with(p))
}

fn wait_task(node: &str, upid: &str, timeout: Duration) -> Result<()> {
    let path = format!("/nodes/{node}/tasks/{upid}/status");
    let ok = wait_until(timeout, Duration::from_secs(3), || {
        let status = pvesh("get", &path, &[])?;
        if str_field(&status, "status").as_deref() != Some("stopped") {
            return Ok(false);
        }
        match str_field(&status, "exitstatus").as_deref() {
            Some("OK") => Ok(true),
            other => bail!("task {upid} failed: {}", other.unwrap_or("unknown")),
        }
    })?;
    if !ok {
        bail!("task {upid} did not finish within {}s", timeout.as_secs());
    }
    Ok(())
}

pub fn set_maintenance(node: &str, enable: bool) -> Result<()> {
    let mode = if enable { "enable" } else { "disable" };
    pvesh(
        "set",
        &format!("/nodes/{node}/maintenance"),
        &[("maintenance-mode", mode)],
    )?;
    Ok(())
}

/// Returns the ids of all OSDs located on `node`, or `None` if Ceph is not installed.
pub fn ceph_osds(node: &str) -> Result<Option<Vec<u64>>> {
    let tree = match pvesh("get", &format!("/nodes/{node}/ceph/osd"), &[]) {
        Ok(tree) => tree,
        Err(err) if format!("{err:#}").contains("binary not installed") => return Ok(None),
        Err(err) => return Err(err),
    };
    let mut ids = Vec::new();
    collect_host_osds(&tree["root"], node, false, &mut ids);
    Ok(Some(ids))
}

/// Walks the CRUSH tree and collects the OSDs below the host bucket named `node`.
fn collect_host_osds(item: &Value, node: &str, in_host: bool, ids: &mut Vec<u64>) {
    let kind = item.get("type").and_then(Value::as_str);
    let in_host = in_host
        || (kind == Some("host")
            && item.get("name").and_then(Value::as_str).is_some_and(|n| is_host(n, node)));
    if in_host && kind == Some("osd") {
        if let Some(id) = osd_id(item) {
            ids.push(id);
        }
    }
    if let Some(children) = item.get("children").and_then(Value::as_array) {
        for child in children {
            collect_host_osds(child, node, in_host, ids);
        }
    }
}

/// Compares a CRUSH host name with a PVE node name, ignoring case and domain.
fn is_host(crush_name: &str, node: &str) -> bool {
    let short = |n: &str| n.split('.').next().unwrap_or(n).to_ascii_lowercase();
    short(crush_name) == short(node)
}

/// PVE may encode OSD ids as numbers or strings; fall back to the `osd.N` name.
fn osd_id(item: &Value) -> Option<u64> {
    match item.get("id") {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.parse().ok(),
        _ => None,
    }
    .or_else(|| item.get("name")?.as_str()?.strip_prefix("osd.")?.parse().ok())
}

/// Marks an OSD as `in` or `out` of the cluster.
pub fn ceph_osd_set(node: &str, id: u64, mark_in: bool) -> Result<()> {
    let action = if mark_in { "in" } else { "out" };
    pvesh("create", &format!("/nodes/{node}/ceph/osd/{id}/{action}"), &[])?;
    Ok(())
}

pub fn reboot(node: &str) -> Result<()> {
    pvesh("create", &format!("/nodes/{node}/status"), &[("command", "reboot")])?;
    Ok(())
}

pub fn guests() -> Result<Vec<Guest>> {
    let list = pvesh("get", "/cluster/resources", &[("type", "vm")])?;
    let list = list.as_array().context("unexpected /cluster/resources format")?;
    Ok(list
        .iter()
        .map(|g| Guest {
            id: str_field(g, "id").unwrap_or_default(),
            node: str_field(g, "node").unwrap_or_default(),
            running: str_field(g, "status").as_deref() == Some("running"),
            ha_managed: g.get("hastate").is_some_and(|s| !s.is_null()),
        })
        .collect())
}

/// Polls `check` every `interval` until it returns `true` or `timeout` expires.
/// Returns `Ok(false)` on timeout. Errors from `check` abort immediately.
pub fn wait_until<F>(timeout: Duration, interval: Duration, mut check: F) -> Result<bool>
where
    F: FnMut() -> Result<bool>,
{
    let start = Instant::now();
    loop {
        if check()? {
            return Ok(true);
        }
        if start.elapsed() >= timeout {
            return Ok(false);
        }
        thread::sleep(interval);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_cluster_status() {
        let data = json!([
            {"type": "cluster", "name": "lab", "quorate": 1, "nodes": 2},
            {"type": "node", "name": "pve1", "ip": "10.0.0.1", "online": 1, "local": 1},
            {"type": "node", "name": "pve2", "ip": "10.0.0.2", "online": 0, "local": 0}
        ]);
        let status = parse_cluster_status(data.as_array().unwrap());
        assert!(status.quorate);
        assert_eq!(status.nodes.len(), 2);
        assert!(status.nodes[0].local && status.nodes[0].online);
        assert!(!status.nodes[1].online);
        assert_eq!(status.nodes[1].ip.as_deref(), Some("10.0.0.2"));
    }

    #[test]
    fn extracts_upid_from_task_log() {
        let output = Value::String(
            "starting apt-get updateHit:1 http://deb.debian.org/debian trixie InRelease\n\
             Reading package lists...\n\"UPID:pve03:00093428:01249077:6B181154:aptupdate::root@pam:\"\n"
                .into(),
        );
        assert_eq!(
            extract_upid(&output).as_deref(),
            Some("UPID:pve03:00093428:01249077:6B181154:aptupdate::root@pam:")
        );
        let plain = Value::String("UPID:pve03:1:2:3:aptupdate::root@pam:".into());
        assert_eq!(extract_upid(&plain).as_deref(), Some("UPID:pve03:1:2:3:aptupdate::root@pam:"));
    }

    #[test]
    fn collects_osds_of_host() {
        let tree = json!({"root": {"children": [{
            "type": "root", "name": "default", "id": -1,
            "children": [
                {"type": "host", "name": "pve1", "id": -3, "children": [
                    {"type": "osd", "name": "osd.0", "id": 0},
                    {"type": "osd", "name": "osd.2", "id": 2}
                ]},
                {"type": "host", "name": "pve2", "id": -5, "children": [
                    {"type": "osd", "name": "osd.1", "id": 1}
                ]}
            ]
        }]}});
        let mut ids = Vec::new();
        collect_host_osds(&tree["root"], "pve1", false, &mut ids);
        assert_eq!(ids, vec![0, 2]);
    }

    #[test]
    fn collects_osds_with_string_ids_and_fqdn_host() {
        let tree = json!({"root": {"children": [{
            "type": "root", "name": "default", "id": "-1",
            "children": [
                {"type": "host", "name": "PVE1.example.com", "id": "-3", "children": [
                    {"type": "osd", "name": "osd.0", "id": "0"},
                    {"type": "osd", "name": "osd.4"}
                ]}
            ]
        }]}});
        let mut ids = Vec::new();
        collect_host_osds(&tree["root"], "pve1", false, &mut ids);
        assert_eq!(ids, vec![0, 4]);
    }

    #[test]
    fn parses_versions() {
        assert_eq!(parse_version("9.3.1"), Some((9, 3, 1)));
        assert_eq!(parse_version("9.3"), Some((9, 3, 0)));
        assert_eq!(parse_version("10.0.2~beta1"), Some((10, 0, 2)));
        assert_eq!(parse_version("garbage"), None);
        assert!(parse_version("9.2.9").unwrap() < (9, 3, 1));
    }

    #[test]
    fn detects_reboot_packages() {
        assert!(needs_reboot("proxmox-kernel-6.8.12-4-pve-signed"));
        assert!(needs_reboot("libc6"));
        assert!(!needs_reboot("pve-manager"));
    }
}
