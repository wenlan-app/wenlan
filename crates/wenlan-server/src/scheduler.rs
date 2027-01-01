// SPDX-License-Identifier: Apache-2.0
//! Event-driven steep scheduler.
//!
//! Owns all steep scheduling: BurstEnd (per-agent adaptive gap), Idle (automatic
//! recap batching after 10 minutes without Wenlan writes), Daily
//! (first-wake-after-24h), and Backstop (6-hour safety net).
//! Replaces the former steep loop in main.rs.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

use crate::host_activity::{sample_host_activity, sample_low_battery, HostActivitySnapshot};
use crate::state::SharedState;

mod ambient;
use ambient::*;
mod ambient_admin;
pub(crate) use ambient_admin::{
    ambient_status, force_ambient_sweep, AmbientGateSnapshot, AmbientStatusReport,
    AmbientSweepReport,
};
mod import_priority;
use import_priority::*;

/// 30-minute ceiling for adaptive gap — matches ACTIVITY_GAP_SECS in wenlan-core.
const BURST_GAP_CEILING: Duration = Duration::from_secs(1800);
/// 5-minute floor — prevents premature firing on fast writers.
const BURST_GAP_FLOOR: Duration = Duration::from_secs(300);
/// Minimum writes to qualify as a recap-worthy burst.
const MIN_BURST_WRITES: usize = 3;
/// Wenlan-write batching threshold for the automatic Idle recap trigger.
/// This is not an OS foreground-idle signal or an ambient-enrichment gate.
const AUTOMATIC_BATCH_IDLE_THRESHOLD: Duration = Duration::from_secs(600);
/// Backstop interval — safety net fires all phases.
const BACKSTOP_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// Daily interval — first quiet turn after 24 hours.
const DAILY_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Poll interval — how often the scheduler checks trigger conditions.
const POLL_INTERVAL: Duration = Duration::from_secs(30);
/// Time without keyboard, mouse, or tablet input before heavy background work
/// may start (UX-QUIET-1). Unlike Wenlan write recency, this is a real OS
/// foreground-activity signal. Three minutes is BOINC's default
/// (`idle_time_to_run = 3` in lib/prefs.cpp), whose GPU work, like a local
/// model here, waits while the computer is in use.
const FOREGROUND_INPUT_IDLE_THRESHOLD: Duration = Duration::from_secs(180);
/// Initial delay — lets on-device model warm up before first backstop.
const INITIAL_DELAY: Duration = Duration::from_secs(60);
const DERIVED_RECEIPT_SWEEP_INTERVAL: Duration = Duration::from_secs(30 * 60);
const ENRICHMENT_SWEEP_INTERVAL: Duration = Duration::from_secs(30 * 60);
const RECONCILE_SWEEP_INTERVAL: Duration = Duration::from_secs(30 * 60);
const CITATION_SWEEP_INTERVAL: Duration = Duration::from_secs(30 * 60);
const EDGE_GROUNDING_SWEEP_INTERVAL: Duration = Duration::from_secs(30 * 60);
const CODE_BASIS_RECHECK_SWEEP_INTERVAL: Duration = Duration::from_secs(30 * 60);
/// Changed code basis rows one recheck slice asks the model about; also the
/// slice's model-call budget.
const CODE_BASIS_RECHECK_ROWS_PER_SLICE: usize = 3;
/// Daily cadence for the detected-entity idle-archive housekeeping sweep
/// (#708). The rule is measured in days, so a finer cadence would only find
/// the same rows again; a selected (non-empty) sweep stays due regardless.
const ENTITY_IDLE_ARCHIVE_SWEEP_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Rows one idle-archive sweep may archive before yielding the turn.
const ENTITY_IDLE_ARCHIVE_SWEEP_LIMIT: usize = 500;
const GIB: u64 = 1024 * 1024 * 1024;
/// Target-Mac calibration observed up to 1.59 GiB of additional process RSS
/// during one on-device ambient inference. Round up so background work never
/// consumes the ordinary foreground memory reserve.
const ON_DEVICE_INFERENCE_HEADROOM_BYTES: u64 = 2 * GIB;
const AUTOMATIC_STEEP_PHASE_CURSOR_PREFIX: &str = "automatic_steep_phase_cursor_v1";
const AUTOMATIC_MAINTENANCE_STAGE_CURSOR_KEY: &str = "automatic_maintenance_stage_cursor_v1";

#[derive(Debug, Clone, Copy)]
struct ResourceSnapshot {
    cpu_usage_percent: f32,
    available_memory_bytes: u64,
    total_memory_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResourceBlockReason {
    Warming,
    Unavailable,
    CpuBusy,
    MemoryPressure,
    ForegroundActive,
    HostActivityUnavailable,
    ThermalPressure,
    /// A laptop on battery below `LOW_BATTERY_PERCENT`, with a route that
    /// runs its model on this computer (UX-QUIET-1).
    LowBattery,
}

#[derive(Debug, Clone, Copy)]
struct ResourcePolicy {
    max_cpu_usage_percent: f32,
    min_available_memory_bytes: u64,
    min_available_memory_percent: u64,
    additional_memory_headroom_bytes: u64,
    idle_samples_required: u8,
}

impl ResourcePolicy {
    const fn conservative() -> Self {
        Self {
            max_cpu_usage_percent: 20.0,
            min_available_memory_bytes: 2 * GIB,
            min_available_memory_percent: 15,
            additional_memory_headroom_bytes: 0,
            idle_samples_required: 2,
        }
    }

    const fn with_additional_memory_headroom(mut self, bytes: u64) -> Self {
        self.additional_memory_headroom_bytes = bytes;
        self
    }

    fn block_reason(self, snapshot: ResourceSnapshot) -> Option<ResourceBlockReason> {
        if !snapshot.cpu_usage_percent.is_finite() || snapshot.total_memory_bytes == 0 {
            return Some(ResourceBlockReason::Unavailable);
        }
        let ratio_floor = snapshot
            .total_memory_bytes
            .saturating_mul(self.min_available_memory_percent)
            / 100;
        let memory_floor = self
            .min_available_memory_bytes
            .max(ratio_floor)
            .saturating_add(self.additional_memory_headroom_bytes);
        if snapshot.available_memory_bytes < memory_floor {
            return Some(ResourceBlockReason::MemoryPressure);
        }
        if snapshot.cpu_usage_percent > self.max_cpu_usage_percent {
            return Some(ResourceBlockReason::CpuBusy);
        }
        None
    }
}

fn host_activity_block_reason(snapshot: HostActivitySnapshot) -> Option<ResourceBlockReason> {
    match snapshot {
        #[cfg(any(not(target_os = "macos"), test))]
        HostActivitySnapshot::Unsupported => None,
        HostActivitySnapshot::Unavailable => Some(ResourceBlockReason::HostActivityUnavailable),
        HostActivitySnapshot::Observed { thermal_state, .. } if thermal_state != 0 => {
            Some(ResourceBlockReason::ThermalPressure)
        }
        HostActivitySnapshot::Observed { idle_for, .. }
            if idle_for < FOREGROUND_INPUT_IDLE_THRESHOLD =>
        {
            Some(ResourceBlockReason::ForegroundActive)
        }
        HostActivitySnapshot::Observed { .. } => None,
    }
}

#[derive(Debug, Default)]
struct ResourceAdmission {
    consecutive_idle_samples: u8,
}

impl ResourceAdmission {
    fn observe(&mut self, snapshot: ResourceSnapshot, policy: ResourcePolicy) -> bool {
        if policy.block_reason(snapshot).is_some() {
            self.consecutive_idle_samples = 0;
            return false;
        }
        self.consecutive_idle_samples = self.consecutive_idle_samples.saturating_add(1);
        self.consecutive_idle_samples >= policy.idle_samples_required
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rb01ProfileBlockReason {
    ResourceUnavailable,
    ThermalUnavailable,
    ThermalPressure,
    CpuBusy,
    MemoryPressure,
    Warming,
}

#[cfg(test)]
const RB01_PROFILE_ADMISSION_MAX_SAMPLES: usize = 4;

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rb01ProfileSampleAction {
    Retry,
    Admit,
    Fail(Rb01ProfileBlockReason),
}

#[cfg(test)]
#[derive(Debug, Default)]
struct Rb01ProfileAdmission {
    resources: ResourceAdmission,
}

#[cfg(test)]
impl Rb01ProfileAdmission {
    fn observe(
        &mut self,
        snapshot: Option<ResourceSnapshot>,
        thermal_state: Option<u8>,
        policy: ResourcePolicy,
    ) -> Result<(), Rb01ProfileBlockReason> {
        let Some(snapshot) = snapshot else {
            self.resources = ResourceAdmission::default();
            return Err(Rb01ProfileBlockReason::ResourceUnavailable);
        };
        let Some(thermal_state) = thermal_state else {
            self.resources = ResourceAdmission::default();
            return Err(Rb01ProfileBlockReason::ThermalUnavailable);
        };
        if thermal_state != 0 {
            self.resources = ResourceAdmission::default();
            return Err(Rb01ProfileBlockReason::ThermalPressure);
        }

        if let Some(reason) = policy.block_reason(snapshot) {
            self.resources.observe(snapshot, policy);
            return Err(match reason {
                ResourceBlockReason::CpuBusy => Rb01ProfileBlockReason::CpuBusy,
                ResourceBlockReason::MemoryPressure => Rb01ProfileBlockReason::MemoryPressure,
                ResourceBlockReason::Warming | ResourceBlockReason::Unavailable => {
                    Rb01ProfileBlockReason::ResourceUnavailable
                }
                // Host reasons cannot originate from ResourcePolicy; these
                // arms keep this test-only adapter exhaustive as the shared
                // production reason enum evolves.
                ResourceBlockReason::ForegroundActive => Rb01ProfileBlockReason::Warming,
                ResourceBlockReason::HostActivityUnavailable => {
                    Rb01ProfileBlockReason::ThermalUnavailable
                }
                ResourceBlockReason::ThermalPressure => Rb01ProfileBlockReason::ThermalPressure,
                ResourceBlockReason::LowBattery => Rb01ProfileBlockReason::ResourceUnavailable,
            });
        }

        if self.resources.observe(snapshot, policy) {
            Ok(())
        } else {
            Err(Rb01ProfileBlockReason::Warming)
        }
    }
}

#[cfg(test)]
fn rb01_profile_sample_action(
    admission: &mut Rb01ProfileAdmission,
    snapshot: Option<ResourceSnapshot>,
    thermal_state: Option<u8>,
    policy: ResourcePolicy,
    sample_index: usize,
    max_samples: usize,
) -> Rb01ProfileSampleAction {
    match admission.observe(snapshot, thermal_state, policy) {
        Ok(()) => Rb01ProfileSampleAction::Admit,
        Err(Rb01ProfileBlockReason::CpuBusy | Rb01ProfileBlockReason::Warming)
            if sample_index < max_samples =>
        {
            Rb01ProfileSampleAction::Retry
        }
        Err(reason) => Rb01ProfileSampleAction::Fail(reason),
    }
}

#[cfg(test)]
fn rb01_profile_requested(value: Option<&str>) -> bool {
    value == Some("1")
}

#[derive(Debug, Clone, Copy)]
struct ThermalPolicy {
    minimum_cooldown: Duration,
    recovery_multiplier: u32,
}

impl ThermalPolicy {
    /// No rest between background laps (UX-QUIET-1, 2026-11-04).
    ///
    /// The earlier rest (19x, then 4x the lap, at least 120 s) was a chosen
    /// budget, not a measured heat limit, and no open-source background
    /// worker we checked (BOINC, KDE Baloo, Folding@home, GNOME localsearch)
    /// rests after each piece of work. Work instead stops at once when the
    /// person returns, the Mac warms, the battery runs low, or CPU/memory
    /// get tight; every item of a lap rechecks those. The mechanism stays so
    /// a measured heat limit can restore a rest here in one place.
    const fn between_laps() -> Self {
        Self {
            minimum_cooldown: Duration::ZERO,
            recovery_multiplier: 0,
        }
    }

    fn cooldown_after(self, elapsed: Duration) -> Duration {
        self.minimum_cooldown
            .max(elapsed.saturating_mul(self.recovery_multiplier))
    }
}

#[derive(Debug, Clone, Copy)]
struct ResourceStatus {
    admitted: bool,
    snapshot: Option<ResourceSnapshot>,
    block_reason: Option<ResourceBlockReason>,
}

fn apply_host_activity(
    status: ResourceStatus,
    host_activity: HostActivitySnapshot,
) -> ResourceStatus {
    let Some(block_reason) = host_activity_block_reason(host_activity) else {
        return status;
    };
    ResourceStatus {
        admitted: false,
        block_reason: Some(block_reason),
        ..status
    }
}

/// Whether background work on this route runs its model on this computer.
/// Only the Anthropic route is known to infer elsewhere; an External endpoint
/// (LM Studio, Ollama) is usually local, and with no model at all the
/// remaining background work (document preparation) is local CPU work.
fn background_route_runs_here(everyday_pin: Option<wenlan_core::refinery::EverydaySource>) -> bool {
    !matches!(
        everyday_pin,
        Some(wenlan_core::refinery::EverydaySource::Anthropic)
    )
}

/// UX-QUIET-1: background work that runs on this computer waits while a
/// laptop's battery is low. Work the person asked for (the import lane)
/// reads its own admission and is not held back here.
fn apply_power_source(
    status: ResourceStatus,
    low_battery: bool,
    route_runs_here: bool,
) -> ResourceStatus {
    if !(low_battery && route_runs_here && status.admitted) {
        return status;
    }
    ResourceStatus {
        admitted: false,
        block_reason: Some(ResourceBlockReason::LowBattery),
        ..status
    }
}

/// UX-QUIET-1: re-checked before every item of an ambient lap, so a person
/// who comes back mid-lap, a computer that warms up, gets busy or runs short
/// of memory, or a battery that runs low stops the next item instead of
/// waiting for the lap to end. The rest window is deliberately not
/// re-checked: the lap's own cooldown is charged after the lap.
fn ambient_item_may_start(
    host_activity: HostActivitySnapshot,
    low_battery: bool,
    everyday_pin: Option<wenlan_core::refinery::EverydaySource>,
    others: ResourceSnapshot,
) -> bool {
    host_activity_block_reason(host_activity).is_none()
        && !(low_battery && background_route_runs_here(everyday_pin))
        && route_policy(everyday_pin).block_reason(others).is_none()
}

/// What heavy work on this route needs free: a model on this computer takes
/// its own memory on top.
fn route_policy(everyday_pin: Option<wenlan_core::refinery::EverydaySource>) -> ResourcePolicy {
    let on_device = matches!(
        everyday_pin,
        Some(wenlan_core::refinery::EverydaySource::OnDevice)
    );
    ResourcePolicy::conservative().with_additional_memory_headroom(if on_device {
        ON_DEVICE_INFERENCE_HEADROOM_BYTES
    } else {
        0
    })
}

/// UX-QUIET-1, light work: reading conversations keeps "Working on" current
/// while the person works, so it does not wait for input idle or a quiet
/// CPU, and charges no rest. It still stops when the computer is warm,
/// short of memory, or low on battery with a model on this computer.
fn light_background_block_reason(
    host_activity: HostActivitySnapshot,
    low_battery: bool,
    everyday_pin: Option<wenlan_core::refinery::EverydaySource>,
    memory: Option<ResourceSnapshot>,
) -> Option<ResourceBlockReason> {
    match host_activity {
        HostActivitySnapshot::Unavailable => {
            return Some(ResourceBlockReason::HostActivityUnavailable)
        }
        HostActivitySnapshot::Observed { thermal_state, .. } if thermal_state != 0 => {
            return Some(ResourceBlockReason::ThermalPressure)
        }
        _ => {}
    }
    let runs_here = background_route_runs_here(everyday_pin);
    if low_battery && runs_here {
        return Some(ResourceBlockReason::LowBattery);
    }
    let Some(memory) = memory else {
        return Some(ResourceBlockReason::Unavailable);
    };
    // The CPU limit is for heavy work; light work only needs the memory.
    route_policy(everyday_pin).block_reason(ResourceSnapshot {
        cpu_usage_percent: 0.0,
        ..memory
    })
}

/// [`light_background_block_reason`] read now, for conversation intake. The
/// route comes from the saved everyday-model setting.
pub(crate) fn light_background_may_run_now() -> bool {
    let config = wenlan_core::config::load_config();
    light_background_may_run_now_for(wenlan_core::refinery::EverydaySource::parse(
        config.everyday_source.as_deref(),
    ))
}

/// The same check for light work that always runs on this computer and loads
/// no language model, whatever model the person chose.
pub fn local_light_work_may_run_now() -> bool {
    light_background_may_run_now_for(Some(wenlan_core::refinery::EverydaySource::Basic))
}

pub(crate) fn light_background_may_run_now_for(
    everyday_pin: Option<wenlan_core::refinery::EverydaySource>,
) -> bool {
    light_background_block_reason(
        sample_host_activity(),
        sample_low_battery(),
        everyday_pin,
        Some(sample_memory()),
    )
    .is_none()
}

/// Why a Steep pass the person asked for may not start or go on right now
/// (UX-QUIET-1). Read between phases and between pages; a step under way
/// finishes.
pub(crate) fn requested_steep_stop_reason(route_uses_on_device: bool) -> Option<String> {
    // The computer a test runs on must not decide what the test sees.
    if cfg!(test) {
        return None;
    }
    requested_steep_stop_words(
        sample_memory(),
        sample_host_activity(),
        route_uses_on_device,
    )
    .map(str::to_string)
}

/// UX-QUIET-1: only a warm computer or one short of memory holds back work
/// the person asked for. A reading that cannot be taken holds nothing back,
/// and the other one still applies.
fn requested_steep_stop_words(
    memory: ResourceSnapshot,
    host_activity: HostActivitySnapshot,
    route_uses_on_device: bool,
) -> Option<&'static str> {
    let policy =
        ResourcePolicy::conservative().with_additional_memory_headroom(if route_uses_on_device {
            ON_DEVICE_INFERENCE_HEADROOM_BYTES
        } else {
            0
        });
    if matches!(
        policy.block_reason(memory),
        Some(ResourceBlockReason::MemoryPressure)
    ) {
        return Some("this computer is low on memory");
    }
    match host_activity {
        HostActivitySnapshot::Observed { thermal_state, .. } if thermal_state != 0 => {
            Some("this computer is running hot")
        }
        _ => None,
    }
}

fn sample_memory() -> ResourceSnapshot {
    let mut system = sysinfo::System::new_with_specifics(
        sysinfo::RefreshKind::nothing()
            .with_memory(sysinfo::MemoryRefreshKind::nothing().with_ram()),
    );
    system.refresh_memory();
    ResourceSnapshot {
        cpu_usage_percent: 0.0,
        available_memory_bytes: system.available_memory(),
        total_memory_bytes: system.total_memory(),
    }
}

/// How busy the other programs are right now, and the free memory: read over
/// one second between two items, while Wenlan starts nothing new.
async fn sample_others() -> ResourceSnapshot {
    let (system, own) = read_second().await;
    ResourceSnapshot {
        cpu_usage_percent: others_cpu_percent(system.global_cpu_usage(), own, system.cpus().len()),
        available_memory_bytes: system.available_memory(),
        total_memory_bytes: system.total_memory(),
    }
}

/// The computer after one second of measuring, and Wenlan's own processor use
/// in that second.
async fn read_second() -> (sysinfo::System, f32) {
    use sysinfo::{CpuRefreshKind, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate};
    let own = [sysinfo::Pid::from_u32(std::process::id())];
    let mut system = sysinfo::System::new_with_specifics(
        sysinfo::RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing().with_cpu_usage())
            .with_memory(MemoryRefreshKind::nothing().with_ram()),
    );
    let read = |system: &mut sysinfo::System| {
        system.refresh_cpu_usage();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&own),
            false,
            ProcessRefreshKind::nothing().with_cpu(),
        );
    };
    read(&mut system);
    // On Windows a process's first reading keeps no starting point, so the
    // second is set once a reading counts.
    tokio::time::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL + Duration::from_millis(50)).await;
    read(&mut system);
    tokio::time::sleep(Duration::from_secs(1)).await;
    read(&mut system);
    system.refresh_memory();
    let used = system.process(own[0]).map_or(0.0, |own| own.cpu_usage());
    (system, used)
}

