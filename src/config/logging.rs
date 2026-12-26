//! Daily file log rotation in `APP_TIMEZONE` (`laravel.YYYY-MM-DD.log`).
//!
//! `laravel-rust`'s built-in `daily` channel delegates to
//! `tracing_appender::rolling`, which rotates strictly on UTC midnight
//! (`OffsetDateTime::now_utc()`). For deployments in `Asia/Jakarta` (`+07:00`),
//! entries written between `00:00` and `06:59 WIB` would otherwise land in
//! yesterday's log file.
//!
//! During config registration we replace `Destination::Daily` with this
//! custom layer so both the filename date and line timestamps follow
//! `APP_TIMEZONE` while honoring `LOG_LEVEL`, `RUST_LOG`, `LOG_DAILY_LEVEL`,
//! and `LOG_DAILY_DAYS`.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use laravel::config::logging::Destination;
use laravel::config::{Config, Section};
use laravel::foundation::LogLayers;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::Layer as _;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::FormatTime;
use tracing_subscriber::fmt::writer::MakeWriter;

use crate::support::FormatHelper;

#[derive(Debug, Clone, Section)]
pub struct LocalDailyLog {
    #[section(default = false)]
    pub enabled: bool,
    #[section(default = "storage/logs")]
    pub path: String,
    #[section(default = 14)]
    pub days: usize,
    #[section(default = "info")]
    pub level: String,
}

/// Remove `Destination::Daily` from `config.logging.channels` and record its
/// settings in [`LocalDailyLog`] so `attach_layer` can install the
/// timezone-aware writer without creating a duplicate UTC log file.
pub fn register(config: &mut Config) {
    let Some(pos) = config
        .logging
        .channels
        .iter()
        .position(|channel| channel.destination == Destination::Daily)
    else {
        config.set(LocalDailyLog::default());
        return;
    };

    let daily = config.logging.channels.remove(pos);
    let level = daily
        .level
        .as_ref()
        .unwrap_or(&config.logging.level)
        .as_str()
        .to_owned();
    let path = config
        .app
        .base_path
        .join(&config.logging.path)
        .to_string_lossy()
        .into_owned();

    config.set(LocalDailyLog {
        enabled: true,
        path,
        days: config.logging.days,
        level,
    });
}

/// Attach the `APP_TIMEZONE`-aware daily file layer if `LOG_CHANNEL` included `daily`.
pub fn attach_layer(layers: &mut LogLayers, config: &Config) {
    let daily = config.section::<LocalDailyLog>();
    if !daily.enabled {
        return;
    }

    let tz = FormatHelper::app_timezone();
    let dir = PathBuf::from(&daily.path);
    let filter = EnvFilter::try_new(&daily.level).unwrap_or_else(|_| EnvFilter::new("info"));
    let maker = LocalDailyMakeWriter::new(dir, daily.days, tz.clone());

    let layer = tracing_subscriber::fmt::layer()
        .with_writer(maker)
        .with_ansi(false)
        .with_timer(AppTimezoneTimer { tz })
        .with_filter(filter);

    layers.layer(layer);
}

/// Build the daily log filename (`laravel.YYYY-MM-DD.log`) in `tz`.
#[must_use]
pub fn daily_log_filename(timestamp: jiff::Timestamp, tz: &jiff::tz::TimeZone) -> String {
    let date = timestamp.to_zoned_datetime(tz.clone()).strftime("%Y-%m-%d");
    format!("laravel.{date}.log")
}

/// Keep only the newest `max_files` `laravel.YYYY-MM-DD.log` files (`0` keeps all).
pub fn prune_old_daily_logs(dir: &Path, max_files: usize) {
    if max_files == 0 {
        return;
    }

    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    let mut daily_files: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_daily_laravel_log(&name) && entry.metadata().is_ok_and(|meta| meta.is_file()) {
                Some(name)
            } else {
                None
            }
        })
        .collect();

    if daily_files.len() <= max_files {
        return;
    }

    daily_files.sort();
    let excess = daily_files.len() - max_files;
    for old_name in daily_files.into_iter().take(excess) {
        let _ = std::fs::remove_file(dir.join(old_name));
    }
}

fn is_daily_laravel_log(name: &str) -> bool {
    let Some(date_part) = name
        .strip_prefix("laravel.")
        .and_then(|rest| rest.strip_suffix(".log"))
    else {
        return false;
    };

    date_part.len() == 10
        && date_part.as_bytes()[4] == b'-'
        && date_part.as_bytes()[7] == b'-'
        && date_part
            .bytes()
            .enumerate()
            .all(|(idx, byte)| idx == 4 || idx == 7 || byte.is_ascii_digit())
}

struct AppTimezoneTimer {
    tz: jiff::tz::TimeZone,
}

impl FormatTime for AppTimezoneTimer {
    fn format_time(&self, writer: &mut Writer<'_>) -> std::fmt::Result {
        write!(
            writer,
            "{}",
            jiff::Timestamp::now()
                .to_zoned_datetime(self.tz.clone())
                .strftime("%Y-%m-%dT%H:%M:%S%.6f%:z")
        )
    }
}

#[derive(Clone)]
struct LocalDailyMakeWriter {
    state: Arc<Mutex<DailyWriterState>>,
}

struct DailyWriterState {
    dir: PathBuf,
    max_files: usize,
    tz: jiff::tz::TimeZone,
    active: Option<(String, File)>,
}

impl LocalDailyMakeWriter {
    fn new(dir: PathBuf, max_files: usize, tz: jiff::tz::TimeZone) -> Self {
        Self {
            state: Arc::new(Mutex::new(DailyWriterState {
                dir,
                max_files,
                tz,
                active: None,
            })),
        }
    }
}

impl<'a> MakeWriter<'a> for LocalDailyMakeWriter {
    type Writer = LocalDailyWriter;

    fn make_writer(&'a self) -> Self::Writer {
        LocalDailyWriter {
            state: Arc::clone(&self.state),
        }
    }
}

struct LocalDailyWriter {
    state: Arc<Mutex<DailyWriterState>>,
}

impl Write for LocalDailyWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let filename = daily_log_filename(jiff::Timestamp::now(), &state.tz);

        let needs_reopen = state
            .active
            .as_ref()
            .is_none_or(|(current, _)| current != &filename);

        if needs_reopen {
            std::fs::create_dir_all(&state.dir)?;
            let path = state.dir.join(&filename);
            let file = OpenOptions::new().create(true).append(true).open(path)?;
            state.active = Some((filename, file));
            prune_old_daily_logs(&state.dir, state.max_files);
        }

        if let Some((_, file)) = state.active.as_mut() {
            file.write(buf)
        } else {
            Ok(buf.len())
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, file)) = state.active.as_mut() {
            file.flush()?;
        }
        Ok(())
    }
}
