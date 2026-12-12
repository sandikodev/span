use crate::config::{AppConfig, OAuthMode, TargetPreference, starter_servers_json};
use crate::embedded_icon_png;
use crate::platform::preflight::shell_quote;
use crate::platform::{
    CheckStatus, EnvironmentScan, OsCommandRunner, PreflightReport, ResolvedTarget,
    detect_environment, run_preflight,
};
use crate::supervisor::{ServiceId, ServiceState, StackController, StackSnapshot};
use cpui::{App, AppControl, Bitmap, FileDialog, IconName, Options, Ui, Waker, Window};
use cpui_desktop::{SingleInstance, Tray, TrayEvent, TrayItem, TrayMenu};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

pub const APP_ID: &str = "io.supergateway.tray";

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

struct SharedBg {
    waker: Option<Waker>,
    latest_seq: u64,
    scan: Option<EnvironmentScan>,
    preflight: Option<PreflightReport>,
    preflight_busy: bool,
    async_error: Option<String>,
    starting_all: bool,
}

pub struct SupergatewayApp {
    instance: Option<SingleInstance>,
    tray: Option<Tray>,
    tray_tried: bool,
    opening_window: bool,
    icon_bitmap: Bitmap,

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
    next_seq: u64,

    stack: Arc<StackController>,
    snapshot: StackSnapshot,
    passcode_buf: String,
    last_error: Option<String>,
    toast_msg: Option<String>,
    pending_copy: Option<String>,

    logs_open: bool,
    log_filter: LogFilter,
    last_tray_signature: String,

    bg: Arc<Mutex<SharedBg>>,
}

