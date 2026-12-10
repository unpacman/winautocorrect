//! Single portable executable entry point (`AutoCorrect.exe`).
//!
//! - `AutoCorrect <subcommand>`: runs the CLI against the shared `AppService` and exits with a
//!   semantic exit code (console output works normally).
//! - `AutoCorrect settings [--section X]`: opens the Settings & Correction Laboratory window.
//!   The tray launches this as a separate short-lived process, so closing it frees all UI memory.
//! - `AutoCorrect` (no subcommand): background mode — system-wide autocorrect with a keyboard
//!   hook, a pipeline worker and a tray icon, until Exit is chosen from the tray menu.

use clap::Parser;
use std::process::ExitCode;

use ac_cli::{run_command, CliArgs, Commands};
use ac_service::AppService;
use ac_storage::PortablePaths;

#[cfg(windows)]
mod background;

fn main() -> ExitCode {
    let args = CliArgs::parse();

    // Background mode must release/detach the console before anything else (Windows only).
    #[cfg(windows)]
    if args.command.is_none() {
        let forwarded: Vec<String> = std::env::args().skip(1).collect();
        if let background::DetachOutcome::Exit(code) = background::detach_from_console(&forwarded) {
            return ExitCode::from(code);
        }
    }

    let paths = match args.portable_root {
        Some(root) => PortablePaths::from_root(root),
        None => match PortablePaths::adjacent_to_current_exe() {
            Ok(p) => p,
            Err(e) => {
                eprintln!("Fatal: unable to determine portable root directory: {}", e);
                return ExitCode::from(5);
            }
        },
    };

    let service = match AppService::open(paths) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Fatal: failed to initialize portable workspace: {}", e);
            return ExitCode::from(5);
        }
    };

    match args.command {
        Some(Commands::Settings { section }) => {
            let section = match section.as_deref() {
                None => None,
                Some(name) => match ac_gui::model::SettingsSection::from_cli_name(name) {
                    Some(s) => Some(s),
                    None => {
                        eprintln!("Unknown settings section '{}'.", name);
                        service.shutdown();
                        return ExitCode::from(2);
                    }
                },
            };
            let code = match ac_gui::run_settings_window_at(
                std::sync::Arc::clone(&service),
                section,
            ) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("GUI error: {}", e);
                    #[cfg(windows)]
                        background::show_error_blocking(
                            "WinAutoCorrect - Settings could not open",
                            &format!(
                                "{e}\n\nAutocorrect itself keeps running. The Settings window needs \
                                 OpenGL 2.0 or newer, which is missing in Remote Desktop sessions, some \
                                 virtual machines and with outdated graphics drivers.\n\nYou can still \
                                 manage everything from a terminal with the command-line interface, for \
                                 example: AutoCorrect status, AutoCorrect toggle off, AutoCorrect --help."
                            ),
                        );
                    ExitCode::from(1)
                }
            };
            service.shutdown();
            code
        }
        Some(cmd) => {
            let code = run_command(&service, cmd, args.json);
            service.shutdown();
            ExitCode::from(code as u8)
        }
        None => {
            #[cfg(windows)]
            {
                ExitCode::from(background::run(service))
            }
            #[cfg(not(windows))]
            {
                eprintln!(
                    "Background autocorrect is Windows-only. Use the CLI (e.g. `AutoCorrect status`)."
                );
                service.shutdown();
                ExitCode::from(4)
            }
        }
    }
}
