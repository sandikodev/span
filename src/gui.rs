//! Desktop control center entry point.
//!
//! Shared by `span ui` (runs in-process on Unix) and the `span-gui` binary
//! (a `windows`-subsystem executable on Windows, where console binaries must
//! not own the desktop window). The GUI is a presentation layer over the same
//! core the CLI uses; it never implements lifecycle logic of its own.

use std::path::PathBuf;

#[cfg(feature = "gui")]
pub fn run(config_path: Option<PathBuf>, minimized: bool) -> Result<(), String> {
    crate::platform::runtime::ensure_managed_path();
    use crate::app::{APP_ID, SpanApp, main_window_options};
    use crate::config::AppConfig;
    use cpui::Bitmap;
    use cpui_desktop::{Acquired, SingleInstance};

    let config = match config_path {
        Some(path) => AppConfig::load_from(&path)
            .map_err(|err| format!("cannot load {}: {err}", path.display()))?,
        None => AppConfig::load_or_default(),
    };

    let instance = match SingleInstance::acquire(APP_ID) {
        Ok(Acquired::Held(instance)) => Some(instance),
        // Another Span window is already open; focus it and exit quietly.
        Ok(Acquired::Forwarded) => return Ok(()),
        Err(_) => None,
    };

    let icon = Bitmap::from_png(crate::embedded_icon_png())
        .map_err(|err| format!("cannot load embedded icon: {err}"))?;
    let options = main_window_options(icon);
    let app = SpanApp::new(instance, Some(config))
        .map_err(|err| format!("cannot initialize the desktop UI: {err}"))?;

    let result = if minimized {
        cpui::run_in_background(options, app)
    } else {
        cpui::run(options, app)
    };
    result.map_err(|err| format!("desktop UI exited: {err}"))
}

#[cfg(not(feature = "gui"))]
pub fn run(_config_path: Option<PathBuf>, _minimized: bool) -> Result<(), String> {
    Err(
        "this binary was built without GUI support (cargo feature `gui` is disabled); \
         rebuild with `cargo build` or use a headless command such as `span doctor`"
            .to_string(),
    )
}
