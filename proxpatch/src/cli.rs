use clap::Parser;

#[derive(Parser, Debug)]
#[command(
    name = "ProxPatch",
    version,
    about = "An automated security patch tool for Proxmox clusters.\nAuthor: Florian Paul Azim Hoberg @gyptazy <contact@gyptazy.com>"
)]
pub struct Cli {
    #[arg(short = 'c', long, help = "Path to ProxPatch config file (default: /etc/proxpatch/proxpatch.yaml)", value_name = "FILE")]
    pub config: Option<String>,

    #[arg(short = 'd', long, help = "Run ProxPatch in debug mode")]
    pub debug: bool,

    #[arg(short = 'n', long, help = "Only show what would be done (implies --once)")]
    pub dry_run: bool,

    #[arg(short = 'o', long, help = "Run a single patch cycle and exit")]
    pub once: bool,
}