/// The whole computer's processor use without Wenlan's own. A process is
/// measured against one processor, the computer against all of them.
fn others_cpu_percent(whole: f32, own: f32, processors: usize) -> f32 {
    (whole - own / processors.max(1) as f32).max(0.0)
}

struct SystemResourceProbe {
    system: sysinfo::System,
    last_refresh: Instant,
    admission: ResourceAdmission,
}

impl SystemResourceProbe {
    fn new(now: Instant) -> Self {
        let refreshes = sysinfo::RefreshKind::nothing()
            .with_cpu(sysinfo::CpuRefreshKind::nothing().with_cpu_usage())
            .with_memory(sysinfo::MemoryRefreshKind::nothing().with_ram());
        Self {
            system: sysinfo::System::new_with_specifics(refreshes),
            last_refresh: now,
            admission: ResourceAdmission::default(),
        }
    }

    fn sample(&mut self, now: Instant, policy: ResourcePolicy) -> ResourceStatus {
        if now.saturating_duration_since(self.last_refresh) < sysinfo::MINIMUM_CPU_UPDATE_INTERVAL {
            return ResourceStatus {
                admitted: false,
                snapshot: None,
                block_reason: Some(ResourceBlockReason::Warming),
            };
        }

        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.last_refresh = now;

        let snapshot = ResourceSnapshot {
            cpu_usage_percent: self.system.global_cpu_usage(),
            available_memory_bytes: self.system.available_memory(),
            total_memory_bytes: self.system.total_memory(),
        };
        let policy_block = policy.block_reason(snapshot);
        let admitted = self.admission.observe(snapshot, policy);
        ResourceStatus {
            admitted,
            snapshot: Some(snapshot),
            block_reason: policy_block
                .or_else(|| (!admitted).then_some(ResourceBlockReason::Warming)),
        }
    }
}

fn observe_deferred_resource_reason(
    previous: &mut Option<ResourceBlockReason>,
    admitted: bool,
    block_reason: Option<ResourceBlockReason>,
) -> Option<ResourceBlockReason> {
    let current = (!admitted).then_some(block_reason).flatten();
    let changed = current.is_some() && current != *previous;
    *previous = current;
    if changed {
        current
    } else {
        None
    }
}

/// Wait until a selected on-device model can be loaded without consuming the
/// scheduler's foreground reserve. The model working set is additive to the
/// normal 2 GiB / 15% floor. Passive startup requires two quiet CPU samples;
/// an explicit import uses the bounded resource policy without waiting for
/// foreground inactivity or CPU quiet.
pub async fn wait_for_startup_model_admission(
    model_working_set_bytes: u64,
    write_signal: &WriteSignal,
    shutdown: &mut tokio::sync::watch::Receiver<bool>,
) -> bool {
    let policy =
        ResourcePolicy::conservative().with_additional_memory_headroom(model_working_set_bytes);
    let mut probe = SystemResourceProbe::new(Instant::now());
    loop {
        let wait_interval = if write_signal.import_priority_active() {
            IMPORT_PRIORITY_TICK
        } else {
            POLL_INTERVAL
        };
        let import_wake = write_signal.import_wake();
        if sleep_or_import_or_shutdown(shutdown, import_wake.as_ref(), wait_interval).await {
            return false;
        }
        let now = Instant::now();
        let host_activity = sample_host_activity();
        let sampled = probe.sample(now, policy);
        let status = if write_signal.import_priority_active() {
            ResourceStatus {
                admitted: import_priority_block_reason_with_headroom(
                    sampled,
                    host_activity,
                    false,
                    model_working_set_bytes,
                )
                .is_none(),
                ..sampled
            }
        } else {
            apply_host_activity(sampled, host_activity)
        };
        if status.admitted {
            tracing::info!(
                "[on-device] startup load admitted by resource policy; reserved_working_set_mb={}",
                model_working_set_bytes / (1024 * 1024)
            );
            return true;
        }
        tracing::debug!(
            "[on-device] startup load deferred reason={:?} cpu_percent={:?} available_memory_mb={:?} reserved_working_set_mb={}",
            status.block_reason,
            status.snapshot.map(|snapshot| snapshot.cpu_usage_percent),
            status
                .snapshot
                .map(|snapshot| snapshot.available_memory_bytes / (1024 * 1024)),
            model_working_set_bytes / (1024 * 1024),
        );
    }
}

fn startup_model_reservation_blocks_route(
    startup_model_load_reserved: bool,
    route_uses_on_device: bool,
) -> bool {
    startup_model_load_reserved && route_uses_on_device
}

fn background_heavy_resource_admitted(
    resource_status: ResourceStatus,
    startup_model_load_reserved: bool,
    route_uses_on_device: bool,
) -> bool {
    let route_memory_admitted = !route_uses_on_device
        || resource_status.snapshot.is_some_and(|snapshot| {
            ResourcePolicy::conservative()
                .with_additional_memory_headroom(ON_DEVICE_INFERENCE_HEADROOM_BYTES)
                .block_reason(snapshot)
                .is_none()
        });
    resource_status.admitted
        && route_memory_admitted
        && !startup_model_reservation_blocks_route(
            startup_model_load_reserved,
            route_uses_on_device,
        )
}

fn periodic_directory_sync_allowed(resource_admitted: bool) -> bool {
    resource_admitted
}

/// Which registered Directory sources a poll may scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirectorySyncScope {
    /// The ordinary resource-admitted pass over every pollable source.
    All,
    /// Only sources that have never synced. A folder the app just registered
    /// must reach the import lane even while ordinary periodic scans defer to
    /// CPU load; later changes to a synced folder still wait for admission.
    FirstSyncOnly,
}

/// Choose this poll's Directory scan. The ordinary scan keeps its resource
/// gate. When that gate is closed, a first-sync-only scan is allowed under
/// the import lane's model-free document-prep admission, which ignores CPU
/// load and input idleness but still defers to memory pressure, thermal
/// pressure, unavailable host telemetry, and the startup model reservation.
/// `host_activity` is sampled only when the ordinary gate is closed.
fn directory_sync_scope(
    filesystem_resource_status: ResourceStatus,
    host_activity: impl FnOnce() -> HostActivitySnapshot,
    startup_model_load_reserved: bool,
) -> Option<DirectorySyncScope> {
    if periodic_directory_sync_allowed(filesystem_resource_status.admitted) {
        return Some(DirectorySyncScope::All);
    }
    import_document_prep_block_reason(
        filesystem_resource_status,
        host_activity(),
        startup_model_load_reserved,
    )
    .is_none()
    .then_some(DirectorySyncScope::FirstSyncOnly)
}

/// Whether a poll keeps the library and the shared Spaces the same with the
/// person's other computers. On a computer that is warm or short of memory
/// (`has_room` is false) it still does, or that computer would fall behind for
/// hours while Settings says Synced; only the quick polls of an import skip it.
fn sharing_pass_due(has_room: bool, since_last: Option<Duration>) -> bool {
    has_room || since_last.is_none_or(|since| since >= POLL_INTERVAL)
}

fn automatic_heavy_turn_allowed(
    system_resources_idle: bool,
    ambient_turn_owed: bool,
    now: Instant,
    next_allowed_at: Instant,
) -> bool {
    !ambient_turn_owed && ambient_turn_allowed(system_resources_idle, now, next_allowed_at)
}

fn refresh_last_write_activity(write_signal: &WriteSignal, last_write_activity: &mut Instant) {
    if let Some(latest) = write_signal
        .snapshot()
        .values()
        .flat_map(|timestamps| timestamps.iter().copied())
        .max()
    {
        *last_write_activity = (*last_write_activity).max(latest);
    }
}

fn automatic_work_consumes_thermal_turn(selected: bool, llm_calls: usize, panicked: bool) -> bool {
    selected || llm_calls > 0 || panicked
}

/// Charge the shared thermal cooldown for one drained ambient lap, if any
/// job in it consumed a thermal turn — against the lap's FULL elapsed wall
/// time (`lap_completed - lap_started`), never a single job's own slice.
///
/// A lap can now run several due jobs back to back (see `drain_due`).
/// Charging only the last thermal-consuming job's elapsed time — the
/// previous, single-job-per-tick behavior — would silently discard every
/// earlier job's wall time and undershoot the duty-cycle budget more and
/// more as laps grow longer. Charging the lap's total elapsed time once,
/// after every due job has run, preserves the invariant regardless of how
/// many jobs a lap drains.
fn charge_lap_thermal_cooldown(
    schedule: &mut AmbientSchedule,
    lap_started: Instant,
    lap_completed: Instant,
    any_job_consumed_thermal_turn: bool,
    policy: ThermalPolicy,
) {
    if any_job_consumed_thermal_turn {
        schedule.note_thermal_work_completion(
            lap_completed,
            lap_completed.saturating_duration_since(lap_started),
            policy,
        );
    }
}

/// Ambient-only provider facade that fails closed after forwarding its call
/// budget of LLM requests (one, unless a job declares a larger slice). The
/// scheduler is serialized today; this guard keeps the thermal invariant true
/// if a slice later gains a hidden nested call.
struct AmbientBudgetProvider {
    inner: Arc<dyn wenlan_core::llm_provider::LlmProvider>,
    calls: Arc<std::sync::atomic::AtomicUsize>,
    max_calls: usize,
}

impl AmbientBudgetProvider {
    #[cfg(test)]
    fn new(inner: Arc<dyn wenlan_core::llm_provider::LlmProvider>) -> Self {
        Self::with_limit(inner, 1)
    }

    fn with_limit(
        inner: Arc<dyn wenlan_core::llm_provider::LlmProvider>,
        max_calls: usize,
    ) -> Self {
        Self {
            inner,
            calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            max_calls,
        }
    }

    #[cfg(test)]
    fn with_shared_calls(
        inner: Arc<dyn wenlan_core::llm_provider::LlmProvider>,
        calls: Arc<std::sync::atomic::AtomicUsize>,
    ) -> Self {
        Self::with_shared_calls_limit(inner, calls, 1)
    }

    fn with_shared_calls_limit(
        inner: Arc<dyn wenlan_core::llm_provider::LlmProvider>,
        calls: Arc<std::sync::atomic::AtomicUsize>,
        max_calls: usize,
    ) -> Self {
        Self {
            inner,
            calls,
            max_calls,
        }
    }

    fn call_count(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl wenlan_core::llm_provider::LlmProvider for AmbientBudgetProvider {
    fn generate<'life0, 'async_trait>(
        &'life0 self,
        request: wenlan_core::llm_provider::LlmRequest,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<String, wenlan_core::llm_provider::LlmError>>
                + Send
                + 'async_trait,
        >,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let max_calls = self.max_calls;
            if self
                .calls
                .fetch_update(
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                    |used| (used < max_calls).then_some(used + 1),
                )
                .is_err()
            {
                return Err(wenlan_core::llm_provider::LlmError::NotAvailable);
            }
            self.inner.generate(request).await
        })
    }

