// v4: the closed list of system tools MacBot may start.
//
// Each entry fixes the program (absolute path, from known install places
// only) and every argument. Nothing from the frontend, the assistant or a
// file name is ever inserted into a command, except one validated path for
// the two tools that inspect an app. There is no shell, no sudo, and a
// timeout on everything.
//
// Tools marked `mutates` run only through `maintenance::run`, after an
// explicit confirmation. The two that switch MacBot's own schedule on and
// off run only through `background::set`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tool {
    // read-only
    DockerContext,
    DockerSystemDf,
    DockerContainers,
    DockerDanglingImages,
    SimctlDevices,
    BrewOutdated,
    BrewCleanupPreview,
    AppSignature,
    AppLastUsed,
    FileVaultStatus,
    FirewallStatus,
    GatekeeperStatus,
    SipStatus,
    SecurityUpdates,
    StartupDiskInfo,
    ScheduleStatus,
    // mutating
    QuickLookReset,
    DnsFlush,
    FinderRestart,
    DockRestart,
    DockerBuildCachePrune,
    DockerDanglingImagesPrune,
    SimctlDeleteUnavailable,
    BrewCleanup,
    ScheduleLoad,
    ScheduleUnload,
}

struct Spec {
    programs: &'static [&'static str],
    args: &'static [&'static str],
    mutates: bool,
    secs: u64,
}

const DOCKER: &[&str] = &["/usr/local/bin/docker", "/opt/homebrew/bin/docker", "~/.docker/bin/docker", "/Applications/Docker.app/Contents/Resources/bin/docker", "/usr/bin/docker"];
const BREW: &[&str] = &["/opt/homebrew/bin/brew", "/usr/local/bin/brew"];

/// MacBot's own schedule file (background.rs).
const SCHEDULE: &str = "~/Library/LaunchAgents/dev.stackpicks.maccleanup.checks.plist";

pub const ALL: &[Tool] = &[
    Tool::DockerContext, Tool::DockerSystemDf, Tool::DockerContainers, Tool::DockerDanglingImages, Tool::SimctlDevices, Tool::BrewOutdated,
    Tool::BrewCleanupPreview, Tool::AppSignature, Tool::AppLastUsed, Tool::QuickLookReset, Tool::DnsFlush, Tool::FinderRestart, Tool::DockRestart,
    Tool::DockerBuildCachePrune, Tool::DockerDanglingImagesPrune, Tool::SimctlDeleteUnavailable, Tool::BrewCleanup,
    Tool::FileVaultStatus, Tool::FirewallStatus, Tool::GatekeeperStatus, Tool::SipStatus, Tool::SecurityUpdates, Tool::StartupDiskInfo,
    Tool::ScheduleStatus, Tool::ScheduleLoad, Tool::ScheduleUnload,
];

fn spec(t: Tool) -> Spec {
    let s = |programs, args, mutates, secs| Spec { programs, args, mutates, secs };
    match t {
        Tool::DockerContext => s(DOCKER, &["context", "inspect", "--format", "{{.Endpoints.docker.Host}}"], false, 5),
        Tool::DockerSystemDf => s(DOCKER, &["system", "df", "--format", "{{json .}}"], false, 30),
        Tool::DockerContainers => s(DOCKER, &["ps", "--all", "--format", "{{.State}}"], false, 10),
        Tool::DockerDanglingImages => s(DOCKER, &["image", "ls", "--filter", "dangling=true", "--quiet"], false, 10),
        Tool::SimctlDevices => s(&["/usr/bin/xcrun"], &["simctl", "list", "devices", "--json"], false, 20),
        Tool::BrewOutdated => s(BREW, &["outdated", "--cask", "--json=v2"], false, 60),
        Tool::BrewCleanupPreview => s(BREW, &["cleanup", "--dry-run"], false, 60),
        Tool::AppSignature => s(&["/usr/bin/codesign"], &["-dv", "--verbose=2"], false, 10),
        Tool::AppLastUsed => s(&["/usr/bin/mdls"], &["-raw", "-name", "kMDItemLastUsedDate"], false, 10),
        Tool::FileVaultStatus => s(&["/usr/bin/fdesetup"], &["status"], false, 10),
        Tool::FirewallStatus => s(&["/usr/libexec/ApplicationFirewall/socketfilterfw"], &["--getglobalstate"], false, 10),
        Tool::GatekeeperStatus => s(&["/usr/sbin/spctl"], &["--status"], false, 10),
        Tool::SipStatus => s(&["/usr/bin/csrutil"], &["status"], false, 10),
        Tool::SecurityUpdates => s(&["/usr/bin/defaults"], &["read", "/Library/Preferences/com.apple.SoftwareUpdate", "CriticalUpdateInstall"], false, 10),
        Tool::StartupDiskInfo => s(&["/usr/sbin/diskutil"], &["info", "-plist", "/"], false, 20),
        Tool::ScheduleStatus => s(&["/bin/launchctl"], &["list", "dev.stackpicks.maccleanup.checks"], false, 10),
        Tool::ScheduleLoad => s(&["/bin/launchctl"], &["load", "-w", SCHEDULE], true, 10),
        Tool::ScheduleUnload => s(&["/bin/launchctl"], &["unload", "-w", SCHEDULE], true, 10),
        Tool::QuickLookReset => s(&["/usr/bin/qlmanage"], &["-r", "cache"], true, 20),
        Tool::DnsFlush => s(&["/usr/bin/dscacheutil"], &["-flushcache"], true, 10),
        Tool::FinderRestart => s(&["/usr/bin/killall"], &["Finder"], true, 10),
        Tool::DockRestart => s(&["/usr/bin/killall"], &["Dock"], true, 10),
        Tool::DockerBuildCachePrune => s(DOCKER, &["builder", "prune", "--force"], true, 300),
        Tool::DockerDanglingImagesPrune => s(DOCKER, &["image", "prune", "--force"], true, 300),
        Tool::SimctlDeleteUnavailable => s(&["/usr/bin/xcrun"], &["simctl", "delete", "unavailable"], true, 300),
        Tool::BrewCleanup => s(BREW, &["cleanup"], true, 600),
    }
}

