use std::cell::RefCell;

use ardia_state::TabId;
use ardia_state::actions::Action;
use ardia_state::settings::SettingsPatch;
use ardia_telemetry::Consent;
use serde_json::json;

use super::cold_init::{SyncRun, sync_cold_start};
use super::{
    Broken, Invariant, Lab, LabOptions, Scenario, Step, assert_holds, expect_only, explore, release,
};

fn landed_late(start: &Option<Consent>, fields: &[&str]) -> Vec<Broken> {
    let now = ardia_telemetry::consent_now();
    if now.is_none() || now == *start {
        return Vec::new();
    }
    let tally = ardia_telemetry::counts::take(now.as_ref());
    fields
        .iter()
        .filter(|field| tally.contains_key(**field))
        .map(|field| {
            Broken::new(
                Invariant::CountStaysInItsConsentEpoch,
                format!(
                    "{field} started in an earlier consent epoch but was counted in the new one"
                ),
            )
        })
        .collect()
}

pub(super) struct SiteCountRun {
    tab: TabId,
    start: Option<Consent>,
}

fn site_count_start() -> (Lab, SiteCountRun) {
    let lab = Lab::new(LabOptions {
        telemetry: true,
        ..LabOptions::default()
    });
    let tab = lab.open(&format!("{}/", lab.origin("count-a")));
    lab.engine
        .set_service_handler("ac_site_settings_get", |_, _| Ok(json!({})));
    lab.engine.gate().hold_services(&["ac_site_settings_get"]);
    let start = ardia_telemetry::consent_now();
    assert!(start.is_some(), "the lab shares while it runs");
    lab.app.refresh_site_panel_for(tab.clone());
    lab.settle();
    (lab, SiteCountRun { tab, start })
}

fn consent_injections<C>() -> Vec<super::Inject<C>> {
    vec![
        ("reset the anonymous id", |lab, _| lab.reset_anonymous_id()),
        ("turn sharing off and on", |lab, _| {
            lab.sharing(false);
            lab.sharing(true);
        }),
    ]
}

fn site_count() -> Scenario<SiteCountRun> {
    let mut injections = consent_injections::<SiteCountRun>();
    injections.push(("navigate to page b", |lab, run| {
        lab.navigate(&run.tab, &format!("{}/", lab.origin("count-b")))
    }));
    Scenario {
        name: "site.rs site settings reply counts",
        start: site_count_start,
        injections,
        max_injections: 2,
        cancels: false,
        check: |_, run, at_end| {
            if !at_end {
                return Vec::new();
            }
            landed_late(&run.start, &["site_settings_replies_for_a_left_page"])
        },
    }
}

#[test]
fn class2_site_settings_reply_counts() {
    let report = explore(&site_count());
    expect_only(&report, &[]);
}

#[test]
fn class2_site_settings_left_page_count_after_id_reset() {
    assert_holds(
        &site_count(),
        &[
            Step::Inject("navigate to page b"),
            Step::Inject("reset the anonymous id"),
            release("#1 ac_site_settings_get"),
        ],
        Invariant::CountStaysInItsConsentEpoch,
    );
}

pub(super) struct ControlRun {
    start: Option<Consent>,
    asked_on: RefCell<bool>,
}

fn control_start() -> (Lab, ControlRun) {
    let lab = Lab::new(LabOptions {
        telemetry: true,
        ..LabOptions::default()
    });
    lab.engine.set_service_handler("ac_cli_control", |_, args| {
        Ok(if args["on"] == json!(true) {
            json!({ "state": "off", "connections": 0, "reason": "Address already in use", "generation": 9 })
        } else {
            json!({ "state": "off", "connections": 0, "generation": 10 })
        })
    });
    lab.engine.gate().hold_services(&["ac_cli_control"]);
    let start = ardia_telemetry::consent_now();
    let _ = lab.app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("cliControl", true),
        from_sync: false,
    });
    lab.settle();
    (
        lab,
        ControlRun {
            start,
            asked_on: RefCell::new(true),
        },
    )
}

