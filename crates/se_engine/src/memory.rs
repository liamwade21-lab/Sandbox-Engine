//! SE's memory settings (main-def.cfg `Memory`) and its memory report in the log (seMemoryManager,
//! FUN_14030b0e0 and FUN_14030aae0).
//!
//! The cache sizes drive the port's matching caches: `CacheSizeSolarSystems` the generated
//! planetary systems kept in the catalog (system.rs, least recently entered dropped first),
//! `CacheSizeLandNode` the terrain nodes of all planets together (terrain.rs, least recently used
//! first; hidden cached patches are `Disabled`), `CacheSizeStarNode` and `CacheSizeGalNode` the procedural star and galaxy octree nodes
//! (procstars.rs, procgalaxies.rs), `CacheSizeGalSysModels` the generated star clusters and nebulae
//! of galaxies (procsystems.rs) and `CacheSizeAtmoModels` the atmosphere models (atmosphere.rs).
//!
//! The selected Vulkan heap budget limits residency in addition to the configured cache sizes.
//! RAM caps remain informational. The port stores individual files instead of a land texture array.
//! Not ported: the
//! `CacheSize*ModelsVRAM` minimums. `CacheSizeGalModels` sets how many galaxy models stay resident
//! (galaxies.rs); the nebula models are a fixed few (nebulae.rs `max_models`).

use bevy::prelude::*;

use crate::config::EngineConfig;

pub struct MemoryPlugin;

impl Plugin for MemoryPlugin {
    fn build(&self, app: &mut App) {
        let limits = app.world().get_resource::<EngineConfig>().map(MemoryLimits::load).unwrap_or_default();
        app.insert_resource(limits)
            .add_systems(PreStartup, configure_video_memory)
            .add_systems(Startup, size_atmosphere_cache);
    }
}

/// Device-local memory usable by this process, in MiB. The renderer is created before PreStartup.
/// Keep the same limits for workers, the main world and the separate render world.
pub(crate) static GPU_BUDGET: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

pub fn gpu_budget_mb() -> u64 {
    GPU_BUDGET.get().copied().unwrap_or(4096)
}

/// Limit one temporary RGBA16F volume target to 1/128 of usable VRAM, at most
/// 64 MiB. At most two nebulae and one accretion disk can request a target.
/// Larger views still render directly at the scene resolution.
pub(crate) fn volume_target_fits(size: UVec2, budget_mb: u64) -> bool {
    let limit = budget_mb.min(8192) * 1024 * 1024 / 128;
    u64::from(size.x) * u64::from(size.y) <= limit / 8
}

/// Query the adapter Bevy actually chose. A registry scan can pick a different card, or one
/// that is no longer installed. Integrated GPUs also share their heap with the CPU.
fn vulkan_memory(adapter: &bevy::render::renderer::RenderAdapter) -> Option<(u64, u64)> {
    use ash::vk;
    // SAFETY: the adapter guard keeps both the physical device and instance alive. Only
    // read-only property queries are made and no Vulkan handles escape this scope.
    let raw = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }?;
    let instance = raw.shared_instance().raw_instance();
    let device = raw.raw_physical_device();
    let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceMemoryProperties2::default();
    if raw.physical_device_capabilities().supports_extension(ash::ext::memory_budget::NAME) {
        properties = properties.push_next(&mut budget);
    }
    // SAFETY: same live instance/device, valid output chain, optional extension checked above.
    unsafe { instance.get_physical_device_memory_properties2(device, &mut properties) };
    let heaps = properties.memory_properties;
    let (i, heap) = heaps.memory_heaps[..heaps.memory_heap_count as usize]
        .iter().enumerate()
        .filter(|(_, h)| h.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
        .max_by_key(|(_, h)| h.size)?;
    let size = heap.size >> 20;
    let allowed = budget.heap_budget[i] >> 20;
    (size > 0).then_some((size, if allowed > 0 { allowed.min(size) } else { size }))
}