pub fn mutates(t: Tool) -> bool {
    spec(t).mutates
}

/// Where the tool is installed, or None.
pub fn locate(t: Tool) -> Option<PathBuf> {
    spec(t).programs.iter().map(|p| match p.strip_prefix("~/") {
        Some(rest) => crate::platform::home().join(rest),
        None => PathBuf::from(p),
    }).find(|p| p.is_file())
}

#[derive(Debug, Clone)]
pub struct Output {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Run a read-only tool. Mutating ones are refused here.
pub fn read(t: Tool, paths: &[&Path]) -> Result<Output, String> {
    if mutates(t) {
        return Err("This tool changes something and needs your confirmation.".into());
    }
    start(t, paths)
}

/// Run a mutating tool. Only `maintenance::run` and
/// `background::set` call this.
pub(crate) fn mutate(t: Tool) -> Result<Output, String> {
    start(t, &[])
}

fn start(t: Tool, paths: &[&Path]) -> Result<Output, String> {
    let sp = spec(t);
    let prog = locate(t).ok_or("Not installed.")?;
    let mut cmd = Command::new(prog);
    cmd.args(sp.args.iter().map(|a| match a.strip_prefix("~/") {
        Some(rest) => crate::platform::home().join(rest).into_os_string(),
        None => a.into(),
    }));
    if !paths.is_empty() {
        if !matches!(t, Tool::AppSignature | Tool::AppLastUsed) {
            return Err("This tool takes no path.".into());
        }
        for p in paths {
            // Absolute, so it can never be read as an option.
            if !p.is_absolute() {
                return Err("Only full paths are accepted.".into());
            }
            cmd.arg(p);
        }
    }
    // A clean environment: DOCKER_HOST and friends can't redirect a command
    // to another machine, and Homebrew doesn't update itself on the side.
    cmd.env_clear()
        .env("HOME", crate::platform::home())
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin")
        .env("LC_ALL", "en_US.UTF-8")
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("HOMEBREW_NO_ANALYTICS", "1")
        .env("HOMEBREW_NO_ENV_HINTS", "1");
    exec(cmd, Duration::from_secs(sp.secs))
}

fn exec(mut cmd: Command, limit: Duration) -> Result<Output, String> {
    use std::io::Read;
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("Couldn't start it: {}", e))?;
    let pipe = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(r) = r {
                let _ = r.take(8 * 1024 * 1024).read_to_end(&mut b);
            }
            String::from_utf8_lossy(&b).into_owned()
        })
    };
    let out = pipe(child.stdout.take().map(|x| Box::new(x) as Box<dyn Read + Send>));
    let err = pipe(child.stderr.take().map(|x| Box::new(x) as Box<dyn Read + Send>));
    let t0 = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if t0.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("It didn't answer in time and was stopped.".into());
            }
            None => std::thread::sleep(Duration::from_millis(25)),
        }
    };
    Ok(Output { ok: status.success(), stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_shell_no_sudo_no_volume_or_system_wide_prune() {
        for t in ALL {
            let s = spec(*t);
            for p in s.programs {
                assert!(p.starts_with('/') || p.starts_with("~/"), "{} is not absolute", p);
                let base = p.rsplit('/').next().unwrap();
                assert!(!["sh", "bash", "zsh", "sudo", "osascript", "rm", "env"].contains(&base), "{}", p);
            }
            let line = s.args.join(" ");
            assert!(!line.contains("volume") && !line.contains("--all --force") && !line.contains("system prune"), "{}", line);
        }
    }

    #[test]
    fn mutating_tools_need_the_maintenance_path() {
        assert!(read(Tool::DockerBuildCachePrune, &[]).unwrap_err().contains("confirmation"));
        assert!(!mutates(Tool::BrewCleanupPreview));
    }

    #[test]
    fn relative_paths_and_extra_paths_are_refused() {
        if locate(Tool::AppSignature).is_some() {
            assert!(read(Tool::AppSignature, &[Path::new("-x")]).is_err());
        }
        if locate(Tool::DockerSystemDf).is_some() {
            assert!(read(Tool::DockerSystemDf, &[Path::new("/x")]).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn slow_command_is_stopped() {
        let mut c = Command::new("/bin/sleep");
        c.arg("20");
        let t = Instant::now();
        assert!(exec(c, Duration::from_millis(200)).unwrap_err().contains("in time"));
        assert!(t.elapsed() < Duration::from_secs(5));
    }
}
