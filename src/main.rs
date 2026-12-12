#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use cpui::{App, AppControl, Bitmap, Options, Ui, Window};
use cpui_desktop::{Acquired, SingleInstance, Tray, TrayEvent, TrayItem, TrayMenu};
use supergateway_tray::embedded_icon_png;

const APP_ID: &str = "io.supergateway.tray";

#[derive(Default)]
struct SmokeApp {
    tray: Option<Tray>,
    tried_tray: bool,
}

impl App for SmokeApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.column().w_fill().p(20).gap(8).children(|ui| {
            ui.heading("Supergateway Tray");
            ui.text("Initializing...").muted();
        });
    }

    fn update(&mut self, app: &mut AppControl<'_>) {
        if !self.tried_tray {
            self.tried_tray = true;
            if let Ok(icon) = Bitmap::from_png(embedded_icon_png())
                && let Ok(tray) = Tray::new(APP_ID, &icon)
            {
                tray.wake_with(app.waker());
                tray.set_tooltip("Supergateway Tray");
                tray.set_menu(
                    &TrayMenu::new()
                        .item(TrayItem::new("open", "Open Control Window"))
                        .item(TrayItem::new("quit", "Quit")),
                );
                self.tray = Some(tray);
            }
        }
        let Some(tray) = &self.tray else {
            if app.windows().is_empty() {
                app.quit();
            }
            return;
        };
        let events: Vec<_> = tray.events().collect();
        for event in events {
            match event {
                TrayEvent::Menu(id) if id == "quit" => {
                    app.quit();
                    return;
                }
                _ => {
                    app.open_window(
                        Window::MAIN,
                        Options::new("Supergateway Tray").size(500, 640),
                    );
                }
            }
        }
    }
}

fn main() -> Result<(), cpui::Error> {
    let Ok(Acquired::Held(_instance)) = SingleInstance::acquire(APP_ID) else {
        return Ok(());
    };
    cpui::run(
        Options::new("Supergateway Tray").size(500, 640),
        SmokeApp::default(),
    )
}
