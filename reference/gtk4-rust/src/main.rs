//! BlueCall's command-line entry point.

use std::process::ExitCode;

use bluecall::cli::{self, Command};
use bluecall::control::{self, Request};

fn remote(request: Request) -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("bluecall: {err}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(control::send(request)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("bluecall: {err}");
            ExitCode::FAILURE
        }
    }
}

fn exit_code(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

fn main() -> ExitCode {
    let parsed = match cli::parse(std::env::args().skip(1)) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("bluecall: {err}");
            return ExitCode::from(2);
        }
    };
    bluecall::logging::init(
        parsed.verbose,
        matches!(parsed.command, Command::Diagnose { .. }),
    );

    match parsed.command {
        Command::Help => {
            print!("{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Command::Version => {
            println!("bluecall {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Command::Diagnose { json } => exit_code(bluecall::diagnostics::run(json)),
        Command::ToggleDialer => remote(Request::ToggleDialer),
        Command::ShowDialer { tab } => match tab.as_deref() {
            None => remote(Request::ShowDialer { tab: None }),
            Some(name) => match control::parse_tab(name) {
                Some(tab) => remote(Request::ShowDialer { tab: Some(tab) }),
                None => {
                    eprintln!(
                        "bluecall: unknown tab '{name}' (expected keypad, recents, contacts or settings)"
                    );
                    ExitCode::from(2)
                }
            },
        },
        Command::ShowSettings => remote(Request::ShowSettings),
        Command::Quit => remote(Request::Quit),
        Command::Run { background } => exit_code(bluecall::app::run(bluecall::app::Options {
            background,
            ..Default::default()
        })),
        #[cfg(feature = "sim")]
        Command::Simulate { scenario, shots } => {
            exit_code(bluecall::app::run(bluecall::app::Options {
                background: true,
                sim: Some(bluecall::app::SimOptions {
                    scenario,
                    shots: shots.map(std::path::PathBuf::from),
                }),
            }))
        }
        #[cfg(not(feature = "sim"))]
        Command::Simulate { .. } => {
            eprintln!(
                "bluecall: this build has no simulation mode (it exists only in development \
                 builds made with `--features sim`)"
            );
            ExitCode::from(2)
        }
    }
}
