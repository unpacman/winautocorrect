//! Resource monitoring and dictionary memory governance.
//!
//! * [`ResourceProbe`] reports process/system memory (real Windows + Linux impls, mockable).
//! * [`Governor`] implements the user-configurable policy: optional "full dictionary in RAM",
//!   optional gradual scale-down when system memory use crosses a threshold, and reversible
//!   restore when pressure ends. It only ever resizes the *caches* of mounted dictionary packs;
//!   pack files on disk, built-in data and the user's learned vocabulary are never touched, so
//!   scaling down is lossless and reversible by construction.
//!
//! Everything is OFF by default (see `ResourceConfig`).

use ac_dictpack::{MultiPackManager, DEFAULT_CACHE_BUDGET_BYTES, MIN_BUDGET_BYTES};
use ac_storage::ResourceConfig;
use serde::{Deserialize, Serialize};

/// Point-in-time resource readings (privacy-safe: numbers only).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ResourceSnapshot {
    /// Resident (working-set) memory of this process.
    pub process_memory_bytes: u64,
    /// Total physical memory.
    pub system_total_bytes: u64,
    /// Physical memory currently in use, 0.0..=100.0.
    pub system_used_percent: f32,
    /// Open OS handles of this process (Windows) when available.
    pub handle_count: Option<u32>,
    /// Cumulative CPU time consumed by this process in milliseconds when available.
    pub process_cpu_ms: Option<u64>,
}

pub trait ResourceProbe: Send + Sync {
    fn snapshot(&self) -> Option<ResourceSnapshot>;
}

/// Real probe for the current platform (`None` readings where unsupported).
#[derive(Debug, Default)]
pub struct SystemProbe;

impl ResourceProbe for SystemProbe {
    fn snapshot(&self) -> Option<ResourceSnapshot> {
        system_snapshot()
    }
}

#[cfg(target_os = "linux")]
fn system_snapshot() -> Option<ResourceSnapshot> {
    fn kib(text: &str, key: &str) -> Option<u64> {
        text.lines()
            .find(|l| l.starts_with(key))?
            .split_whitespace()
            .nth(1)?
            .parse::<u64>()
            .ok()
    }
    let mem = std::fs::read_to_string("/proc/meminfo").ok()?;
    let total = kib(&mem, "MemTotal:")? * 1024;
    let avail = kib(&mem, "MemAvailable:")? * 1024;
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let rss = kib(&status, "VmRSS:").unwrap_or(0) * 1024;
    let used = total.saturating_sub(avail) as f64 / total.max(1) as f64 * 100.0;
    Some(ResourceSnapshot {
        process_memory_bytes: rss,
        system_total_bytes: total,
        system_used_percent: used as f32,
        handle_count: None,
        process_cpu_ms: None,
    })
}

#[cfg(windows)]
fn system_snapshot() -> Option<ResourceSnapshot> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessHandleCount, GetProcessTimes,
    };

    // SAFETY: all-zero is a valid initial `MEMORYSTATUSEX`; `dwLength` is set as required and the
    // struct is a valid out-pointer for the duration of the call.
    let (total, used_percent) = unsafe {
        let mut ms: MEMORYSTATUSEX = std::mem::zeroed();
        ms.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut ms) == 0 {
            return None;
        }
        (ms.ullTotalPhys, ms.dwMemoryLoad as f32)
    };
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle valid for this process; the counters
    // struct is zero-initialised with `cb` set to its exact size.
    let (rss, handles, cpu) = unsafe {
        let proc = GetCurrentProcess();
        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let rss = if GetProcessMemoryInfo(proc, &mut pmc, pmc.cb) != 0 {
            pmc.WorkingSetSize as u64
        } else {
            0
        };
        let mut h = 0u32;
        let handles = if GetProcessHandleCount(proc, &mut h) != 0 {
            Some(h)
        } else {
            None
        };
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut c, mut e, mut k, mut u) = (zero, zero, zero, zero);
        let cpu = if GetProcessTimes(proc, &mut c, &mut e, &mut k, &mut u) != 0 {
            let to100ns =
                |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
            Some((to100ns(k) + to100ns(u)) / 10_000)
        } else {
            None
        };
        (rss, handles, cpu)
    };
    Some(ResourceSnapshot {
        process_memory_bytes: rss,
        system_total_bytes: total,
        system_used_percent: used_percent,
        handle_count: handles,
        process_cpu_ms: cpu,
    })
}

