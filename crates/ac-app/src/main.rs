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

    // `remote` talks to the running instance over the optional AutoHotkey pipe. It needs no
    // dictionaries or settings, so it skips opening the workspace and returns at once.
    if let Some(Commands::Remote {
        command,
        timeout_ms,
    }) = &args.command
    {
        return ExitCode::from(ac_cli::run_remote(command, *timeout_ms, args.json) as u8);
    }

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
            let section_name = section.clone();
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
                    eprintln!("GUI error: {e}");
                    // OpenGL unavailable (Remote Desktop, some VMs, old drivers): retry once in a
                    // child process with the Direct3D renderer, which falls back to the WARP CPU
                    // rasteriser. A window cannot be re-created inside this process.
                    let retried_ok = std::env::var("AC_GUI_RENDERER").is_err() && {
                        let mut cmd = std::process::Command::new(
                            std::env::current_exe().unwrap_or_else(|_| "AutoCorrect".into()),
                        );
                        cmd.env("AC_GUI_RENDERER", "wgpu")
                            .arg("--portable-root")
                            .arg(&service.paths.root)
                            .arg("settings");
                        if let Some(s) = &section_name {
                            cmd.args(["--section", s]);
                        }
                        #[cfg(windows)]
                        {
                            use std::os::windows::process::CommandExt;
                            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
                        }
                        cmd.status().map(|st| st.success()).unwrap_or(false)
                    };
                    if retried_ok {
                        ExitCode::SUCCESS
                    } else {
                        #[cfg(windows)]
                        background::show_error_blocking(
                            "WinAutoCorrect - Settings could not open",
                            &format!(
                                "{e}\n\nNeither OpenGL nor the fallback renderer could start, so the \
                                 Settings window is unavailable. Autocorrect itself keeps running. You can \
                                 manage it from a terminal: AutoCorrect status, AutoCorrect toggle off, \
                                 AutoCorrect --help."
                            ),
                        );
                        ExitCode::from(1)
                    }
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
