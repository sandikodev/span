//! Graphical launcher: the desktop control center without an attached console.
//!
//! `span` is a console binary so that CLI output works in cmd/PowerShell; this
//! sibling binary is built as a Windows GUI-subsystem executable so launching
//! the control center from the Start Menu never flashes a console window.
//! `span ui` starts it detached; on Unix the same GUI runs in-process.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut config: Option<PathBuf> = None;
    let mut minimized = false;
    let mut args = std::env::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" => match args.next() {
                Some(path) => config = Some(PathBuf::from(path)),
                None => {
                    eprintln!("span-gui: --config needs a path");
                    return ExitCode::from(2);
                }
            },
            "--minimized" => minimized = true,
            "-h" | "--help" => {
                println!("usage: span-gui [--config PATH] [--minimized]");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("span-gui: unknown argument `{other}`");
                return ExitCode::from(2);
            }
        }
    }

    span::gui::install_gui_panic_hook();
    match span::gui::run(config, minimized) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            // GUI-subsystem binary: stderr is discarded on Windows,
            // so the log file is the only durable record.
            span::gui::log_gui_line(&format!("span-gui failed: {err}"));
            eprintln!("span-gui: {err}");
            ExitCode::FAILURE
        }
    }
}