#[cfg(not(any(target_os = "linux", windows)))]
fn system_snapshot() -> Option<ResourceSnapshot> {
    None
}

/// What the governor did on a tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GovernorAction {
    /// Nothing changed.
    Steady,
    /// Caches were reduced (pressure).
    ScaledDown,
    /// Caches were grown back (pressure ended).
    ScaledUp,
    /// Settings (RAM mode / auto-scale) changed and budgets were re-applied.
    Reconfigured,
}

/// Observable governor state for the CLI/GUI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GovernorReport {
    pub scale_permille: u32,
    pub pressured: bool,
    pub per_pack_budget_bytes: usize,
    pub cached_bytes: usize,
    pub full_ram_active: bool,
    pub scale_down_events: u64,
    pub scale_up_events: u64,
}

/// Pressure-driven cache governor. All state is runtime-only and derived from config + probe.
#[derive(Debug)]
pub struct Governor {
    scale_permille: u32,
    calm_ticks: u32,
    pressured: bool,
    applied: Option<(bool, bool, u8, u32)>,
    full_ram_active: bool,
    down_events: u64,
    up_events: u64,
}

/// Cache budget used while "full dictionary in RAM" is on: generous but bounded.
const FULL_RAM_FACTOR: usize = 8;
/// Pressure must stay below `threshold - HYSTERESIS` for `CALM_TICKS_TO_RESTORE` ticks.
const HYSTERESIS_PERCENT: f32 = 5.0;
const CALM_TICKS_TO_RESTORE: u32 = 2;

impl Default for Governor {
    fn default() -> Self {
        Self::new()
    }
}

impl Governor {
    pub fn new() -> Self {
        Self {
            scale_permille: 1000,
            calm_ticks: 0,
            pressured: false,
            applied: None,
            full_ram_active: false,
            down_events: 0,
            up_events: 0,
        }
    }

    fn base_budget(cfg: &ResourceConfig, packs: &MultiPackManager) -> usize {
        if cfg.load_full_dictionary_in_ram {
            (packs.total_uncompressed_bytes(false) * FULL_RAM_FACTOR)
                .max(DEFAULT_CACHE_BUDGET_BYTES)
        } else {
            DEFAULT_CACHE_BUDGET_BYTES
        }
    }

    fn floor_permille(cfg: &ResourceConfig, base: usize) -> u32 {
        let floor_bytes = (cfg.min_cache_kib as usize * 1024).max(MIN_BUDGET_BYTES);
        ((floor_bytes * 1000) / base.max(1)).clamp(1, 1000) as u32
    }

    /// Per-pack budget at the current scale; the byte floor is enforced exactly (no rounding).
    fn budget_for(&self, cfg: &ResourceConfig, base: usize) -> usize {
        let floor_bytes = (cfg.min_cache_kib as usize * 1024).max(MIN_BUDGET_BYTES);
        ((base as u128 * u128::from(self.scale_permille) / 1000) as usize).max(floor_bytes)
    }

    fn apply(&mut self, cfg: &ResourceConfig, packs: &MultiPackManager) {
        let base = Self::base_budget(cfg, packs);
        let budget = self.budget_for(cfg, base);
        packs.set_budget_all(budget);
        let full = cfg.load_full_dictionary_in_ram && self.scale_permille == 1000;
        if full && !self.full_ram_active {
            let _ = packs.warm_all(false);
        }
        self.full_ram_active = full;
    }

