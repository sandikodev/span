//! Output rendering for the CLI.
//!
//! Every command renders the same data twice: once for humans and once as a
//! stable JSON envelope. JSON is the machine contract (`--json`), so its shape
//! is versioned independently from the text output.

use serde::Serialize;
use serde_json::json;

/// Current JSON envelope schema. Bump only on breaking shape changes.
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Human,
    Json,
}

impl Mode {
    pub fn is_json(self) -> bool {
        matches!(self, Mode::Json)
    }
}

/// Print a successful JSON envelope to stdout.
pub fn print_json<T: Serialize>(command: &str, data: &T) {
    let envelope = json!({
        "schema_version": SCHEMA_VERSION,
        "command": command,
        "ok": true,
        "data": data,
    });
    if let Ok(text) = serde_json::to_string_pretty(&envelope) {
        println!("{text}");
    }
}

/// Print a failed JSON envelope to stdout so consumers can parse it uniformly.
pub fn print_json_error(command: &str, code: u8, message: &str) {
    let envelope = json!({
        "schema_version": SCHEMA_VERSION,
        "command": command,
        "ok": false,
        "error": { "code": code, "message": message },
    });
    if let Ok(text) = serde_json::to_string_pretty(&envelope) {
        println!("{text}");
    }
}

/// Render a successful JSON envelope as a single line (JSONL streams).
pub fn print_json_line<T: Serialize>(command: &str, data: &T) {
    let envelope = json!({
        "schema_version": SCHEMA_VERSION,
        "command": command,
        "ok": true,
        "data": data,
    });
    if let Ok(text) = serde_json::to_string(&envelope) {
        println!("{text}");
    }
}

/// Render a two-column human-readable list without padding surprises.
pub fn print_rows(rows: &[(String, String)]) {
    let width = rows.iter().map(|(label, _)| label.len()).max().unwrap_or(0);
    for (label, value) in rows {
        println!("{label:<width$} : {value}", width = width);
    }
}