    fn is_available(&self) -> bool {
        self.inner.is_available()
    }

    fn name(&self) -> &str {
        self.inner.name()
    }

    fn backend(&self) -> wenlan_core::llm_provider::LlmBackend {
        self.inner.backend()
    }

    fn corrects_sentences(&self) -> bool {
        self.inner.corrects_sentences()
    }

    fn synthesis_token_limit(&self) -> usize {
        self.inner.synthesis_token_limit()
    }

    fn recommended_max_output(&self) -> u32 {
        self.inner.recommended_max_output()
    }

    fn context_size(&self) -> u32 {
        self.inner.context_size()
    }

    fn kind(&self) -> &'static str {
        self.inner.kind()
    }

    fn model_id(&self) -> String {
        self.inner.model_id()
    }
}

fn with_shared_automatic_budget(
    provider: Option<&Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    calls: Arc<std::sync::atomic::AtomicUsize>,
    max_calls: usize,
) -> Option<Arc<dyn wenlan_core::llm_provider::LlmProvider>> {
    provider.map(|provider| {
        Arc::new(AmbientBudgetProvider::with_shared_calls_limit(
            provider.clone(),
            calls,
            max_calls,
        )) as Arc<dyn wenlan_core::llm_provider::LlmProvider>
    })
}

/// The page writer background work may use: the `synthesis_source` pin, in
/// Automatic only. On demand has none, so nothing here writes pages, arms a
/// window for a late writer, or calls the person's AI tool.
fn automatic_synthesis_pin(
    background_ai_enabled: bool,
    pin: Option<&str>,
) -> Option<wenlan_core::refinery::SynthesisSource> {
    background_ai_enabled
        .then(|| wenlan_core::refinery::SynthesisSource::parse(pin))
        .flatten()
}

/// Model calls one automatic phase turn may make. An Emergence turn writes
/// one new page through steep's new-page path, which says how many it needs.
/// Every other phase keeps the single call.
fn automatic_phase_call_budget(phase: wenlan_core::refinery::Phase) -> usize {
    match phase {
        wenlan_core::refinery::Phase::Emergence => wenlan_core::steep_new::NEW_PAGE_MODEL_CALLS,
        _ => 1,
    }
}

/// Whether the page writer bills per call: the Anthropic and external API
/// routes. The on-device model costs nothing.
fn page_writer_is_paid(pin: Option<wenlan_core::refinery::SynthesisSource>) -> bool {
    matches!(
        pin,
        Some(
            wenlan_core::refinery::SynthesisSource::Anthropic
                | wenlan_core::refinery::SynthesisSource::External
        )
    )
}

/// Whether a writer on `pin` that wrote `pages_today` new pages today must
/// stop: only a paid writer, at `PAID_NEW_PAGES_PER_DAY` (8, the existing
/// first-import batch; our own choice, not a benchmark).
fn paid_daily_cap_applies(
    pin: Option<wenlan_core::refinery::SynthesisSource>,
    pages_today: usize,
) -> bool {
    page_writer_is_paid(pin) && pages_today >= wenlan_core::steep_new::PAID_NEW_PAGES_PER_DAY
}

/// The persisted daily cap on a paid writer's new pages, across every
/// automatic round and import window. Logged once per local day; the rest
/// waits for the next day. Fails closed when the count cannot be read.
async fn paid_daily_cap_reached(
    db: &wenlan_core::db::MemoryDB,
    pin: Option<wenlan_core::refinery::SynthesisSource>,
    logged_day: &mut Option<String>,
) -> bool {
    if !page_writer_is_paid(pin) {
        return false;
    }
    let day = wenlan_core::steep_new::local_day();
    let pages_today = match wenlan_core::steep_new::paid_new_pages_on(db, &day).await {
        Ok(pages) => pages,
        Err(error) => {
            tracing::warn!("[scheduler] paid page count unreadable, holding page writing: {error}");
            return true;
        }
    };
    if !paid_daily_cap_applies(pin, pages_today) {
        return false;
    }
    if logged_day.as_deref() != Some(day.as_str()) {
        tracing::info!(
            "[scheduler] paid page writer reached today's cap pages={pages_today} day={day} route={}; the rest waits for the next day",
            pin.map_or("none", |pin| pin.as_str()),
        );
        *logged_day = Some(day);
    }
    true
}

/// Count new pages a paid writer just wrote toward today's cap.
async fn note_paid_pages(
    db: &wenlan_core::db::MemoryDB,
    pin: Option<wenlan_core::refinery::SynthesisSource>,
    pages: usize,
) {
    if pages == 0 || !page_writer_is_paid(pin) {
        return;
    }
    let day = wenlan_core::steep_new::local_day();
    if let Err(error) = wenlan_core::steep_new::note_paid_new_pages(db, &day, pages).await {
        tracing::warn!("[scheduler] failed to count paid pages for {day}: {error}");
    }
}

fn derived_receipt_sweep_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|last| now.duration_since(last) >= DERIVED_RECEIPT_SWEEP_INTERVAL)
}

async fn run_derived_receipt_sweep_if_due<F, Fut, E>(
    last: &mut Option<Instant>,
    now: Instant,
    sweep: F,
) -> Result<bool, E>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<(), E>>,
{
    if !derived_receipt_sweep_due(*last, now) {
        return Ok(false);
    }
    let result = sweep().await;
    *last = Some(now);
    result.map(|()| true)
}

/// Lightweight write-event tracker shared between store handlers and the scheduler.
///
/// `handle_store_memory` calls `record()` after each successful store.
/// The scheduler reads snapshots and drains completed bursts via `drain_up_to()`.
#[derive(Clone)]
pub struct WriteSignal {
    inner: Arc<Mutex<HashMap<String, Vec<Instant>>>>,
    import_priority: Arc<Mutex<ImportPriority>>,
    pub(super) import_wake: Arc<Notify>,
    pub(super) import_persist_lock: Arc<tokio::sync::Mutex<()>>,
}

impl Default for WriteSignal {
    fn default() -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
            import_priority: Arc::new(Mutex::new(ImportPriority::default())),
            import_wake: Arc::new(Notify::new()),
            import_persist_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }
}

impl WriteSignal {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a write event for an agent. The store route calls this after the
    /// durable write so automatic recap batching observes the latest write.
    pub fn record(&self, agent: &str) {
        let mut map = self.inner.lock().unwrap();
        map.entry(agent.to_string())
            .or_default()
            .push(Instant::now());
    }

    /// Record a write with an explicit timestamp (for testing).
    #[cfg(test)]
    pub fn record_at(&self, agent: &str, at: Instant) {
        let mut map = self.inner.lock().unwrap();
        map.entry(agent.to_string()).or_default().push(at);
    }

    /// Snapshot all agents and their timestamps. Does NOT drain.
    pub fn snapshot(&self) -> HashMap<String, Vec<Instant>> {
        self.inner.lock().unwrap().clone()
    }

    /// Atomically drain timestamps <= cutoff for one agent.
    /// Returns the drained timestamps. Timestamps after cutoff remain
    /// for the next burst — prevents TOCTOU race.
    pub fn drain_up_to(&self, agent: &str, cutoff: Instant) -> Vec<Instant> {
        let mut map = self.inner.lock().unwrap();
        if let Some(timestamps) = map.get_mut(agent) {
            let (drained, remaining): (Vec<_>, Vec<_>) =
                timestamps.drain(..).partition(|t| *t <= cutoff);
            if remaining.is_empty() {
                map.remove(agent);
            } else {
                *timestamps = remaining;
            }
            drained
        } else {
            Vec::new()
        }
    }

    /// True if any agent has written since `since`.
    pub fn has_activity_since(&self, since: Instant) -> bool {
        let map = self.inner.lock().unwrap();
        map.values().any(|ts| ts.iter().any(|t| *t > since))
    }
}

