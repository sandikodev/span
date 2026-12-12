#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use cpui::Bitmap;
use cpui_desktop::{Acquired, SingleInstance};
use std::path::PathBuf;
use supergateway_tray::app::{APP_ID, SupergatewayApp, main_window_options};
use supergateway_tray::embedded_icon_png;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut minimized = false;
    let mut config_path: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--minimized" => minimized = true,
            "--config" => {
                if let Some(p) = args.next() {
                    config_path = Some(PathBuf::from(p));
                }
            }
            _ => {}
        }
    }

    let instance = match SingleInstance::acquire(APP_ID) {
        Ok(Acquired::Held(inst)) => Some(inst),
        Ok(Acquired::Forwarded) => return Ok(()),
        Err(_) => None,
    };

    let icon = Bitmap::from_png(embedded_icon_png())?;
    let options = main_window_options(icon);
    let app = SupergatewayApp::new(instance, config_path)?;

    if minimized {
        cpui::run_in_background(options, app)?;
    } else {
        cpui::run(options, app)?;
    }
    Ok(())
}
