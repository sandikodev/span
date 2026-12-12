pub mod detect;
pub mod preflight;

pub use detect::{
    EnvironmentScan, ResolvedTarget, check_loopback_port_free, check_tcp_reachable,
    detect_environment, open_external_target, parse_upstream_urls, parse_wsl_list_utf16,
    parse_wslconfig_mirrored, windows_path_to_wsl, wsl_shell_path_prefix,
};
pub use preflight::{
    CheckStatus, CmdResult, CommandRunner, OsCommandRunner, PreflightItem, PreflightReport,
    TargetEnv, run_preflight,
};