/// Compute the adaptive gap for a burst given its write timestamps.
///
/// Formula: `clamp(2 * median_interval, BURST_GAP_FLOOR, BURST_GAP_CEILING)`.
/// With < 2 timestamps (0 intervals), returns `BURST_GAP_CEILING` — a single
/// write naturally times out at the ceiling.
pub fn adaptive_gap(timestamps: &[Instant]) -> Duration {
    if timestamps.len() < 2 {
        return BURST_GAP_CEILING;
    }

    let mut sorted: Vec<Instant> = timestamps.to_vec();
    sorted.sort();

    let mut intervals: Vec<Duration> = Vec::with_capacity(sorted.len() - 1);
    for pair in sorted.windows(2) {
        intervals.push(pair[1].duration_since(pair[0]));
    }

    // Median of intervals
    intervals.sort();
    let median = if intervals.len().is_multiple_of(2) {
        let mid = intervals.len() / 2;
        (intervals[mid - 1] + intervals[mid]) / 2
    } else {
        intervals[intervals.len() / 2]
    };

    let gap = median * 2;
    gap.clamp(BURST_GAP_FLOOR, BURST_GAP_CEILING)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AutomaticTrigger {
    Maintenance,
    BurstEnd {
        agent: String,
        last_write: Instant,
        writes: usize,
        gap: Duration,
    },
    Idle,
    Daily,
    Backstop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MaintenanceAdmission {
    None,
    Ready,
    YieldToDueSteep,
}

fn maintenance_admission(
    maintenance_pending: bool,
    maintenance_stage_ran_since_steep: bool,
) -> MaintenanceAdmission {
    match (maintenance_pending, maintenance_stage_ran_since_steep) {
        (false, _) => MaintenanceAdmission::None,
        (true, false) => MaintenanceAdmission::Ready,
        (true, true) => MaintenanceAdmission::YieldToDueSteep,
    }
}

impl AutomaticTrigger {
    fn steep_kind(&self) -> Option<wenlan_core::refinery::TriggerKind> {
        match self {
            Self::Maintenance => None,
            Self::BurstEnd { .. } => Some(wenlan_core::refinery::TriggerKind::BurstEnd),
            Self::Idle => Some(wenlan_core::refinery::TriggerKind::Idle),
            Self::Daily => Some(wenlan_core::refinery::TriggerKind::Daily),
            Self::Backstop => Some(wenlan_core::refinery::TriggerKind::Backstop),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct AutomaticPhaseOutcome {
    selected: bool,
    progressed: bool,
    more: bool,
    retryable: bool,
    paused: bool,
    panicked: bool,
    /// New pages Emergence wrote this turn.
    pages_created: usize,
}

impl From<&wenlan_core::refinery::SteepPhaseSliceReport> for AutomaticPhaseOutcome {
    fn from(report: &wenlan_core::refinery::SteepPhaseSliceReport) -> Self {
        Self {
            selected: report.selected,
            progressed: report.progressed,
            more: report.more,
            retryable: report.retryable,
            paused: report.paused,
            panicked: false,
            pages_created: report.result.distilled as usize,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct AutomaticMaintenanceOutcome {
    selected: bool,
    progressed: bool,
    more: bool,
    retryable: bool,
    paused: bool,
    panicked: bool,
    cleanup_card_emitted: bool,
}

impl From<&wenlan_core::maintenance::MaintenanceSliceReport> for AutomaticMaintenanceOutcome {
    fn from(report: &wenlan_core::maintenance::MaintenanceSliceReport) -> Self {
        Self {
            selected: report.selected,
            progressed: report.progressed,
            more: report.more,
            retryable: report.retryable,
            paused: report.paused,
            panicked: false,
            cleanup_card_emitted: report.result.merge_cards_emitted
                + report.result.retro_cards_emitted
                > 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutomaticBatchDisposition {
    Pending,
    Complete,
}

/// One finite automatic steep round. The trigger's completion marker is not
/// advanced until every eligible phase has yielded once. A phase with proven
/// additional progress moves to the tail, so it cannot monopolize the round.
struct AutomaticSteepBatch {
    trigger: AutomaticTrigger,
    phases: VecDeque<wenlan_core::refinery::Phase>,
}

/// Automatic work is deliberately narrower than the foreground steep API.
/// A phase earns this allowlist only after its scheduler entry point has a
/// durable cursor and a source-proven per-turn work bound:
/// - Detect: no model; at most `detect_max_candidates_per_tick` candidates a
///   turn, and the memberships it declined are kept in app metadata.
/// - Emergence: one new page a turn through steep's new-page path
///   (`steep_new::write_one_new_page`, at most four model calls); a written
///   page's items are cited and leave the list, and items that did not
///   become a page are kept in app metadata until they change.
/// - ReDistill: one page a turn through the stale-page cursor.
fn automatic_phase_allowed(phase: wenlan_core::refinery::Phase) -> bool {
    matches!(
        phase,
        wenlan_core::refinery::Phase::Detect
            | wenlan_core::refinery::Phase::Emergence
            | wenlan_core::refinery::Phase::ReDistill
    )
}

/// The steep phases automatic runs leave out, in canonical order. They run
/// only when steep is asked for, so the scheduler names them once at start:
/// otherwise a phase such as recaps or reweave looks like it is broken.
fn held_out_automatic_phases() -> Vec<wenlan_core::refinery::Phase> {
    wenlan_core::refinery::Phase::ALL
        .iter()
        .copied()
        .filter(|phase| !automatic_phase_allowed(*phase))
        .collect()
}

fn held_out_automatic_phases_line() -> String {
    let held = held_out_automatic_phases()
        .iter()
        .map(|phase| phase.as_str())
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "[scheduler] automatic steep holds out phases={held} \
         reason=no durable cursor and per-turn work bound yet; they run only when steep is asked for"
    )
}

fn automatic_kind_has_work(kind: wenlan_core::refinery::TriggerKind) -> bool {
    wenlan_core::refinery::Phase::ALL
        .iter()
        .copied()
        .any(|phase| kind.runs_phase(phase) && automatic_phase_allowed(phase))
}

impl AutomaticSteepBatch {
    fn new(trigger: AutomaticTrigger, cursor: Option<wenlan_core::refinery::Phase>) -> Self {
        let kind = trigger
            .steep_kind()
            .expect("maintenance is scheduled through its own stage round");
        let mut phases = wenlan_core::refinery::Phase::ALL
            .iter()
            .copied()
            .filter(|phase| kind.runs_phase(*phase) && automatic_phase_allowed(*phase))
            .collect::<VecDeque<_>>();
        if let Some(cursor) = cursor {
            if let Some(position) = phases.iter().position(|phase| *phase == cursor) {
                phases.rotate_left(position);
            }
        }
        Self { trigger, phases }
    }

    fn next_phase(&self) -> Option<wenlan_core::refinery::Phase> {
        self.phases.front().copied()
    }

    #[cfg(test)]
    fn remaining_phases(&self) -> Vec<wenlan_core::refinery::Phase> {
        self.phases.iter().copied().collect()
    }

    fn complete_phase(
        &mut self,
        attempted: wenlan_core::refinery::Phase,
        outcome: AutomaticPhaseOutcome,
    ) -> AutomaticBatchDisposition {
        let selected = self
            .phases
            .pop_front()
            .expect("automatic batch cannot complete a phase while empty");
        debug_assert_eq!(selected, attempted);
        if outcome.progressed && outcome.more && !outcome.retryable && !outcome.paused {
            self.phases.push_back(attempted);
        }
        if self.phases.is_empty() {
            AutomaticBatchDisposition::Complete
        } else {
            AutomaticBatchDisposition::Pending
        }
    }

    fn cursor_after_attempt(
        &self,
        attempted: wenlan_core::refinery::Phase,
    ) -> wenlan_core::refinery::Phase {
        self.next_phase().unwrap_or_else(|| {
            let kind = self
                .trigger
                .steep_kind()
                .expect("automatic steep batch always has a steep trigger");
            let attempted_index = wenlan_core::refinery::Phase::ALL
                .iter()
                .position(|phase| *phase == attempted)
                .unwrap_or(0);
            (1..=wenlan_core::refinery::Phase::ALL.len())
                .map(|offset| {
                    wenlan_core::refinery::Phase::ALL
                        [(attempted_index + offset) % wenlan_core::refinery::Phase::ALL.len()]
                })
                .find(|phase| kind.runs_phase(*phase) && automatic_phase_allowed(*phase))
                .expect("a constructed automatic steep batch has an allowlisted phase")
        })
    }
}

struct AutomaticMaintenanceRound {
    stages: VecDeque<wenlan_core::maintenance::MaintenanceStage>,
}

impl AutomaticMaintenanceRound {
    fn new(cursor: Option<wenlan_core::maintenance::MaintenanceStage>) -> Self {
        let mut stages = wenlan_core::maintenance::MaintenanceStage::ALL
            .iter()
            .copied()
            .collect::<VecDeque<_>>();
        if let Some(cursor) = cursor {
            if let Some(position) = stages.iter().position(|stage| *stage == cursor) {
                stages.rotate_left(position);
            }
        }
        Self { stages }
    }

    /// One pass over the stages that need no model, for On demand mode.
    /// Automatic mode reaches the same stages through its own round, which
    /// follows an automatic steep batch.
    fn model_free() -> Self {
        Self {
            stages: wenlan_core::maintenance::MaintenanceStage::ALL
                .iter()
                .copied()
                .filter(|stage| !stage.needs_model())
                .collect(),
        }
    }

    fn next_stage(&self) -> Option<wenlan_core::maintenance::MaintenanceStage> {
        self.stages.front().copied()
    }

    #[cfg(test)]
    fn remaining_stages(&self) -> Vec<wenlan_core::maintenance::MaintenanceStage> {
        self.stages.iter().copied().collect()
    }

    fn complete_stage(
        &mut self,
        attempted: wenlan_core::maintenance::MaintenanceStage,
        outcome: AutomaticMaintenanceOutcome,
    ) -> AutomaticBatchDisposition {
        let selected = self
            .stages
            .pop_front()
            .expect("maintenance round cannot complete a stage while empty");
        debug_assert_eq!(selected, attempted);
        if outcome.cleanup_card_emitted {
            self.stages.retain(|stage| {
                !matches!(
                    stage,
                    wenlan_core::maintenance::MaintenanceStage::RetroReview
                        | wenlan_core::maintenance::MaintenanceStage::NearDuplicate
                )
            });
        }
        if outcome.progressed && outcome.more && !outcome.retryable && !outcome.paused {
            self.stages.push_back(attempted);
        }
        if self.stages.is_empty() {
            AutomaticBatchDisposition::Complete
        } else {
            AutomaticBatchDisposition::Pending
        }
    }

    fn cursor_after_attempt(
        &self,
        attempted: wenlan_core::maintenance::MaintenanceStage,
    ) -> wenlan_core::maintenance::MaintenanceStage {
        self.next_stage().unwrap_or_else(|| {
            let attempted_index = wenlan_core::maintenance::MaintenanceStage::ALL
                .iter()
                .position(|stage| *stage == attempted)
                .unwrap_or(0);
            wenlan_core::maintenance::MaintenanceStage::ALL
                [(attempted_index + 1) % wenlan_core::maintenance::MaintenanceStage::ALL.len()]
        })
    }
}

async fn load_automatic_maintenance_cursor(
    db: &wenlan_core::db::MemoryDB,
) -> Option<wenlan_core::maintenance::MaintenanceStage> {
    let value = db
        .get_app_metadata(AUTOMATIC_MAINTENANCE_STAGE_CURSOR_KEY)
        .await
        .ok()
        .flatten()?;
    wenlan_core::maintenance::MaintenanceStage::ALL
        .iter()
        .copied()
        .find(|stage| stage.as_str() == value)
}

async fn persist_automatic_maintenance_cursor(
    db: &wenlan_core::db::MemoryDB,
    stage: wenlan_core::maintenance::MaintenanceStage,
) {
    if let Err(error) = db
        .set_app_metadata(AUTOMATIC_MAINTENANCE_STAGE_CURSOR_KEY, stage.as_str())
        .await
    {
        tracing::warn!("[scheduler] failed to persist maintenance stage cursor '{stage}': {error}");
    }
}

fn automatic_phase_cursor_key(trigger: wenlan_core::refinery::TriggerKind) -> String {
    let suffix = match trigger {
        wenlan_core::refinery::TriggerKind::BurstEnd => "burst_end",
        wenlan_core::refinery::TriggerKind::Idle => "idle",
        wenlan_core::refinery::TriggerKind::Daily => "daily",
        wenlan_core::refinery::TriggerKind::Backstop => "backstop",
    };
    format!("{AUTOMATIC_STEEP_PHASE_CURSOR_PREFIX}_{suffix}")
}

async fn load_automatic_phase_cursor(
    db: &wenlan_core::db::MemoryDB,
    trigger: wenlan_core::refinery::TriggerKind,
) -> Option<wenlan_core::refinery::Phase> {
    let value = db
        .get_app_metadata(&automatic_phase_cursor_key(trigger))
        .await
        .ok()
        .flatten()?;
    wenlan_core::refinery::Phase::ALL
        .iter()
        .copied()
        .find(|phase| phase.as_str() == value)
}

async fn persist_automatic_phase_cursor(
    db: &wenlan_core::db::MemoryDB,
    trigger: wenlan_core::refinery::TriggerKind,
    phase: wenlan_core::refinery::Phase,
) {
    if let Err(error) = db
        .set_app_metadata(&automatic_phase_cursor_key(trigger), phase.as_str())
        .await
    {
        tracing::warn!(
            "[scheduler] failed to persist {:?} phase cursor '{}': {error}",
            trigger,
            phase
        );
    }
}

fn queues_maintenance_followup(trigger: &AutomaticTrigger) -> bool {
    matches!(trigger, AutomaticTrigger::Idle | AutomaticTrigger::Backstop)
}

/// Drain completed write bursts that cannot produce any bounded automatic
/// phase. This is bookkeeping only: it must not consume a thermal turn or
/// leave an unsupported BurstEnd trigger resident forever.
fn drain_expired_unactionable_bursts(write_signal: &WriteSignal, now: Instant) -> usize {
    let snapshot = write_signal.snapshot();
    let burst_end_supported = automatic_kind_has_work(wenlan_core::refinery::TriggerKind::BurstEnd);
    let mut drained = 0usize;
    for (agent, timestamps) in snapshot {
        if timestamps.is_empty() {
            continue;
        }
        if timestamps.len() >= MIN_BURST_WRITES && burst_end_supported {
            continue;
        }
        let Some(last_write) = timestamps.iter().copied().max() else {
            continue;
        };
        if now.saturating_duration_since(last_write) > adaptive_gap(&timestamps) {
            drained += write_signal.drain_up_to(&agent, last_write).len();
        }
    }
    drained
}

/// Choose at most one automatic heavy trigger for a scheduler poll. Burst
/// candidates are deterministic so a map iteration cannot accidentally turn
/// one poll into N inference-heavy runs.
fn select_due_automatic_trigger(
    now: Instant,
    snapshot: &HashMap<String, Vec<Instant>>,
    maintenance: MaintenanceAdmission,
    last_write_activity: Instant,
    idle_fired: bool,
    last_daily: Instant,
    last_backstop: Instant,
) -> Option<AutomaticTrigger> {
    if maintenance == MaintenanceAdmission::Ready {
        return Some(AutomaticTrigger::Maintenance);
    }
    let mut bursts = snapshot
        .iter()
        .filter_map(|(agent, timestamps)| {
            if timestamps.len() < MIN_BURST_WRITES {
                return None;
            }
            let last_write = timestamps.iter().copied().max()?;
            let gap = adaptive_gap(timestamps);
            (now.saturating_duration_since(last_write) > gap).then(|| AutomaticTrigger::BurstEnd {
                agent: agent.clone(),
                last_write,
                writes: timestamps.len(),
                gap,
            })
        })
        .collect::<Vec<_>>();
    bursts.sort_by(|left, right| match (left, right) {
        (
            AutomaticTrigger::BurstEnd {
                agent: left_agent, ..
            },
            AutomaticTrigger::BurstEnd {
                agent: right_agent, ..
            },
        ) => left_agent.cmp(right_agent),
        _ => std::cmp::Ordering::Equal,
    });
    if automatic_kind_has_work(wenlan_core::refinery::TriggerKind::BurstEnd) {
        if let Some(burst) = bursts.into_iter().next() {
            return Some(burst);
        }
    }
    if !idle_fired
        && now.saturating_duration_since(last_write_activity) >= AUTOMATIC_BATCH_IDLE_THRESHOLD
        && automatic_kind_has_work(wenlan_core::refinery::TriggerKind::Idle)
    {
        return Some(AutomaticTrigger::Idle);
    }
    if now.saturating_duration_since(last_daily) > DAILY_INTERVAL
        && automatic_kind_has_work(wenlan_core::refinery::TriggerKind::Daily)
    {
        return Some(AutomaticTrigger::Daily);
    }
    if now.saturating_duration_since(last_backstop) > BACKSTOP_INTERVAL
        && automatic_kind_has_work(wenlan_core::refinery::TriggerKind::Backstop)
    {
        return Some(AutomaticTrigger::Backstop);
    }
    (maintenance != MaintenanceAdmission::None).then_some(AutomaticTrigger::Maintenance)
}

/// Material for pages that arrived without a store-route write. The Idle
/// trigger fires once per quiet period and is re-armed only by
/// [`WriteSignal::record`], which the store route alone calls; folder
/// documents prepared by the ambient lap and material an import lane left
/// behind never reset it, so after the one Idle batch ran (often while the
/// import was still being prepared, finding everything already tried) the
/// waiting material got no Emergence turn until the six-hour backstop.
///
/// This re-arms the Idle trigger for such material. The Idle round still
/// waits for its quiet period and the ordinary resource and input-idle
/// admission (UX-QUIET-1); only its once-per-quiet-period latch is reset. A
/// batch already under way finishes first, and one more Idle batch follows.
#[derive(Debug, Default)]
struct IdleRearm {
    pending: bool,
}

impl IdleRearm {
    fn note_material_waiting(&mut self) {
        self.pending = true;
    }

    fn apply(&mut self, idle_fired: &mut bool, batch_running: bool) {
        if self.pending && !batch_running {
            *idle_fired = false;
            self.pending = false;
        }
    }
}

/// An ambient job that may have turned a document into material for pages.
fn ambient_job_brings_material(job: AmbientJob, selected: bool) -> bool {
    job == AmbientJob::Document && selected
}

#[cfg(test)]
fn idle_due(idle_fired: bool, idle_since: Instant, now: Instant) -> bool {
    !idle_fired && now.duration_since(idle_since) >= AUTOMATIC_BATCH_IDLE_THRESHOLD
}

/// Spawn the event-driven steep scheduler.
///
/// Runs a single tokio task with a 30-second poll loop. All work is awaited
/// inline, and the sticky lifecycle signal is checked at every owned boundary
/// so shutdown finishes the current item without starting another.
pub fn spawn_scheduler(
    shared: SharedState,
    write_signal: WriteSignal,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let import_wake = write_signal.import_wake();
        let resource_policy = ResourcePolicy::conservative();
        let thermal_policy = ThermalPolicy::between_laps();
        // Initialize before the built-in startup delay so the first explicit
        // CPU refresh has a valid comparison window without sleeping inside a
        // scheduler poll.
        let mut resource_probe = SystemResourceProbe::new(Instant::now());
        let mut filesystem_resource_probe = SystemResourceProbe::new(Instant::now());
        if sleep_or_import_or_shutdown(&mut shutdown, &import_wake, INITIAL_DELAY).await {
            tracing::info!("[scheduler] shutdown before initial delay completed");
            return;
        }
        tracing::info!("{}", held_out_automatic_phases_line());

        let mut last_backstop = Instant::now();
        let mut idle_fired = false;
        let mut idle_rearm = IdleRearm::default();
        let mut last_poll_activity = Instant::now();
        let ambient_started_at = Instant::now();
        let mut last_write_activity = write_signal
            .snapshot()
            .values()
            .flat_map(|timestamps| timestamps.iter().copied())
            .max()
            .unwrap_or(ambient_started_at);
        let mut ambient_schedule = AmbientSchedule::new(ambient_started_at);
        let mut last_derived_receipt_sweep = None;
        let mut last_stall_look: Option<Instant> = None;
        let mut maintenance_pending = false;
        let mut maintenance_stage_ran_since_steep = false;
        let mut steep_batch: Option<AutomaticSteepBatch> = None;
        // The local day the paid page cap was last logged, so it logs once.
        let mut paid_cap_logged_day: Option<String> = None;
        let mut maintenance_round: Option<AutomaticMaintenanceRound> = None;
        let mut on_demand_maintenance_round: Option<AutomaticMaintenanceRound> = None;
        // One-time cleanups of data written under older rules; a failed pass
        // is retried on the next polls, at most three times per daemon run.
        let mut one_time_cleanup_tries_left = 3u8;
        let mut ambient_turn_owed = false;
        let mut last_deferred_resource_reason = None;
        let mut document_prep_claim_log = DocumentPrepClaimLog::default();
        let mut page_writer_arrival = PageWriterArrival::default();

        // Load persisted daily timestamp from DB (survives restarts)
        let last_daily_epoch = load_last_daily(&shared).await;
        let mut last_daily = if last_daily_epoch > 0 {
            // Convert epoch secs to an Instant offset from now.
            let now_epoch = chrono::Utc::now().timestamp();
            let secs_ago = (now_epoch - last_daily_epoch).max(0) as u64;
            Instant::now()
                .checked_sub(Duration::from_secs(secs_ago))
                .unwrap_or_else(Instant::now) // can't go back that far → fire on next eligible poll
        } else {
            // No record → fire Daily on first eligible poll.
            // Offset must exceed 24h so `duration_since(last_daily) > 24h` is true.
            Instant::now()
                .checked_sub(Duration::from_secs(25 * 60 * 60))
                .unwrap_or_else(Instant::now)
        };

        let (import_priority_until, import_priority_cap) =
            load_import_priority_until(&shared).await;
        if import_priority_until > 0
            && write_signal.restore_import_priority(import_priority_until, import_priority_cap)
        {
            tracing::info!(
                "[scheduler] restored import priority deadline_epoch={import_priority_until} cap_epoch={import_priority_cap}"
            );
        }

        tracing::info!(
            "[scheduler] started — poll every {}s",
            POLL_INTERVAL.as_secs()
        );

        let mut last_sharing_pass: Option<Instant> = None;
        let mut memories_without_vector = 0;
        loop {
            let wait_interval = if write_signal.import_priority_active() {
                IMPORT_PRIORITY_TICK
            } else {
                POLL_INTERVAL
            };
            if sleep_or_import_or_shutdown(&mut shutdown, &import_wake, wait_interval).await {
                break;
            }

            let coordinator = {
                let state = shared.read().await;
                state.maintenance_coordinator.clone()
            };
            let Some(_maintenance_guard) = coordinator.try_begin_background() else {
                tracing::debug!("[scheduler] maintenance fence active; skipping poll");
                continue;
            };

            // Reset idle flag if any new activity arrived since last poll
            if write_signal.has_activity_since(last_poll_activity) {
                idle_fired = false;
                if let Some(latest) = write_signal
                    .snapshot()
                    .values()
                    .flat_map(|timestamps| timestamps.iter().copied())
                    .max()
                {
                    last_write_activity = last_write_activity.max(latest);
                }
            }
            last_poll_activity = Instant::now();
            idle_rearm.apply(&mut idle_fired, steep_batch.is_some());

            // Snapshot shared state — drop the read guard immediately
            let snapshot = {
                let s = shared.read().await;
                s.db.clone().map(|db| {
                    (
                        db,
                        s.llm.clone(),
                        s.api_llm.clone(),
                        s.synthesis_llm.clone(),
                        s.external_llm.clone(),
                        s.prompts.clone(),
                        s.tuning.refinery.clone(),
                        s.tuning.confidence.clone(),
                        s.tuning.distillation.clone(),
                        s.startup_model_load_reserved
                            .load(std::sync::atomic::Ordering::Acquire),
                    )
                })
            };

            let Some((
                db,
                llm,
                api_llm,
                synthesis_llm,
                external_llm,
                prompts,
                refinery_cfg,
                confidence_cfg,
                distillation_cfg,
                startup_model_load_reserved,
            )) = snapshot
            else {
                tracing::debug!("[scheduler] db not initialized, skipping poll");
                continue;
            };

            // Read routing consent and the knowledge root once per poll. Missing
            // pins authorize no background inference; deterministic work stays
            // available and pinned-but-missing providers never cross sources.
            let runtime_config = wenlan_core::config::load_config();
            let background_ai_enabled = runtime_config.background_ai_enabled();
            let everyday_pin = background_ai_enabled
                .then(|| {
                    wenlan_core::refinery::EverydaySource::parse(
                        runtime_config.everyday_source.as_deref(),
                    )
                })
                .flatten();
            // The library's main computer alone writes page text in the
            // background (see `wenlan_core::shared_space::library`). The
            // page writer pin carries the steep new-page and synthesis work,
            // the import window and the page-writer arrival; page growth is
            // gated at `AmbientAvailability::with_page_writing`.
            let page_writing_allowed = tokio::task::spawn_blocking(|| {
                wenlan_core::shared_space::library::page_writing_allowed_at(
                    &wenlan_core::shared_space::settings_path(),
                )
            })
            .await
            .unwrap_or(true);
            let synthesis_pin = automatic_synthesis_pin(
                background_ai_enabled && page_writing_allowed,
                runtime_config.synthesis_source.as_deref(),
            );
            if crate::lifecycle::shutdown_requested(&shutdown) {
                break;
            }
            let filesystem_resource_status =
                filesystem_resource_probe.sample(Instant::now(), resource_policy);
            // --- 0a. Linked Obsidian vaults: copy note changes both ways ---
            //
            // Each linked vault has a folder in the pages folder holding a
            // copy of every note; the page watcher below makes those copies
            // pages. Runs first, so an Obsidian edit reaches its page in the
            // same poll. Plain file reads and writes, no model.
            if !runtime_config.linked_vaults.is_empty() {
                let config = runtime_config.clone();
                match tokio::task::spawn_blocking(move || {
                    wenlan_core::linked_vault::bridge_all(&config)
                })
                .await
                {
                    Ok(results) => {
                        for (link, result) in results {
                            // Until the person lets the AI change the vault,
                            // its notes' pages are locked: an AI change waits
                            // for them instead of landing.
                            if let Ok(stats) = &result {
                                if !link.ai_may_edit() {
                                    for page in &stats.new_pages {
                                        if let Err(e) =
                                            db.set_page_review_required(page, true).await
                                        {
                                            tracing::warn!(
                                                "[scheduler] linked vault {}: lock {page}: {e}",
                                                link.folder
                                            );
                                        }
                                    }
                                }
                            }
                            match result {
                                Ok(stats) if stats != Default::default() => tracing::info!(
                                    "[scheduler] linked vault {}: {stats:?}",
                                    link.folder
                                ),
                                Ok(_) => {}
                                Err(e) => {
                                    tracing::warn!("[scheduler] linked vault {}: {e}", link.folder)
                                }
                            }
                        }
                    }
                    Err(e) => tracing::warn!("[scheduler] linked vaults: {e}"),
                }
            }
            // --- 0. Filesystem page watcher: md → DB ---
            //
            // md is canonical. When the user edits a page in Obsidian / VS
            // Code / etc., reflect the change back into the DB so refinery
            // and search stay aligned with what the user actually wrote.
            // Cheap: a dir scan + frontmatter parse + content compare per
            // file. No LLM, no embedding, no network. Skips files whose
            // origin_version frontmatter trails the DB (daemon wrote
            // last). Runs every poll so freshness ≈ POLL_INTERVAL.
            let knowledge_path = runtime_config.knowledge_path_or_default();
            let mut pages_edited = false;
            match wenlan_core::sources::page_watcher::sync_filesystem_edits(&db, &knowledge_path)
                .await
            {
                Ok(stats) if stats.applied > 0 => {
                    pages_edited = true;
                    tracing::info!(
                        "[scheduler] page-watcher applied {} fs_edit(s)",
                        stats.applied
                    );
                }
                Ok(_) => {}
                Err(e) => tracing::warn!("[scheduler] page-watcher error: {e}"),
            }
            // A rule the person wrote in a file counts at once (UX-SKILL-10):
            // no model, so this runs on every pass. It writes only when a
            // file was edited or a rules page joined, left or moved.
            crate::skill_grow::sync_rules_files_after_file_changes(
                &db,
                &knowledge_path,
                pages_edited,
            )
            .await;
            if crate::lifecycle::shutdown_requested(&shutdown) {
                break;
            }

            // --- 0b. Directory sources: cheap mtime/hash sync only (§4). ---
            //
            // Mirrors the page-watcher Step-0 as a cheap per-poll pass: run the
            // SAME sync routine the HTTP handler runs over each registered
            // Directory source (mtime+hash diff, deletion propagation — no LLM),
            // Changed files are queued here; the ambient controller claims at
            // most one bounded document slice after resource/cooldown admission.
            let directory_scope = directory_sync_scope(
                filesystem_resource_status,
                sample_host_activity,
                startup_model_load_reserved,
            );
            if let Some(scope) = directory_scope {
                if scope == DirectorySyncScope::FirstSyncOnly {
                    tracing::debug!(
                        "[scheduler] periodic directory sync deferred reason={:?}; scanning never-synced sources only",
                        filesystem_resource_status.block_reason
                    );
                }
                if sync_directory_sources_in_scope(&db, scope).await {
                    // A never-synced source just queued files (the app adds
                    // folders without calling sync). Give them the import
                    // lane once; later polls of that source never re-arm it.
                    if let Err(error) = write_signal.persist_and_request_import(&db, None).await {
                        tracing::warn!(
                            "[scheduler] failed to request import priority for first directory sync: {error}"
                        );
                    }
                }
            } else {
                tracing::debug!(
                    "[scheduler] directory sync deferred reason={:?}",
                    filesystem_resource_status.block_reason
                );
            }
            // Obsidian vaults embed changed notes directly. The ordinary pass
            // stores up to 50 changed notes per vault; while the CPU is busy
            // (the first-sync-only scope above) a pass still runs, under the
            // same memory and thermal gates, but stores only a few, so an
            // edit made in Obsidian does not wait for the machine to go idle.
            let obsidian_note_limit = match directory_scope {
                Some(DirectorySyncScope::All) => {
                    Some(crate::source_routes::obsidian_sync::OBSIDIAN_POLL_NOTE_LIMIT)
                }
                Some(DirectorySyncScope::FirstSyncOnly) => {
                    Some(crate::source_routes::obsidian_sync::OBSIDIAN_BUSY_NOTE_LIMIT)
                }
                None => None,
            };
            if let Some(note_limit) = obsidian_note_limit {
                sync_obsidian_sources(&shared, &db, note_limit).await;
            }
            // The library, shared Spaces and pages: one pass of each with its shared
            // folder. Heat and low memory only slow it down (`EASY_TURN`). A
            // Space whose pass the route is running is skipped; a folder that
            // is not there pauses it.
            let has_room = directory_scope.is_some();
            if sharing_pass_due(has_room, last_sharing_pass.map(|at| at.elapsed())) {
                let person_name = wenlan_core::shared_space::person_name(&db)
                    .await
                    .unwrap_or_default();
                let rules_edit_proposals = if wenlan_core::rulesync_personal::enabled() {
                    crate::rulesync_routes::sent_edit_proposal_ids().unwrap_or_else(|error| {
                        tracing::warn!("[rulesync] could not inspect confirmed edits: {error:#}");
                        Vec::new()
                    })
                } else {
                    Vec::new()
                };
                crate::spaces_routes::meet_late(&shared).await;
                let runs = wenlan_core::shared_space::sync_shared_spaces(
                    &db,
                    &wenlan_core::shared_space::settings_path(),
                    Some(knowledge_path.as_path()),
                    person_name.as_deref(),
                    &rules_edit_proposals,
                    (!has_room).then_some(wenlan_core::shared_space::EASY_TURN),
                )
                .await;
                for (_, run) in &runs {
                    if !run.refused_proposals.is_empty() {
                        if let Err(error) =
                            crate::rulesync_routes::reopen_edits_after_old_host_refusal(
                                &run.refused_proposals,
                            )
                        {
                            tracing::warn!("[rulesync] could not keep the refused shared edit waiting: {error:#}");
                        }
                    }
                }
                // Memories taken from another computer wait for a vector, and
                // for room to make it.
                memories_without_vector += runs
                    .iter()
                    .map(|(_, run)| run.counts.memories_applied)
                    .sum::<u32>();
                if has_room {
                    crate::spaces_routes::wake_embedding_for_memories(std::mem::take(
                        &mut memories_without_vector,
                    ));
                }
                crate::rulesync_routes::sidebar_order_tick(&shared, &db).await;
                if wenlan_core::rulesync_personal::enabled() {
                    crate::rulesync_routes::library_tick(&shared, &db).await;
                    crate::skill_grow::sync_rules_files_quietly(
                        &db,
                        Some(knowledge_path.as_path()),
                    )
                    .await;
                }
                last_sharing_pass = Some(Instant::now());
            }
            if crate::lifecycle::shutdown_requested(&shutdown) {
                break;
            }

            // Filesystem sync can take long enough for fresh writes to arrive;
            // all time comparisons below must use a post-sync clock sample.
            let now = Instant::now();
            let host_activity = sample_host_activity();
            let resource_status = apply_power_source(
                apply_host_activity(resource_probe.sample(now, resource_policy), host_activity),
                sample_low_battery(),
                background_route_runs_here(everyday_pin),
            );
            let import_route_uses_on_device = matches!(
                everyday_pin,
                Some(wenlan_core::refinery::EverydaySource::OnDevice)
            ) || matches!(
                synthesis_pin,
                Some(wenlan_core::refinery::SynthesisSource::OnDevice)
            );
            let import_block_reason = import_priority_block_reason(
                resource_status,
                host_activity,
                startup_model_load_reserved,
                import_route_uses_on_device,
            );
            let document_prep_block_reason = import_document_prep_block_reason(
                resource_status,
                host_activity,
                startup_model_load_reserved,
            );

            // Publish the gate state this tick actually observed so
            // `/api/ambient/status` can report it without re-sampling
            // CPU/host-activity independently (see `AmbientGateSnapshot`).
            {
                let import_snapshot = write_signal.import_priority_snapshot();
                let import_priority_admitted = import_lane_open(
                    import_snapshot,
                    write_signal.import_priority_should_finish(now),
                    now,
                    if import_snapshot.is_some_and(|import| import.document_prep_open())
                        && document_prep_block_reason.is_none()
                    {
                        None
                    } else {
                        import_block_reason
                    },
                );
                let ambient_gate = {
                    let state = shared.read().await;
                    state.ambient_gate.clone()
                };
                *ambient_gate.lock().unwrap() = Some(AmbientGateSnapshot {
                    admitted: resource_status.admitted,
                    import_priority_admitted,
                    blocked_reason: resource_status
                        .block_reason
                        .map(|reason| format!("{reason:?}")),
                    sampled_at_epoch: chrono::Utc::now().timestamp(),
                });
            }

            // All automatic heavy work shares the same resource and cooldown
            // gate as the ambient lanes. The Idle recap trigger additionally
            // keeps its Wenlan-write batching window in trigger selection.
            refresh_last_write_activity(&write_signal, &mut last_write_activity);
            let changed_deferred_reason = observe_deferred_resource_reason(
                &mut last_deferred_resource_reason,
                resource_status.admitted,
                resource_status.block_reason,
            );
            if !resource_status.admitted {
                let log_deferred = |reason: ResourceBlockReason| {
                    format!(
                        "[scheduler] heavy work deferred reason={reason:?} cpu_percent={:?} available_memory_mb={:?}",
                        resource_status
                            .snapshot
                            .map(|snapshot| snapshot.cpu_usage_percent),
                        resource_status.snapshot.map(|snapshot| {
                            snapshot.available_memory_bytes / (1024 * 1024)
                        }),
                    )
                };
                if let Some(reason) = changed_deferred_reason {
                    tracing::info!("{}", log_deferred(reason));
                } else if let Some(reason) = resource_status.block_reason {
                    tracing::debug!("{}", log_deferred(reason));
                }
            }
            drain_expired_unactionable_bursts(&write_signal, now);
            let snap = write_signal.snapshot();

            // A fresh import gets a short, event-driven head start. This lane
            // is deliberately before ordinary automatic work: it uses the
            // same existing ambient slices, but ignores foreground-idle and
            // CPU threshold/cooldown gates while retaining memory, thermal,
            // provider-consent, startup-reservation, and shutdown guards.
            // A page writer that arrives after the material (a pin set later,
            // an on-device model that finished loading) arms the same import
            // window for material no page cites yet, so it gets written
            // without the person asking again. Only Automatic has a pin here.
            let page_writer_usable = synthesis_pin.is_some()
                && wenlan_core::refinery::resolve_synthesis(
                    synthesis_pin,
                    synthesis_llm.as_ref(),
                    api_llm.as_ref(),
                    external_llm.as_ref(),
                    llm.as_ref(),
                )
                .llm
                .is_some();
            if page_writer_arrival.observe(synthesis_pin, page_writer_usable)
                && !write_signal.import_priority_active()
            {
                match wenlan_core::steep_new::new_material_count(
                    &db,
                    &wenlan_core::read_scope::ReadScope::Global,
                )
                .await
                {
                    Ok(waiting) if waiting > 0 => {
                        match write_signal.persist_and_request_import(&db, None).await {
                            Ok(()) => tracing::info!(
                                "[scheduler] page writer ready route={} waiting={waiting}; armed the import window",
                                synthesis_pin.map_or("none", |pin| pin.as_str()),
                            ),
                            Err(error) => tracing::warn!(
                                "[scheduler] failed to arm the import window for a late page writer: {error}"
                            ),
                        }
                    }
                    Ok(_) => {}
                    Err(error) => tracing::warn!(
                        "[scheduler] could not count material waiting for a page: {error}"
                    ),
                }
            }

            let mut import_work_ran = false;
            let import_lane_was_open = write_signal.import_priority_snapshot().is_some();
            if let Some(import_snapshot) = write_signal.import_priority_snapshot() {
                let import_generation = import_snapshot.generation;
                if write_signal.import_priority_mark_started() {
                    tracing::info!(
                        "[scheduler] import priority started deadline_epoch={} max_slices={}",
                        import_snapshot.deadline_epoch,
                        IMPORT_PRIORITY_MAX_AMBIENT_SLICES,
                    );
                }
                if now >= import_snapshot.deadline
                    || write_signal.import_priority_should_finish(now)
                {
                    if finish_import_priority(&write_signal, &db, import_generation).await {
                        tracing::info!("[scheduler] import priority finished reason=deadline");
                    }
                } else {
                    let everyday_provider = resolve_ambient_provider(
                        everyday_pin,
                        api_llm.as_ref(),
                        external_llm.as_ref(),
                        llm.as_ref(),
                    );
                    // Background AI off resolves no provider either.
                    let prep_only = everyday_provider.is_none();
                    if prep_only {
                        write_signal.import_priority_keep_preparing_documents();
                    }
                    let import_snapshot = write_signal
                        .import_priority_snapshot()
                        .unwrap_or(import_snapshot);
                    let turn = plan_import_lane_turn(
                        &import_snapshot,
                        chrono::Utc::now().timestamp(),
                        import_block_reason,
                        document_prep_block_reason,
                        everyday_provider.is_some(),
                        everyday_pin.is_some(),
                    );
                    match turn {
                        ImportLaneTurn::Wait(reason) => {
                            tracing::debug!(
                                "[scheduler] import priority deferred reason={}",
                                reason.log_reason()
                            );
                        }
                        ImportLaneTurn::FinishNoAuthorizedProvider => {
                            if finish_import_priority(&write_signal, &db, import_generation).await {
                                tracing::info!(
                                    "[scheduler] import priority finished reason=no_authorized_provider"
                                );
                            }
                        }
                        ImportLaneTurn::DocumentPrep | ImportLaneTurn::Inference => {
                            let ambient_run_lock = {
                                let state = shared.read().await;
                                state.ambient_run_lock.clone()
                            };
                            match ambient_run_lock.try_lock() {
                                Err(_) => {
                                    // Contention runs and records nothing, so the
                                    // lane stays open and replans next tick.
                                    tracing::debug!(
                                    "[scheduler] import priority deferred reason=ambient_run_lock"
                                );
                                }
                                Ok(_ambient_run_guard) => {
                                    let Some(current) = write_signal.import_priority_snapshot()
                                    else {
                                        continue;
                                    };
                                    let processing_generation = current.generation;
                                    if turn == ImportLaneTurn::DocumentPrep {
                                        let (prepared, report) = run_import_document_prep_turn(
                                            &db,
                                            &prompts,
                                            &knowledge_path,
                                            &mut document_prep_claim_log,
                                            IMPORT_DOCUMENT_PREP_TURN,
                                            &shutdown,
                                        )
                                        .await;
                                        if prepared > 0
                                            && report.outcome != DocumentPrepOutcome::Prepared
                                        {
                                            write_signal.import_priority_note_document(
                                                processing_generation,
                                                DocumentPrepOutcome::Prepared,
                                                chrono::Utc::now().timestamp(),
                                            );
                                        }
                                        write_signal.import_priority_note_document(
                                            processing_generation,
                                            report.outcome,
                                            chrono::Utc::now().timestamp(),
                                        );
                                        import_work_ran = prepared > 0
                                            || !matches!(
                                                report.outcome,
                                                DocumentPrepOutcome::Idle
                                                    | DocumentPrepOutcome::ClaimFailed
                                            );
                                        // A prepared document is material the
                                        // page writer has not seen yet: keep
                                        // the lane open for it, up to its
                                        // hard cap. So does prep that runs
                                        // alone (see `prep_extends_import_lane`).
                                        let turn_outcome = if prepared > 0 {
                                            DocumentPrepOutcome::Prepared
                                        } else {
                                            report.outcome
                                        };
                                        if prep_extends_import_lane(
                                            turn_outcome,
                                            synthesis_pin,
                                            prep_only,
                                        ) {
                                            match write_signal
                                                .extend_import_priority(
                                                    &db,
                                                    processing_generation,
                                                )
                                                .await
                                            {
                                                Ok(Some(deadline_epoch)) => tracing::info!(
                                                    "[scheduler] import priority extended deadline_epoch={deadline_epoch} reason=document_prepared"
                                                ),
                                                Ok(None) => {}
                                                Err(error) => tracing::warn!(
                                                    "[scheduler] failed to persist import priority extension: {error}"
                                                ),
                                            }
                                        }
                                        if import_work_ran {
                                            tracing::info!(
                                            "[scheduler] import priority document_prep done prepared={prepared} outcome={:?} slice={} panicked={} elapsed_ms={}",
                                            report.outcome,
                                            current.ambient_slices.saturating_add(1),
                                            report.panicked,
                                            report.elapsed.as_millis(),
                                        );
                                        }
                                    } else if !wenlan_core::config::load_config()
                                        .background_ai_enabled()
                                    {
                                        tracing::debug!(
                                            "[scheduler] import priority inference deferred: background AI off"
                                        );
                                    } else if let Some(phase) = current.synthesis_phase {
                                        let shared_calls =
                                            Arc::new(std::sync::atomic::AtomicUsize::new(0));
                                        let phase_kind = match phase {
                                            ImportSynthesisPhase::Detect => {
                                                wenlan_core::refinery::Phase::Detect
                                            }
                                            ImportSynthesisPhase::Emergence => {
                                                wenlan_core::refinery::Phase::Emergence
                                            }
                                        };
                                        let call_budget = automatic_phase_call_budget(phase_kind);
                                        let budgeted_llm = with_shared_automatic_budget(
                                            llm.as_ref(),
                                            shared_calls.clone(),
                                            call_budget,
                                        );
                                        let budgeted_api_llm = with_shared_automatic_budget(
                                            api_llm.as_ref(),
                                            shared_calls.clone(),
                                            call_budget,
                                        );
                                        let budgeted_synthesis_llm = with_shared_automatic_budget(
                                            synthesis_llm.as_ref(),
                                            shared_calls.clone(),
                                            call_budget,
                                        );
                                        let budgeted_external_llm = with_shared_automatic_budget(
                                            external_llm.as_ref(),
                                            shared_calls,
                                            call_budget,
                                        );
                                        let synthesis_available =
                                            wenlan_core::refinery::resolve_synthesis(
                                                synthesis_pin,
                                                budgeted_synthesis_llm.as_ref(),
                                                budgeted_api_llm.as_ref(),
                                                budgeted_external_llm.as_ref(),
                                                budgeted_llm.as_ref(),
                                            )
                                            .llm
                                            .is_some();
                                        if !synthesis_available {
                                            if synthesis_pin.is_none()
                                                && finish_import_priority(
                                                    &write_signal,
                                                    &db,
                                                    import_generation,
                                                )
                                                .await
                                            {
                                                tracing::info!(
                                                "[scheduler] import priority finished reason=no_authorized_synthesis_provider"
                                            );
                                            } else {
                                                tracing::debug!(
                                                "[scheduler] import priority deferred reason=pinned_synthesis_provider_loading"
                                            );
                                            }
                                        } else if phase == ImportSynthesisPhase::Emergence
                                            && paid_daily_cap_reached(
                                                &db,
                                                synthesis_pin,
                                                &mut paid_cap_logged_day,
                                            )
                                            .await
                                        {
                                            write_signal.import_priority_finish_synthesis(
                                                processing_generation,
                                            );
                                        } else {
                                            tracing::info!(
                                                "[scheduler] import priority phase={phase_kind} started pass={}",
                                                current.synthesis_retries.saturating_add(1),
                                            );
                                            let outcome = fire_steep_phase_safe(
                                                &db,
                                                budgeted_llm.as_ref(),
                                                budgeted_api_llm.as_ref(),
                                                budgeted_synthesis_llm.as_ref(),
                                                budgeted_external_llm.as_ref(),
                                                &prompts,
                                                &refinery_cfg,
                                                &confidence_cfg,
                                                &distillation_cfg,
                                                wenlan_core::refinery::TriggerKind::Idle,
                                                phase_kind,
                                                "ImportPriority",
                                            )
                                            .await;
                                            write_signal.import_priority_note_phase(
                                                processing_generation,
                                                phase,
                                                ImportSynthesisOutcome {
                                                    progressed: outcome.progressed,
                                                    more: outcome.more,
                                                    pages_created: outcome.pages_created,
                                                },
                                            );
                                            // Keep writing while material is
                                            // left: a turn that moved the queue
                                            // on and reports more extends the
                                            // lane, up to its hard cap.
                                            if phase == ImportSynthesisPhase::Emergence
                                                && outcome.progressed
                                                && outcome.more
                                            {
                                                match write_signal
                                                    .extend_import_priority(
                                                        &db,
                                                        processing_generation,
                                                    )
                                                    .await
                                                {
                                                    Ok(Some(deadline_epoch)) => tracing::info!(
                                                        "[scheduler] import priority extended deadline_epoch={deadline_epoch} reason=more_material"
                                                    ),
                                                    Ok(None) => {}
                                                    Err(error) => tracing::warn!(
                                                        "[scheduler] failed to persist import priority extension: {error}"
                                                    ),
                                                }
                                            }
                                            note_paid_pages(
                                                &db,
                                                synthesis_pin,
                                                outcome.pages_created,
                                            )
                                            .await;
                                            import_work_ran = true;
                                            tracing::info!(
                                            "[scheduler] import priority phase={} done selected={} progressed={} more={} pages_created={} retryable={} panicked={}",
                                            phase_kind,
                                            outcome.selected,
                                            outcome.progressed,
                                            outcome.more,
                                            outcome.pages_created,
                                            outcome.retryable,
                                            outcome.panicked,
                                        );
                                            if let Some(after) =
                                                write_signal.import_priority_snapshot()
                                            {
                                                if after.synthesis_retries
                                                    > current.synthesis_retries
                                                {
                                                    tracing::info!(
                                                        "[scheduler] import priority wrote no page this pass; preparing and linking again before the next detect retry={}",
                                                        after.synthesis_retries
                                                    );
                                                }
                                            }
                                        }
                                    } else if current.ambient_slices
                                        < IMPORT_PRIORITY_MAX_AMBIENT_SLICES
                                    {
                                        let job = current.next_job;
                                        tracing::info!(
                                        "[scheduler] import priority job={job:?} started slice={}",
                                        current.ambient_slices.saturating_add(1),
                                    );
                                        let report = run_ambient_job_safe(
                                            job,
                                            &db,
                                            llm.as_ref(),
                                            api_llm.as_ref(),
                                            external_llm.as_ref(),
                                            everyday_pin,
                                            &prompts,
                                            &refinery_cfg,
                                            &distillation_cfg,
                                            Some(knowledge_path.as_path()),
                                        )
                                        .await;
                                        write_signal.import_priority_note_ambient(
                                            processing_generation,
                                            report.selected,
                                        );
                                        import_work_ran = true;
                                        tracing::info!(
                                        "[scheduler] import priority job={:?} done selected={} llm_calls={} panicked={} elapsed_ms={}",
                                        report.job,
                                        report.selected,
                                        report.llm_calls,
                                        report.panicked,
                                        report.elapsed.as_millis(),
                                    );
                                    }
                                    let finished =
                                        write_signal.import_priority_should_finish(Instant::now());
                                    if finished
                                        && finish_import_priority(
                                            &write_signal,
                                            &db,
                                            processing_generation,
                                        )
                                        .await
                                    {
                                        tracing::info!(
                                        "[scheduler] import priority finished reason=bounded_work"
                                    );
                                    }
                                }
                            };
                        }
                    }
                }
            }

            if import_lane_was_open && write_signal.import_priority_snapshot().is_none() {
                // The lane ended (its work, deadline or hard cap, the paid cap): what it
                // did not write waits for the idle-gated rounds.
                idle_rearm.note_material_waiting();
            }

            let selected_automatic = if background_ai_enabled
                && wenlan_core::config::load_config().background_ai_enabled()
                && !import_work_ran
                && automatic_heavy_turn_allowed(
                    background_heavy_resource_admitted(
                        resource_status,
                        startup_model_load_reserved,
                        matches!(
                            synthesis_pin,
                            Some(wenlan_core::refinery::SynthesisSource::OnDevice)
                        ),
                    ),
                    ambient_turn_owed,
                    now,
                    ambient_schedule.next_allowed_at,
                ) {
                steep_batch
                    .as_ref()
                    .map(|batch| batch.trigger.clone())
                    .or_else(|| {
                        select_due_automatic_trigger(
                            now,
                            &snap,
                            maintenance_admission(
                                maintenance_pending,
                                maintenance_stage_ran_since_steep,
                            ),
                            last_write_activity,
                            idle_fired,
                            last_daily,
                            last_backstop,
                        )
                    })
            } else {
                None
            };
            let mut automatic_work_ran = false;

            if let Some(trigger) = selected_automatic {
                let shared_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
                let budgeted_llm =
                    with_shared_automatic_budget(llm.as_ref(), shared_calls.clone(), 1);
                let budgeted_api_llm =
                    with_shared_automatic_budget(api_llm.as_ref(), shared_calls.clone(), 1);
                let budgeted_synthesis_llm =
                    with_shared_automatic_budget(synthesis_llm.as_ref(), shared_calls.clone(), 1);
                let budgeted_external_llm =
                    with_shared_automatic_budget(external_llm.as_ref(), shared_calls.clone(), 1);
                let maintenance_llm = resolve_maintenance_provider(
                    synthesis_pin,
                    budgeted_synthesis_llm.as_ref(),
                    budgeted_api_llm.as_ref(),
                    budgeted_external_llm.as_ref(),
                    budgeted_llm.as_ref(),
                );
                let label = match &trigger {
                    AutomaticTrigger::Maintenance => "Maintenance",
                    AutomaticTrigger::BurstEnd { .. } => "BurstEnd",
                    AutomaticTrigger::Idle => "Idle",
                    AutomaticTrigger::Daily => "Daily",
                    AutomaticTrigger::Backstop => "Backstop",
                };
                // Setup and provider resolution may race with a stop request.
                // Re-check the sticky signal at the final launch boundary so
                // shutdown never starts a new steep/maintenance item.
                if crate::lifecycle::shutdown_requested(&shutdown) {
                    break;
                }

                let (automatic_selected, automatic_panicked) = match trigger {
                    AutomaticTrigger::Maintenance => {
                        if maintenance_round.is_none() {
                            let cursor = load_automatic_maintenance_cursor(&db).await;
                            maintenance_round = Some(AutomaticMaintenanceRound::new(cursor));
                        }
                        let stage = maintenance_round
                            .as_ref()
                            .and_then(AutomaticMaintenanceRound::next_stage)
                            .expect("pending maintenance round has a stage");
                        tracing::info!(
                            "[scheduler] Maintenance stage={stage} — deferred automatic turn"
                        );
                        if !wenlan_core::config::load_config().background_ai_enabled() {
                            continue;
                        }
                        let outcome = fire_maintenance_stage_safe(
                            db.as_ref(),
                            maintenance_llm.as_ref(),
                            &prompts,
                            &distillation_cfg,
                            Some(knowledge_path.as_path()),
                            stage,
                            label,
                        )
                        .await;
                        let (disposition, cursor) = {
                            let round = maintenance_round
                                .as_mut()
                                .expect("maintenance round survives its stage");
                            let disposition = round.complete_stage(stage, outcome);
                            (disposition, round.cursor_after_attempt(stage))
                        };
                        persist_automatic_maintenance_cursor(&db, cursor).await;
                        if disposition == AutomaticBatchDisposition::Complete {
                            maintenance_round = None;
                            maintenance_pending = false;
                            maintenance_stage_ran_since_steep = false;
                        } else {
                            maintenance_stage_ran_since_steep = true;
                        }
                        (outcome.selected, outcome.panicked)
                    }
                    trigger => {
                        maintenance_stage_ran_since_steep = false;
                        if steep_batch.is_none() {
                            let kind = trigger
                                .steep_kind()
                                .expect("maintenance handled in the previous match arm");
                            let cursor = load_automatic_phase_cursor(&db, kind).await;
                            steep_batch = Some(AutomaticSteepBatch::new(trigger.clone(), cursor));
                        }
                        let (kind, phase) = {
                            let batch = steep_batch
                                .as_ref()
                                .expect("automatic steep batch initialized above");
                            (
                                batch
                                    .trigger
                                    .steep_kind()
                                    .expect("automatic steep batch has a steep trigger"),
                                batch
                                    .next_phase()
                                    .expect("automatic steep batch has an eligible phase"),
                            )
                        };
                        if let AutomaticTrigger::BurstEnd {
                            agent, writes, gap, ..
                        } = &trigger
                        {
                            tracing::info!(
                                "[scheduler] BurstEnd phase={} for agent '{}' — {} writes, gap {:?}",
                                phase,
                                agent,
                                writes,
                                gap
                            );
                        } else {
                            tracing::info!("[scheduler] {label} phase={phase}");
                        }
                        if !wenlan_core::config::load_config().background_ai_enabled() {
                            continue;
                        }
                        let outcome = if phase == wenlan_core::refinery::Phase::Emergence
                            && paid_daily_cap_reached(&db, synthesis_pin, &mut paid_cap_logged_day)
                                .await
                        {
                            // Not progressed: the batch drops Emergence for
                            // this round; the rest waits for the next day.
                            AutomaticPhaseOutcome::default()
                        } else {
                            let call_budget = automatic_phase_call_budget(phase);
                            let phase_llm = with_shared_automatic_budget(
                                llm.as_ref(),
                                shared_calls.clone(),
                                call_budget,
                            );
                            let phase_api_llm = with_shared_automatic_budget(
                                api_llm.as_ref(),
                                shared_calls.clone(),
                                call_budget,
                            );
                            let phase_synthesis_llm = with_shared_automatic_budget(
                                synthesis_llm.as_ref(),
                                shared_calls.clone(),
                                call_budget,
                            );
                            let phase_external_llm = with_shared_automatic_budget(
                                external_llm.as_ref(),
                                shared_calls.clone(),
                                call_budget,
                            );
                            fire_steep_phase_safe(
                                &db,
                                phase_llm.as_ref(),
                                phase_api_llm.as_ref(),
                                phase_synthesis_llm.as_ref(),
                                phase_external_llm.as_ref(),
                                &prompts,
                                &refinery_cfg,
                                &confidence_cfg,
                                &distillation_cfg,
                                kind,
                                phase,
                                label,
                            )
                            .await
                        };
                        note_paid_pages(&db, synthesis_pin, outcome.pages_created).await;
                        let (disposition, cursor) = {
                            let batch = steep_batch
                                .as_mut()
                                .expect("automatic steep batch survives its phase");
                            let disposition = batch.complete_phase(phase, outcome);
                            (disposition, batch.cursor_after_attempt(phase))
                        };
                        // Persist after every attempt, including captured errors
                        // and panics, so one poison phase cannot pin restarts.
                        persist_automatic_phase_cursor(&db, kind, cursor).await;

                        if disposition == AutomaticBatchDisposition::Complete {
                            let completed = steep_batch
                                .take()
                                .expect("completed automatic steep batch exists")
                                .trigger;
                            if queues_maintenance_followup(&completed) {
                                maintenance_pending = true;
                            }
                            match completed {
                                AutomaticTrigger::BurstEnd {
                                    agent, last_write, ..
                                } => {
                                    write_signal.drain_up_to(&agent, last_write);
                                }
                                AutomaticTrigger::Idle => idle_fired = true,
                                AutomaticTrigger::Daily => {
                                    last_daily = Instant::now();
                                    let epoch = chrono::Utc::now().timestamp().to_string();
                                    if let Err(error) =
                                        db.set_app_metadata("last_daily_steep_ts", &epoch).await
                                    {
                                        tracing::warn!(
                                            "[scheduler] failed to persist last_daily_steep_ts: {error}"
                                        );
                                    }
                                }
                                AutomaticTrigger::Backstop => last_backstop = Instant::now(),
                                AutomaticTrigger::Maintenance => unreachable!(
                                    "maintenance never enters an automatic steep batch"
                                ),
                            }
                        }
                        (outcome.selected, outcome.panicked)
                    }
                };
                automatic_work_ran = true;
                // A multi-phase steep or maintenance round must yield one
                // admitted slot to the ambient round-robin before continuing.
                ambient_turn_owed = true;
                let completion = Instant::now();
                let llm_calls = shared_calls.load(std::sync::atomic::Ordering::SeqCst);
                if automatic_work_consumes_thermal_turn(
                    automatic_selected,
                    llm_calls,
                    automatic_panicked,
                ) {
                    ambient_schedule.note_thermal_work_completion(
                        completion,
                        completion.saturating_duration_since(now),
                        thermal_policy,
                    );
                }
                tracing::info!(
                    "[scheduler] automatic trigger={} selected={} llm_calls={} panicked={} elapsed_ms={} next_eligible_ms={}",
                    label,
                    automatic_selected,
                    llm_calls,
                    automatic_panicked,
                    completion.saturating_duration_since(now).as_millis(),
                    ambient_schedule
                        .next_allowed_at
                        .saturating_duration_since(completion)
                        .as_millis(),
                );
            }
            if crate::lifecycle::shutdown_requested(&shutdown) {
                break;
            }

            let look_every = Duration::from_secs(wenlan_core::steep_new::STALL_LOOK_SECS as u64);
            if last_stall_look.is_none_or(|last| now.duration_since(last) >= look_every) {
                last_stall_look = Some(now);
                let look_at = chrono::Utc::now().timestamp();
                // A computer that is not the library's main one never writes pages.
                let on = page_writing_allowed
                    && wenlan_core::config::load_config().background_ai_enabled();
                if let Err(error) = wenlan_core::steep_new::look_for_stall(&db, on, look_at).await {
                    tracing::warn!("[scheduler] stall look error: {error}");
                }
            }

            if let Err(error) =
                run_derived_receipt_sweep_if_due(&mut last_derived_receipt_sweep, now, || {
                    db.record_derived_artifact_sweep()
                })
                .await
            {
                tracing::warn!("[scheduler] derived receipt sweep error: {error}");
            }
            if crate::lifecycle::shutdown_requested(&shutdown) {
                break;
            }

            // --- Housekeeping: model-free upkeep, in both steep modes. ---
            //
            // Decay, promotion, pruning and eviction run once a day whatever
            // the mode. In On demand mode the same daily run also queues one
            // pass over the maintenance stages that only detect work, so
            // review cards and orphan labels still appear for the user's AI
            // to act on. Import priority defers both.
            if !import_work_ran && !write_signal.import_priority_active() {
                if one_time_cleanup_tries_left > 0 {
                    one_time_cleanup_tries_left -= 1;
                    let report = wenlan_core::housekeeping::run_one_time_cleanups(&db).await;
                    if report.hub_links_removed > 0
                        || report.duplicate_recaps_removed > 0
                        || report.archived_primaries.moved + report.archived_primaries.unfiled > 0
                    {
                        tracing::info!(
                            "[scheduler] one-time cleanup: hub_links_removed={} duplicate_recaps_removed={} archived_primaries_moved={} archived_primaries_unfiled={}",
                            report.hub_links_removed,
                            report.duplicate_recaps_removed,
                            report.archived_primaries.moved,
                            report.archived_primaries.unfiled,
                        );
                    }
                    if report.errors.is_empty() {
                        one_time_cleanup_tries_left = 0;
                    } else {
                        tracing::warn!("[scheduler] one-time cleanup: errors={:?}", report.errors);
                    }
                }
                let now_epoch = chrono::Utc::now().timestamp();
                if wenlan_core::housekeeping::housekeeping_due(
                    wenlan_core::housekeeping::last_housekeeping_run(&db).await,
                    now_epoch,
                ) {
                    // The trust scan reads first, so its report names what
                    // this run's orphaned-source cleanup is about to remove.
                    match wenlan_core::trust_scan::run_and_store(
                        &db,
                        Some(knowledge_path.as_path()),
                        now_epoch,
                    )
                    .await
                    {
                        Ok(scan) => tracing::info!(
                            "[scheduler] trust scan: pages={} damaged={} cjk_losses={} source_mismatches={} sourceless={} dangling_links={} dangling_listed={} outside_edit_false_positives={:?} backfill_give_ups={} errors={:?}",
                            scan.counts.pages_scanned,
                            scan.damaged_pages.len(),
                            scan.counts.cjk_losses,
                            scan.counts.source_mismatches,
                            scan.counts.sourceless_pages,
                            scan.counts.dangling_links,
                            scan.counts.dangling_listed,
                            scan.counts.outside_edit_false_positives,
                            scan.counts.backfill_give_ups,
                            scan.errors,
                        ),
                        Err(error) => tracing::warn!("[scheduler] trust scan not stored: {error}"),
                    }
                    let report = wenlan_core::housekeeping::run_housekeeping(&db, now_epoch).await;
                    tracing::info!(
                        "[scheduler] housekeeping: decayed={} promoted={} rejections_pruned={} search_words_erased={} orphaned_page_sources={} hub_links_removed={} archived_primaries_refiled={} evicted={} errors={:?}",
                        report.memories_decayed,
                        report.memories_promoted,
                        report.rejections_pruned,
                        report.search_words_erased,
                        report.orphaned_page_sources,
                        report.hub_links_removed,
                        report.archived_primaries_refiled,
                        report.memories_evicted,
                        report.errors,
                    );
                    if !background_ai_enabled && on_demand_maintenance_round.is_none() {
                        on_demand_maintenance_round = Some(AutomaticMaintenanceRound::model_free());
                    }
                }
                if background_ai_enabled {
                    // Automatic mode runs these stages in its own round.
                    on_demand_maintenance_round = None;
                } else if !automatic_work_ran && resource_status.admitted {
                    if let Some(stage) = on_demand_maintenance_round
                        .as_ref()
                        .and_then(AutomaticMaintenanceRound::next_stage)
                    {
                        let outcome = fire_maintenance_stage_safe(
                            db.as_ref(),
                            None,
                            &prompts,
                            &distillation_cfg,
                            Some(knowledge_path.as_path()),
                            stage,
                            "OnDemand",
                        )
                        .await;
                        let round = on_demand_maintenance_round
                            .as_mut()
                            .expect("on-demand maintenance round survives its stage");
                        if round.complete_stage(stage, outcome)
                            == AutomaticBatchDisposition::Complete
                        {
                            on_demand_maintenance_round = None;
                        }
                    }
                }
            }
            if crate::lifecycle::shutdown_requested(&shutdown) {
                break;
            }

            // --- 5. Ambient enrichment: drain every currently-due job once
            //        per quiet tick — at most one full round-robin lap
            //        (`AmbientJob::ALL.len()` attempts) — each still capped
            //        at one durable slice / one LLM request maximum. Never
            //        detached. Looping here (instead of firing only the
            //        first due job) is what lets a later-cursor job such as
            //        Citation run in the same quiet window as an
            //        always-due earlier one such as Document; the resource
            //        gate is still checked once on entry, not per job, so a
            //        long drain cannot be interrupted mid-lap by its own
            //        thermal cooldown. ---
            refresh_last_write_activity(&write_signal, &mut last_write_activity);
            let ambient_now = Instant::now();
            if !automatic_work_ran
                && ambient_turn_allowed(
                    background_heavy_resource_admitted(
                        resource_status,
                        startup_model_load_reserved,
                        matches!(
                            everyday_pin,
                            Some(wenlan_core::refinery::EverydaySource::OnDevice)
                        ),
                    ),
                    ambient_now,
                    ambient_schedule.next_allowed_at,
                )
            {
                // A force-sweep request (`POST /api/ambient/sweep`) and this
                // tick's own ambient section must never run concurrently: two
                // ambient jobs in flight at once means doubled on-device LLM
                // contention and a real risk of the same document/page being
                // claimed twice. `try_lock` (never `.lock().await`) because
                // the scheduler must keep servicing its OTHER duties every
                // poll — it must not block behind a force-sweep lap that can
                // run for minutes. `ambient_turn_owed` is deliberately left
                // untouched when the lock is contended: the ambient lane did
                // not get its turn this tick, so it must not be marked as
                // having received one (that would starve it behind a
                // long-running sweep).
                let ambient_run_lock = {
                    let state = shared.read().await;
                    state.ambient_run_lock.clone()
                };
                match ambient_run_lock.try_lock() {
                    Err(_) => {
                        tracing::debug!(
                            "[scheduler] ambient tick skipped: force-sweep holds the ambient-run lock"
                        );
                    }
                    Ok(_ambient_run_guard) => {
                        let ambient_provider_available = resolve_ambient_provider(
                            everyday_pin,
                            api_llm.as_ref(),
                            external_llm.as_ref(),
                            llm.as_ref(),
                        )
                        .is_some();
                        let availability =
                            AmbientAvailability::for_provider(ambient_provider_available)
                                .with_page_writing(page_writing_allowed);
                        // Post-lap thermal accounting: the cooldown must
                        // reflect the FULL lap's wall time, not just the last
                        // job run. `note_thermal_work_completion` used to be
                        // called once per job inside this loop with that
                        // job's own `report.elapsed` — harmless when a tick
                        // could only ever run one job, but now that
                        // `drain_due` can return several jobs in one lap,
                        // only the LAST thermal-consuming job's (typically
                        // much smaller) elapsed time would size the cooldown,
                        // silently discarding every earlier job's wall time
                        // and undershooting the duty-cycle budget.
                        // Accumulate a lap-consumed flag instead and charge
                        // the cooldown once after the loop, against the
                        // whole lap's elapsed time.
                        let mut lap_consumed_thermal_turn = false;
                        let mut first_item = true;
                        for job in ambient_schedule.drain_due(ambient_now, availability) {
                            // The gate was read on entry; read it again before
                            // every later item (UX-QUIET-1).
                            if !std::mem::take(&mut first_item) {
                                // Takes a second, so who is here is read after it.
                                let others = sample_others().await;
                                if !ambient_item_may_start(
                                    sample_host_activity(),
                                    sample_low_battery(),
                                    everyday_pin,
                                    others,
                                ) {
                                    tracing::info!(
                                        "[scheduler] ambient lap stopped before job={job:?}: the computer is in use, warm, busy, short of memory, or low on battery"
                                    );
                                    break;
                                }
                            }
                            // A toggle can land during this lap. Do not start
                            // another inference job after an explicit Off.
                            if !matches!(job, AmbientJob::Document | AmbientJob::EntityIdleArchive)
                                && !wenlan_core::config::load_config().background_ai_enabled()
                            {
                                continue;
                            }
                            // Availability/selection is intentionally cheap,
                            // but may still race with shutdown. Do not start
                            // another ambient item after the stop signal
                            // became sticky.
                            if crate::lifecycle::shutdown_requested(&shutdown) {
                                break;
                            }
                            tracing::info!(
                                "[scheduler] ambient turn started job={:?} cpu_percent={:?} available_memory_mb={:?}",
                                job,
                                resource_status
                                    .snapshot
                                    .map(|snapshot| snapshot.cpu_usage_percent),
                                resource_status
                                    .snapshot
                                    .map(|snapshot| snapshot.available_memory_bytes / (1024 * 1024)),
                            );
                            let report = run_ambient_job_safe(
                                job,
                                &db,
                                llm.as_ref(),
                                api_llm.as_ref(),
                                external_llm.as_ref(),
                                if wenlan_core::config::load_config().background_ai_enabled() {
                                    everyday_pin
                                } else {
                                    None
                                },
                                &prompts,
                                &refinery_cfg,
                                &distillation_cfg,
                                Some(knowledge_path.as_path()),
                            )
                            .await;
                            if ambient_job_brings_material(report.job, report.selected) {
                                idle_rearm.note_material_waiting();
                            }
                            let completion = Instant::now();
                            ambient_schedule.note_job_result(
                                report.job,
                                completion,
                                !should_backoff_ambient_lane(report.selected, report.llm_calls),
                            );
                            // Fresh-document preparation can be CPU-heavy
                            // even before an LLM call, so a selected document
                            // also consumes the conservative thermal turn
                            // budget.
                            if report.panicked
                                || ambient_work_consumes_thermal_turn(
                                    report.job,
                                    report.selected,
                                    report.llm_calls,
                                    report.page_growth_terminal_no_match_committed,
                                )
                            {
                                lap_consumed_thermal_turn = true;
                            }
                            tracing::info!(
                                "[scheduler] ambient job={:?} selected={} llm_calls={} panicked={} elapsed_ms={}",
                                report.job,
                                report.selected,
                                report.llm_calls,
                                report.panicked,
                                report.elapsed.as_millis(),
                            );
                        }
                        let lap_completed = Instant::now();
                        charge_lap_thermal_cooldown(
                            &mut ambient_schedule,
                            ambient_now,
                            lap_completed,
                            lap_consumed_thermal_turn,
                            ThermalPolicy::between_laps(),
                        );
                        tracing::info!(
                            "[scheduler] ambient lap complete next_eligible_ms={}",
                            ambient_schedule
                                .next_allowed_at
                                .saturating_duration_since(lap_completed)
                                .as_millis(),
                        );
                        // The ambient lane received its admission opportunity
                        // for this tick. Empty work is enough to release the
                        // debt; known selected work owns the shared cooldown
                        // through `note_thermal_work_completion`.
                        ambient_turn_owed = false;
                    }
                };
            }
            if crate::lifecycle::shutdown_requested(&shutdown) {
                break;
            }
        }
        tracing::info!("[scheduler] stopped after shutdown request");
    })
}

/// Background polling covers Directory and OKF bundle sources, respects an
/// explicit pause, and keeps probing unavailable roots so transient
/// filesystem failures can recover automatically.
fn should_poll_directory_source(source: &wenlan_types::sources::Source) -> bool {
    matches!(
        source.source_type,
        wenlan_types::sources::SourceType::Directory | wenlan_types::sources::SourceType::Okf
    ) && !matches!(source.status, wenlan_types::sources::SyncStatus::Paused)
}

/// Background polling covers Obsidian vaults and Logseq graphs too, with the
/// same pause and recovery rules as Directory sources.
fn should_poll_obsidian_source(source: &wenlan_types::sources::Source) -> bool {
    matches!(
        source.source_type,
        wenlan_types::sources::SourceType::Obsidian | wenlan_types::sources::SourceType::Logseq
    ) && !matches!(source.status, wenlan_types::sources::SyncStatus::Paused)
}

/// Sync every pollable Obsidian vault and Logseq graph inside the poll, like the Directory
/// pass. A vault whose sync (started by the app) is still running is
/// skipped, and each pass stores at most `note_limit` changed notes per
/// vault, so a large batch of edits spreads over several polls instead of
/// holding the loop.
async fn sync_obsidian_sources(
    shared: &SharedState,
    db: &Arc<wenlan_core::db::MemoryDB>,
    note_limit: usize,
) {
    let config = wenlan_core::config::load_config();
    let vaults: Vec<_> = config
        .sources
        .into_iter()
        .filter(should_poll_obsidian_source)
        .collect();
    if vaults.is_empty() {
        return;
    }
    let quality_gate = {
        let state = shared.read().await;
        state.quality_gate.clone()
    };
    for source in vaults {
        match crate::source_routes::obsidian_sync::try_sync_obsidian_source(
            db.clone(),
            &quality_gate,
            &source,
            note_limit,
        )
        .await
        {
            Some(Ok(_)) => {}
            None => tracing::debug!(
                "[scheduler] obsidian sync '{}' skipped: a sync is already running",
                source.id
            ),
            Some(Err(e)) => {
                tracing::warn!("[scheduler] obsidian sync '{}' failed: {e}", source.id);
            }
        }
    }
}

/// One Directory-source sync + document-enrichment-queue-drive pass (§4).
/// Factored out of the 30s poll loop so it is unit-testable without the timer.
/// Sync every recoverable Directory source via the shared source route. This
/// only discovers changes and updates the durable queue; LLM work is owned by
/// the ambient scheduler below.
///
/// Returns true when a source that had never synced newly queued files, so the
/// caller can give that first import the bounded import lane. Intentional
/// bound: a source that has synced before (including one first synced while
/// empty) gets no trigger, and its later files wait for the idle-gated lap.
/// The one exception is an OKF bundle handing over its next batch: files left
/// waiting by the previous sync are still part of that first import.
#[cfg(test)]
async fn sync_directory_sources(db: &Arc<wenlan_core::db::MemoryDB>) -> bool {
    sync_directory_sources_in_scope(db, DirectorySyncScope::All).await
}

/// [`sync_directory_sources`] restricted to `scope`. `FirstSyncOnly` skips
/// every source that has synced before, so a repeated first-only pass finds
/// nothing once the first scan recorded its `last_sync`.
async fn sync_directory_sources_in_scope(
    db: &Arc<wenlan_core::db::MemoryDB>,
    scope: DirectorySyncScope,
) -> bool {
    let config = wenlan_core::config::load_config();
    let mut first_sync_queued = false;
    for source in config.sources.iter().filter(|source| {
        should_poll_directory_source(source)
            && (scope == DirectorySyncScope::All || source.last_sync.is_none())
    }) {
        match crate::source_routes::sync_directory_source(db.clone(), source, &config).await {
            Ok(outcome) => {
                let continues_import = source.last_sync.is_none()
                    || (source.source_type == wenlan_types::sources::SourceType::Okf
                        && source.waiting_files > 0);
                first_sync_queued |= continues_import && outcome.newly_queued > 0;
            }
            Err(e) => {
                tracing::warn!("[scheduler] directory sync '{}' failed: {e}", source.id);
            }
        }
    }
    first_sync_queued
}

fn resolve_maintenance_provider(
    synthesis_pin: Option<wenlan_core::refinery::SynthesisSource>,
    synthesis_llm: Option<&Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    api_llm: Option<&Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    external_llm: Option<&Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    llm: Option<&Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
) -> Option<Arc<dyn wenlan_core::llm_provider::LlmProvider>> {
    wenlan_core::refinery::resolve_synthesis(
        synthesis_pin,
        synthesis_llm,
        api_llm,
        external_llm,
        llm,
    )
    .llm
    .cloned()
}

async fn fire_maintenance_stage_safe(
    db: &wenlan_core::db::MemoryDB,
    llm: Option<&Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    prompts: &wenlan_core::prompts::PromptRegistry,
    distillation_cfg: &wenlan_core::tuning::DistillationConfig,
    knowledge_path: Option<&std::path::Path>,
    stage: wenlan_core::maintenance::MaintenanceStage,
    label: &str,
) -> AutomaticMaintenanceOutcome {
    let config = wenlan_core::maintenance::MaintenanceTickConfig {
        page_match_threshold: distillation_cfg.page_match_threshold,
        formation_threshold: distillation_cfg.formation_threshold,
        page_min_cluster_size: distillation_cfg.page_min_cluster_size,
        token_limit: distillation_cfg.ondevice_token_limit,
        max_unlinked_cluster_size: distillation_cfg.max_unlinked_cluster_size,
        max_grouped_cluster_size: distillation_cfg.max_grouped_cluster_size,
    };
    let result =
        std::panic::AssertUnwindSafe(wenlan_core::maintenance::run_maintenance_stage_slice(
            db,
            llm,
            prompts,
            &config,
            knowledge_path,
            stage,
        ));
    match futures::FutureExt::catch_unwind(result).await {
        Ok(Ok(report)) => {
            let result = &report.result;
            tracing::info!(
                "[scheduler] {label} maintenance stage={stage}: selected={}, progressed={}, more={}, retryable={}, paused={}; work pages={}, pairs={}, source_rows={}, raw_seeds={}, eligible_seed_probes={}, ANN_rows={}, fully_filtered_seeds={}, truncated={}; {} merge card(s), {} discovery card(s), {} retro card(s) from {} observed, {} machine refresh(es), {} human card(s), {} orphan label(s)",
                report.selected,
                report.progressed,
                report.more,
                report.retryable,
                report.paused,
                report.work.pages_examined,
                report.work.pairs_examined,
                report.work.source_rows_examined,
                report.work.seeds_examined,
                report.work.eligible_seeds_probed,
                report.work.neighbor_rows_examined,
                report.work.fully_filtered_seeds,
                report.work.truncated,
                result.merge_cards_emitted,
                result.discovery_cards_emitted,
                result.retro_cards_emitted,
                result.retro_expected_card_volume,
                result.stale_machine_refreshed,
                result.stale_human_cards,
                result.orphan_labels_checked
            );
            AutomaticMaintenanceOutcome::from(&report)
        }
        Ok(Err(error)) => {
            tracing::warn!("[scheduler] {label} maintenance stage={stage} error: {error}");
            AutomaticMaintenanceOutcome {
                retryable: true,
                ..AutomaticMaintenanceOutcome::default()
            }
        }
        Err(error) => {
            let message = if let Some(message) = error.downcast_ref::<&str>() {
                message.to_string()
            } else if let Some(message) = error.downcast_ref::<String>() {
                message.clone()
            } else {
                "unknown panic".to_string()
            };
            tracing::error!(
                "[scheduler] {label} maintenance stage={stage} PANICKED — scheduler continues: {message}"
            );
            AutomaticMaintenanceOutcome {
                panicked: true,
                retryable: true,
                ..AutomaticMaintenanceOutcome::default()
            }
        }
    }
}

/// Load the persisted last_daily_steep_ts from DB. Returns epoch seconds or 0.
async fn load_last_daily(shared: &SharedState) -> i64 {
    let db = {
        let s = shared.read().await;
        s.db.clone()
    };
    let Some(db) = db else {
        return 0;
    };
    match db.get_app_metadata("last_daily_steep_ts").await {
        Ok(Some(val)) => val.parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

/// Load the short-lived import priority deadline and its hard cap. Both are
/// wall-clock values so a daemon restart can resume only the remaining part of
/// the same window (extensions included) and extend it no further than the
/// same cap; expired or malformed values are ignored (a missing cap means no
/// extension).
async fn load_import_priority_until(shared: &SharedState) -> (i64, i64) {
    let db = {
        let s = shared.read().await;
        s.db.clone()
    };
    let Some(db) = db else {
        return (0, 0);
    };
    let load = |key: &'static str| {
        let db = db.clone();
        async move {
            db.get_app_metadata(key)
                .await
                .ok()
                .flatten()
                .and_then(|value| value.parse::<i64>().ok())
                .unwrap_or(0)
        }
    };
    (
        load(IMPORT_PRIORITY_METADATA_KEY).await,
        load(IMPORT_PRIORITY_CAP_METADATA_KEY).await,
    )
}

async fn finish_import_priority(
    write_signal: &WriteSignal,
    db: &wenlan_core::db::MemoryDB,
    generation: u64,
) -> bool {
    match write_signal.finish_import_priority(db, generation).await {
        Ok(finished) => finished,
        Err(error) => {
            tracing::warn!("[scheduler] failed to clear import priority metadata: {error}");
            false
        }
    }
}

/// Fire one steep phase with panic isolation. Every outcome returns to the
/// finite batch so its durable cursor advances even after an error or panic.
#[allow(clippy::too_many_arguments)]
async fn fire_steep_phase_safe(
    db: &wenlan_core::db::MemoryDB,
    llm: Option<&std::sync::Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    api_llm: Option<&std::sync::Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    synthesis_llm: Option<&std::sync::Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    external_llm: Option<&std::sync::Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    prompts: &wenlan_core::prompts::PromptRegistry,
    refinery_cfg: &wenlan_core::tuning::RefineryConfig,
    confidence_cfg: &wenlan_core::tuning::ConfidenceConfig,
    distillation_cfg: &wenlan_core::tuning::DistillationConfig,
    trigger: wenlan_core::refinery::TriggerKind,
    phase: wenlan_core::refinery::Phase,
    label: &str,
) -> AutomaticPhaseOutcome {
    let result = std::panic::AssertUnwindSafe(fire_steep_phase(
        db,
        llm,
        api_llm,
        synthesis_llm,
        external_llm,
        prompts,
        refinery_cfg,
        confidence_cfg,
        distillation_cfg,
        trigger,
        phase,
        label,
    ));
    match futures::FutureExt::catch_unwind(result).await {
        Ok(outcome) => outcome,
        Err(error) => {
            let message = if let Some(message) = error.downcast_ref::<&str>() {
                message.to_string()
            } else if let Some(message) = error.downcast_ref::<String>() {
                message.clone()
            } else {
                "unknown panic".to_string()
            };
            tracing::error!(
                "[scheduler] {label} phase={phase} PANICKED — scheduler continues: {message}"
            );
            AutomaticPhaseOutcome {
                panicked: true,
                retryable: true,
                ..AutomaticPhaseOutcome::default()
            }
        }
    }
}

/// Fire one phase with the given trigger, log its result, and return scheduler
/// control metadata. Phase errors are captured inside `SteepPhaseSliceReport`.
#[allow(clippy::too_many_arguments)]
async fn fire_steep_phase(
    db: &wenlan_core::db::MemoryDB,
    llm: Option<&std::sync::Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    api_llm: Option<&std::sync::Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    synthesis_llm: Option<&std::sync::Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    external_llm: Option<&std::sync::Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    prompts: &wenlan_core::prompts::PromptRegistry,
    refinery_cfg: &wenlan_core::tuning::RefineryConfig,
    confidence_cfg: &wenlan_core::tuning::ConfidenceConfig,
    distillation_cfg: &wenlan_core::tuning::DistillationConfig,
    trigger: wenlan_core::refinery::TriggerKind,
    phase: wenlan_core::refinery::Phase,
    label: &str,
) -> AutomaticPhaseOutcome {
    let started = std::time::Instant::now();
    let knowledge_path = wenlan_core::config::load_config().knowledge_path_or_default();
    match wenlan_core::refinery::run_periodic_steep_phase_with_api(
        db,
        llm,
        api_llm,
        synthesis_llm,
        external_llm,
        prompts,
        refinery_cfg,
        confidence_cfg,
        distillation_cfg,
        Some(&knowledge_path),
        trigger,
        phase,
    )
    .await
    {
        Ok(report) => {
            let errors = report
                .result
                .phases
                .iter()
                .filter(|phase| phase.error.is_some())
                .count();
            tracing::info!(
                "[scheduler] {label} phase={phase} complete in {}ms — {} error(s), selected={}, progressed={}, more={}, retryable={}, paused={}",
                started.elapsed().as_millis(),
                errors,
                report.selected,
                report.progressed,
                report.more,
                report.retryable,
                report.paused,
            );

            for phase_result in &report.result.phases {
                if phase_result.nudge != wenlan_core::refinery::Nudge::Silent {
                    if let Some(ref headline) = phase_result.headline {
                        if let Err(e) = db
                            .log_agent_activity("origin", "steep", &[], None, headline)
                            .await
                        {
                            tracing::warn!(
                                "[scheduler] log activity for phase {} failed: {}",
                                phase_result.name,
                                e
                            );
                        }
                    }
                }
            }
            AutomaticPhaseOutcome::from(&report)
        }
        Err(error) => {
            tracing::warn!("[scheduler] {label} phase={phase} error: {error}");
            AutomaticPhaseOutcome {
                retryable: true,
                ..AutomaticPhaseOutcome::default()
            }
        }
    }
}

#[cfg(test)]
#[path = "scheduler/scheduler_tests.rs"]
mod tests;
