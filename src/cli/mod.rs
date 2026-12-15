//! Command-line interface.
//!
//! `span` is CLI-first: the desktop control center is one command (`span ui`)
//! and one cargo feature (`gui`) among a headless core that works over SSH and
//! on machines with no display server at all.
//!
//! Exit codes are part of the contract:
//!
//! * `0` success,
//! * `1` runtime failure (stack did not start, doctor found errors, ...),
//! * `2` usage or configuration error.

pub mod config_cmd;
pub mod doctor;
pub mod info;
pub mod lifecycle;
pub mod setup;
pub mod status;
pub mod supervise;

use crate::config::{AppConfig, default_config_toml_path};
use crate::output::{self, Mode};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;

pub const EXIT_OK: u8 = 0;
pub const EXIT_FAILURE: u8 = 1;
pub const EXIT_USAGE: u8 = 2;

#[derive(Debug, Parser)]
#[command(
    name = "span",
    version,
    about = "Local-first native bridge connecting your devices, MCP servers, and AI workflows",
    after_help = "Examples:\n  span setup                     report runtime component detection\n  span start                     start stack + tunnel (prints the public URL)\n  span status                    is it running? which URL?\n  span tunnel login              Cloudflare sign-in for named tunnels\n\nNo command = desktop GUI (needs a display; headless hosts use the commands above).",
    propagate_version = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,

    /// Path to config.toml (defaults to the platform configuration directory)
    #[arg(long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Path to servers.json (MCP server definitions) for this invocation
    #[arg(long, global = true, value_name = "PATH")]
    pub servers: Option<PathBuf>,

    /// Emit a machine-readable JSON envelope instead of human-readable text
    #[arg(long, global = true)]
    pub json: bool,

    /// Open the desktop control center minimized to the notification area
    #[arg(long, hide = true)]
    pub minimized: bool,
}

#[derive(Debug, Subcommand)]
pub enum ConfigAction {
    /// Write a default config.toml if none exists (never overwrites)
    Init,
}

#[derive(Debug, Subcommand)]
pub enum TunnelAction {
    /// Open the Cloudflare browser login flow (named-tunnel origin cert)
    Login,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Print version and build provenance
    Version,
    /// Show host environment, configuration paths and detected tools
    Info,
    /// Show supervisor and service state
    Status,
    /// Run readiness checks and print remediation hints
    Doctor,
    /// Start the MCP stack in the background
    Start {
        /// Stay in the foreground and stream the supervisor to this terminal
        #[arg(long)]
        foreground: bool,
    },
    /// Stop the running MCP stack
    Stop {
        /// Kill the supervisor and its children if it does not stop gracefully
        #[arg(long)]
        force: bool,
    },
    /// Restart the MCP stack
    Restart {
        /// Kill the current supervisor if it does not stop gracefully
        #[arg(long)]
        force: bool,
    },
    /// Print or follow the supervisor log
    Logs {
        /// Number of lines to print from the end of the log
        #[arg(short = 'n', long, value_name = "N", default_value_t = 50)]
        lines: usize,
        /// Keep printing new lines as they are written (Ctrl+C to exit)
        #[arg(short, long)]
        follow: bool,
    },
    /// Cloudflare Tunnel helpers (browser login for named tunnels)
    Tunnel {
        #[command(subcommand)]
        action: TunnelAction,
    },
    /// Detect required components (Node/Bun, supergateway, cloudflared).
    /// Report-only: runtimes ship bundled in release archives, or use
    /// your own system installs.
    Setup,
    /// Inspect or initialize Span configuration
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Launch the desktop control center (the default when no command is given)
    Ui {
        /// Start minimized to the notification area
        #[arg(long)]
        minimized: bool,
    },
    /// Internal: run the supervisor in the foreground (used by `span start`)
    #[command(hide = true)]
    Supervise,
}

impl Cli {
    pub fn mode(&self) -> Mode {
        if self.json { Mode::Json } else { Mode::Human }
    }

    pub fn command_name(&self) -> &'static str {
        match &self.command {
            None => "ui",
            Some(Command::Version) => "version",
            Some(Command::Info) => "info",
            Some(Command::Status) => "status",
            Some(Command::Doctor) => "doctor",
            Some(Command::Start { .. }) => "start",
            Some(Command::Stop { .. }) => "stop",
            Some(Command::Restart { .. }) => "restart",
            Some(Command::Logs { .. }) => "logs",
            Some(Command::Config { .. }) => "config",
            Some(Command::Setup) => "setup",
            Some(Command::Tunnel { .. }) => "tunnel",
            Some(Command::Ui { .. }) => "ui",
            Some(Command::Supervise) => "supervise",
        }
    }

    /// Load configuration, treating an existing default file as authoritative.
    pub fn load_config(&self) -> Result<AppConfig, CliError> {
        let mut config = match &self.config {
            Some(path) => AppConfig::load_from(path)
                .map_err(|err| CliError::usage(format!("cannot load {}: {err}", path.display())))?,
            None => {
                let path = default_config_toml_path();
                if path.exists() {
                    AppConfig::load_from(&path).map_err(|err| {
                        CliError::usage(format!("cannot load {}: {err}", path.display()))
                    })?
                } else {
                    AppConfig::default()
                }
            }
        };
        if let Some(servers) = &self.servers {
            config.config_path = servers.clone();
        }
        Ok(config)
    }
}

