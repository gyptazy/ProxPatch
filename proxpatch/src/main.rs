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

    /// Patch the cluster immediately (single cycle) and exit instead of running as a daemon.
    #[arg(long, visible_alias = "once")]
    patch_now: bool,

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
        "proxpatch {} started (sleep_wait_time={}s, migration_wait_time={}s, ceph_support={}, ignore_all_nodes_online={}, dry_run={})",
        env!("CARGO_PKG_VERSION"),
        config.sleep_wait_time,
        config.migration_wait_time,
        config.ceph_support,
        config.ignore_all_nodes_online,
        cli.dry_run
    );

    loop {
        let result = patch::run_cycle(&config, cli.dry_run);
        match &result {
            Ok(()) => info!("Patch cycle finished successfully"),
            Err(err) => error!("Patch cycle aborted: {err:#}"),
        }

        if cli.patch_now {
            std::process::exit(if result.is_ok() { 0 } else { 1 });
        }
        info!("Sleeping for {} until the next cycle", format_hours(config.sleep_wait_time));
        thread::sleep(Duration::from_secs(config.sleep_wait_time));
    }
}

/// Formats seconds as hours, e.g. "12 hours" or "1.5 hours".
fn format_hours(secs: u64) -> String {
    let hours = secs as f64 / 3600.0;
    let hours = format!("{hours:.2}");
    let hours = hours.trim_end_matches('0').trim_end_matches('.');
    let unit = if hours == "1" { "hour" } else { "hours" };
    format!("{hours} {unit}")
}

#[cfg(test)]
mod tests {
    use super::format_hours;

    #[test]
    fn formats_hours() {
        assert_eq!(format_hours(43200), "12 hours");
        assert_eq!(format_hours(3600), "1 hour");
        assert_eq!(format_hours(5400), "1.5 hours");
        assert_eq!(format_hours(600), "0.17 hours");
    }
}
