//! Command-line interface.

use std::fmt;

/// What the process was asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Run the background application (the default). `background` marks a
    /// start by the session rather than by the user.
    Run {
        background: bool,
    },
    /// Print a diagnostic report and exit.
    Diagnose {
        json: bool,
    },
    /// Ask the running instance to open or close the dialer.
    ToggleDialer,
    /// Ask the running instance to open the dialer on a tab.
    ShowDialer {
        tab: Option<String>,
    },
    /// Ask the running instance to open its settings.
    ShowSettings,
    /// Ask the running instance to quit.
    Quit,
    /// Run a simulated scenario (development builds only).
    Simulate {
        scenario: String,
        shots: Option<String>,
    },
    Version,
    Help,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cli {
    pub command: Command,
    pub verbose: bool,
}

/// A command-line problem to show the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliError(pub String);

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

pub const USAGE: &str = "\
BlueCall - Bluetooth phone calls on your Fedora KDE desktop

USAGE:
    bluecall [OPTIONS]                 start BlueCall (it lives in the system tray)
    bluecall --diagnose [--json]
    bluecall --toggle-dialer | --show-dialer [TAB] | --settings | --quit

OPTIONS:
    -h, --help              Show this help
    -V, --version           Show the version
    -v, --verbose           Log at debug level (or set RUST_LOG)
        --background        Start quietly (used by the autostart entry)
        --diagnose          Print a diagnostic report and exit
        --json              With --diagnose: machine-readable output
        --toggle-dialer     Open the dialer, or hide it if it is open
        --show-dialer [TAB] Open the dialer on keypad, recents or contacts
        --settings          Open the dialer's settings
        --quit              Stop the running instance
";

/// Parses the arguments after the program name.
pub fn parse<I, S>(args: I) -> Result<Cli, CliError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut args = args.into_iter().map(Into::into).peekable();
    let mut command = Command::Run { background: false };
    let mut verbose = false;
    let mut json = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => command = Command::Help,
            "-V" | "--version" => command = Command::Version,
            "-v" | "--verbose" => verbose = true,
            "--json" => json = true,
            "--background" => command = Command::Run { background: true },
            "--diagnose" => command = Command::Diagnose { json: false },
            "--toggle-dialer" => command = Command::ToggleDialer,
            "--show-dialer" => {
                // The tab is optional; another option must not be mistaken for it.
                let tab = args.next_if(|next| !next.starts_with('-'));
                command = Command::ShowDialer { tab };
            }
            "--settings" => command = Command::ShowSettings,
            "--quit" => command = Command::Quit,
            "--simulate" => {
                let scenario = args
                    .next()
                    .ok_or_else(|| CliError("--simulate needs a scenario name".into()))?;
                let shots = args.next_if(|next| !next.starts_with('-'));
                command = Command::Simulate { scenario, shots };
            }
            other => {
                return Err(CliError(format!("unknown argument: {other}\n\n{USAGE}")));
            }
        }
    }
    if json {
        match command {
            Command::Diagnose { .. } => command = Command::Diagnose { json: true },
            _ => return Err(CliError("--json is only valid with --diagnose".into())),
        }
    }
    Ok(Cli { command, verbose })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_args(args: &[&str]) -> Result<Cli, CliError> {
        parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn no_arguments_runs_the_application() {
        let cli = parse_args(&[]).unwrap();
        assert_eq!(cli.command, Command::Run { background: false });
        assert!(!cli.verbose);
    }

    #[test]
    fn every_command_is_recognised() {
        assert_eq!(parse_args(&["--help"]).unwrap().command, Command::Help);
        assert_eq!(parse_args(&["-V"]).unwrap().command, Command::Version);
        assert_eq!(
            parse_args(&["--diagnose"]).unwrap().command,
            Command::Diagnose { json: false }
        );
        assert_eq!(
            parse_args(&["--diagnose", "--json"]).unwrap().command,
            Command::Diagnose { json: true }
        );
        assert_eq!(
            parse_args(&["--toggle-dialer"]).unwrap().command,
            Command::ToggleDialer
        );
        assert_eq!(
            parse_args(&["--show-dialer", "contacts"]).unwrap().command,
            Command::ShowDialer {
                tab: Some("contacts".into())
            }
        );
        assert_eq!(
            parse_args(&["--show-dialer"]).unwrap().command,
            Command::ShowDialer { tab: None }
        );
        assert_eq!(
            parse_args(&["--settings"]).unwrap().command,
            Command::ShowSettings
        );
        assert_eq!(parse_args(&["--quit"]).unwrap().command, Command::Quit);
        assert!(parse_args(&["-v"]).unwrap().verbose);
        assert_eq!(
            parse_args(&["--background"]).unwrap().command,
            Command::Run { background: true }
        );
        // An option after --show-dialer is not taken for a tab name.
        let cli = parse_args(&["--show-dialer", "-v"]).unwrap();
        assert_eq!(cli.command, Command::ShowDialer { tab: None });
        assert!(cli.verbose);
    }

    #[test]
    fn mistakes_are_reported() {
        assert!(parse_args(&["--frobnicate"]).is_err());
        assert!(parse_args(&["--json"]).is_err());
        assert!(parse_args(&["--simulate"]).is_err());
        let err = parse_args(&["--json"]).unwrap_err();
        assert!(err.to_string().contains("--diagnose"));
    }

    #[test]
    fn simulate_takes_a_scenario_and_optional_output_directory() {
        assert_eq!(
            parse_args(&["--simulate", "incoming", "/tmp/shots"])
                .unwrap()
                .command,
            Command::Simulate {
                scenario: "incoming".into(),
                shots: Some("/tmp/shots".into())
            }
        );
    }
}
