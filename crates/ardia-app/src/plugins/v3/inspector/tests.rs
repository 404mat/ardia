use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use ardia_ui::plugins::disclosure::AccessToggle;
use ardia_ui::plugins::inspector::{InspectorAction, Stream};
use serde_json::json;

use super::super::cleanup_tests::{PLUGIN, WAIT, manager, plugin};
use super::super::pillars_tests::FakeEngine;
use super::super::safe_mode::{SAFE_MODE_ON, SafeModeReason};
use super::proc_stats::CpuMeter;
use super::*;

fn running(data: &std::path::Path, config: &std::path::Path) -> (Arc<FakeEngine>, Arc<Manager>) {
    plugin(data, json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data, config, &engine, false);
    manager.discover();
    assert_eq!(
        manager.set_grant(PLUGIN, AccessToggle::Enabled, true),
        Ok(true)
    );
    manager.enable(PLUGIN).expect("it starts");
    assert!(manager.settle_extensions(WAIT));
    (engine, manager)
}

#[test]
fn the_report_shows_processes_extensions_console_and_reload_time_for_a_live_plugin() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let (_engine, manager) = running(data.path(), config.path());
    let ctx = manager.running(PLUGIN).unwrap();
    let killed = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&killed);
    ctx.processes.started(
        1,
        std::process::id(),
        vec!["mock-cli".into(), "--json".into()],
        Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }),
    );
    ctx.processes.output(1, "stderr", "booting\n");
    ctx.runtime()
        .expect("the runtime is attached")
        .diagnostics()
        .log(ardia_shell::ConsoleLevel::Warn, "careful");

    let mut meter = CpuMeter::default();
    let report = report::report(&manager, &mut meter, Instant::now());
    assert_eq!(report.safe_mode, None);
    let plugin = report
        .plugins
        .iter()
        .find(|plugin| plugin.id == PLUGIN)
        .expect("the plugin is listed");
    assert!(plugin.running);
    assert_eq!(plugin.owner, format!("plugin:{PLUGIN}"));
    assert_eq!(plugin.name, "Ext Only");
    let process = &plugin.processes[0];
    assert_eq!(process.argv, vec!["mock-cli", "--json"]);
    assert!(process.rss_bytes.is_some_and(|rss| rss > 0));
    assert_eq!(process.tail[0].stream, Stream::Stderr);
    assert_eq!(process.tail[0].text, "booting");
    assert_eq!(plugin.extensions.len(), 1);
    assert_eq!(plugin.extensions[0].name, "companion");
    assert_eq!(plugin.extensions[0].profile, "Default");
    assert!(
        plugin
            .console
            .iter()
            .any(|row| row.level == ardia_shell::ConsoleLevel::Warn && row.message == "careful")
    );

    assert_eq!(
        run(
            &manager,
            InspectorAction::Kill {
                plugin: PLUGIN.into(),
                process: 1,
            }
        ),
        Ok(())
    );
    assert_eq!(killed.load(Ordering::SeqCst), 1);
    assert!(
        run(
            &manager,
            InspectorAction::Kill {
                plugin: PLUGIN.into(),
                process: 2,
            }
        )
        .is_err()
    );

    assert_eq!(
        run(&manager, InspectorAction::Reload(PLUGIN.into())),
        Ok(())
    );
    let reloaded = manager.running(PLUGIN).expect("it runs again");
    assert!(!Arc::ptr_eq(&ctx, &reloaded));
    assert!(
        reloaded.processes.is_empty(),
        "a reload starts a fresh ledger"
    );
    let after = report::report(&manager, &mut meter, Instant::now());
    assert!(after.plugins[0].last_reload_ms.is_some());
    manager.shutdown();
}

#[test]
fn disable_from_the_inspector_stops_the_plugin_and_turns_it_off() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let (_engine, manager) = running(data.path(), config.path());
    assert_eq!(
        run(&manager, InspectorAction::Disable(PLUGIN.into())),
        Ok(())
    );
    assert!(!manager.is_running(PLUGIN));
    let report = report::report(&manager, &mut CpuMeter::default(), Instant::now());
    assert!(!report.plugins[0].running);
    assert!(report.plugins[0].processes.is_empty());
    manager.shutdown();
}

#[test]
fn safe_mode_pauses_every_plugin_refuses_restarts_and_resumes_them_on_exit() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let (_engine, manager) = running(data.path(), config.path());
    assert!(manager.enter_safe_mode(SafeModeReason::Chord));
    assert!(!manager.enter_safe_mode(SafeModeReason::Inspector));
    assert_eq!(manager.safe_mode(), Some(SafeModeReason::Chord));
    assert!(!manager.is_running(PLUGIN), "the plugin is paused");
    assert_eq!(manager.enable(PLUGIN), Err(SAFE_MODE_ON.to_owned()));
    assert_eq!(
        manager.reload(PLUGIN),
        Err(SAFE_MODE_ON.to_owned()),
        "no timer, command or reload brings it back"
    );
    assert!(!manager.is_running(PLUGIN));
    let report = report::report(&manager, &mut CpuMeter::default(), Instant::now());
    assert_eq!(
        report.safe_mode.as_deref(),
        Some(SafeModeReason::Chord.banner())
    );

    assert_eq!(run(&manager, InspectorAction::ExitSafeMode), Ok(()));
    assert_eq!(manager.safe_mode(), None);
    assert!(manager.is_running(PLUGIN), "approved plugins resume");
    assert_eq!(manager.exit_safe_mode(), Ok(0));
    assert_eq!(run(&manager, InspectorAction::EnterSafeMode), Ok(()));
    assert_eq!(manager.safe_mode(), Some(SafeModeReason::Inspector));
    manager.shutdown();
}

#[test]
fn a_clean_quit_soon_after_launch_never_counts_toward_the_crash_guard() {
    use super::super::crash_guard::{self, Verdict};
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let (_engine, manager) = running(data.path(), config.path());
    let marker = crash_guard::path(data.path());
    let now = ardia_shell::diagnostics::now_ms();
    assert_eq!(
        crash_guard::note_launch(&marker, now - 2_000, true),
        Verdict::Normal
    );
    assert_eq!(
        crash_guard::note_launch(&marker, now - 1_000, true),
        Verdict::Normal
    );
    manager.shutdown();
    assert!(
        !marker.exists(),
        "quitting cleanly clears every launch so far"
    );
    assert_eq!(
        crash_guard::note_launch(&marker, now + 1_000, true),
        Verdict::Normal
    );
}

#[test]
fn a_stale_safe_mode_enter_never_overrides_a_newer_exit() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let (_engine, manager) = running(data.path(), config.path());
    let enter = manager.safe_mode_stamp();
    let exit = manager.safe_mode_stamp();
    assert!(manager.answer_safe_mode(exit, None));
    assert!(
        !manager.answer_safe_mode(enter, Some(SafeModeReason::Chord)),
        "the older Enter woke up last and is dropped"
    );
    assert_eq!(manager.safe_mode(), None);
    assert!(manager.is_running(PLUGIN));

    for _ in 0..3 {
        assert!(manager.request_safe_mode(Some(SafeModeReason::Chord)));
        assert!(manager.request_safe_mode(None));
    }
    let settled = manager.safe_mode_stamp();
    assert!(manager.answer_safe_mode(settled, None));
    assert_eq!(manager.safe_mode(), None, "the last choice, Exit, wins");
    assert!(manager.is_running(PLUGIN));
    manager.shutdown();
}
