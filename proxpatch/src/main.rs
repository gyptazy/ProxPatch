mod config;
mod logger;
mod patch;
mod pve;
mod ssh;
mod state;

use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use clap::Parser;
use log::{error, info};

use crate::config::Config;

/// Rolling patch automation for Proxmox VE clusters.
#[derive(Parser, Debug)]
#[command(version, about)]
struct Cli {
    /// Path to the YAML configuration file (optional).
    #[arg(short, long, default_value = config::DEFAULT_CONFIG_PATH)]
    config: PathBuf,

    /// Run a single patch cycle and exit instead of looping forever.
    #[arg(long)]
    once: bool,

    /// Only report what would be done; do not upgrade, enter maintenance or reboot.
    #[arg(long)]
    dry_run: bool,

    /// Enable debug logging.
    #[arg(short, long)]
    debug: bool,
}

fn main() {
    let cli = Cli::parse();
    logger::init(cli.debug);

    let config = match Config::load(&cli.config) {
        Ok(config) => config,
        Err(err) => {
            error!("Failed to load configuration: {err:#}");
            std::process::exit(1);
        }
    };
    info!(
        "proxpatch {} started (sleep_wait_time={}s, migration_wait_time={}s, dry_run={})",
        env!("CARGO_PKG_VERSION"),
        config.sleep_wait_time,
        config.migration_wait_time,
        cli.dry_run
    );

    loop {
        match patch::run_cycle(&config, cli.dry_run) {
            Ok(()) => info!("Patch cycle finished successfully"),
            Err(err) => error!("Patch cycle aborted: {err:#}"),
        }

        if cli.once {
            break;
        }
        info!("Sleeping for {} seconds until the next cycle", config.sleep_wait_time);
        thread::sleep(Duration::from_secs(config.sleep_wait_time));
    }
}