    /// One governor step. `probe` is only consulted when auto scale-down is enabled.
    pub fn tick(
        &mut self,
        cfg: &ResourceConfig,
        packs: &MultiPackManager,
        probe: &dyn ResourceProbe,
    ) -> GovernorAction {
        let key = (
            cfg.load_full_dictionary_in_ram,
            cfg.auto_scale_down,
            cfg.memory_threshold_percent,
            cfg.min_cache_kib,
        );
        let mut action = GovernorAction::Steady;
        if self.applied != Some(key) {
            self.applied = Some(key);
            self.scale_permille = 1000;
            self.calm_ticks = 0;
            self.pressured = false;
            self.apply(cfg, packs);
            action = GovernorAction::Reconfigured;
        }
        if !cfg.auto_scale_down {
            return action;
        }
        let Some(snap) = probe.snapshot() else {
            return action;
        };
        let used = snap.system_used_percent;
        let threshold = f32::from(cfg.memory_threshold_percent);
        let base = Self::base_budget(cfg, packs);
        let floor = Self::floor_permille(cfg, base);
        if used >= threshold {
            self.calm_ticks = 0;
            self.pressured = true;
            if self.scale_permille > floor {
                // Gradual: halve per tick, never below the floor.
                self.scale_permille = (self.scale_permille / 2).max(floor);
                self.down_events += 1;
                self.apply(cfg, packs);
                return GovernorAction::ScaledDown;
            }
        } else if used <= threshold - HYSTERESIS_PERCENT {
            self.calm_ticks += 1;
            if self.scale_permille < 1000 && self.calm_ticks >= CALM_TICKS_TO_RESTORE {
                self.calm_ticks = 0;
                self.scale_permille = (self.scale_permille * 2).min(1000);
                if self.scale_permille == 1000 {
                    self.pressured = false;
                }
                self.up_events += 1;
                self.apply(cfg, packs);
                return GovernorAction::ScaledUp;
            }
        } else {
            self.calm_ticks = 0;
        }
        action
    }

