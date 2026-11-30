//! Start TradingView Desktop with `--remote-debugging-port` — port of
//! `src/main/tv-launch.ts`. Never kills a running TradingView: one started
//! without the flag is reported, and the owner closes it himself.
//!
//! TradingView Desktop on Windows is an MSIX package (`TradingView.Desktop`):
//! no Uninstall key, the exe lives under `InstallLocation`, which
//! `Get-AppxPackage` reports.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::status::{cdp_probe, tv_running};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launched {
    /// The port already answers: nothing was started.
    AlreadyUp,
    /// Started, and the port answered.
    Started,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LaunchError {
    #[error("TradingView runs without the debugging port")]
    RunningWithoutFlag,
    #[error("TradingView Desktop not found")]
    ExeNotFound,
    #[error("could not start TradingView: {0}")]
    SpawnFailed(String),
    #[error("TradingView started but the port did not answer")]
    Timeout,
}

impl LaunchError {
    pub fn key(&self) -> &'static str {
        match self {
            LaunchError::RunningWithoutFlag => "tv.error.running_without_flag",
            LaunchError::ExeNotFound => "tv.error.exe_not_found",
            LaunchError::SpawnFailed(_) => "tv.error.spawn_failed",
            LaunchError::Timeout => "tv.error.timeout",
        }
    }
}

pub fn flag(port: u16) -> String {
    format!("--remote-debugging-port={port}")
}

/// The MSIX package's folder (read-only query).
pub const APPX_QUERY: &str =
    "(Get-AppxPackage -Name 'TradingView.Desktop' | Select-Object -First 1).InstallLocation";

/// Where TradingView.exe may be: the configured path, the MSIX package's
/// folder (`appx` = what [`APPX_QUERY`] answered), the old per-user installer.
pub fn candidates(
    configured: &str,
    appx: Option<&str>,
    local_app_data: Option<&Path>,
) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if !configured.trim().is_empty() {
        v.push(PathBuf::from(configured.trim()));
    }
    if let Some(a) = appx.map(str::trim).filter(|a| !a.is_empty()) {
        v.push(Path::new(a).join("TradingView.exe"));
    }
    if let Some(l) = local_app_data {
        v.push(
            l.join("Programs")
                .join("TradingView")
                .join("TradingView.exe"),
        );
    }
    v
}

async fn appx_location() -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    crate::status::output(
        Path::new("powershell"),
        &["-NoProfile", "-NonInteractive", "-Command", APPX_QUERY],
        Duration::from_secs(15),
    )
    .await
}

pub async fn find_exe(configured: &str) -> Option<PathBuf> {
    let appx = appx_location().await;
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let found = candidates(configured, appx.as_deref(), local.as_deref())
        .into_iter()
        .find(|p| p.is_file());
    if found.is_some() || cfg!(windows) {
        return found;
    }
    // Linux / macOS dev runs: whatever `tradingview` PATH has.
    Some(PathBuf::from("tradingview"))
}

/// How TradingView is started on Windows: through the shell
/// (`Start-Process`, i.e. ShellExecuteEx), like a double click. Started
/// with CreateProcess straight from the MSIX package folder, TradingView
/// 3.5 comes up without the flag: the window opens 20-30 s later and the
/// port never answers (the owner's father's PC, 2026-11-30); the same exe
/// and flag through `Start-Process` answered at once.
pub fn start_script(exe: &Path, port: u16) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', "''"));
    format!(
        "Start-Process -FilePath {} -ArgumentList {}",
        q(&exe.to_string_lossy()),
        q(&flag(port))
    )
}

/// The shell start (e of the auto-fix ladder, and `launch`).
pub fn start(exe: &Path, port: u16) -> std::io::Result<std::process::Child> {
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("powershell");
        c.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &start_script(exe, port),
        ]);
        c
    } else {
        let mut c = std::process::Command::new(exe);
        c.arg(flag(port));
        c
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW for the PowerShell that only hands over to the
        // shell; TradingView itself is the shell's child, not ours.
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn()
}

/// The old way (f of the ladder): CreateProcess on the exe itself, the flag
/// as its argument. Kept as the last resort: on TradingView 3.5 it brought
/// the window up without the port (see [`start_script`]).
pub fn start_direct(exe: &Path, port: u16) -> std::io::Result<std::process::Child> {
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(flag(port))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    cmd.spawn()
}

