//! Persists which node proxpatch put into maintenance mode. This is needed
//! because the node proxpatch runs on reboots itself, which kills the process;
//! the next start then finishes the job by disabling maintenance mode again.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

const STATE_DIR: &str = "/var/lib/proxpatch";
const STATE_FILE: &str = "/var/lib/proxpatch/state.json";

#[derive(Debug, Serialize, Deserialize)]
pub struct State {
    pub maintenance_node: String,
}

pub fn load() -> Result<Option<State>> {
    match fs::read_to_string(STATE_FILE) {
        Ok(content) => Ok(Some(
            serde_json::from_str(&content).with_context(|| format!("corrupt {STATE_FILE}"))?,
        )),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("cannot read {STATE_FILE}")),
    }
}

pub fn save(node: &str) -> Result<()> {
    fs::create_dir_all(STATE_DIR).with_context(|| format!("cannot create {STATE_DIR}"))?;
    let state = State { maintenance_node: node.to_string() };
    fs::write(STATE_FILE, serde_json::to_string(&state)?)
        .with_context(|| format!("cannot write {STATE_FILE}"))
}

pub fn clear() -> Result<()> {
    if Path::new(STATE_FILE).exists() {
        fs::remove_file(STATE_FILE).with_context(|| format!("cannot remove {STATE_FILE}"))?;
    }
    Ok(())
}
