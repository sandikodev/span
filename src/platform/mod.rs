pub mod detect;
pub mod preflight;
pub mod runtime;

pub use detect::{
    EnvironmentScan, ResolvedTarget, check_loopback_port_free, check_tcp_reachable,
    command_for_program, detect_environment, node_entry_for_shim, open_external_target,
    parse_upstream_urls, parse_wsl_list_utf16, parse_wslconfig_mirrored, resolve_in_dirs,
    resolve_program_on_path, windows_path_to_wsl, wsl_shell_path_prefix,
};
pub use preflight::{
    CheckStatus, CmdResult, CommandRunner, OsCommandRunner, PreflightItem, PreflightReport,
    TargetEnv, run_preflight,
};

/// Local wall-clock timestamp for log files: `YYYY-MM-DD HH:MM:SS`.
///
/// Uses the C library on Unix and `GetLocalTime` on Windows so it inherits the
/// user's timezone and needs no extra dependency.
pub fn local_datetime() -> String {
    #[cfg(unix)]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let ok = unsafe { !libc::localtime_r(&secs, &mut tm).is_null() };
        if ok {
            return format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min,
                tm.tm_sec
            );
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut st) };
        return format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        );
    }
    #[allow(unreachable_code)]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        format!("{secs}")
    }
}
