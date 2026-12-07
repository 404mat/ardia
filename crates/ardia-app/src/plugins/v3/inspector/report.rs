use std::time::Instant;

use ardia_shell::{ConsoleLevel, Diagnostics};
use ardia_ui::plugins::inspector::{
    AppReport, ConsoleKind, ConsoleRow, ExtensionRow, PluginReport, ViewTimingRow,
};

use super::super::manager::{Inspected, Manager};
use super::super::pillars::Pillars;
use super::proc_stats::CpuMeter;

pub fn console_kind(level: ConsoleLevel) -> ConsoleKind {
    match level {
        ConsoleLevel::Debug => ConsoleKind::Debug,
        ConsoleLevel::Log => ConsoleKind::Log,
        ConsoleLevel::Warn => ConsoleKind::Warn,
        ConsoleLevel::Error => ConsoleKind::Error,
    }
}

pub fn console_rows(diagnostics: &Diagnostics) -> Vec<ConsoleRow> {
    diagnostics
        .console()
        .into_iter()
        .map(|line| ConsoleRow {
            at_ms: line.at_ms,
            kind: console_kind(line.level),
            message: line.message,
        })
        .collect()
}

pub fn view_rows(diagnostics: &Diagnostics) -> Vec<ViewTimingRow> {
    diagnostics
        .renders()
        .into_iter()
        .map(|(view, timing)| ViewTimingRow {
            view,
            renders: timing.renders,
            last_ms: timing.last_ms,
            average_ms: timing.average_ms,
            peak_ms: timing.peak_ms,
        })
        .collect()
}

fn page_assets(pillars: &Pillars) -> (Vec<String>, Vec<String>) {
    let set = pillars.scripts.lock();
    let scripts = set
        .scripts
        .iter()
        .map(|script| format!("script {}  {}", script.id, script.rule.matches.join(", ")))
        .collect();
    let styles = set
        .styles
        .iter()
        .map(|style| format!("style {}  {}", style.id, style.rule.matches.join(", ")))
        .collect();
    (scripts, styles)
}

pub fn plugin_report(
    manager: &Manager,
    inspected: Inspected,
    meter: &mut CpuMeter,
    now: Instant,
) -> PluginReport {
    let Inspected {
        id,
        manifest,
        problems,
        ctx,
    } = inspected;
    let (name, version) = manifest
        .as_ref()
        .map(|manifest| (manifest.name.clone(), manifest.version.clone()))
        .unwrap_or_else(|| (id.clone(), String::new()));
    let mut report = PluginReport {
        owner: super::super::host::owner_of(&id),
        name,
        version,
        running: ctx.is_some(),
        problems,
        last_reload_ms: manager.last_reload_ms(&id),
        ..PluginReport::default()
    };
    if let Some(ctx) = ctx {
        report.processes = ctx.processes.sampled_rows(meter, now);
        if let Some(runtime) = ctx.runtime() {
            report.console = console_rows(runtime.diagnostics());
            report.views = view_rows(runtime.diagnostics());
        }
    }
    if let Some(pillars) = manager.pillars(&id) {
        report.extensions = pillars
            .owned()
            .into_iter()
            .map(|owned| ExtensionRow {
                name: owned.name,
                id: owned.id,
                profile: owned.profile,
            })
            .collect();
        let (scripts, styles) = page_assets(&pillars);
        report.scripts = scripts;
        report.styles = styles;
        report.bridge_clients = pillars.bridge().map_or(0, |bridge| bridge.clients().len());
    }
    report.id = id;
    report
}

pub fn report(manager: &Manager, meter: &mut CpuMeter, now: Instant) -> AppReport {
    let plugins: Vec<PluginReport> = manager
        .inspected()
        .into_iter()
        .map(|inspected| plugin_report(manager, inspected, meter, now))
        .collect();
    let live: Vec<u32> = plugins
        .iter()
        .flat_map(|plugin| plugin.processes.iter().map(|row| row.pid))
        .collect();
    meter.forget_except(&live);
    AppReport {
        safe_mode: manager.safe_mode().map(|reason| reason.banner().to_owned()),
        plugins,
    }
}
