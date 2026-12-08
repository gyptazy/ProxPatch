//! Logger that writes to stderr and to the local syslog daemon.

use std::sync::Mutex;

use log::{Level, LevelFilter, Log, Metadata, Record};
use syslog::{Facility, Formatter3164, LoggerBackend};

struct ProxLogger {
    level: LevelFilter,
    syslog: Option<Mutex<syslog::Logger<LoggerBackend, Formatter3164>>>,
}

impl Log for ProxLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= self.level
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let msg = record.args().to_string();
        eprintln!("[{}] {}", record.level(), msg);

        if let Some(syslog) = &self.syslog {
            if let Ok(mut syslog) = syslog.lock() {
                let _ = match record.level() {
                    Level::Error => syslog.err(&msg),
                    Level::Warn => syslog.warning(&msg),
                    Level::Info => syslog.info(&msg),
                    Level::Debug | Level::Trace => syslog.debug(&msg),
                };
            }
        }
    }

    fn flush(&self) {}
}

pub fn init(debug: bool) {
    let formatter = Formatter3164 {
        facility: Facility::LOG_DAEMON,
        hostname: None,
        process: "proxpatch".into(),
        pid: std::process::id(),
    };
    let syslog = match syslog::unix(formatter) {
        Ok(logger) => Some(Mutex::new(logger)),
        Err(err) => {
            eprintln!("[WARN] syslog unavailable, logging to stderr only: {err}");
            None
        }
    };
    let level = if debug { LevelFilter::Debug } else { LevelFilter::Info };

    log::set_boxed_logger(Box::new(ProxLogger { level, syslog }))
        .expect("logger initialised twice");
    log::set_max_level(level);
}