impl SupergatewayApp {
    pub fn new(
        instance: Option<SingleInstance>,
        custom_config_path: Option<PathBuf>,
    ) -> Result<Self, String> {
        let mut config = AppConfig::load_or_default();
        if let Some(p) = custom_config_path {
            config.config_path = p;
        }
        let icon_bitmap = Bitmap::from_png(embedded_icon_png())
            .map_err(|e| format!("decode embedded icon: {e}"))?;

        let bg = Arc::new(Mutex::new(SharedBg {
            waker: None,
            latest_seq: 0,
            scan: None,
            preflight: None,
            preflight_busy: true,
            async_error: None,
            starting_all: false,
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

        let mut app = Self {
            instance,
            tray: None,
            tray_tried: false,
            opening_window: false,
            icon_bitmap,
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
            next_seq: 0,
            stack,
            snapshot,
            passcode_buf,
            last_error: None,
            toast_msg: None,
            pending_copy: None,
            logs_open: false,
            log_filter: LogFilter::All,
            last_tray_signature: String::new(),
            bg,
        };

        // Initial non-blocking environment scan + preflight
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
        if self.selected_target_idx == 0 {
            self.config.target = TargetPreference::Auto;
        } else {
            self.config.target = match self.current_target() {
                ResolvedTarget::Wsl { distro, .. } => TargetPreference::Wsl(Some(distro)),
                _ => TargetPreference::Native,
            };
        }
        self.passcode_buf = self.stack.passcode(&self.config).unwrap_or_default();
        if save_to_disk {
            let _ = self.config.save();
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
            let script = format!("mkdir -p \"$(dirname {q_path})\" && printf '%s' {q_body} > {q_path}");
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
            if let Some(parent) = target_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(&target_path, content)
                .map_err(|e| format!("Failed to write {}: {e}", target_path.display()))
        };

        match write_res {
            Ok(()) => {
                self.config_path_input = target_path.to_string_lossy().into_owned();
                self.last_error = None;
                self.toast_msg = Some(format!("Created starter config at {}", target_path.display()));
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
        if self.bg.lock().unwrap().starting_all {
            return;
        }
        let cfg = self.config.clone();
        let target = self.current_target();
        let cached_preflight = if !self.preflight_stale {
            self.preflight.clone()
        } else {
            None
        };
        let stack = Arc::clone(&self.stack);
        let bg = Arc::clone(&self.bg);
        self.bg.lock().unwrap().starting_all = true;
        self.last_error = None;

        thread::spawn(move || {
            let report = cached_preflight
                .unwrap_or_else(|| run_preflight(&cfg, &target, &OsCommandRunner));
            let res = stack.start_all(&cfg, &target, &report);
            let waker = {
                let mut g = bg.lock().unwrap();
                g.preflight = Some(report);
                g.preflight_busy = false;
                g.starting_all = false;
                g.async_error = res.err();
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

    fn overall_status(&self) -> (&'static str, cpui::Tone) {
        let states = [
            &self.snapshot.supergateway,
            &self.snapshot.oauth_proxy,
            &self.snapshot.tunnel,
        ];
        if states.iter().any(|s| matches!(s, ServiceState::Failed(_))) {
            return ("Degraded", cpui::Tone::Danger);
        }
        if self.snapshot.tunnel == ServiceState::Running
            && self.snapshot.supergateway == ServiceState::Running
        {
            return ("Live", cpui::Tone::Success);
        }
        if self.any_active() {
            return ("Starting", cpui::Tone::Warning);
        }
        ("Stopped", cpui::Tone::Neutral)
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
                Some(url) => format!("Supergateway Tray — {status_label}\n{url}"),
                None => format!("Supergateway Tray — {status_label}"),
            };
            tray.set_tooltip(&tip);
            tray.set_menu(&self.build_tray_menu());
        }
    }
}

impl App for SupergatewayApp {
    fn update(&mut self, app: &mut AppControl<'_>) {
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
                            matches!(t, ResolvedTarget::WindowsNative | ResolvedTarget::UnixNative)
                        })
                        .map(|i| i + 1)
                        .unwrap_or(0),
                    TargetPreference::Wsl(Some(name)) => scan
                        .available_targets
                        .iter()
                        .position(|t| matches!(t, ResolvedTarget::Wsl { distro, .. } if distro == name))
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
            self.preflight_busy = g.preflight_busy || g.starting_all;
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
                }
                Err(err) => {
                    self.toast_msg = Some(format!("System tray unavailable ({err})"));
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
            self.toast_msg = Some("Copied to clipboard".into());
        }
        if let Some([chosen]) = ui.file_dialog_result("servers_json") {
            self.config_path_input = chosen.to_string_lossy().into_owned();
            self.trigger_preflight(false);
        }

        self.snapshot = self.stack.snapshot();
        let (status_label, status_tone) = self.overall_status();

        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().p(16).gap(12).children(|ui| {
                // Header
                ui.row().w_fill().gap(10).items_center().children(|ui| {
                    ui.image(&self.icon_bitmap).size(36, 36);
                    ui.column().w_fill().gap(2).children(|ui| {
                        ui.row().gap(8).items_center().children(|ui| {
                            ui.heading("Supergateway Tray");
                            ui.badge(status_label).tone(status_tone);
                        });
                        ui.text("Portable MCP gateway & tunnel supervisor").text_sm().muted();
                    });
                    if self.any_active() {
                        if ui.button("Stop All").icon(IconName::Stop).danger().clicked() {
                            self.stack.stop_all();
                        }
                    } else if ui.button("Start All").icon(IconName::Play).primary().clicked() {
                        self.start_all();
                    }
                });

                if let Some(err) = self.last_error.clone()
                    && ui.alert(&err).danger().closable().closed()
                {
                    self.last_error = None;
                } else if let Some(msg) = self.toast_msg.clone()
                    && ui.alert(&msg).closable().closed()
                {
                    self.toast_msg = None;
                }

                // Target & Config Card
                ui.card().w_fill().p(12).gap(10).children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text("Environment").font_semibold();
                        if self.preflight_stale && !self.preflight_busy {
                            ui.badge("Stale").tone(cpui::Tone::Warning);
                        }
                        ui.spacer();
                        if ui.button("Re-check").icon(IconName::Refresh).small().outline().clicked() {
                            self.trigger_preflight(true);
                        }
                    });

                    let mut options = vec![(0usize, format!("Auto ({})", self.scan.recommended.label()))];
                    for (i, t) in self.scan.available_targets.iter().enumerate() {
                        options.push((i + 1, t.label()));
                    }
                    if ui.select(&mut self.selected_target_idx, &options).w_fill().changed() {
                        self.trigger_preflight(false);
                    }

                    ui.row().w_fill().gap(6).items_center().children(|ui| {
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
                        if ui.button("Browse").small().outline().clicked() {
                            ui.show_file_dialog(
                                "servers_json",
                                FileDialog::open_file()
                                    .title("Select Supergateway servers.json")
                                    .filter("JSON / JSONC", &["json", "jsonc"]),
                            );
                        }
                        if ui.button("Create Starter").small().ghost().clicked() {
                            self.create_starter_config();
                        }
                    });

                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        let oauth_opts = [
                            (UiOAuthChoice::BuiltIn, "OAuth 2.1 (Built-in)"),
                            (UiOAuthChoice::External, "OAuth (External cmd)"),
                            (UiOAuthChoice::Disabled, "No OAuth"),
                        ];
                        if ui.select(&mut self.oauth_choice, &oauth_opts).small().changed() {
                            self.preflight_stale = true;
                            let _ = self.sync_inputs_to_config(true);
                        }
                        ui.text("SG:").text_sm().muted();
                        if ui.text_input(&mut self.sg_port_input).small().mono().w(62).changed() {
                            self.preflight_stale = true;
                        }
                        ui.text("OAuth:").text_sm().muted();
                        if ui.text_input(&mut self.oauth_port_input).small().mono().w(62).changed() {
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

                // Real Preflight Readiness Card
                ui.card().w_fill().p(12).gap(6).children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text("Preflight Readiness").font_semibold();
                        ui.spacer();
                        if self.preflight_busy {
                            ui.spinner();
                        }
                    });
                    if let Some(report) = &self.preflight {
                        for (idx, item) in report.items.iter().enumerate() {
                            ui.key(idx, |ui| {
                                ui.row().w_fill().gap(8).items_center().children(|ui| {
                                    let (tag, tone) = match item.status {
                                        CheckStatus::Ok => ("OK", cpui::Tone::Success),
                                        CheckStatus::Warning => ("WARN", cpui::Tone::Warning),
                                        CheckStatus::Error => ("ERR", cpui::Tone::Danger),
                                    };
                                    ui.badge(tag).tone(tone);
                                    ui.text(&item.name).text_sm().font_medium();
                                    ui.text(&item.detail).text_sm().muted().truncate();
                                });
                                if let Some(hint) = &item.remediation {
                                    ui.text(format!("  -> {hint}")).text_sm().muted();
                                }
                            });
                        }
                    } else {
                        ui.text("Running dependency checks...").text_sm().muted();
                    }
                });

                // 3-Service Stack Card
                ui.card().w_fill().p(12).gap(8).children(|ui| {
                    ui.text("Services").font_semibold();
                    let target = self.current_target();
                    let preflight = if !self.preflight_stale {
                        self.preflight.clone()
                    } else {
                        None
                    };
                    let sg_port = self.config.supergateway_port;
                    let oauth_port = self.config.oauth_port;

                    self.service_row(
                        ui,
                        ServiceId::Supergateway,
                        format!(":{sg_port}"),
                        self.snapshot.supergateway.clone(),
                        &target,
                        preflight.as_ref(),
                    );
                    self.service_row(
                        ui,
                        ServiceId::OAuthProxy,
                        format!(":{oauth_port}"),
                        self.snapshot.oauth_proxy.clone(),
                        &target,
                        preflight.as_ref(),
                    );
                    self.service_row(
                        ui,
                        ServiceId::Tunnel,
                        "trycloudflare".into(),
                        self.snapshot.tunnel.clone(),
                        &target,
                        preflight.as_ref(),
                    );
                });

                // Connection Card
                ui.card().w_fill().p(12).gap(8).children(|ui| {
                    ui.text("Connection").font_semibold();
                    if self.snapshot.endpoints.is_empty() {
                        ui.text("Start the stack to generate a Quick Tunnel HTTPS URL.")
                            .text_sm()
                            .muted();
                    } else {
                        for (i, url) in self.snapshot.endpoints.iter().enumerate() {
                            ui.key(i, |ui| {
                                let mut url_ro = url.clone();
                                ui.row().w_fill().gap(6).items_center().children(|ui| {
                                    ui.text_input(&mut url_ro).read_only().mono().small().w_fill();
                                    if ui.button("Copy").icon(IconName::Copy).small().primary().clicked() {
                                        ui.copy_text(url);
                                        self.toast_msg = Some(format!("Copied {url}"));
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
                            if ui.button("Copy").icon(IconName::Copy).small().outline().clicked() {
                                ui.copy_text(&self.passcode_buf);
                                self.toast_msg = Some("Copied OAuth passcode".into());
                            }
                            if ui
                                .button("Regenerate")
                                .icon(IconName::Refresh)
                                .small()
                                .ghost()
                                .clicked()
                            {
                                match self.stack.regenerate_passcode(&self.config) {
                                    Ok(next) => {
                                        self.passcode_buf = next;
                                        self.toast_msg =
                                            Some("Passcode rotated; active tokens revoked.".into());
                                    }
                                    Err(e) => self.last_error = Some(e),
                                }
                            }
                        });
                    }
                });

                // Collapsible Logs Drawer
                let mut logs_open = self.logs_open;
                ui.collapsible("Logs").open(&mut logs_open).children(|ui| {
                    ui.column().w_fill().gap(8).children(|ui| {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.segmented(&mut self.log_filter).small().children(|ui| {
                                ui.item(LogFilter::All, "All");
                                ui.item(LogFilter::Supergateway, "SG");
                                ui.item(LogFilter::OAuth, "OAuth");
                                ui.item(LogFilter::Tunnel, "Tunnel");
                            });
                            ui.spacer();
                            if ui.button("Copy").small().ghost().clicked() {
                                let all_text: String = self
                                    .filtered_logs()
                                    .into_iter()
                                    .map(|l| format!("[{}] [{}] {}", l.timestamp, l.service.label(), l.line))
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                ui.copy_text(&all_text);
                                self.toast_msg = Some("Copied visible logs".into());
                            }
                            if ui.button("Clear").small().ghost().clicked() {
                                self.stack.clear_logs();
                            }
                        });
                        let danger_color = ui.theme().danger;
                        ui.scroll().h(170).w_fill().bordered().rounded_md().p(8).children(|ui| {
                            ui.column().w_fill().gap(2).children(|ui| {
                                let entries = self.filtered_logs();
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
                                            if entry.is_err {
                                                t.text_color(danger_color);
                                            }
                                        });
                                    }
                                }
                            });
                        });
                    });
                });
                self.logs_open = logs_open;
            });
        });
    }
}

