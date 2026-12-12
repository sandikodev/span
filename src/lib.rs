pub mod app;
pub mod config;
pub mod oauth;
pub mod platform;
pub mod supervisor;

pub fn embedded_icon_png() -> &'static [u8] {
    include_bytes!("../assets/icon-256.png")
}
