//! Build-time provenance for `span version` and JSON envelopes.
//!
//! Values are baked in as environment variables so the binary can report which
//! commit, toolchain and target it was produced from without extra dependencies.
//! Everything degrades to `unknown` when the information is unavailable (for
//! example when building from a source tarball without `.git`).

use std::process::Command;

fn capture(command: &mut Command) -> Option<String> {
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

fn main() {
    // .git/HEAD alone does not change between commits (it holds the
    // ref name); watch the ref file and packed-refs so the embedded
    // commit hash is rebuilt after every commit.
    if std::path::Path::new(".git").exists() {
        println!("cargo:rerun-if-changed=.git/HEAD");
        // Resolve the current ref through git (normal loose/packed
        // layouts watch the file that moves per commit; linked-worktree
        // loose refs and reftable are best-effort only — packed-refs
        // below covers packed refs, and a stale hash is cosmetic
        // provenance only).
        let head = std::fs::read_to_string(".git/HEAD").unwrap_or_default();
        let refname = head.trim().strip_prefix("ref: ").unwrap_or("HEAD");
        let refpath = capture(Command::new("git").args(["rev-parse", "--git-path", refname]));
        match &refpath {
            Some(p) => println!("cargo:rerun-if-changed={p}"),
            None => println!("cargo:rerun-if-changed=.git/refs/heads/main"),
        }
        let common = capture(Command::new("git").args([
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
        ]));
        match &common {
            Some(dir) => {
                println!("cargo:rerun-if-changed={dir}/packed-refs");
                let reftable = std::path::Path::new(dir).join("reftable");
                if reftable.is_dir() {
                    println!("cargo:rerun-if-changed={}", reftable.display());
                }
            }
            None => println!("cargo:rerun-if-changed=.git/packed-refs"),
        }
    }
    println!("cargo:rerun-if-env-changed=RUSTC");

    let commit = capture(Command::new("git").args(["rev-parse", "--short=12", "HEAD"]))
        .unwrap_or_else(|| "unknown".to_string());

    let rustc_bin = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    let rustc = capture(Command::new(rustc_bin).arg("--version"))
        .and_then(|line| line.strip_prefix("rustc ").map(str::to_string))
        .unwrap_or_else(|| "unknown".to_string());

    let target = std::env::var("TARGET").unwrap_or_else(|_| "unknown".to_string());

    println!("cargo:rustc-env=SPAN_GIT_COMMIT={commit}");
    println!("cargo:rustc-env=SPAN_RUSTC_VERSION={rustc}");
    println!("cargo:rustc-env=SPAN_BUILD_TARGET={target}");
}
