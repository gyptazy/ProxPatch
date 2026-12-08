use log::LevelFilter;

/// Logs to the systemd journal when running as a service and to stderr when
/// started interactively.
pub fn init(debug: bool) {
    let level = if debug { LevelFilter::Debug } else { LevelFilter::Info };

    #[cfg(target_os = "linux")]
    {
        use std::io::IsTerminal;
        if !std::io::stderr().is_terminal() {
            if let Ok(journal) = systemd_journal_logger::JournalLog::new() {
                if journal.install().is_ok() {
                    log::set_max_level(level);
                    return;
                }
            }
        }
    }

    env_logger::Builder::new()
        .filter_level(level)
        .format_target(false)
        .parse_default_env()
        .init();
}