    pub fn report(&self, cfg: &ResourceConfig, packs: &MultiPackManager) -> GovernorReport {
        let base = Self::base_budget(cfg, packs);
        GovernorReport {
            scale_permille: self.scale_permille,
            pressured: self.pressured,
            per_pack_budget_bytes: self.budget_for(cfg, base),
            cached_bytes: packs.total_cached_bytes(),
            full_ram_active: self.full_ram_active,
            scale_down_events: self.down_events,
            scale_up_events: self.up_events,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;
    use std::path::PathBuf;

    struct Mock(Mutex<f32>);
    impl Mock {
        fn set(&self, v: f32) {
            *self.0.lock() = v;
        }
    }
    impl ResourceProbe for Mock {
        fn snapshot(&self) -> Option<ResourceSnapshot> {
            Some(ResourceSnapshot {
                system_used_percent: *self.0.lock(),
                system_total_bytes: 16 << 30,
                ..Default::default()
            })
        }
    }

    fn shipped(lang: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../Dictionaries/Languages")
            .join(format!("{lang}.acpack"))
    }

    fn packs() -> MultiPackManager {
        let m = MultiPackManager::new();
        m.mount(shipped("en-US"), DEFAULT_CACHE_BUDGET_BYTES)
            .expect("mount");
        m.mount(shipped("hi-Latn"), DEFAULT_CACHE_BUDGET_BYTES)
            .expect("mount");
        m
    }

    fn cfg(full: bool, auto: bool) -> ResourceConfig {
        ResourceConfig {
            load_full_dictionary_in_ram: full,
            auto_scale_down: auto,
            memory_threshold_percent: 75,
            min_cache_kib: 64,
        }
    }

    #[test]
    fn everything_is_off_by_default_and_changes_nothing() {
        let c = ResourceConfig::default();
        assert!(!c.load_full_dictionary_in_ram && !c.auto_scale_down);
        assert_eq!(c.memory_threshold_percent, 75);
        let m = packs();
        let probe = Mock(Mutex::new(99.0)); // extreme pressure, but auto scale-down is off
        let mut g = Governor::new();
        g.tick(&c, &m, &probe);
        assert_eq!(g.tick(&c, &m, &probe), GovernorAction::Steady);
        assert_eq!(g.report(&c, &m).scale_permille, 1000);
    }

    #[test]
    fn full_ram_mode_loads_everything_and_toggles_off_again() {
        let m = packs();
        let probe = Mock(Mutex::new(10.0));
        let mut g = Governor::new();
        assert_eq!(
            g.tick(&cfg(true, false), &m, &probe),
            GovernorAction::Reconfigured
        );
        let r = g.report(&cfg(true, false), &m);
        assert!(r.full_ram_active && r.cached_bytes > 3_000_000, "{r:?}");
        g.tick(&cfg(false, false), &m, &probe);
        assert!(!g.report(&cfg(false, false), &m).full_ram_active);
    }

    #[test]
    fn pressure_scales_down_gradually_floors_and_restores_with_hysteresis() {
        let m = packs();
        let probe = Mock(Mutex::new(50.0));
        let c = cfg(true, true);
        let mut g = Governor::new();
        g.tick(&c, &m, &probe);
        let full_cached = g.report(&c, &m).cached_bytes;
        assert!(full_cached > 3_000_000);

        probe.set(90.0); // above the 75 % threshold
        let mut budgets = vec![g.report(&c, &m).per_pack_budget_bytes];
        for _ in 0..20 {
            g.tick(&c, &m, &probe);
            budgets.push(g.report(&c, &m).per_pack_budget_bytes);
        }
        // gradual (monotonic decrease), reaches the floor, never below it
        assert!(budgets.windows(2).all(|w| w[1] <= w[0]), "{budgets:?}");
        let floor = 64 * 1024;
        assert_eq!(*budgets.last().expect("b"), floor, "{budgets:?}");
        let r = g.report(&c, &m);
        assert!(r.pressured && !r.full_ram_active);
        assert!(r.cached_bytes <= 2 * floor, "{r:?}");

        // lookups still correct (data on disk untouched)
        assert!(m.is_valid_in_any_pack("information"));
        assert!(m.lookup_rule_in_packs("recieve").is_some());

        // inside the hysteresis band (71..75): no restore
        probe.set(72.0);
        for _ in 0..5 {
            g.tick(&c, &m, &probe);
        }
        assert!(g.report(&c, &m).pressured);

        // calm (<= 70): restores gradually and completely
        probe.set(40.0);
        let mut last = g.report(&c, &m).per_pack_budget_bytes;
        let mut grew = false;
        for _ in 0..40 {
            g.tick(&c, &m, &probe);
            let b = g.report(&c, &m).per_pack_budget_bytes;
            assert!(b >= last, "restore must be monotonic");
            grew |= b > last;
            last = b;
        }
        let r = g.report(&c, &m);
        assert!(
            grew && !r.pressured && r.scale_permille == 1000 && r.full_ram_active,
            "{r:?}"
        );
        assert!(
            r.cached_bytes > 3_000_000,
            "full RAM mode must be restored: {r:?}"
        );
        assert!(r.scale_down_events > 0 && r.scale_up_events > 0);
    }

    #[test]
    fn unsupported_probe_never_scales() {
        struct None_;
        impl ResourceProbe for None_ {
            fn snapshot(&self) -> Option<ResourceSnapshot> {
                None
            }
        }
        let m = packs();
        let mut g = Governor::new();
        let c = cfg(false, true);
        g.tick(&c, &m, &None_);
        assert_eq!(g.tick(&c, &m, &None_), GovernorAction::Steady);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn system_probe_reports_sane_numbers() {
        let s = SystemProbe.snapshot().expect("probe");
        assert!(s.system_total_bytes > 0 && s.process_memory_bytes > 0);
        assert!((0.0..=100.0).contains(&s.system_used_percent));
    }
}
