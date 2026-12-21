//! Env-gated diagnostic logging for library code.
//!
//! Library code must not unconditionally write to stderr: the host
//! owns the terminal. Diagnostics go through [`bitras_error!`],
//! [`bitras_warn!`] or [`bitras_info!`], gated by the `BITRAS_LOG`
//! environment variable:
//!
//! | `BITRAS_LOG` | error | warn | info |
//! |---|:-:|:-:|:-:|
//! | unset (default) | ok | ok | |
//! | `off` / `none` / `0` | | | |
//! | `error` | ok | | |
//! | `warn` | ok | ok | |
//! | `info` / `debug` / `trace` | ok | ok | ok |
//!
//! The level is parsed once per process. Per-frame `[prof]` timing
//! output in the iced compositor is a separate diagnostic instrument
//! and does not go through this gate.

use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Filter {
    Off,
    Error,
    Warn,
    Info,
}

/// Severity of a diagnostic emitted through the `bitras_*` macros.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warn,
    Info,
}

fn parse_filter(value: Option<&str>) -> Filter {
    match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("off" | "none" | "0") => Filter::Off,
        Some("error") => Filter::Error,
        Some("info" | "debug" | "trace") => Filter::Info,
        // Unset or unrecognized: warnings and errors, no info.
        _ => Filter::Warn,
    }
}

fn filter() -> Filter {
    static FILTER: OnceLock<Filter> = OnceLock::new();
    *FILTER.get_or_init(|| parse_filter(std::env::var("BITRAS_LOG").ok().as_deref()))
}

/// Whether a diagnostic at `level` is enabled under the current
/// `BITRAS_LOG` setting. The setting is read once per process.
pub fn enabled(level: Level) -> bool {
    fn rank(filter: Filter) -> u8 {
        match filter {
            Filter::Off => 0,
            Filter::Error => 1,
            Filter::Warn => 2,
            Filter::Info => 3,
        }
    }
    fn needed(level: Level) -> u8 {
        match level {
            Level::Error => 1,
            Level::Warn => 2,
            Level::Info => 3,
        }
    }
    rank(filter()) >= needed(level)
}

/// Emit an error diagnostic to stderr unless `BITRAS_LOG=off` (or
/// the filter is below error, which only `off` is).
#[macro_export]
macro_rules! bitras_error {
    ($($arg:tt)*) => {
        if $crate::log::enabled($crate::log::Level::Error) {
            eprintln!($($arg)*);
        }
    };
}

/// Emit a warning diagnostic to stderr (default on; silenced by
/// `BITRAS_LOG=off` or `BITRAS_LOG=error`).
#[macro_export]
macro_rules! bitras_warn {
    ($($arg:tt)*) => {
        if $crate::log::enabled($crate::log::Level::Warn) {
            eprintln!($($arg)*);
        }
    };
}

/// Emit an informational diagnostic to stderr (off by default;
/// enable with `BITRAS_LOG=info`).
#[macro_export]
macro_rules! bitras_info {
    ($($arg:tt)*) => {
        if $crate::log::enabled($crate::log::Level::Info) {
            eprintln!($($arg)*);
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_filter_defaults_to_warn() {
        assert_eq!(parse_filter(None), Filter::Warn);
        assert_eq!(parse_filter(Some("")), Filter::Warn);
        assert_eq!(parse_filter(Some("garbage")), Filter::Warn);
    }

    #[test]
    fn parse_filter_levels() {
        assert_eq!(parse_filter(Some("off")), Filter::Off);
        assert_eq!(parse_filter(Some("NONE")), Filter::Off);
        assert_eq!(parse_filter(Some(" 0 ")), Filter::Off);
        assert_eq!(parse_filter(Some("error")), Filter::Error);
        assert_eq!(parse_filter(Some("warn")), Filter::Warn);
        assert_eq!(parse_filter(Some("info")), Filter::Info);
        assert_eq!(parse_filter(Some("DEBUG")), Filter::Info);
        assert_eq!(parse_filter(Some("trace")), Filter::Info);
    }
}
