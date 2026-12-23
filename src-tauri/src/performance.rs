// v4: Performance Center. Live values from the system, sampled only while
// the screen is open. Anything the system doesn't report is `None` and is
// shown as unavailable; nothing is estimated and nothing is ever killed.

use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use sysinfo::{Components, CpuRefreshKind, MemoryRefreshKind, Networks, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System, UpdateKind};

#[derive(Debug, Clone, Serialize, Default)]
pub struct Battery {
    pub percent: Option<f64>,
    pub charging: Option<bool>,
    pub on_ac: Option<bool>,
    pub cycles: Option<i64>,
    pub health_percent: Option<f64>,
    pub temperature_c: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Interface {
    pub name: String,
    pub down_per_sec: f64,
    pub up_per_sec: f64,
    pub total_down: u64,
    pub total_up: u64,
}

/// One program: an app with all its helper processes, or a single process.
#[derive(Debug, Clone, Serialize, Default)]
pub struct Program {
    pub name: String,
    pub is_app: bool,
    pub processes: usize,
    /// Percent of one core; 200 = two cores busy.
    pub cpu: f64,
    pub memory: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Default)]
pub struct Point {
    pub at_ms: i64,
    pub cpu: f64,
    pub memory: f64,
    pub down: f64,
    pub up: f64,
    pub read: Option<f64>,
    pub write: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Sample {
    /// False for the first sample: rates need two readings.
    pub warmed_up: bool,
    pub cpu_total: f64,
    pub cpu_cores: Vec<f64>,
    pub cpu_name: String,
    pub load: Option<[f64; 3]>,
    pub memory_total: u64,
    pub memory_used: u64,
    pub memory_available: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    /// "normal" | "warning" | "critical", as judged by macOS itself.
    pub memory_pressure: Option<String>,
    pub volumes: Vec<crate::models::VolumeInfo>,
    pub disk_read_per_sec: Option<f64>,
    pub disk_write_per_sec: Option<f64>,
    pub interfaces: Vec<Interface>,
    pub down_per_sec: f64,
    pub up_per_sec: f64,
    pub battery: Option<Battery>,
    /// "nominal" | "fair" | "serious" | "critical"
    pub thermal: Option<String>,
    pub temperatures: Vec<(String, f32)>,
    pub by_cpu: Vec<Program>,
    pub by_memory: Vec<Program>,
    pub process_count: usize,
    /// Programs macOS reports as suspended. Not the same as "not responding",
    /// which macOS offers no public way to ask.
    pub suspended: Vec<String>,
    pub uptime_secs: u64,
    pub history: Vec<Point>,
}

struct Inner {
    sys: System,
    nets: Networks,
    disk: Option<(u64, u64)>,
    last: Option<Instant>,
    history: VecDeque<Point>,
    cached: Option<Sample>,
}

const HISTORY: usize = 150;

#[derive(Default)]
pub struct Sampler(Mutex<Option<Inner>>);

/// "Google Chrome Helper" in ".../Google Chrome.app/Contents/..." belongs
/// to Google Chrome: the outermost bundle names the app.
pub fn app_of(exe: Option<&Path>) -> Option<String> {
    exe?.components().find_map(|c| c.as_os_str().to_str()?.strip_suffix(".app").map(String::from))
}

pub fn group(procs: impl Iterator<Item = (String, Option<String>, f64, u64)>) -> Vec<Program> {
    let mut m: HashMap<(String, bool), Program> = HashMap::new();
    for (name, app, cpu, mem) in procs {
        let is_app = app.is_some();
        let n = app.unwrap_or(name);
        let p = m.entry((n.clone(), is_app)).or_insert_with(|| Program { name: n, is_app, ..Default::default() });
        p.processes += 1;
        p.cpu += cpu;
        p.memory += mem;
    }
    m.into_values().collect()
}

impl Sampler {
    /// Read everything once. Calls closer together than half a second get
    /// the previous answer: rates over shorter gaps are noise.
    pub fn sample(&self) -> Sample {
        let mut g = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let inner = g.get_or_insert_with(|| Inner { sys: System::new(), nets: Networks::new(), disk: None, last: None, history: VecDeque::new(), cached: None });
        let now = Instant::now();
        let dt = inner.last.map(|t| now.duration_since(t));
        if let (Some(d), Some(c)) = (dt, &inner.cached) {
            if d < Duration::from_millis(500) {
                return c.clone();
            }
        }
        // After a long gap an average says nothing about now: start over.
        let secs = dt.filter(|d| *d < Duration::from_secs(60)).map(|d| d.as_secs_f64());
        inner.sys.refresh_specifics(RefreshKind::new().with_cpu(CpuRefreshKind::new().with_cpu_usage()).with_memory(MemoryRefreshKind::everything()));
        inner.sys.refresh_processes_specifics(ProcessesToUpdate::All, ProcessRefreshKind::new().with_cpu().with_memory().with_exe(UpdateKind::OnlyIfNotSet));
        if inner.last.is_none() {
            inner.nets.refresh_list();
        } else {
            inner.nets.refresh();
        }
        let rate = |b: u64| secs.map_or(0.0, |s| b as f64 / s);
        let mut interfaces: Vec<Interface> = inner
            .nets
            .iter()
            .filter(|(n, d)| !n.starts_with("lo") && d.total_received() + d.total_transmitted() > 0)
            .map(|(n, d)| Interface { name: n.clone(), down_per_sec: rate(d.received()), up_per_sec: rate(d.transmitted()), total_down: d.total_received(), total_up: d.total_transmitted() })
            .collect();
        interfaces.sort_by(|a, b| b.total_down.cmp(&a.total_down).then(a.name.cmp(&b.name)));
        // A VPN tunnel carries traffic the physical interface already counts.
        let physical = |n: &str| !["utun", "tun", "tap", "ipsec", "ppp", "bridge", "awdl", "llw", "docker", "veth", "wg"].iter().any(|p| n.starts_with(p));
        let sum = |f: fn(&Interface) -> f64| interfaces.iter().filter(|i| physical(&i.name)).map(f).sum::<f64>();
        let (down, up) = (sum(|i| i.down_per_sec), sum(|i| i.up_per_sec));

        let disk = disk_bytes();
        let per = |a: u64, b: u64| secs.map(|s| a.saturating_sub(b) as f64 / s);
        let (read, write) = match (disk, inner.disk) {
            (Some(n), Some(o)) => (per(n.0, o.0), per(n.1, o.1)),
            _ => (None, None),
        };

        let mut progs = group(inner.sys.processes().values().filter(|p| p.thread_kind().is_none()).map(|p| (p.name().to_string_lossy().into_owned(), app_of(p.exe()), p.cpu_usage() as f64, p.memory())));
        progs.sort_by(|a, b| b.memory.cmp(&a.memory));
        let by_memory = progs.iter().take(12).cloned().collect();
        progs.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
        let by_cpu = progs.into_iter().take(12).collect();

        let total = inner.sys.total_memory();
        let used = inner.sys.used_memory();
        let cpu_total = inner.sys.global_cpu_usage() as f64;
        let warmed = secs.is_some();
        if warmed {
            if inner.history.len() == HISTORY {
                inner.history.pop_front();
            }
            inner.history.push_back(Point { at_ms: chrono::Utc::now().timestamp_millis(), cpu: cpu_total, memory: if total > 0 { used as f64 / total as f64 * 100.0 } else { 0.0 }, down, up, read, write });
        } else {
            inner.history.clear();
        }
        let la = System::load_average();
        let mut temps: Vec<(String, f32)> = Components::new_with_refreshed_list().iter().filter(|c| c.temperature().is_finite() && c.temperature() > 0.0).map(|c| (c.label().to_string(), c.temperature())).collect();
        temps.sort_by(|a, b| b.1.total_cmp(&a.1));
        temps.truncate(8);
        let s = Sample {
            warmed_up: warmed,
            cpu_total,
            cpu_cores: inner.sys.cpus().iter().map(|c| c.cpu_usage() as f64).collect(),
            cpu_name: inner.sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default(),
            load: (!cfg!(windows)).then_some([la.one, la.five, la.fifteen]),
            memory_total: total,
            memory_used: used,
            memory_available: inner.sys.available_memory(),
            swap_total: inner.sys.total_swap(),
            swap_used: inner.sys.used_swap(),
            memory_pressure: memory_pressure(),
            volumes: crate::discovery::volumes::list_volumes(),
            disk_read_per_sec: read,
            disk_write_per_sec: write,
            interfaces,
            down_per_sec: down,
            up_per_sec: up,
            battery: battery(),
            thermal: thermal(),
            temperatures: temps,
            by_cpu,
            by_memory,
            process_count: inner.sys.processes().values().filter(|p| p.thread_kind().is_none()).count(),
            suspended: {
                let mut v: Vec<String> = inner.sys.processes().values().filter(|p| p.thread_kind().is_none() && p.status() == sysinfo::ProcessStatus::Stop).map(|p| app_of(p.exe()).unwrap_or_else(|| p.name().to_string_lossy().into_owned())).collect();
                v.sort();
                v.dedup();
                v
            },
            uptime_secs: System::uptime(),
            history: inner.history.iter().copied().collect(),
        };
        inner.disk = disk;
        inner.last = Some(now);
        inner.cached = Some(s.clone());
        s
    }
}

#[cfg(target_os = "macos")]
fn memory_pressure() -> Option<String> {
    let name = std::ffi::CString::new("kern.memorystatus_vm_pressure_level").ok()?;
    let mut v: i32 = 0;
    let mut len = std::mem::size_of::<i32>();
    let rc = unsafe { libc::sysctlbyname(name.as_ptr(), &mut v as *mut i32 as *mut libc::c_void, &mut len, std::ptr::null_mut(), 0) };
    if rc != 0 {
        return None;
    }
    match v {
        1 => Some("normal".into()),
        2 => Some("warning".into()),
        4 => Some("critical".into()),
        _ => None,
    }
}
#[cfg(target_os = "macos")]
fn thermal() -> Option<String> {
    use objc2_foundation::{NSProcessInfo, NSProcessInfoThermalState as T};
    Some(match NSProcessInfo::processInfo().thermalState() {
        T::Nominal => "nominal",
        T::Fair => "fair",
        T::Serious => "serious",
        T::Critical => "critical",
        _ => return None,
    }.into())
}
#[cfg(target_os = "macos")]
use crate::platform::iokit::{battery, disk_bytes};

#[cfg(not(target_os = "macos"))]
fn memory_pressure() -> Option<String> {
    None
}
#[cfg(not(target_os = "macos"))]
fn thermal() -> Option<String> {
    None
}
#[cfg(not(target_os = "macos"))]
fn battery() -> Option<Battery> {
    None
}
#[cfg(not(target_os = "macos"))]
fn disk_bytes() -> Option<(u64, u64)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_are_counted_with_their_app() {
        let exe = Path::new("/Applications/Google Chrome.app/Contents/Frameworks/X.framework/Helpers/Google Chrome Helper.app/Contents/MacOS/h");
        assert_eq!(app_of(Some(exe)).as_deref(), Some("Google Chrome"));
        assert_eq!(app_of(Some(Path::new("/usr/sbin/cupsd"))), None);
        let g = group(vec![("a".into(), Some("Chrome".into()), 10.0, 5), ("b".into(), Some("Chrome".into()), 5.0, 6), ("cupsd".into(), None, 1.0, 1)].into_iter());
        let c = g.iter().find(|p| p.name == "Chrome").unwrap();
        assert_eq!((c.processes, c.cpu, c.memory, c.is_app), (2, 15.0, 11, true));
    }

    #[test]
    fn two_samples_give_real_rates_and_history() {
        let s = Sampler::default();
        let a = s.sample();
        assert!(!a.warmed_up && a.history.is_empty() && a.disk_read_per_sec.is_none());
        std::thread::sleep(Duration::from_millis(700));
        let b = s.sample();
        assert!(b.warmed_up && b.history.len() == 1);
        assert!(b.memory_total > 0 && b.memory_used <= b.memory_total);
        assert!((0.0..=100.5).contains(&b.cpu_total), "{}", b.cpu_total);
        assert!(!b.cpu_cores.is_empty() && !b.by_memory.is_empty() && !b.volumes.is_empty());
        #[cfg(target_os = "macos")]
        {
            assert!(b.memory_pressure.is_some() && b.thermal.is_some());
            eprintln!("macOS sample: pressure {:?} thermal {:?} battery {:?} disk {:?}/{:?}", b.memory_pressure, b.thermal, b.battery, b.disk_read_per_sec, b.disk_write_per_sec);
        }
    }
}
