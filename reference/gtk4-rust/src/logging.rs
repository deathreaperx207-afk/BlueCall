//! Logging setup.
//!
//! BlueCall never logs caller numbers, contact names or call history. The
//! default level is `info`; `RUST_LOG` overrides it (for example
//! `RUST_LOG=bluecall=debug`).

use tracing_subscriber::EnvFilter;

/// Installs the global log subscriber. Safe to call once.
///
/// `report` is set for commands whose output is a report on the terminal
/// (`--diagnose`): the findings are in the report itself, so only errors are
/// logged next to it.
pub fn init(verbose: bool, report: bool) {
    let default = default_filter(verbose, report);
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .with_writer(std::io::stderr)
        .try_init();
}

fn default_filter(verbose: bool, report: bool) -> &'static str {
    match (verbose, report) {
        (true, _) => "bluecall=debug",
        (false, true) => "bluecall=error",
        (false, false) => "bluecall=info",
    }
}

#[cfg(test)]
mod tests {
    use super::default_filter;

    #[test]
    fn reports_are_quiet_unless_verbose() {
        assert_eq!(default_filter(false, false), "bluecall=info");
        assert_eq!(default_filter(false, true), "bluecall=error");
        assert_eq!(default_filter(true, true), "bluecall=debug");
        assert_eq!(default_filter(true, false), "bluecall=debug");
    }
}