#[derive(Debug)]
pub struct CliError {
    pub code: u8,
    pub message: String,
}

impl CliError {
    pub fn failure(message: impl Into<String>) -> Self {
        Self {
            code: EXIT_FAILURE,
            message: message.into(),
        }
    }

    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            code: EXIT_USAGE,
            message: message.into(),
        }
    }
}

/// CLI entry point, called from `main`.
pub fn run() -> ExitCode {
    crate::platform::runtime::ensure_managed_path();
    let cli = Cli::parse();
    match dispatch(&cli) {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            if cli.mode().is_json() {
                output::print_json_error(cli.command_name(), err.code, &err.message);
            } else {
                eprintln!("error: {}", err.message);
            }
            ExitCode::from(err.code)
        }
    }
}

fn dispatch(cli: &Cli) -> Result<u8, CliError> {
    match &cli.command {
        None => launch_ui(cli, cli.minimized),
        Some(Command::Version) => info::version(cli.mode()),
        Some(Command::Info) => info::info(cli),
        Some(Command::Status) => status::status(cli),
        Some(Command::Doctor) => doctor::doctor(cli),
        Some(Command::Start { foreground }) => lifecycle::start(cli, *foreground),
        Some(Command::Stop { force }) => lifecycle::stop(cli, *force),
        Some(Command::Restart { force }) => lifecycle::restart(cli, *force),
        Some(Command::Logs { lines, follow }) => lifecycle::logs(cli, *lines, *follow),
        Some(Command::Setup) => setup::setup(cli),
        Some(Command::Tunnel { action }) => match action {
            TunnelAction::Login => lifecycle::tunnel_login(cli),
        },
        Some(Command::Config { action }) => match action {
            ConfigAction::Init => config_cmd::config_init(cli),
        },
        Some(Command::Ui { minimized }) => launch_ui(cli, *minimized),
        Some(Command::Supervise) => supervise::run(cli),
    }
}

/// Launch the desktop control center.
///
/// On Windows `span` is a console binary (so CLI output works in cmd), which
/// means the GUI must live in the sibling `span-gui` GUI-subsystem binary;
/// launching it detached keeps the console clean. On Unix the GUI runs
/// in-process.
#[cfg(all(windows, feature = "gui"))]
fn launch_ui(cli: &Cli, minimized: bool) -> Result<u8, CliError> {
    use std::process::{Command, Stdio};

    let exe = std::env::current_exe()
        .map_err(|e| CliError::failure(format!("locate current executable: {e}")))?;
    let gui = exe.with_file_name("span-gui.exe");
    if !gui.exists() {
        return Err(CliError::failure(format!(
            "the desktop UI binary is missing: {} (reinstall Span, or run a CLI command instead)",
            gui.display()
        )));
    }
    let mut command = Command::new(&gui);
    if let Some(config) = &cli.config {
        command.arg("--config").arg(config);
    }
    if minimized {
        command.arg("--minimized");
    }
    command.stdin(Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|e| CliError::failure(format!("launch {}: {e}", gui.display())))?;
    // Poll briefly: a GUI that dies within ~600ms (missing display,
    // GPU/window creation failure, config load error) must surface
    // here instead of a silent prompt return. The windows-subsystem
    // child has no console, so point at its log file.
    let log_path = crate::gui::gui_log_path();
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        match child.try_wait() {
            Ok(Some(status)) => {
                return Err(CliError::failure(format!(
                    "span-gui exited immediately ({status}); if Span is already running in the tray it was forwarded there and should come to the foreground — otherwise see the GUI log: {}",
                    log_path.display()
                )));
            }
            Ok(None) => {}
            Err(e) => {
                return Err(CliError::failure(format!(
                    "waiting for span-gui: {e} (see GUI log: {})",
                    log_path.display()
                )));
            }
        }
    }
    Ok(EXIT_OK)
}

#[cfg(not(all(windows, feature = "gui")))]
fn launch_ui(cli: &Cli, minimized: bool) -> Result<u8, CliError> {
    crate::gui::run(cli.config.clone(), minimized).map_err(CliError::failure)?;
    Ok(EXIT_OK)
}
