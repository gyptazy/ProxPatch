//! SSH is only used for the things the Proxmox API cannot do: running
//! `apt-get dist-upgrade` and inspecting whether a node needs a reboot.

use anyhow::{bail, Context, Result};
use log::debug;
use std::process::{Command, Stdio};

pub struct Ssh {
    user: String,
}

impl Ssh {
    pub fn new(user: &str) -> Self {
        Self { user: user.to_string() }
    }

    /// Prefix for commands that need root privileges.
    pub fn sudo(&self) -> &'static str {
        if self.user == "root" {
            ""
        } else {
            "sudo "
        }
    }

    /// Runs `script` on `host` and returns its stdout.
    pub fn run(&self, host: &str, script: &str) -> Result<String> {
        debug!("→ ssh {}@{}: {}", self.user, host, script);
        let output = Command::new("ssh")
            .args([
                "-o", "BatchMode=yes",
                "-o", "StrictHostKeyChecking=accept-new",
                "-o", "ConnectTimeout=15",
                &format!("{}@{}", self.user, host),
                script,
            ])
            .stdin(Stdio::null())
            .output()
            .with_context(|| format!("failed to execute ssh to {host}"))?;

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!(
                "command on {} failed ({}): {}",
                host,
                output.status,
                tail(&format!("{stdout}\n{stderr}"), 20)
            );
        }
        Ok(stdout)
    }
}

/// Returns the last `lines` non-empty lines of `text` for compact error messages.
fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}
