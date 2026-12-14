pub mod cli;
pub mod config;
pub mod gui;
pub mod oauth;
pub mod output;
pub mod platform;
pub mod state;
pub mod supervisor;

#[cfg(feature = "gui")]
pub mod app;

pub fn embedded_icon_png() -> &'static [u8] {
    include_bytes!("../assets/icon-256.png")
}
