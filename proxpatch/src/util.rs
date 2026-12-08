use anyhow::{bail, Result};
use log::debug;
use std::time::{Duration, Instant};

/// Calls `check` every `interval` until it returns `Ok(true)` or `timeout` elapses.
///
/// Errors from `check` are treated as "not ready yet": while a node reboots or
/// the cluster regains quorum, API calls are expected to fail temporarily.
pub fn wait_until<F>(what: &str, timeout: Duration, interval: Duration, mut check: F) -> Result<()>
where
    F: FnMut() -> Result<bool>,
{
    let deadline = Instant::now() + timeout;
    loop {
        match check() {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(e) => debug!("… waiting for {}: {:#}", what, e),
        }
        if Instant::now() >= deadline {
            bail!("timed out after {}s waiting for {}", timeout.as_secs(), what);
        }
        std::thread::sleep(interval);
    }
}
