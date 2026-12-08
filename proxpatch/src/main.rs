mod ceph;
mod cli;
mod cluster;
mod config;
mod evacuate;
mod logging;
mod maintenance;
mod models;
mod proxlb;
mod pve;
mod ssh;
mod state;
mod updates;
mod util;
mod workflow;

use clap::Parser;
use log::{error, info};
use std::process::ExitCode;
use std::time::Duration;

use cli::Cli;

/// Retry interval while a node is still out of service from a failed cycle.
const RETRY_INTERVAL: Duration = Duration::from_secs(5 * 60);

fn main() -> ExitCode {
    let cli = Cli::parse();
    logging::init(cli.debug);
    info!("→ Starting ProxPatch v{} (https://gyptazy.com/proxpatch/)", env!("CARGO_PKG_VERSION"));

    loop {
        // The config is re-read every cycle so changes apply without a restart.
        let (result, wait) = match config::load(cli.config.as_deref()) {
            Ok(cfg) => {
                let result = workflow::run_cycle(&cfg, cli.dry_run);
                let wait = if workflow::has_unfinished_work(&cfg) {
                    RETRY_INTERVAL
                } else {
                    cfg.interval()
                };
                (result, wait)
            }
            Err(e) => (Err(e), config::Config::default().interval()),
        };

        if let Err(e) = &result {
            error!("✗ Patch cycle failed: {:#}", e);
        }
        if cli.once || cli.dry_run {
            return if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }

        info!("→ Next patch cycle in {} minutes", wait.as_secs() / 60);
        std::thread::sleep(wait);
    }
}