/// Start it (detached) and wait up to `wait` for the port.
pub async fn launch(port: u16, configured: &str, wait: Duration) -> Result<Launched, LaunchError> {
    let probe = Duration::from_millis(1500);
    if cdp_probe(port, probe).await.up {
        return Ok(Launched::AlreadyUp);
    }
    if tokio::task::spawn_blocking(tv_running)
        .await
        .unwrap_or(false)
    {
        return Err(LaunchError::RunningWithoutFlag);
    }
    let exe = match find_exe(configured).await {
        Some(e) => e,
        None => {
            tracing::warn!(
                configured,
                "tradingview: exe not found (configured path, MSIX package, per-user install)"
            );
            return Err(LaunchError::ExeNotFound);
        }
    };
    tracing::info!(exe = %exe.display(), flag = %flag(port), "tradingview: starting");
    let child = start(&exe, port).map_err(|e| {
        tracing::error!(exe = %exe.display(), error = %e, "tradingview: spawn failed");
        LaunchError::SpawnFailed(e.to_string())
    })?;
    tracing::info!(pid = child.id(), "tradingview: start requested");
    drop(child);
    let until = tokio::time::Instant::now() + wait;
    while tokio::time::Instant::now() < until {
        if cdp_probe(port, probe).await.up {
            return Ok(Launched::Started);
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    // What the journal needs to tell «started without the flag» from «the
    // port is taken» or «it never started».
    let procs = tokio::task::spawn_blocking(tv_processes)
        .await
        .unwrap_or_default();
    let listener = port_owner(port).await;
    tracing::warn!(
        port,
        processes = ?procs,
        port_owner = listener.as_deref().unwrap_or(""),
        "tradingview: the port did not answer"
    );
    Err(LaunchError::Timeout)
}

/// TradingView's processes with their command lines (whether the flag
/// reached the main process). Command lines hold no secret here.
pub fn tv_processes() -> Vec<String> {
    tv_process_list()
        .into_iter()
        .map(|(pid, cmd)| format!("{pid} {cmd}"))
        .collect()
}

/// TradingView's processes: (pid, command line).
pub fn tv_process_list() -> Vec<(u32, String)> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
    );
    sys.processes()
        .values()
        .filter(|p| crate::status::is_tradingview_name(&p.name().to_string_lossy()))
        .map(|p| {
            let cmd: Vec<String> = p
                .cmd()
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            (p.pid().as_u32(), cmd.join(" "))
        })
        .take(12)
        .collect()
}

/// Which process listens on the port (Windows: `Get-NetTCPConnection`).
pub async fn port_owner(port: u16) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let script = format!(
        "Get-NetTCPConnection -LocalPort {port} -State Listen -ErrorAction SilentlyContinue | ForEach-Object {{ \"$($_.LocalAddress):$($_.LocalPort) pid $($_.OwningProcess) $((Get-Process -Id $_.OwningProcess -ErrorAction SilentlyContinue).ProcessName)\" }}; exit 0"
    );
    crate::status::output(
        Path::new("powershell"),
        &["-NoProfile", "-NonInteractive", "-Command", &script],
        Duration::from_secs(10),
    )
    .await
    .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_it_is_looked_for() {
        let c = candidates(
            "  ",
            Some(r"C:\Program Files\WindowsApps\TradingView.Desktop_2.9.0_x64__n534cwy3pjxzj "),
            Some(Path::new(r"C:\Users\T\AppData\Local")),
        );
        assert_eq!(c.len(), 2);
        assert!(c[0].ends_with("TradingView.exe"));
        assert!(c[0].to_string_lossy().contains("TradingView.Desktop_2.9.0"));
        assert!(c[1].to_string_lossy().contains("Programs"));
        let c = candidates("D:/tv/TradingView.exe", None, None);
        assert_eq!(c, vec![PathBuf::from("D:/tv/TradingView.exe")]);
        assert_eq!(flag(9223), "--remote-debugging-port=9223");
        assert_eq!(
            start_script(
                Path::new(
                    r"C:\Program Files\WindowsApps\TradingView.Desktop_3.5.1.8500_x64__n534cwy3pjxzj\TradingView.exe"
                ),
                9223
            ),
            r"Start-Process -FilePath 'C:\Program Files\WindowsApps\TradingView.Desktop_3.5.1.8500_x64__n534cwy3pjxzj\TradingView.exe' -ArgumentList '--remote-debugging-port=9223'"
        );
        assert!(start_script(Path::new("C:/it's/TradingView.exe"), 9222)
            .contains("'C:/it''s/TradingView.exe'"));
        assert!(APPX_QUERY.contains("Get-AppxPackage -Name 'TradingView.Desktop'"));
        assert_eq!(
            LaunchError::RunningWithoutFlag.key(),
            "tv.error.running_without_flag"
        );
    }
}
