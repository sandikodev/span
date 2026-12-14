use crate::config::{AppConfig, OAuthMode, TargetPreference, starter_servers_json};
use crate::embedded_icon_png;
use crate::platform::preflight::shell_quote;
use crate::platform::{
    CheckStatus, EnvironmentScan, OsCommandRunner, PreflightReport, ResolvedTarget,
    detect_environment, open_external_target, run_preflight,
};
use crate::supervisor::{LogLevel, ServiceId, ServiceState, StackController, StackSnapshot};
use cpui::{App, AppControl, Bitmap, FileDialog, IconName, Options, Tone, Ui, Waker, Window};
use cpui_desktop::{SingleInstance, Tray, TrayEvent, TrayItem, TrayMenu};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

pub const APP_ID: &str = "io.github.sandikodev.span";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppTab {
    Overview,
    Setup,
    Preflight,
    Logs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LogFilter {
    All,
    Supergateway,
    OAuth,
    Tunnel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UiOAuthChoice {
    BuiltIn,
    External,
    Disabled,
}

#[derive(Debug, Clone)]
struct ToastNotice {
    text: String,
    tone: Tone,
}

struct SharedBg {
    waker: Option<Waker>,
    latest_seq: u64,
    scan: Option<EnvironmentScan>,
    preflight: Option<PreflightReport>,
    preflight_busy: bool,
    async_error: Option<String>,
    async_toast: Option<ToastNotice>,
    starting_all: bool,
    busy_service: Option<ServiceId>,
    install_busy: bool,
    install_lines: Vec<String>,
    install_result: Option<Result<Vec<String>, String>>,
}

pub struct SpanApp {
    instance: Option<SingleInstance>,
    tray: Option<Tray>,
    tray_tried: bool,
    tray_unavailable_reason: Option<String>,
    opening_window: bool,
    icon_bitmap: Bitmap,

    active_tab: AppTab,
    config: AppConfig,
    config_path_input: String,
    sg_port_input: String,
    oauth_port_input: String,
    ext_oauth_cmd_input: String,
    ext_passcode_file_input: String,

    scan: EnvironmentScan,
    /// Index 0 = Auto (follows scan.recommended), 1.. = explicit available_targets[idx - 1]
    selected_target_idx: usize,
    oauth_choice: UiOAuthChoice,
    preflight: Option<PreflightReport>,
    preflight_busy: bool,
    preflight_stale: bool,
    starting_all: bool,
    busy_service: Option<ServiceId>,
    next_seq: u64,

    stack: Arc<StackController>,
    snapshot: StackSnapshot,
    passcode_buf: String,
    last_error: Option<String>,
    pending_toast: Option<ToastNotice>,
    pending_copy: Option<String>,

    log_filter: LogFilter,
    auto_scroll_logs: bool,
    last_log_count: usize,
    last_tray_signature: String,

    bg: Arc<Mutex<SharedBg>>,

    // First-run onboarding wizard (shown only when neither a config
    // nor a servers.json exists yet; reopenable from the Setup tab).
    show_onboarding: bool,
    onboarding_components: Vec<crate::platform::runtime::ComponentStatus>,
    install_busy: bool,
    install_lines: Vec<String>,
}

/// True when Span has never been configured on this machine: no
/// config.toml and no servers.json at the configured path yet.
fn needs_onboarding(config_toml_exists: bool, servers_exists: bool) -> bool {
    !config_toml_exists && !servers_exists
}

impl SpanApp {
    /// `config_override` lets the CLI hand in a configuration it already
    /// resolved (for example `span ui --config /path/config.toml`); without it
    /// the GUI loads the default configuration itself.
    pub fn new(
        instance: Option<SingleInstance>,
        config_override: Option<AppConfig>,
    ) -> Result<Self, String> {
        let config = match config_override {
            Some(config) => config,
            None => AppConfig::load_or_default(),
        };
        let icon_bitmap = Bitmap::from_png(embedded_icon_png())
            .map_err(|e| format!("decode embedded icon: {e}"))?;

        let bg = Arc::new(Mutex::new(SharedBg {
            waker: None,
            latest_seq: 0,
            scan: None,
            preflight: None,
            preflight_busy: true,
            async_error: None,
            async_toast: None,
            starting_all: false,
            busy_service: None,
            install_busy: false,
            install_lines: Vec::new(),
            install_result: None,
        }));

        let bg_wake = Arc::clone(&bg);
        let stack = Arc::new(StackController::new(Arc::new(move || {
            if let Some(w) = &bg_wake.lock().unwrap().waker {
                w.wake();
            }
        }))?);

        let initial_target = if cfg!(target_os = "windows") {
            ResolvedTarget::WindowsNative
        } else {
            ResolvedTarget::UnixNative
        };
        let scan = EnvironmentScan {
            available_targets: vec![initial_target.clone()],
            recommended: initial_target,
        };

        let oauth_choice = match &config.oauth_mode {
            OAuthMode::BuiltIn => UiOAuthChoice::BuiltIn,
            OAuthMode::External { .. } => UiOAuthChoice::External,
            OAuthMode::Disabled => UiOAuthChoice::Disabled,
        };
        let ext_oauth_cmd_input = match &config.oauth_mode {
            OAuthMode::External { command } => command.clone(),
            _ => String::new(),
        };
        let ext_passcode_file_input = config
            .external_oauth_passcode_file
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();

        let snapshot = stack.snapshot();
        let passcode_buf = stack.passcode(&config).unwrap_or_default();
        let show_onboarding = needs_onboarding(
            crate::config::default_config_toml_path().exists(),
            config.config_path.exists(),
        );
        let onboarding_components = if show_onboarding {
            crate::platform::runtime::detect_components()
        } else {
            Vec::new()
        };

        let mut app = Self {
            instance,
            tray: None,
            tray_tried: false,
            tray_unavailable_reason: None,
            opening_window: false,
            icon_bitmap,
            active_tab: AppTab::Overview,
            config_path_input: config.config_path.to_string_lossy().into_owned(),
            sg_port_input: config.supergateway_port.to_string(),
            oauth_port_input: config.oauth_port.to_string(),
            ext_oauth_cmd_input,
            ext_passcode_file_input,
            config,
            scan,
            selected_target_idx: 0,
            oauth_choice,
            preflight: None,
            preflight_busy: true,
            preflight_stale: true,
            starting_all: false,
            busy_service: None,
            next_seq: 0,
            stack,
            snapshot,
            passcode_buf,
            last_error: None,
            pending_toast: None,
            pending_copy: None,
            log_filter: LogFilter::All,
            auto_scroll_logs: true,
            last_log_count: 0,
            last_tray_signature: String::new(),
            bg,
            show_onboarding,
            onboarding_components,
            install_busy: false,
            install_lines: Vec::new(),
        };

        app.trigger_preflight(true);
        Ok(app)
    }

    fn current_target(&self) -> ResolvedTarget {
        if self.selected_target_idx == 0 {
            return self.scan.recommended.clone();
        }
        self.scan
            .available_targets
            .get(self.selected_target_idx - 1)
            .cloned()
            .unwrap_or_else(|| self.scan.recommended.clone())
    }

    fn has_multiple_targets(&self) -> bool {
        self.scan.available_targets.len() > 1
    }

    fn push_toast(&mut self, text: impl Into<String>, tone: Tone) {
        self.pending_toast = Some(ToastNotice {
            text: text.into(),
            tone,
        });
    }

    fn sync_inputs_to_config(&mut self, save_to_disk: bool) -> Result<(), String> {
        let sg_port = self
            .sg_port_input
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(|| "Supergateway port must be a number between 1 and 65535.".to_string())?;
        let oauth_port = self
            .oauth_port_input
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(|| "OAuth proxy port must be a number between 1 and 65535.".to_string())?;

        self.config.config_path = PathBuf::from(self.config_path_input.trim());
        self.config.supergateway_port = sg_port;
        self.config.oauth_port = oauth_port;
        self.config.oauth_mode = match self.oauth_choice {
            UiOAuthChoice::BuiltIn => OAuthMode::BuiltIn,
            UiOAuthChoice::External => OAuthMode::External {
                command: self.ext_oauth_cmd_input.trim().to_string(),
            },
            UiOAuthChoice::Disabled => OAuthMode::Disabled,
        };
        let ext_pass = self.ext_passcode_file_input.trim();
        self.config.external_oauth_passcode_file = if ext_pass.is_empty() {
            None
        } else {
            Some(PathBuf::from(ext_pass))
        };
        if !self.has_multiple_targets() || self.selected_target_idx == 0 {
            self.config.target = TargetPreference::Auto;
        } else {
            self.config.target = match self.current_target() {
                ResolvedTarget::Wsl { distro, .. } => TargetPreference::Wsl(Some(distro)),
                _ => TargetPreference::Native,
            };
        }
        self.passcode_buf = self.stack.passcode(&self.config).unwrap_or_default();
        if save_to_disk {
            self.config.save()?;
        }
        Ok(())
    }

    fn trigger_preflight(&mut self, rescan_targets: bool) {
        if let Err(err) = self.sync_inputs_to_config(!rescan_targets) {
            self.last_error = Some(err);
            return;
        }
        self.last_error = None;
        self.next_seq += 1;
        let seq = self.next_seq;
        let cfg = self.config.clone();
        let target = self.current_target();
        self.preflight_busy = true;
        self.preflight_stale = false;
        {
            let mut g = self.bg.lock().unwrap();
            g.latest_seq = seq;
            g.preflight_busy = true;
        }
        let bg = Arc::clone(&self.bg);
        thread::spawn(move || {
            let scan_opt = if rescan_targets {
                Some(detect_environment(&cfg.target))
            } else {
                None
            };
            let active_target = if matches!(cfg.target, TargetPreference::Auto)
                && let Some(s) = &scan_opt
            {
                s.recommended.clone()
            } else {
                target
            };
            let report = run_preflight(&cfg, &active_target, &OsCommandRunner);
            let waker = {
                let mut g = bg.lock().unwrap();
                if g.latest_seq == seq {
                    if let Some(s) = scan_opt {
                        g.scan = Some(s);
                    }
                    g.preflight = Some(report);
                    g.preflight_busy = false;
                }
                g.waker.clone()
            };
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    fn start_component_install(&mut self) {
        if self.install_busy {
            return;
        }
        self.install_busy = true;
        self.install_lines.clear();
        {
            let mut g = self.bg.lock().unwrap();
            g.install_busy = true;
            g.install_lines.clear();
            g.install_result = None;
        }
        let bg = Arc::clone(&self.bg);
        thread::spawn(move || {
            let progress_bg = Arc::clone(&bg);
            let result = crate::platform::runtime::install_missing(|line| {
                let waker = {
                    let mut g = progress_bg.lock().unwrap();
                    g.install_lines.push(line.to_string());
                    g.waker.clone()
                };
                if let Some(w) = waker {
                    w.wake();
                }
            });
            let waker = {
                let mut g = bg.lock().unwrap();
                g.install_busy = false;
                g.install_result = Some(result);
                g.waker.clone()
            };
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    fn create_starter_config(&mut self) {
        let target = self.current_target();
        let os_hint = match target {
            ResolvedTarget::WindowsNative => "windows",
            _ => "linux",
        };
        let target_path = if self.config_path_input.trim().is_empty() {
            crate::config::default_servers_json_path()
        } else {
            PathBuf::from(self.config_path_input.trim())
        };
        let content = starter_servers_json(os_hint);
        let raw_str = target_path.to_string_lossy();

        let write_res = if let ResolvedTarget::Wsl { distro, .. } = &target
            && raw_str.starts_with('/')
        {
            let q_path = shell_quote(&raw_str);
            let q_body = shell_quote(&content);
            let script = format!(
                "mkdir -p \"$(dirname {q_path})\" && set -C && printf '%s' {q_body} > {q_path}"
            );
            let mut cmd = std::process::Command::new("wsl.exe");
            cmd.args(["-d", distro, "--", "bash", "-lc", &script]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            cmd.output()
                .map_err(|e| format!("wsl.exe failed: {e}"))
                .and_then(|o| {
                    if o.status.success() {
                        Ok(())
                    } else {
                        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
                    }
                })
        } else {
            // Native: route through the create-new writer so a racing
            // creator or planted symlink is never clobbered/followed
            // (the `content` variable above serves the WSL branch).
            match crate::config::AppConfig::write_starter_servers_if_missing(&target_path) {
                Ok(true) => Ok(()),
                Ok(false) => Err(format!(
                    "{} already exists — left untouched",
                    target_path.display()
                )),
                Err(e) => Err(e),
            }
        };

        match write_res {
            Ok(()) => {
                self.config_path_input = target_path.to_string_lossy().into_owned();
                self.last_error = None;
                self.push_toast(
                    format!("Created starter config at {}", target_path.display()),
                    Tone::Success,
                );
                self.trigger_preflight(false);
            }
            Err(e) => {
                self.last_error = Some(e);
            }
        }
    }

    fn start_all(&mut self) {
        if let Err(err) = self.sync_inputs_to_config(true) {
            self.last_error = Some(err);
            return;
        }
        {
            let mut g = self.bg.lock().unwrap();
            if g.starting_all || g.busy_service.is_some() {
                return;
            }
            g.starting_all = true;
        }
        self.starting_all = true;
        self.last_error = None;

        let cfg = self.config.clone();
        let target = self.current_target();
        let cached_preflight = if !self.preflight_stale {
            self.preflight.clone()
        } else {
            None
        };
        let stack = Arc::clone(&self.stack);
        let bg = Arc::clone(&self.bg);

        thread::spawn(move || {
            let report =
                cached_preflight.unwrap_or_else(|| run_preflight(&cfg, &target, &OsCommandRunner));
            let res = stack.start_all(&cfg, &target, &report);
            let waker = {
                let mut g = bg.lock().unwrap();
                g.preflight = Some(report);
                g.preflight_busy = false;
                g.starting_all = false;
                if let Err(err) = res {
                    g.async_error = Some(err);
                } else {
                    g.async_toast = Some(ToastNotice {
                        text: "All services started".into(),
                        tone: Tone::Success,
                    });
                }
                g.waker.clone()
            };
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    fn restart_all(&mut self) {
        self.stack.stop_all();
        self.start_all();
    }

    fn start_or_restart_service(&mut self, id: ServiceId, restart: bool) {
        if let Err(err) = self.sync_inputs_to_config(true) {
            self.last_error = Some(err);
            return;
        }
        {
            let mut g = self.bg.lock().unwrap();
            if g.starting_all || g.busy_service.is_some() {
                return;
            }
            g.busy_service = Some(id);
        }
        self.busy_service = Some(id);
        self.last_error = None;

        let cfg = self.config.clone();
        let target = self.current_target();
        let cached_preflight = if !restart && !self.preflight_stale {
            self.preflight.clone()
        } else {
            None
        };
        let stack = Arc::clone(&self.stack);
        let bg = Arc::clone(&self.bg);

        thread::spawn(move || {
            if restart {
                stack.stop_service(id);
            }
            let report =
                cached_preflight.unwrap_or_else(|| run_preflight(&cfg, &target, &OsCommandRunner));
            let res = stack.start_service(id, &cfg, &target, &report);
            let waker = {
                let mut g = bg.lock().unwrap();
                g.preflight = Some(report);
                g.preflight_busy = false;
                g.busy_service = None;
                if let Err(err) = res {
                    g.async_error = Some(err);
                } else if restart {
                    g.async_toast = Some(ToastNotice {
                        text: format!("Restarted {}", id.label()),
                        tone: Tone::Success,
                    });
                }
                g.waker.clone()
            };
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    fn any_active(&self) -> bool {
        self.snapshot.supergateway.is_active()
            || self.snapshot.oauth_proxy.is_active()
            || self.snapshot.tunnel.is_active()
    }

    fn overall_status(&self) -> (&'static str, Tone) {
        let states = [
            &self.snapshot.supergateway,
            &self.snapshot.oauth_proxy,
            &self.snapshot.tunnel,
        ];
        if states.iter().any(|s| matches!(s, ServiceState::Failed(_))) {
            return ("Degraded", Tone::Danger);
        }
        if self.snapshot.tunnel == ServiceState::Running
            && self.snapshot.supergateway == ServiceState::Running
        {
            return ("Live", Tone::Success);
        }
        if self.any_active() || self.starting_all {
            return ("Starting", Tone::Warning);
        }
        ("Stopped", Tone::Neutral)
    }

    fn preflight_has_errors(&self) -> bool {
        self.preflight
            .as_ref()
            .is_some_and(PreflightReport::has_errors)
    }

    fn preflight_issue_counts(&self) -> (usize, usize, usize) {
        let Some(report) = &self.preflight else {
            return (0, 0, 0);
        };
        let mut ok = 0;
        let mut warn = 0;
        let mut err = 0;
        for item in &report.items {
            match item.status {
                CheckStatus::Ok => ok += 1,
                CheckStatus::Warning => warn += 1,
                CheckStatus::Error => err += 1,
            }
        }
        (ok, warn, err)
    }

    fn servers_json_missing_or_invalid(&self) -> bool {
        self.preflight.as_ref().is_some_and(|r| {
            r.items
                .iter()
                .any(|i| i.name == "servers.json" && i.status == CheckStatus::Error)
        })
    }

    fn open_servers_file_dialog(&mut self, ui: &mut Ui<'_>) {
        ui.show_file_dialog(
            "servers_json",
            FileDialog::open_file()
                .title("Select Supergateway servers.json")
                .filter("JSON / JSONC", &["json", "jsonc"]),
        );
    }

    fn open_config_path(&mut self, folder_only: bool) {
        let raw = self.config_path_input.trim();
        if raw.is_empty() {
            self.last_error = Some("No servers.json path configured.".into());
            return;
        }
        let path = PathBuf::from(raw);
        let to_open = if folder_only {
            path.parent()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| raw.to_string())
        } else {
            raw.to_string()
        };
        let target = self.current_target();
        if let Err(err) = open_external_target(&target, &to_open, false) {
            self.last_error = Some(err);
        }
    }

    fn build_tray_menu(&self) -> TrayMenu {
        let has_url = !self.snapshot.endpoints.is_empty();
        let has_pass = self.stack.passcode(&self.config).is_some();
        let toggle_label = if self.any_active() {
            "Stop All"
        } else {
            "Start All"
        };
        TrayMenu::new()
            .item(TrayItem::new("open", "Open Control Window"))
            .item(TrayItem::new("toggle_all", toggle_label))
            .separator()
            .item(TrayItem::new("copy_url", "Copy MCP URL").disabled(!has_url))
            .item(TrayItem::new("copy_pass", "Copy OAuth Passcode").disabled(!has_pass))
            .separator()
            .item(TrayItem::new("quit", "Quit"))
    }

    fn sync_tray(&mut self) {
        let Some(tray) = &self.tray else {
            return;
        };
        let (status_label, _) = self.overall_status();
        let sig = format!(
            "{}:{}:{}:{}",
            status_label,
            self.any_active(),
            self.oauth_choice != UiOAuthChoice::Disabled,
            self.snapshot
                .endpoints
                .first()
                .map(String::as_str)
                .unwrap_or("")
        );
        if sig != self.last_tray_signature {
            self.last_tray_signature = sig;
            let tip = match self.snapshot.endpoints.first() {
                Some(url) => format!("Span — {status_label}\n{url}"),
                None => format!("Span — {status_label}"),
            };
            tray.set_tooltip(&tip);
            tray.set_menu(&self.build_tray_menu());
        }
    }
}

impl App for SpanApp {
    fn update(&mut self, app: &mut AppControl<'_>) {
        let mut install_completed = false;
        {
            let mut g = self.bg.lock().unwrap();
            if g.waker.is_none() {
                g.waker = Some(app.waker());
            }
            if let Some(scan) = g.scan.take() {
                self.selected_target_idx = match &self.config.target {
                    TargetPreference::Auto => 0,
                    TargetPreference::Native => scan
                        .available_targets
                        .iter()
                        .position(|t| {
                            matches!(
                                t,
                                ResolvedTarget::WindowsNative | ResolvedTarget::UnixNative
                            )
                        })
                        .map(|i| i + 1)
                        .unwrap_or(0),
                    TargetPreference::Wsl(Some(name)) => scan
                        .available_targets
                        .iter()
                        .position(
                            |t| matches!(t, ResolvedTarget::Wsl { distro, .. } if distro == name),
                        )
                        .map(|i| i + 1)
                        .unwrap_or(0),
                    TargetPreference::Wsl(None) => scan
                        .available_targets
                        .iter()
                        .position(|t| matches!(t, ResolvedTarget::Wsl { .. }))
                        .map(|i| i + 1)
                        .unwrap_or(0),
                };
                self.scan = scan;
            }
            if let Some(rep) = g.preflight.take() {
                self.preflight = Some(rep);
                self.preflight_stale = false;
            }
            if let Some(err) = g.async_error.take() {
                self.last_error = Some(err);
            }
            if let Some(toast) = g.async_toast.take() {
                self.pending_toast = Some(toast);
            }
            self.starting_all = g.starting_all;
            self.busy_service = g.busy_service;
            if !g.install_lines.is_empty() {
                let lines = std::mem::take(&mut g.install_lines);
                self.install_lines.extend(lines);
            }
            if let Some(result) = g.install_result.take() {
                match result {
                    Ok(names) => {
                        self.pending_toast = Some(ToastNotice {
                            text: format!("Installed: {}", names.join(", ")),
                            tone: Tone::Success,
                        });
                        self.onboarding_components = crate::platform::runtime::detect_components();
                        install_completed = true;
                    }
                    Err(err) => self.last_error = Some(err),
                }
            }
            self.install_busy = g.install_busy;
            self.preflight_busy = g.preflight_busy || g.starting_all || g.busy_service.is_some();
        }
        if install_completed {
            self.trigger_preflight(true);
        }

        if !app.windows().is_empty() {
            self.opening_window = false;
        }

        if let Some(inst) = &self.instance {
            inst.wake_with(app.waker());
            let mut activated = false;
            for _ in inst.activations() {
                activated = true;
            }
            if activated {
                self.opening_window = true;
                app.open_window(Window::MAIN, main_window_options(self.icon_bitmap.clone()));
                app.focus_window(Window::MAIN);
            }
        }

        if !self.tray_tried {
            self.tray_tried = true;
            match Tray::new(APP_ID, &self.icon_bitmap) {
                Ok(tray) => {
                    tray.wake_with(app.waker());
                    self.tray = Some(tray);
                    self.tray_unavailable_reason = None;
                }
                Err(err) => {
                    let raw = err.to_string();
                    let cleaned = raw
                        .strip_prefix("unavailable:")
                        .unwrap_or(&raw)
                        .trim()
                        .to_string();
                    self.tray_unavailable_reason = Some(cleaned);
                    self.opening_window = true;
                    app.open_window(Window::MAIN, main_window_options(self.icon_bitmap.clone()));
                }
            }
        }

        self.snapshot = self.stack.snapshot();
        self.sync_tray();

        if self.tray.is_none() && !self.opening_window && app.windows().is_empty() {
            self.stack.stop_all();
            app.quit();
            return;
        }

        let events: Vec<TrayEvent> = self
            .tray
            .as_ref()
            .map(|t| t.events().collect())
            .unwrap_or_default();

        for event in events {
            match event {
                TrayEvent::Menu(id) if id == "quit" => {
                    self.stack.stop_all();
                    app.quit();
                    return;
                }
                TrayEvent::Menu(id) if id == "toggle_all" => {
                    if self.any_active() {
                        self.stack.stop_all();
                    } else {
                        self.start_all();
                    }
                    self.snapshot = self.stack.snapshot();
                    self.sync_tray();
                }
                TrayEvent::Menu(id) if id == "copy_url" => {
                    if let Some(url) = self.snapshot.endpoints.first().cloned() {
                        copy_fallback_if_hidden(
                            app,
                            &url,
                            &mut self.pending_copy,
                            &mut self.opening_window,
                            &self.icon_bitmap,
                        );
                    }
                }
                TrayEvent::Menu(id) if id == "copy_pass" => {
                    if let Some(pass) = self.stack.passcode(&self.config) {
                        copy_fallback_if_hidden(
                            app,
                            &pass,
                            &mut self.pending_copy,
                            &mut self.opening_window,
                            &self.icon_bitmap,
                        );
                    }
                }
                TrayEvent::Clicked | TrayEvent::Menu(_) => {
                    self.opening_window = true;
                    app.open_window(Window::MAIN, main_window_options(self.icon_bitmap.clone()));
                    app.focus_window(Window::MAIN);
                }
                _ => {}
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        if let Some(text) = self.pending_copy.take() {
            ui.copy_text(&text);
            self.push_toast("Copied to clipboard", Tone::Success);
        }
        if let Some([chosen]) = ui.file_dialog_result("servers_json") {
            self.config_path_input = chosen.to_string_lossy().into_owned();
            self.trigger_preflight(false);
        }
        if let Some(toast) = self.pending_toast.take() {
            ui.toast(toast.text).tone(toast.tone);
        }

        self.snapshot = self.stack.snapshot();

        if self.show_onboarding {
            self.render_onboarding(ui);
            return;
        }

        ui.column().fill().p(14).gap(10).children(|ui| {
            self.render_header(ui);

            if let Some(err) = self.last_error.clone()
                && ui.alert(&err).danger().closable().closed()
            {
                self.last_error = None;
            }

            let (_, warn_cnt, err_cnt) = self.preflight_issue_counts();
            let preflight_label = if err_cnt > 0 {
                format!("Preflight ({err_cnt}!)")
            } else if warn_cnt > 0 {
                format!("Preflight ({warn_cnt})")
            } else {
                "Preflight".to_string()
            };
            let log_count = self.snapshot.logs.len();
            let logs_label = if log_count > 0 {
                format!("Logs ({log_count})")
            } else {
                "Logs".to_string()
            };
            let tab_items = [
                (AppTab::Overview, "Overview".to_string()),
                (AppTab::Setup, "Setup".to_string()),
                (AppTab::Preflight, preflight_label),
                (AppTab::Logs, logs_label),
            ];
            ui.tabs(&mut self.active_tab, &tab_items).line();

            match self.active_tab {
                AppTab::Overview => self.render_overview_tab(ui),
                AppTab::Setup => self.render_setup_tab(ui),
                AppTab::Preflight => self.render_preflight_tab(ui),
                AppTab::Logs => self.render_logs_tab(ui),
            }
        });
    }
}

impl SpanApp {
    fn render_header(&mut self, ui: &mut Ui<'_>) {
        let (status_label, status_tone) = self.overall_status();
        let target_label = self.current_target().label();
        let tray_label = if self.tray.is_some() {
            "Tray active"
        } else {
            "Window mode"
        };

        ui.row().w_fill().gap(10).items_center().children(|ui| {
            ui.image(&self.icon_bitmap).size(34, 34);
            ui.column().w_fill().gap(2).children(|ui| {
                ui.row().gap(8).items_center().children(|ui| {
                    ui.heading("Span");
                    ui.badge(status_label).tone(status_tone);
                });
                let sub = ui
                    .text(format!("{target_label} · {tray_label}"))
                    .text_sm()
                    .muted()
                    .response();
                if let Some(reason) = &self.tray_unavailable_reason {
                    ui.tooltip(&sub, format!("System tray unavailable: {reason}"));
                }
            });

            if let Some(url) = self.snapshot.endpoints.first().cloned()
                && self.active_tab != AppTab::Overview
                && ui
                    .button("Copy URL")
                    .icon(IconName::Copy)
                    .icon_only()
                    .outline()
                    .small()
                    .tooltip("Copy primary MCP URL")
                    .clicked()
            {
                ui.copy_text(&url);
                self.push_toast(format!("Copied {url}"), Tone::Success);
            }

            if self.any_active() {
                if ui
                    .button("Restart")
                    .icon(IconName::Refresh)
                    .icon_only()
                    .outline()
                    .loading(self.starting_all)
                    .tooltip("Restart all services")
                    .clicked()
                {
                    self.restart_all();
                }
                if ui
                    .button("Stop All")
                    .icon(IconName::Stop)
                    .danger()
                    .clicked()
                {
                    self.stack.stop_all();
                }
            } else {
                let start_blocked = self.preflight_has_errors() || self.preflight_busy;
                let tip = if self.starting_all {
                    "Starting stack..."
                } else if self.preflight_busy {
                    "Checking dependencies..."
                } else if self.preflight_has_errors() {
                    "Fix preflight errors (e.g. missing servers.json) before starting"
                } else {
                    "Start Supergateway, OAuth proxy, and Cloudflare Tunnel"
                };
                if ui
                    .button("Start All")
                    .icon(IconName::Play)
                    .primary()
                    .loading(self.starting_all)
                    .disabled(start_blocked)
                    .tooltip(tip)
                    .clicked()
                {
                    self.start_all();
                }
            }
        });
    }

    fn render_overview_tab(&mut self, ui: &mut Ui<'_>) {
        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                self.render_readiness_strip(ui);
                self.render_services_card(ui);
                self.render_connection_card(ui);
            });
        });
    }

    fn render_readiness_strip(&mut self, ui: &mut Ui<'_>) {
        let (_, warn_cnt, err_cnt) = self.preflight_issue_counts();

        if self.preflight.is_none() || (self.preflight_busy && !self.starting_all) {
            ui.card().w_fill().p(10).children(|ui| {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.spinner();
                    ui.text("Checking runtime dependencies & servers.json...")
                        .text_sm()
                        .muted();
                });
            });
            return;
        }

        if err_cnt == 0 && warn_cnt == 0 {
            let route_cnt = self
                .preflight
                .as_ref()
                .map(|r| r.endpoints.len())
                .unwrap_or(0);
            ui.card().w_fill().p(10).children(|ui| {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.badge("Ready").success();
                    ui.text(format!(
                        "All checks passed · {route_cnt} endpoint{} configured",
                        if route_cnt == 1 { "" } else { "s" }
                    ))
                    .text_sm();
                    if self.preflight_stale {
                        ui.badge("Modified").warning();
                    }
                    ui.spacer();
                    if ui.button("Checks").small().outline().clicked() {
                        self.active_tab = AppTab::Preflight;
                    }
                    if ui
                        .button("Re-check")
                        .icon(IconName::Refresh)
                        .icon_only()
                        .small()
                        .outline()
                        .tooltip("Re-run preflight checks")
                        .clicked()
                    {
                        self.trigger_preflight(true);
                    }
                });
            });
            return;
        }

        let sg_missing = self.servers_json_missing_or_invalid();
        let issues: Vec<_> = self
            .preflight
            .as_ref()
            .map(|r| {
                r.items
                    .iter()
                    .filter(|i| i.status != CheckStatus::Ok)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();

        ui.card().w_fill().p(10).gap(6).children(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                if err_cnt > 0 {
                    ui.badge(format!("{err_cnt} Error")).danger();
                }
                if warn_cnt > 0 {
                    ui.badge(format!("{warn_cnt} Warn")).warning();
                }
                ui.text("Action needed before launch")
                    .text_sm()
                    .font_medium();
                ui.spacer();
                if ui.button("All Checks").small().outline().clicked() {
                    self.active_tab = AppTab::Preflight;
                }
                if ui
                    .button("Re-check")
                    .icon(IconName::Refresh)
                    .icon_only()
                    .small()
                    .outline()
                    .tooltip("Re-run preflight checks")
                    .clicked()
                {
                    self.trigger_preflight(true);
                }
            });

            for (idx, item) in issues.iter().take(3).enumerate() {
                ui.key(idx, |ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        let (tag, tone) = match item.status {
                            CheckStatus::Error => ("ERR", Tone::Danger),
                            CheckStatus::Warning => ("WARN", Tone::Warning),
                            CheckStatus::Ok => ("OK", Tone::Success),
                        };
                        ui.badge(tag).tone(tone);
                        ui.text(&item.name).text_sm().font_medium();
                        ui.text(&item.detail).text_sm().muted().truncate();
                    });
                });
            }

            if sg_missing {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    if ui
                        .button("Create Starter servers.json")
                        .icon(IconName::Plus)
                        .small()
                        .primary()
                        .clicked()
                    {
                        self.create_starter_config();
                    }
                    if ui
                        .button("Browse...")
                        .icon(IconName::FolderOpen)
                        .small()
                        .outline()
                        .clicked()
                    {
                        self.open_servers_file_dialog(ui);
                    }
                    ui.spacer();
                    if ui
                        .button("Setup")
                        .icon(IconName::Settings)
                        .small()
                        .outline()
                        .clicked()
                    {
                        self.active_tab = AppTab::Setup;
                    }
                });
            }
        });
    }

    fn render_services_card(&mut self, ui: &mut Ui<'_>) {
        let sg_port = self.config.supergateway_port;
        let oauth_port = self.config.oauth_port;
        let target = self.current_target();
        let preflight = (!self.preflight_stale)
            .then(|| self.preflight.clone())
            .flatten();

        let route_note = preflight
            .as_ref()
            .filter(|r| !r.endpoints.is_empty())
            .map(|r| {
                format!(
                    ":{sg_port} · {} route{}",
                    r.endpoints.len(),
                    if r.endpoints.len() == 1 { "" } else { "s" }
                )
            })
            .unwrap_or_else(|| format!(":{sg_port}"));

        let oauth_note = match self.oauth_choice {
            UiOAuthChoice::BuiltIn => format!(":{oauth_port} · Built-in"),
            UiOAuthChoice::External => format!(":{oauth_port} · External"),
            UiOAuthChoice::Disabled => "Disabled".to_string(),
        };

        let tunnel_note = if preflight
            .as_ref()
            .is_some_and(|r| r.use_windows_cloudflared_fallback)
        {
            "trycloudflare · Win fallback".to_string()
        } else {
            "trycloudflare".to_string()
        };

        ui.card().w_fill().p(12).gap(8).children(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.text("Services").font_semibold();
                ui.spacer();
                if ui
                    .button("Logs")
                    .icon(IconName::FileText)
                    .small()
                    .outline()
                    .clicked()
                {
                    self.active_tab = AppTab::Logs;
                }
            });

            self.service_row(
                ui,
                ServiceId::Supergateway,
                route_note,
                self.snapshot.supergateway.clone(),
                false,
                &target,
                preflight.as_ref(),
            );
            self.service_row(
                ui,
                ServiceId::OAuthProxy,
                oauth_note,
                self.snapshot.oauth_proxy.clone(),
                self.oauth_choice == UiOAuthChoice::Disabled,
                &target,
                preflight.as_ref(),
            );
            self.service_row(
                ui,
                ServiceId::Tunnel,
                tunnel_note,
                self.snapshot.tunnel.clone(),
                false,
                &target,
                preflight.as_ref(),
            );
        });
    }

    fn render_connection_card(&mut self, ui: &mut Ui<'_>) {
        let cfg_name = std::path::Path::new(self.config_path_input.trim())
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("servers.json")
            .to_string();
        let full_cfg_path = self.config_path_input.clone();

        ui.card().w_fill().p(12).gap(8).children(|ui| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.text("Connection").font_semibold();
                ui.spacer();
                let cfg_btn = ui
                    .button(&cfg_name)
                    .icon(IconName::Settings)
                    .small()
                    .outline()
                    .tooltip(format!("Config: {full_cfg_path} (click to edit in Setup)"));
                if cfg_btn.clicked() {
                    self.active_tab = AppTab::Setup;
                }
            });

            if self.snapshot.endpoints.is_empty() {
                if let Some(rep) = &self.preflight
                    && !rep.endpoints.is_empty()
                {
                    let sg_port = self.config.supergateway_port;
                    let preview: Vec<String> = rep
                        .endpoints
                        .iter()
                        .map(|e| {
                            if e.route_path == "(stdio)" {
                                format!("http://127.0.0.1:{sg_port} ({} · stdio)", e.name)
                            } else {
                                format!("http://127.0.0.1:{sg_port}{} ({})", e.route_path, e.name)
                            }
                        })
                        .collect();
                    ui.text(format!("Local preview: {}", preview.join(", ")))
                        .text_sm()
                        .muted();
                } else {
                    ui.text("Start the stack to generate a Quick Tunnel HTTPS URL.")
                        .text_sm()
                        .muted();
                }
            } else {
                let endpoints = self.snapshot.endpoints.clone();
                for (i, url) in endpoints.iter().enumerate() {
                    ui.key(i, |ui| {
                        let mut url_ro = url.clone();
                        let open_url = url.split_whitespace().next().unwrap_or(url).to_string();
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text_input(&mut url_ro)
                                .read_only()
                                .mono()
                                .small()
                                .w_fill();
                            if ui
                                .button("Copy")
                                .icon(IconName::Copy)
                                .small()
                                .primary()
                                .clicked()
                            {
                                ui.copy_text(url);
                                self.push_toast(format!("Copied {url}"), Tone::Success);
                            }
                            if ui
                                .button("Open")
                                .icon(IconName::ExternalLink)
                                .icon_only()
                                .small()
                                .outline()
                                .tooltip("Open URL in browser")
                                .clicked()
                            {
                                let target = self.current_target();
                                if let Err(err) = open_external_target(&target, &open_url, true) {
                                    self.last_error = Some(err);
                                }
                            }
                        });
                    });
                }
            }

            if self.oauth_choice != UiOAuthChoice::Disabled {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text("Passcode:").text_sm().muted();
                    ui.text_input(&mut self.passcode_buf)
                        .read_only()
                        .password()
                        .revealable()
                        .mono()
                        .small()
                        .w_fill();
                    if ui
                        .button("Copy")
                        .icon(IconName::Copy)
                        .small()
                        .outline()
                        .clicked()
                    {
                        ui.copy_text(&self.passcode_buf);
                        self.push_toast("Copied OAuth passcode", Tone::Success);
                    }
                    if ui
                        .button("Rotate")
                        .icon(IconName::Refresh)
                        .small()
                        .outline()
                        .tooltip("Generate a new passcode and revoke active tokens")
                        .clicked()
                    {
                        match self.stack.regenerate_passcode(&self.config) {
                            Ok(next) => {
                                self.passcode_buf = next;
                                self.push_toast(
                                    "Passcode rotated; active tokens revoked",
                                    Tone::Success,
                                );
                            }
                            Err(e) => self.last_error = Some(e),
                        }
                    }
                });
            }
        });
    }

    fn render_onboarding(&mut self, ui: &mut Ui<'_>) {
        let components = self.onboarding_components.clone();
        let all_found = !components.is_empty() && components.iter().all(|c| c.found);
        ui.column().fill().p(18).gap(12).children(|ui| {
            ui.text("Welcome to Span").font_semibold();
            ui.text(
                "Span connects ChatGPT, Gemini and Claude to MCP servers on this machine \
                 through a secure tunnel. This wizard takes you from zero to connected — \
                 nothing is installed system-wide, and downloads go to Span's own managed folder.",
            )
            .text_sm()
            .muted();

            ui.card().w_fill().p(12).gap(8).children(|ui| {
                ui.text("Components on this machine").font_semibold();
                for c in &components {
                    let state = if c.found { "found" } else { "missing" };
                    let detail = match (&c.version, &c.path) {
                        (Some(v), Some(p)) => format!("{state} · {v} · {p}"),
                        _ => format!("{state} · {}", c.source),
                    };
                    ui.text(format!("{} — {} [{}]", c.name, detail, c.source))
                        .text_sm()
                        .mono();
                }
                if matches!(self.current_target(), ResolvedTarget::Wsl { .. }) {
                    ui.text(
                        "Your target is a WSL distro: components must be installed \
                         inside the distro, not on Windows. Managed download is \
                         unavailable for WSL targets — see the Preflight tab.",
                    )
                    .text_sm()
                    .muted();
                } else if all_found {
                    ui.text(
                        "All components already present — nothing to download. \
                         Found runtimes are used as-is; Span won't update or remove them.",
                    )
                    .text_sm()
                    .muted();
                } else if ui
                    .button(if self.install_busy {
                        "Installing…"
                    } else {
                        "Install missing components"
                    })
                    .primary()
                    .clicked()
                {
                    self.start_component_install();
                }
                ui.text(
                    "Downloads need internet plus curl and tar (usually preinstalled). \
                     Managed installs land in Span's own folder; system installs are not changed.",
                )
                .text_sm()
                .muted();
                for line in self.install_lines.iter().rev().take(6).rev() {
                    ui.text(line).text_sm().mono();
                }
            });

            ui.card().w_fill().p(12).gap(8).children(|ui| {
                ui.text("Tunnel").font_semibold();
                ui.text(
                    "Quick tunnel (default): no account needed. Its URL changes on every \
                     start, so reconnect your AI client after each restart. Named tunnel: \
                     stable URL via a free Cloudflare account — run `span tunnel login` \
                     in a terminal when you want one.",
                )
                .text_sm()
                .muted();
                if self.config.tunnel_token_file.is_some() && self.config.tunnel_hostname.is_none()
                {
                    ui.text(
                        "Named tunnel token configured but no hostname — set \
                         tunnel_hostname in config.toml so Span can show your \
                         stable URL to clients.",
                    )
                    .text_sm()
                    .muted();
                }
            });

            ui.text(format!(
                "Starter config target: {} (written only if missing; demo folder only)",
                self.config_path_input
            ))
            .text_sm()
            .muted();
            ui.row().w_fill().gap(8).children(|ui| {
                if ui
                    .button("Create starter configuration")
                    .outline()
                    .clicked()
                {
                    let starter_target = std::path::PathBuf::from(self.config_path_input.trim());
                    if !self.config_path_input.trim().is_empty() && starter_target.exists() {
                        self.pending_toast = Some(ToastNotice {
                            text: "Starter config already exists — left untouched".into(),
                            tone: Tone::Warning,
                        });
                    } else if matches!(self.current_target(), ResolvedTarget::Wsl { .. }) {
                        self.create_starter_config();
                    } else {
                        match crate::config::AppConfig::write_starter_servers_if_missing(
                            &starter_target,
                        ) {
                            Ok(true) => {
                                self.pending_toast = Some(ToastNotice {
                                    text: "Starter config created (demo folder only)".into(),
                                    tone: Tone::Success,
                                });
                            }
                            Ok(false) => {
                                self.pending_toast = Some(ToastNotice {
                                    text: "Starter config already exists — left untouched".into(),
                                    tone: Tone::Warning,
                                });
                            }
                            Err(e) => self.last_error = Some(e),
                        }
                    }
                    let _ = crate::config::AppConfig::write_default_config_if_missing(
                        &crate::config::default_config_toml_path(),
                    );
                    self.onboarding_components = crate::platform::runtime::detect_components();
                }
                if ui.button("Start Span").primary().clicked() {
                    let (_, _, err_cnt) = self.preflight_issue_counts();
                    if err_cnt > 0 {
                        self.pending_toast = Some(ToastNotice {
                            text: "Fix the Preflight errors first — see the Preflight tab".into(),
                            tone: Tone::Warning,
                        });
                    } else {
                        self.show_onboarding = false;
                        self.start_all();
                    }
                }
                if ui.button("Skip for now").outline().clicked() {
                    self.show_onboarding = false;
                }
            });
        });
    }

    fn render_setup_tab(&mut self, ui: &mut Ui<'_>) {
        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    if ui
                        .button("Setup wizard")
                        .small()
                        .outline()
                        .icon(IconName::Plus)
                        .clicked()
                    {
                        self.onboarding_components = crate::platform::runtime::detect_components();
                        self.show_onboarding = true;
                    }
                    ui.text("First-run onboarding: components, starter config, start")
                        .text_sm()
                        .muted();
                });
                // 1. Execution Target Card (no redundant Auto selector when only 1 target exists)
                ui.card().w_fill().p(12).gap(8).children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text("Execution Target").font_semibold();
                        ui.spacer();
                        if ui
                            .button("Re-scan")
                            .icon(IconName::Refresh)
                            .small()
                            .outline()
                            .clicked()
                        {
                            self.trigger_preflight(true);
                        }
                    });

                    if self.has_multiple_targets() {
                        let mut options =
                            vec![(0usize, format!("Auto ({})", self.scan.recommended.label()))];
                        for (i, t) in self.scan.available_targets.iter().enumerate() {
                            options.push((i + 1, t.label()));
                        }
                        if ui
                            .select(&mut self.selected_target_idx, &options)
                            .small()
                            .w_fill()
                            .changed()
                        {
                            self.trigger_preflight(false);
                        }
                    } else {
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.badge(self.current_target().label()).primary();
                            ui.text("Single local runtime detected").text_sm().muted();
                        });
                    }
                    if matches!(self.current_target(), ResolvedTarget::Wsl { .. }) {
                        ui.text(
                            "WSL target: paths inside servers.json must exist inside the distro (e.g. /home/<user>/...), not Windows paths.",
                        )
                        .text_sm()
                        .muted();
                    }
                });

                // 2. Gateway Config Card (full-width path input + proper outlined buttons below)
                let cfg_err = self.servers_json_missing_or_invalid();
                ui.card().w_fill().p(12).gap(8).children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text("Gateway Config (servers.json)").font_semibold();
                        if self.preflight_stale {
                            ui.badge("Unapplied").warning();
                        } else if cfg_err {
                            ui.badge("Missing / Invalid").danger();
                        } else if self.preflight.is_some() {
                            ui.badge("Valid").success();
                        }
                    });

                    if ui
                        .text_input(&mut self.config_path_input)
                        .placeholder("Path to servers.json")
                        .small()
                        .mono()
                        .w_fill()
                        .changed()
                    {
                        self.preflight_stale = true;
                    }

                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        if ui
                            .button("Browse...")
                            .icon(IconName::FolderOpen)
                            .small()
                            .outline()
                            .clicked()
                        {
                            self.open_servers_file_dialog(ui);
                        }
                        let starter_btn = ui.button("Create Starter").icon(IconName::Plus).small();
                        let starter_btn = if cfg_err {
                            starter_btn.primary()
                        } else {
                            starter_btn.outline()
                        };
                        if starter_btn
                            .tooltip("Write a starter servers.json at the configured path")
                            .clicked()
                        {
                            self.create_starter_config();
                        }
                        if ui
                            .button("Open File")
                            .icon(IconName::ExternalLink)
                            .small()
                            .outline()
                            .disabled(cfg_err)
                            .clicked()
                        {
                            self.open_config_path(false);
                        }
                        if ui
                            .button("Folder")
                            .icon(IconName::Folder)
                            .small()
                            .outline()
                            .clicked()
                        {
                            self.open_config_path(true);
                        }
                        ui.spacer();
                        if self.preflight_stale && ui.button("Apply").small().primary().clicked() {
                            self.trigger_preflight(false);
                        }
                    });
                });

                // 3. Gateway & OAuth Settings Card
                ui.card().w_fill().p(12).gap(8).children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text("Gateway & OAuth").font_semibold();
                        ui.spacer();
                        if ui
                            .button("Apply & Re-check")
                            .icon(IconName::Check)
                            .small()
                            .outline()
                            .clicked()
                        {
                            self.trigger_preflight(false);
                        }
                    });

                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text("OAuth Mode:").text_sm().muted();
                        let oauth_opts = [
                            (UiOAuthChoice::BuiltIn, "OAuth 2.1 (Built-in)"),
                            (UiOAuthChoice::External, "OAuth (External cmd)"),
                            (UiOAuthChoice::Disabled, "No OAuth"),
                        ];
                        if ui
                            .select(&mut self.oauth_choice, &oauth_opts)
                            .small()
                            .w_fill()
                            .changed()
                        {
                            self.preflight_stale = true;
                            let _ = self.sync_inputs_to_config(true);
                            self.trigger_preflight(false);
                        }
                    });

                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text("Supergateway Port:").text_sm().muted();
                        if ui
                            .text_input(&mut self.sg_port_input)
                            .small()
                            .mono()
                            .w(80)
                            .changed()
                        {
                            self.preflight_stale = true;
                        }
                        ui.spacer();
                        ui.text("OAuth Port:").text_sm().muted();
                        if ui
                            .text_input(&mut self.oauth_port_input)
                            .small()
                            .mono()
                            .w(80)
                            .changed()
                        {
                            self.preflight_stale = true;
                        }
                    });

                    if self.oauth_choice == UiOAuthChoice::External {
                        if ui
                            .text_input(&mut self.ext_oauth_cmd_input)
                            .placeholder("External OAuth command (uses SUPERGATEWAY_* env vars)")
                            .small()
                            .mono()
                            .w_fill()
                            .changed()
                        {
                            let _ = self.sync_inputs_to_config(true);
                        }
                        if ui
                            .text_input(&mut self.ext_passcode_file_input)
                            .placeholder("Optional passcode file path (SUPERGATEWAY_PASSCODE_FILE)")
                            .small()
                            .mono()
                            .w_fill()
                            .changed()
                        {
                            let _ = self.sync_inputs_to_config(true);
                        }
                    } else if self.oauth_choice == UiOAuthChoice::Disabled
                        && ui
                            .switch(
                                &mut self.config.allow_unauthenticated_tunnel,
                                "Allow unauthenticated public tunnel (unsafe for shell tools)",
                            )
                            .changed()
                    {
                        let _ = self.config.save();
                    }
                });
            });
        });
    }

    fn render_preflight_tab(&mut self, ui: &mut Ui<'_>) {
        let (ok_cnt, warn_cnt, err_cnt) = self.preflight_issue_counts();

        ui.column().fill().gap(8).children(|ui| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.badge(format!("{ok_cnt} OK")).success();
                if warn_cnt > 0 {
                    ui.badge(format!("{warn_cnt} Warn")).warning();
                }
                if err_cnt > 0 {
                    ui.badge(format!("{err_cnt} Error")).danger();
                }
                if self.preflight_busy && !self.starting_all {
                    ui.spinner();
                }
                ui.spacer();
                if ui
                    .button("Re-check")
                    .icon(IconName::Refresh)
                    .small()
                    .outline()
                    .clicked()
                {
                    self.trigger_preflight(true);
                }
            });

            ui.scroll().fill().children(|ui| {
                ui.column().w_fill().gap(8).children(|ui| {
                    if let Some(report) = self.preflight.clone() {
                        for (idx, item) in report.items.iter().enumerate() {
                            ui.key(idx, |ui| {
                                ui.card().w_fill().p(10).gap(4).children(|ui| {
                                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                                        let (tag, tone) = match item.status {
                                            CheckStatus::Ok => ("OK", Tone::Success),
                                            CheckStatus::Warning => ("WARN", Tone::Warning),
                                            CheckStatus::Error => ("ERR", Tone::Danger),
                                        };
                                        ui.badge(tag).tone(tone);
                                        ui.text(&item.name).font_medium();
                                    });
                                    ui.text(&item.detail).text_sm().muted();
                                    if let Some(hint) = &item.remediation {
                                        ui.text(format!("Fix: {hint}")).text_sm();
                                    }
                                    if item.name == "servers.json"
                                        && item.status == CheckStatus::Error
                                    {
                                        ui.row().gap(6).items_center().children(|ui| {
                                            if ui
                                                .button("Create Starter")
                                                .icon(IconName::Plus)
                                                .small()
                                                .primary()
                                                .clicked()
                                            {
                                                self.create_starter_config();
                                            }
                                            if ui
                                                .button("Browse...")
                                                .icon(IconName::FolderOpen)
                                                .small()
                                                .outline()
                                                .clicked()
                                            {
                                                self.open_servers_file_dialog(ui);
                                            }
                                        });
                                    }
                                });
                            });
                        }
                    } else {
                        ui.text("Running dependency checks...").text_sm().muted();
                    }
                });
            });
        });
    }

    fn render_logs_tab(&mut self, ui: &mut Ui<'_>) {
        ui.column().fill().gap(8).children(|ui| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.segmented(&mut self.log_filter).small().children(|ui| {
                    ui.item(LogFilter::All, "All");
                    ui.item(LogFilter::Supergateway, "SG");
                    ui.item(LogFilter::OAuth, "OAuth");
                    ui.item(LogFilter::Tunnel, "Tunnel");
                });
                ui.spacer();
                ui.checkbox(&mut self.auto_scroll_logs, "Follow");
                if ui
                    .button("Copy")
                    .icon(IconName::Copy)
                    .small()
                    .outline()
                    .clicked()
                {
                    let all_text: String = self
                        .filtered_logs()
                        .into_iter()
                        .map(|l| format!("[{}] [{}] {}", l.timestamp, l.service.label(), l.line))
                        .collect::<Vec<_>>()
                        .join("\n");
                    ui.copy_text(&all_text);
                    self.push_toast("Copied visible logs", Tone::Success);
                }
                if ui
                    .button("Clear")
                    .icon(IconName::Trash)
                    .small()
                    .outline()
                    .clicked()
                {
                    self.stack.clear_logs();
                    self.last_log_count = 0;
                }
            });

            let danger_color = ui.theme().danger;
            let warning_color = ui.theme().warning;
            let entries = self.filtered_logs();
            let current_len = entries.len();
            let (_, scroll_res) = ui
                .scroll()
                .fill()
                .bordered()
                .rounded_md()
                .p(8)
                .children_with_response(|ui| {
                    ui.column().w_fill().gap(2).children(|ui| {
                        if entries.is_empty() {
                            ui.text("No logs yet.").text_sm().muted();
                        } else {
                            for (i, entry) in entries.into_iter().enumerate() {
                                ui.key(i, |ui| {
                                    let line = format!(
                                        "[{}] [{}] {}",
                                        entry.timestamp,
                                        entry.service.label(),
                                        entry.line
                                    );
                                    let t = ui.text(line).text_sm().mono();
                                    match entry.level {
                                        LogLevel::Error => {
                                            t.text_color(danger_color);
                                        }
                                        LogLevel::Warn => {
                                            t.text_color(warning_color);
                                        }
                                        LogLevel::Info => {}
                                    }
                                });
                            }
                        }
                    });
                });
            if self.auto_scroll_logs
                && current_len != self.last_log_count
                && let Some(m) = ui.scroll_metrics(&scroll_res)
            {
                ui.set_scroll_offset(&scroll_res, m.max_offset());
            }
            self.last_log_count = current_len;
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn service_row(
        &mut self,
        ui: &mut Ui<'_>,
        id: ServiceId,
        sub: String,
        state: ServiceState,
        disabled_by_config: bool,
        _target: &ResolvedTarget,
        _preflight: Option<&PreflightReport>,
    ) {
        let tone = if disabled_by_config {
            Tone::Neutral
        } else {
            match &state {
                ServiceState::Running => Tone::Success,
                ServiceState::Starting => Tone::Warning,
                ServiceState::Failed(_) => Tone::Danger,
                ServiceState::Stopped => Tone::Neutral,
            }
        };
        let badge_text = if disabled_by_config {
            "Disabled"
        } else {
            state.short_label()
        };
        let is_busy = self.busy_service == Some(id);

        ui.column().w_fill().gap(2).children(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.text(id.label()).font_medium();
                ui.text(sub).text_sm().mono().muted();
                ui.spacer();
                let badge = ui.badge(badge_text).tone(tone).response();
                if let ServiceState::Failed(err) = &state {
                    ui.tooltip(&badge, err);
                }
                if state.is_active() {
                    if ui
                        .button("Restart")
                        .icon(IconName::Refresh)
                        .icon_only()
                        .small()
                        .outline()
                        .loading(is_busy)
                        .disabled(self.starting_all || (self.busy_service.is_some() && !is_busy))
                        .tooltip(format!("Restart {}", id.label()))
                        .clicked()
                    {
                        self.start_or_restart_service(id, true);
                    }
                    if ui.button("Stop").small().outline().clicked() {
                        self.stack.stop_service(id);
                    }
                } else {
                    let tip = if disabled_by_config {
                        "Enable OAuth in Setup to start OAuth Proxy"
                    } else {
                        "Start service"
                    };
                    if ui
                        .button("Start")
                        .small()
                        .outline()
                        .loading(is_busy)
                        .disabled(
                            disabled_by_config
                                || self.starting_all
                                || (self.busy_service.is_some() && !is_busy),
                        )
                        .tooltip(tip)
                        .clicked()
                    {
                        self.start_or_restart_service(id, false);
                    }
                }
            });
            if let ServiceState::Failed(err) = &state {
                let danger = ui.theme().danger;
                ui.text(err).text_sm().text_color(danger).truncate();
            }
        });
    }

    fn filtered_logs(&self) -> Vec<crate::supervisor::LogEntry> {
        self.snapshot
            .logs
            .iter()
            .filter(|e| match self.log_filter {
                LogFilter::All => true,
                LogFilter::Supergateway => e.service == ServiceId::Supergateway,
                LogFilter::OAuth => e.service == ServiceId::OAuthProxy,
                LogFilter::Tunnel => e.service == ServiceId::Tunnel,
            })
            .cloned()
            .collect()
    }
}

