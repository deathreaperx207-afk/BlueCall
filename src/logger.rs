//! Minimal logger — no third-party logging dependency.
//!
//! Phone numbers are redacted by default; enable `BLUECALL_LOG=full` to see them
//! (the user is explicitly opting in, e.g. for a bug report).

use std::sync::atomic::{AtomicBool, Ordering};

static FULL: AtomicBool = AtomicBool::new(false);

pub fn init() {
    FULL.store(
        std::env::var("BLUECALL_LOG")
            .map(|v| v == "full")
            .unwrap_or(false),
        Ordering::Relaxed,
    );
}

/// Redact an E.164-ish number for logging: keep the last four digits.
pub fn redact_number(n: &str) -> String {
    if FULL.load(Ordering::Relaxed) {
        return n.to_string();
    }
    let chars: Vec<char> = n.chars().collect();
    if chars.len() <= 4 {
        "••••".to_string()
    } else {
        format!("••••{}", &n[n.len() - 4..])
    }
}

pub fn redact_maybe_number(n: &Option<String>) -> String {
    match n {
        Some(s) if !s.is_empty() => redact_number(s),
        _ => "none".to_string(),
    }
}

macro_rules! log_line {
    ($tag:expr, $($arg:tt)*) => {
        eprintln!("[{}] {} {}", $tag, crate::logger::timestamp(), format!($($arg)*))
    };
}

pub fn info(args: std::fmt::Arguments<'_>) {
    log_line!("info", "{args}");
}

pub fn warn(args: std::fmt::Arguments<'_>) {
    log_line!("warn", "{args}");
}

pub fn error(args: std::fmt::Arguments<'_>) {
    log_line!("error", "{args}");
}

pub fn debug(args: std::fmt::Arguments<'_>) {
    if crate::verbose() {
        log_line!("debug", "{args}");
    }
}

fn timestamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let mins = (secs / 60) % 60;
    let hrs = (secs / 3600) % 24;
    let sec = secs % 60;
    format!("{hrs:02}:{mins:02}:{sec:02}")
}

#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => { $crate::logger::info(format_args!($($arg)*)) };
}
#[macro_export]
macro_rules! log_warn {
    ($($arg:tt)*) => { $crate::logger::warn(format_args!($($arg)*)) };
}
#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => { $crate::logger::error(format_args!($($arg)*)) };
}
#[macro_export]
macro_rules! log_debug {
    ($($arg:tt)*) => { $crate::logger::debug(format_args!($($arg)*)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_numbers() {
        assert_eq!(redact_number("+15551234567"), "••••4567");
        assert_eq!(redact_number("123"), "••••");
        assert_eq!(redact_maybe_number(&None), "none");
        assert_eq!(redact_maybe_number(&Some(String::new())), "none");
    }
}