fn video_budget(physical: u64, allowed: u64, shared: bool, limits: &MemoryLimits, cap: Option<u64>) -> u64 {
    let mut mb = physical.min(allowed);
    if shared {
        mb = mb.min(3072);
    }
    if limits.video_strategy == 0 && limits.video_size_mb > 0 {
        mb = mb.min(limits.video_size_mb);
    }
    mb.saturating_sub(limits.video_reserved_mb).min(cap.unwrap_or(u64::MAX))
}

/// A recovered launch saves the minimum preset. Keep its small caches on
/// subsequent launches until the player changes presets or graphics devices.
fn minimum_profile(text: &str, gpu: &str) -> bool {
    let doc = se_core::sc::parse(text);
    doc.sub("Graphics").is_some_and(|g| g.str("GPU") == Some(gpu)
        && g.str("Preset").is_some_and(|name| name.eq_ignore_ascii_case("Potato")))
}

fn configure_video_memory(adapter: Option<Res<bevy::render::renderer::RenderAdapter>>, cfg: Res<EngineConfig>, mut limits: ResMut<MemoryLimits>) {
    let device = adapter.as_deref().and_then(vulkan_memory);
    let (physical, allowed) = device.unwrap_or((3072, 3072));
    let info = adapter.as_ref().map(|a| a.get_info());
    let shared = info.as_ref().is_some_and(|a| a.device_type != wgpu::DeviceType::DiscreteGpu);
    let cap = std::env::var("SE_VRAM_MB").ok().and_then(|s| s.parse::<u64>().ok()).filter(|n| *n > 0);
    let small = cfg.safe_gpu || (!crate::settings::scripted(&cfg)
        && info.as_ref().is_some_and(|a| std::fs::read_to_string(crate::settings::user_file("settings.cfg"))
            .is_ok_and(|text| minimum_profile(&text, &a.name))));
    let cap = if small { Some(cap.unwrap_or(1536).min(1536)) } else { cap };
    let mb = video_budget(physical, allowed, shared, &limits, cap);
    GPU_BUDGET.set(mb).ok();
    let (land, stars, galaxies, atmospheres) = match mb {
        ..=2560 => (960, 2304, 1024, 3),
        ..=4096 => (1800, 4096, 2048, 5),
        ..=6144 => (3000, 8192, 4096, 9),
        _ => (PORT_LAND_NODES, 50000, 10000, 20),
    };
    if std::env::var_os("SE_LAND_NODES").is_none() {
        limits.land_nodes = limits.land_nodes.min(land);
    }
    limits.star_nodes = limits.star_nodes.min(stars);
    limits.gal_nodes = limits.gal_nodes.min(galaxies);
    limits.atmo_models = if limits.atmo_models == 0 { atmospheres } else { limits.atmo_models.min(atmospheres) };
    // Keep the original SE config report separate from the limits we actually apply.
    for line in limits.report(ram_mb(), device.map(|(size, _)| size)) {
        info!("{line}");
    }
    if device.is_none() {
        warn!("Could not query the Vulkan heap. Using a conservative memory profile.");
    }
    info!("Vulkan local memory {physical} MiB, driver budget {allowed} MiB, shared {shared}, cache profile {mb} MiB (terrain {}, stars {}, atmospheres {})",
        limits.land_nodes, limits.star_nodes, limits.atmo_models);
}

fn size_atmosphere_cache(limits: Res<MemoryLimits>, cfg: Res<EngineConfig>, cache: Option<ResMut<crate::atmosphere::AtmosphereCache>>) {
    if let Some(mut c) = cache {
        c.set_cap(limits.atmo_models);
        // main-def.cfg `AtmoAnalyticTransm` (true): how SE generates a model without an .atm file.
        let analytic = std::fs::read_to_string(cfg.se_path.join("config/main-def.cfg"))
            .ok()
            .and_then(|t| se_core::sc::parse(&t).find_deep("AtmoAnalyticTransm").and_then(|i| i.args.first().and_then(|a| a.as_bool())))
            .unwrap_or(true);
        c.set_analytic_transm(analytic);
    }
}

