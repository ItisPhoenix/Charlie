//! The island's Tasks panel: CPU, GPU, memory, disk and network load and the busiest apps, like Task Manager.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use serde::Serialize;
use sysinfo::{Networks, ProcessesToUpdate, System};

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskSnapshot {
    pub cpu: f32,
    pub ram_used_mb: f32,
    pub ram_total_mb: f32,
    /// Bytes per second since the last snapshot.
    pub disk_bps: f64,
    pub net_down_bps: f64,
    pub net_up_bps: f64,
    pub processes: usize,
    pub uptime_s: u64,
    /// Busiest GPU engine type, like Task Manager; None when Windows has no GPU counters.
    pub gpu: Option<f32>,
    /// The three apps using the most CPU (then memory), processes of one app added together.
    pub top: Vec<TopApp>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopApp {
    pub name: String,
    /// Share of the whole CPU, 0-100.
    pub cpu: f32,
    pub ram_mb: f32,
    pub icon: Option<String>,
}

/// One process as read: name, exe path, CPU in per-core percent, memory in bytes.
pub(crate) struct ProcessRow {
    pub name: String,
    pub exe: String,
    pub cpu: f32,
    pub memory: u64,
}

const TOP_APPS: usize = 3;

/// The busiest apps: processes grouped by name, CPU as a share of all cores, highest CPU then memory first (pure).
pub(crate) fn top_apps(rows: Vec<ProcessRow>, cores: usize) -> Vec<(TopApp, String)> {
    let mut apps: HashMap<String, (f32, u64, String)> = HashMap::new();
    for row in rows {
        let name = row.name.trim_end_matches(".exe").trim_end_matches(".EXE").to_string();
        if name.is_empty() || name == "System Idle Process" || name == "Idle" {
            continue;
        }
        let entry = apps.entry(name).or_insert((0.0, 0, row.exe.clone()));
        entry.0 += row.cpu;
        entry.1 += row.memory;
        if entry.2.is_empty() {
            entry.2 = row.exe;
        }
    }
    let cores = cores.max(1) as f32;
    let mut list: Vec<_> = apps
        .into_iter()
        .map(|(name, (cpu, memory, exe))| (TopApp { name, cpu: (cpu / cores).min(100.0), ram_mb: memory as f32 / MB, icon: None }, exe))
        .collect();
    list.sort_by(|a, b| b.0.cpu.total_cmp(&a.0.cpu).then(b.0.ram_mb.total_cmp(&a.0.ram_mb)));
    list.truncate(TOP_APPS);
    list
}

/// GPU load like Task Manager: per engine type (3D, copy, video…) the engines' utilisation added up, then the busiest type (pure).
pub(crate) fn gpu_percent(engines: &[(String, f64)]) -> f32 {
    let mut by_type: HashMap<&str, f64> = HashMap::new();
    for (instance, value) in engines {
        let kind = instance.rsplit_once("engtype_").map_or("", |(_, kind)| kind);
        *by_type.entry(kind).or_default() += value.max(0.0);
    }
    by_type.values().copied().fold(0.0, f64::max).min(100.0) as f32
}

/// Kept between calls: CPU, disk and network are measured between two refreshes.
struct Meters {
    system: System,
    networks: Networks,
    at: Instant,
    gpu: Option<gpu::Counter>,
    icons: HashMap<String, Option<String>>,
}

static METERS: Mutex<Option<Meters>> = Mutex::new(None);

const MB: f32 = 1024.0 * 1024.0;

/// Bytes over the time since the last reading, per second; nothing on the first reading (pure).
pub(crate) fn per_second(bytes: u64, seconds: f64) -> f64 {
    if seconds <= 0.05 {
        0.0
    } else {
        bytes as f64 / seconds
    }
}

#[tauri::command]
pub fn task_snapshot(window: tauri::WebviewWindow) -> Result<TaskSnapshot, String> {
    crate::require_window(&window, &["island"])?;
    let mut guard = crate::lock_recovering(&METERS);
    let first = guard.is_none();
    let meters = guard.get_or_insert_with(|| Meters {
        system: System::new(),
        networks: Networks::new_with_refreshed_list(),
        at: Instant::now(),
        gpu: gpu::Counter::open(),
        icons: HashMap::new(),
    });
    let seconds = if first {
        0.0
    } else {
        meters.at.elapsed().as_secs_f64()
    };
    meters.at = Instant::now();
    let system = &mut meters.system;
    system.refresh_cpu_usage();
    system.refresh_memory();
    system.refresh_processes(ProcessesToUpdate::All, true);
    meters.networks.refresh(true);
    let disk: u64 = system
        .processes()
        .values()
        .map(|p| p.disk_usage().read_bytes + p.disk_usage().written_bytes)
        .sum();
    let (down, up) = meters.networks.values().fold((0u64, 0u64), |(d, u), n| {
        (d + n.received(), u + n.transmitted())
    });
    let rows = system
        .processes()
        .values()
        .map(|p| ProcessRow {
            name: p.name().to_string_lossy().into_owned(),
            exe: p.exe().map(|path| path.to_string_lossy().into_owned()).unwrap_or_default(),
            cpu: p.cpu_usage(),
            memory: p.memory(),
        })
        .collect();
    let icons = &mut meters.icons;
    let top = top_apps(rows, system.cpus().len())
        .into_iter()
        .map(|(mut app, exe)| {
            app.icon = icons.entry(exe.clone()).or_insert_with(|| crate::system::dock::icon_data_url(&exe)).clone();
            app
        })
        .collect();
    let gpu = meters.gpu.as_ref().and_then(|counter| counter.read()).map(|engines| gpu_percent(&engines));
    Ok(TaskSnapshot {
        cpu: system.global_cpu_usage(),
        ram_used_mb: system.used_memory() as f32 / MB,
        ram_total_mb: system.total_memory() as f32 / MB,
        disk_bps: per_second(disk, seconds),
        net_down_bps: per_second(down, seconds),
        net_up_bps: per_second(up, seconds),
        processes: system.processes().len(),
        uptime_s: System::uptime(),
        gpu: if first { None } else { gpu },
        top,
    })
}

/// The GPU engine counters Task Manager reads, through the Windows performance counter API.
#[cfg(windows)]
mod gpu {
    use windows::core::w;
    use windows::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
        PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_MORE_DATA,
    };

    pub struct Counter {
        query: isize,
        counter: isize,
    }

    impl Counter {
        pub fn open() -> Option<Self> {
            let mut query = 0;
            let mut counter = 0;
            // SAFETY: plain PDH calls with out-pointers to locals; the query is closed again on failure and in Drop.
            unsafe {
                if PdhOpenQueryW(None, 0, &mut query) != 0 {
                    return None;
                }
                if PdhAddEnglishCounterW(query, w!("\\GPU Engine(*)\\Utilization Percentage"), 0, &mut counter) != 0 {
                    PdhCloseQuery(query);
                    return None;
                }
                PdhCollectQueryData(query);
            }
            Some(Self { query, counter })
        }

        /// Every engine instance and its utilisation since the last read.
        pub fn read(&self) -> Option<Vec<(String, f64)>> {
            // SAFETY: the buffer is sized by PDH's own first call and u64-aligned for the item structs it holds.
            unsafe {
                if PdhCollectQueryData(self.query) != 0 {
                    return None;
                }
                let (mut size, mut count) = (0u32, 0u32);
                if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, None) != PDH_MORE_DATA {
                    return Some(Vec::new());
                }
                let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
                let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
                if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items)) != 0 {
                    return None;
                }
                Some(
                    std::slice::from_raw_parts(items, count as usize)
                        .iter()
                        .filter(|item| item.FmtValue.CStatus == 0)
                        .map(|item| (item.szName.to_string().unwrap_or_default(), item.FmtValue.Anonymous.doubleValue))
                        .collect(),
                )
            }
        }
    }

    impl Drop for Counter {
        fn drop(&mut self) {
            // SAFETY: the query was opened by `open` and is closed once.
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}

#[cfg(not(windows))]
mod gpu {
    pub struct Counter;
    impl Counter {
        pub fn open() -> Option<Self> {
            None
        }
        pub fn read(&self) -> Option<Vec<(String, f64)>> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_need_a_real_interval() {
        assert_eq!(per_second(1_000, 0.0), 0.0);
        assert_eq!(per_second(4_000, 2.0), 2_000.0);
    }

    #[test]
    fn gpu_load_is_the_busiest_engine_type() {
        let engines = [
            ("pid_1_luid_0x1_phys_0_eng_0_engtype_3D".to_string(), 30.0),
            ("pid_2_luid_0x1_phys_0_eng_0_engtype_3D".to_string(), 25.0),
            ("pid_2_luid_0x1_phys_0_eng_5_engtype_VideoDecode".to_string(), 40.0),
        ];
        assert_eq!(gpu_percent(&engines), 55.0);
        assert_eq!(gpu_percent(&[("x_engtype_3D".to_string(), 180.0)]), 100.0);
        assert_eq!(gpu_percent(&[]), 0.0);
    }

    #[test]
    fn top_apps_add_up_processes_and_skip_idle() {
        let row = |name: &str, cpu: f32, mb: u64| ProcessRow { name: name.into(), exe: format!("C:\\{name}"), cpu, memory: mb * 1024 * 1024 };
        let top = top_apps(vec![row("chrome.exe", 40.0, 500), row("chrome.exe", 40.0, 300), row("System Idle Process", 300.0, 0), row("code.exe", 60.0, 900), row("a.exe", 1.0, 10), row("b.exe", 0.0, 2000)], 4);
        let names: Vec<_> = top.iter().map(|(app, _)| app.name.as_str()).collect();
        assert_eq!(names, ["chrome", "code", "a"]);
        assert_eq!((top[0].0.cpu, top[0].0.ram_mb), (20.0, 800.0));
    }
}