fn program_control_counts() -> Scenario<ControlRun> {
    Scenario {
        name: "program_control.rs failure counts",
        start: control_start,
        injections: consent_injections::<ControlRun>(),
        max_injections: 1,
        cancels: false,
        check: |_, run, at_end| {
            if !at_end || !*run.asked_on.borrow() {
                return Vec::new();
            }
            landed_late(
                &run.start,
                &["cli_control_failures", "cli_control_failure_notes_kept"],
            )
        },
    }
}

#[test]
fn class2_program_control_failure_counts() {
    let report = explore(&program_control_counts());
    expect_only(&report, &[]);
}

pub(super) struct SyncCountRun {
    sync: SyncRun,
    start: Option<Consent>,
}

fn sync_count() -> Scenario<SyncCountRun> {
    Scenario {
        name: "sync_engine ui_bridge cold init counts",
        start: || {
            let (lab, sync) = sync_cold_start(true);
            let start = ardia_telemetry::consent_now();
            (lab, SyncCountRun { sync, start })
        },
        injections: consent_injections::<SyncCountRun>(),
        max_injections: 1,
        cancels: false,
        check: |_, run, at_end| {
            let _ = &run.sync;
            if !at_end {
                return Vec::new();
            }
            landed_late(&run.start, &["sync_cold_inits", "sync_cold_init_ms"])
        },
    }
}

#[test]
fn class2_sync_cold_init_counts() {
    let report = explore(&sync_count());
    expect_only(&report, &[]);
}

#[test]
fn class2_sync_cold_init_count_after_id_reset() {
    assert_holds(
        &sync_count(),
        &[
            Step::Inject("reset the anonymous id"),
            release("sync cold init"),
        ],
        Invariant::CountStaysInItsConsentEpoch,
    );
}

#[test]
fn a_pinned_close_confirmed_after_sharing_restarts_counts_in_the_epoch_it_was_asked_in() {
    let lab = Lab::new(LabOptions {
        telemetry: true,
        ..LabOptions::default()
    });
    let home = format!("{}/#/home", lab.origin("pinned"));
    let tab = lab.open(&home);
    let _ = lab.app.dispatch_action(Action::SetPin {
        tab: tab.clone(),
        pin: Some(ardia_state::model::TabPin::TILE),
    });
    lab.settle();
    lab.navigate(&tab, &format!("{}/#/settings", lab.origin("pinned")));
    lab.settle();
    let engine_tab = lab.app.engine_tab(&tab).expect("the pin has a page");
    lab.engine
        .set_asks_before_leaving(engine_tab, true)
        .expect("the page can ask");
    let start = ardia_telemetry::consent_now();
    lab.close(&tab);
    lab.settle();
    assert_eq!(
        lab.engine.leave_prompts(),
        vec![engine_tab],
        "the page asks first"
    );
    lab.sharing(false);
    lab.sharing(true);
    assert!(lab.engine.answer_leave_prompt(engine_tab, true));
    lab.settle();
    assert_eq!(
        lab.url_of(&tab).as_deref(),
        Some(home.as_str()),
        "the close went through"
    );
    let late = landed_late(&start, &["pinned_closes_back_to_pinned_url"]);
    assert!(late.is_empty(), "{late:?}");
}

#[test]
fn unloading_a_top_app_asks_the_page_before_it_leaves_like_a_close() {
    let lab = Lab::new(LabOptions::default());
    let tab = lab.open(&format!("{}/", lab.origin("unload")));
    let _ = lab.app.dispatch_action(Action::SetPin {
        tab: tab.clone(),
        pin: Some(ardia_state::model::TabPin::TILE),
    });
    lab.settle();
    let engine_tab = lab.app.engine_tab(&tab).expect("the pin has a page");
    lab.engine
        .set_asks_before_leaving(engine_tab, true)
        .expect("the page can ask");
    let _ = lab
        .app
        .dispatch_action(Action::UnloadTopApp { tab: tab.clone() });
    lab.settle();
    assert_eq!(
        lab.engine.leave_prompts(),
        vec![engine_tab],
        "the page asks first"
    );
    assert!(lab.engine.answer_leave_prompt(engine_tab, false));
    lab.settle();
    assert!(
        lab.state()
            .tab(tab.as_str())
            .is_some_and(|t| t.page.has_page()),
        "staying keeps the page"
    );
}