/// The most terrain nodes the port keeps, whatever `CacheSizeLandNode` says (SE's main-def.cfg: 10000,
/// "at least 4000 for LOD 0, 10000 for LOD 1"). Each of the port's nodes holds about six GPU buffers,
/// four bind groups and a texture (its materials' uniforms, its normal map), and wgpu's work for
/// every command buffer (its resource tracking) grows with the GPU objects ever alive at once: with 10000 nodes kept
/// (60000 buffers) a planet's same view took 16 ms after some minutes of flying about against 9.5 ms at
/// first, with 4000 at most 11.8 ms (the user's 2026-11-04 report: "the more time you play, the worse
/// the performance gets"). Only nodes unused for a while are dropped, so a view needing more keeps them.
pub const PORT_LAND_NODES: usize = 4000;

/// main-def.cfg `Memory`.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct MemoryLimits {
    /// `VideoMemoryStrategy`: 0 the VRAM limit is `VideoMemorySize`, 1 the larger of it and the
    /// physical VRAM, 2 the free VRAM (NVidia only).
    pub video_strategy: u8,
    /// `VideoMemorySize` and `VideoMemoryReserved` (MB).
    pub video_size_mb: u64,
    pub video_reserved_mb: u64,
    /// `RAMSizeMax` (MB) and `RAMSizeMaxPercentage` (of the physical RAM).
    pub ram_max_mb: u64,
    pub ram_max_percent: u64,
    /// `CacheSizeSolarSystems`: planetary systems kept in memory.
    pub solar_systems: usize,
    /// `CacheSizeLandNode`, `CacheSizeStarNode`, `CacheSizeGalNode`: octree / quadtree nodes kept.
    pub land_nodes: usize,
    pub star_nodes: usize,
    pub gal_nodes: usize,
    /// `CacheSizeGalSysModels`: galaxy subsystems (their star clusters and nebulae) kept.
    pub gal_sys_models: usize,
    /// `CacheSizeAtmoModels`: atmosphere models kept (0: no limit).
    pub atmo_models: usize,
}

impl Default for MemoryLimits {
    /// main-def.cfg's values.
    fn default() -> Self {
        Self {
            video_strategy: 1,
            video_size_mb: 3072,
            video_reserved_mb: 50,
            ram_max_mb: 8192,
            ram_max_percent: 85,
            solar_systems: 64,
            land_nodes: 10000,
            star_nodes: 50000,
            gal_nodes: 10000,
            gal_sys_models: 32,
            atmo_models: 0,
        }
    }
}

impl MemoryLimits {
    /// Reads the `Memory` block of SE's main-def.cfg text; missing keys keep SE's defaults. The node
    /// caches' 0 ("auto") keeps the default too (SE's automatic sizes are not decoded).
    pub fn from_main_def(text: &str) -> Self {
        let doc = se_core::sc::parse(text);
        let d = Self::default();
        let num = |k: &str| doc.find_deep(k).and_then(|i| i.f64()).filter(|v| *v >= 0.0);
        let int = |k: &str, def: u64| num(k).map_or(def, |v| v as u64);
        let nodes = |k: &str, def: usize| num(k).filter(|v| *v >= 1.0).map_or(def, |v| v as usize);
        Self {
            video_strategy: int("VideoMemoryStrategy", d.video_strategy as u64).min(2) as u8,
            video_size_mb: int("VideoMemorySize", d.video_size_mb),
            video_reserved_mb: int("VideoMemoryReserved", d.video_reserved_mb),
            ram_max_mb: int("RAMSizeMax", d.ram_max_mb),
            ram_max_percent: int("RAMSizeMaxPercentage", d.ram_max_percent).min(100),
            solar_systems: nodes("CacheSizeSolarSystems", d.solar_systems),
            land_nodes: nodes("CacheSizeLandNode", d.land_nodes),
            star_nodes: nodes("CacheSizeStarNode", d.star_nodes),
            gal_nodes: nodes("CacheSizeGalNode", d.gal_nodes),
            gal_sys_models: nodes("CacheSizeGalSysModels", d.gal_sys_models),
            atmo_models: int("CacheSizeAtmoModels", d.atmo_models as u64) as usize,
        }
    }

