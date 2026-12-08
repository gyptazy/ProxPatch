//! Thin wrapper around the local `pvesh` CLI.
//!
//! ProxPatch runs on a cluster node, so every API call goes through the local
//! `pvesh` binary. Requests for other nodes (`/nodes/{node}/...`) are proxied
//! by Proxmox itself, which means no API tokens or credentials are required.

use anyhow::{anyhow, bail, Context, Result};
use log::{debug, warn};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::util::wait_until;

fn call(method: &str, path: &str, args: &[(&str, &str)]) -> Result<Value> {
    let mut cmd = Command::new("pvesh");
    cmd.arg(method).arg(path);
    for (key, value) in args {
        cmd.arg(format!("--{key}")).arg(value);
    }
    cmd.args(["--output-format", "json"]).stdin(Stdio::null());

    debug!("→ pvesh {} {} {:?}", method, path, args);
    let output = cmd
        .output()
        .with_context(|| format!("failed to execute 'pvesh {method} {path}'"))?;

    if !output.status.success() {
        bail!(
            "'pvesh {} {}' failed: {}",
            method,
            path,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stdout = stdout.trim();
    if stdout.is_empty() {
        return Ok(Value::Null);
    }

    // Some endpoints print plain text (e.g. task logs) instead of JSON.
    Ok(serde_json::from_str(stdout).unwrap_or_else(|_| Value::String(stdout.to_string())))
}

pub fn get<T: DeserializeOwned>(path: &str) -> Result<T> {
    get_with(path, &[])
}

pub fn get_with<T: DeserializeOwned>(path: &str, args: &[(&str, &str)]) -> Result<T> {
    let value = call("get", path, args)?;
    serde_json::from_value(value).with_context(|| format!("unexpected response from GET {path}"))
}

pub fn set(path: &str, args: &[(&str, &str)]) -> Result<Value> {
    call("set", path, args)
}

pub fn create(path: &str, args: &[(&str, &str)]) -> Result<Value> {
    call("create", path, args)
}

/// Runs a `create` call and, if it spawned a worker task, waits for it to finish.
pub fn create_and_wait(path: &str, args: &[(&str, &str)], timeout: Duration) -> Result<()> {
    match create(path, args)? {
        Value::String(upid) if upid.starts_with("UPID:") => wait_task(&upid, timeout),
        _ => Ok(()),
    }
}

#[derive(Debug, Deserialize)]
struct TaskStatus {
    status: String,
    exitstatus: Option<String>,
}

/// Extracts the node name from a UPID (`UPID:<node>:<pid>:...`).
pub fn upid_node(upid: &str) -> Result<&str> {
    let mut parts = upid.split(':');
    match (parts.next(), parts.next()) {
        (Some("UPID"), Some(node)) if !node.is_empty() => Ok(node),
        _ => Err(anyhow!("invalid UPID '{upid}'")),
    }
}

/// Polls a worker task until it has stopped and checks its exit status.
pub fn wait_task(upid: &str, timeout: Duration) -> Result<()> {
    let path = format!("/nodes/{}/tasks/{}/status", upid_node(upid)?, upid);
    let mut exitstatus = None;

    wait_until(&format!("task {upid}"), timeout, Duration::from_secs(2), || {
        let status: TaskStatus = get(&path)?;
        if status.status == "stopped" {
            exitstatus = Some(status.exitstatus.unwrap_or_default());
            return Ok(true);
        }
        Ok(false)
    })?;

    match exitstatus.as_deref() {
        Some("OK") => Ok(()),
        Some(s) if s.starts_with("WARNINGS") => {
            warn!("! Task {} finished with {}", upid, s);
            Ok(())
        }
        Some(s) => bail!("task {upid} failed: {s}"),
        None => bail!("task {upid} ended without exit status"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_upid_node() {
        let upid = "UPID:pve01:0002A1B3:01B2C3D4:6751A2B3:qmigrate:100:root@pam:";
        assert_eq!(upid_node(upid).unwrap(), "pve01");
        assert!(upid_node("garbage").is_err());
        assert!(upid_node("UPID::1").is_err());
    }
}
