pub mod config;

pub fn embedded_icon_png() -> &'static [u8] {
    include_bytes!("../assets/icon-256.png")
}