    pub fn load(cfg: &EngineConfig) -> Self {
        let mut m = std::fs::read_to_string(cfg.se_path.join("config/main-def.cfg")).map_or_else(|_| Self::default(), |t| Self::from_main_def(&t));
        // The port keeps at most PORT_LAND_NODES terrain nodes (`SE_LAND_NODES` overrides it, for tests).
        m.land_nodes = m.land_nodes.min(PORT_LAND_NODES);
        if let Some(n) = std::env::var("SE_LAND_NODES").ok().and_then(|v| v.trim().parse().ok()) {
            m.land_nodes = n;
        }
        m
    }

    /// SE's "Max SE RAM" (MB): `RAMSizeMaxPercentage` of the physical RAM, at most `RAMSizeMax`.
    pub fn max_ram_mb(&self, total_mb: u64) -> u64 {
        (total_mb * self.ram_max_percent / 100).min(self.ram_max_mb)
    }

    /// SE's "Max SE VRAM" (MB) and whether the config forced it: strategy 0 takes `VideoMemorySize`,
    /// the others the larger of it and the physical VRAM when that is known.
    pub fn max_vram_mb(&self, physical_mb: Option<u64>) -> (u64, bool) {
        match physical_mb {
            Some(p) if self.video_strategy != 0 && p > 0 => (p.max(self.video_size_mb), false),
            _ => (self.video_size_mb, self.video_strategy == 0),
        }
    }

    /// SE's memory report, line by line (FUN_14030b0e0, FUN_14030aae0).
    pub fn report(&self, ram: Option<(u64, u64)>, vram_mb: Option<u64>) -> Vec<String> {
        let mut out = Vec::new();
        if let Some((total, avail)) = ram {
            out.push(format!("Total      RAM: {total} Mb"));
            out.push(format!("Available  RAM: {avail} Mb"));
            out.push(format!("Max SE     RAM: {} Mb", self.max_ram_mb(total)));
        }
        out.push(match vram_mb {
            Some(v) => format!("Physical  VRAM: {v} Mb"),
            None => "Physical  VRAM: UNSUPPORTED".to_string(),
        });
        // SE asks the driver for the free VRAM only with strategy 2 (GL_NVX_gpu_memory_info); the
        // port has no such query.
        out.push(format!("Available VRAM: {}", if self.video_strategy == 2 { "UNSUPPORTED" } else { "DISABLED" }));
        let (max, forced) = self.max_vram_mb(vram_mb);
        out.push(format!("Max SE    VRAM: {max} Mb {}", if forced { "(forced by config)" } else { "(max of physical and config)" }));
        out.push(format!("System OS VRAM: {} Mb (from config)", self.video_reserved_mb));
        out
    }
}

/// The entries a cache of `len` entries drops to get back to `cap`: the least recently used
/// (`last_used`, larger is later) of those that may go.
pub fn lru_victims<K>(len: usize, cap: usize, entries: impl Iterator<Item = (K, u64)>) -> Vec<K> {
    if len <= cap {
        return Vec::new();
    }
    let mut v: Vec<(K, u64)> = entries.collect();
    v.sort_by_key(|e| e.1);
    v.into_iter().take(len - cap).map(|e| e.0).collect()
}

/// Physical RAM: total and available (MB), as SE reads them (GlobalMemoryStatusEx).
#[cfg(windows)]
fn ram_mb() -> Option<(u64, u64)> {
    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
    }
    let mut m = MemoryStatusEx {
        length: std::mem::size_of::<MemoryStatusEx>() as u32,
        memory_load: 0,
        total_phys: 0,
        avail_phys: 0,
        total_page_file: 0,
        avail_page_file: 0,
        total_virtual: 0,
        avail_virtual: 0,
        avail_extended_virtual: 0,
    };
    // SAFETY: `m` is a MEMORYSTATUSEX with its length set, which is all the call writes to.
    let ok = unsafe { GlobalMemoryStatusEx(&mut m) } != 0;
    ok.then_some((m.total_phys >> 20, m.avail_phys >> 20))
}

#[cfg(not(windows))]
fn ram_mb() -> Option<(u64, u64)> {
    None
}