pub fn main_window_options(icon: Bitmap) -> Options {
    Options::new("Span")
        .size(580, 620)
        .min_size(500, 500)
        .icon(icon)
}

fn copy_fallback_if_hidden(
    app: &mut AppControl<'_>,
    text: &str,
    pending: &mut Option<String>,
    opening_window: &mut bool,
    icon: &Bitmap,
) {
    if !app.windows().is_empty() {
        *pending = Some(text.to_string());
        return;
    }
    #[cfg(windows)]
    {
        use std::io::Write;
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        if let Ok(mut child) = Command::new("clip.exe")
            .creation_flags(0x0800_0000)
            .stdin(Stdio::piped())
            .spawn()
            && let Some(mut stdin) = child.stdin.take()
        {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = (pending, opening_window, icon);
    }
    #[cfg(not(windows))]
    {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let candidates: &[(&str, &[&str])] = &[
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
            ("pbcopy", &[]),
        ];
        for (prog, args) in candidates {
            if let Ok(mut child) = Command::new(prog).args(*args).stdin(Stdio::piped()).spawn()
                && let Some(mut stdin) = child.stdin.take()
                && stdin.write_all(text.as_bytes()).is_ok()
            {
                drop(stdin);
                if child.wait().is_ok_and(|s| s.success()) {
                    return;
                }
            }
        }
        *pending = Some(text.to_string());
        *opening_window = true;
        app.open_window(Window::MAIN, main_window_options(icon.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::needs_onboarding;

    #[test]
    fn onboarding_only_when_nothing_configured_yet() {
        assert!(needs_onboarding(false, false));
        assert!(!needs_onboarding(true, false));
        assert!(!needs_onboarding(false, true));
        assert!(!needs_onboarding(true, true));
    }
}