impl SupergatewayApp {
    fn service_row(
        &mut self,
        ui: &mut Ui<'_>,
        id: ServiceId,
        sub: String,
        state: ServiceState,
        target: &ResolvedTarget,
        preflight: Option<&PreflightReport>,
    ) {
        let tone = match &state {
            ServiceState::Running => cpui::Tone::Success,
            ServiceState::Starting => cpui::Tone::Warning,
            ServiceState::Failed(_) => cpui::Tone::Danger,
            ServiceState::Stopped => cpui::Tone::Neutral,
        };
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(id.label()).font_medium();
            ui.text(sub).text_sm().mono().muted();
            ui.spacer();
            ui.badge(state.label()).tone(tone);
            if state.is_active() {
                if ui.button("Stop").small().outline().clicked() {
                    self.stack.stop_service(id);
                }
            } else if ui.button("Start").small().outline().clicked() {
                if let Err(err) = self.sync_inputs_to_config(true) {
                    self.last_error = Some(err);
                    return;
                }
                let rep = preflight
                    .cloned()
                    .unwrap_or_else(|| run_preflight(&self.config, target, &OsCommandRunner));
                if let Err(e) = self.stack.start_service(id, &self.config, target, &rep) {
                    self.last_error = Some(e);
                } else {
                    self.last_error = None;
                }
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
    Options::new("Supergateway Tray")
        .size(540, 680)
        .min_size(440, 520)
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
            if let Ok(mut child) = Command::new(prog)
                .args(*args)
                .stdin(Stdio::piped())
                .spawn()
                && let Some(mut stdin) = child.stdin.take()
                && stdin.write_all(text.as_bytes()).is_ok()
            {
                drop(stdin);
                if child.wait().is_ok_and(|s| s.success()) {
                    return;
                }
            }
        }
        // Fallback: briefly open main window so cpui::Ui::copy_text handles clipboard
        *pending = Some(text.to_string());
        *opening_window = true;
        app.open_window(Window::MAIN, main_window_options(icon.clone()));
    }
}