/// The port's own memory (MB): its working set and its private (committed) bytes
/// (K32GetProcessMemoryInfo), for perf.rs.
#[cfg(windows)]
pub fn process_mb() -> Option<(u64, u64)> {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        quota_peak_paged: usize,
        quota_paged: usize,
        quota_peak_nonpaged: usize,
        quota_nonpaged: usize,
        pagefile: usize,
        peak_pagefile: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
    }
    let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Default::default() };
    // SAFETY: `c` is a PROCESS_MEMORY_COUNTERS with its size set; the pseudo handle needs no closing.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) } != 0;
    ok.then_some(((c.working_set >> 20) as u64, (c.pagefile >> 20) as u64))
}

#[cfg(not(windows))]
pub fn process_mb() -> Option<(u64, u64)> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn minimum_profile_follows_the_saved_device_and_preset() {
        let file = "Graphics\n{\n    GPU \"Adapter A\"\n    Preset \"Potato\"\n}\n";
        assert!(super::minimum_profile(file, "Adapter A"));
        assert!(!super::minimum_profile(file, "Adapter B"));
        assert!(!super::minimum_profile(&file.replace("Potato", "High"), "Adapter A"));
    }

    #[test]
    fn budget_never_assumes_the_config_minimum_is_real() {
        let mut m = super::MemoryLimits::default();
        assert_eq!(super::video_budget(2048, 1760, false, &m, None), 1710);
        assert_eq!(super::video_budget(12288, 10000, true, &m, None), 3022);
        assert_eq!(super::video_budget(8192, 10600, false, &m, Some(2048)), 2048);
        m.video_strategy = 0;
        assert_eq!(super::video_budget(8192, 7000, false, &m, None), 3022);
        assert_eq!(super::video_budget(1024, 900, false, &m, Some(8192)), 850);
    }

    use super::*;

    #[test]
    fn reads_main_def_and_reports_like_se() {
        let m = MemoryLimits::from_main_def(
            "Memory\n{\n\tVideoMemoryStrategy 0\n\tVideoMemorySize 4096\n\tRAMSizeMax 4000\n\tCacheSizeSolarSystems 8\n\tCacheSizeLandNode 0\n\tCacheSizeAtmoModels 12\n}\n",
        );
        assert_eq!((m.video_strategy, m.video_size_mb, m.ram_max_mb, m.solar_systems), (0, 4096, 4000, 8));
        // 0 ("auto") keeps the default node cache.
        assert_eq!((m.land_nodes, m.atmo_models, m.star_nodes), (10000, 12, 50000));
        assert_eq!(MemoryLimits::from_main_def(""), MemoryLimits::default());
        let d = MemoryLimits::default();
        // 85% of 16 GB is above RAMSizeMax 8192.
        assert_eq!(d.max_ram_mb(16303), 8192);
        assert_eq!(d.max_ram_mb(8000), 6800);
        assert_eq!(d.max_vram_mb(Some(16303)), (16303, false));
        assert_eq!(d.max_vram_mb(Some(2048)), (3072, false));
        assert_eq!(m.max_vram_mb(Some(16303)), (4096, true));
        let r = d.report(Some((16303, 9000)), Some(16303));
        assert_eq!(r[0], "Total      RAM: 16303 Mb");
        assert_eq!(r[2], "Max SE     RAM: 8192 Mb");
        assert_eq!(r[4], "Available VRAM: DISABLED");
        assert_eq!(r[5], "Max SE    VRAM: 16303 Mb (max of physical and config)");
        assert_eq!(r[6], "System OS VRAM: 50 Mb (from config)");
    }

    #[test]
    fn lru_drops_the_oldest() {
        let e = [("a", 5), ("b", 1), ("c", 9), ("d", 3)];
        assert_eq!(lru_victims(6, 4, e.into_iter()), vec!["b", "d"]);
        assert!(lru_victims(4, 4, e.into_iter()).is_empty());
        // Only what may go is dropped, even when that leaves the cache over its size.
        assert_eq!(lru_victims(10, 4, e.into_iter()).len(), 4);
    }
}
