use ardia_ui::host::UpdaterState;
use ardia_ui::site::model::ContentBlockerView;
use serde_json::{Value, json};

use super::table::{Run, SocketMethod};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const METHODS: &[SocketMethod] = &[SocketMethod {
    name: "features.status",
    mutates: false,
    description: "What Settings shows for the features a packaged build must ship working, read from the same state and copy Settings renders: the platform, Updates (whether this instance is set up, whether this build carries update config, and the not-set-up line Settings › Updates would show), the built-in ad blocker (loaded, ready, on, list and filter counts, and whether Settings' Content Blocking toggles are available) and the words Settings › Sync composes its platform copy from",
    params,
    result: "{platform, updates: {configured, buildConfigured, notSetUp, buildNotSetUp, channel, canCheck, version}, adBlocker: {loaded, ready, enabled, settingsAvailable, lists, enabledLists, networkFilters, cosmeticFilters, error}, syncCopy}",
    run: Run::Now(status),
    wait: None,
}];

fn params() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

pub fn platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

pub fn updates_row(state: &UpdaterState, build_configured: bool) -> Value {
    let channel = match state.channel {
        ardia_ui::host::UpdateChannel::Stable => "stable",
        ardia_ui::host::UpdateChannel::Nightly => "nightly",
    };
    let as_built = UpdaterState {
        configured: build_configured,
        ..state.clone()
    };
    json!({
        "configured": state.configured,
        "buildConfigured": build_configured,
        "notSetUp": ardia_ui::settings::updates::not_set_up(Some(state)),
        "buildNotSetUp": ardia_ui::settings::updates::not_set_up(Some(&as_built)),
        "channel": channel,
        "canCheck": state.can_check,
        "version": state.version,
    })
}

pub fn blocker_row(view: Option<&ContentBlockerView>) -> Value {
    let Some(view) = view else {
        return json!({
            "loaded": false,
            "ready": false,
            "enabled": false,
            "settingsAvailable": false,
            "lists": 0,
            "enabledLists": 0,
            "networkFilters": 0,
            "cosmeticFilters": 0,
            "error": Value::Null,
        });
    };
    json!({
        "loaded": true,
        "ready": view.stats.ready,
        "enabled": view.enabled,
        "settingsAvailable": ardia_ui::settings::general_subpages::blocker_available(Some(view)).is_some(),
        "lists": view.lists.len(),
        "enabledLists": view.lists.iter().filter(|list| list.enabled).count(),
        "networkFilters": view.stats.network_filters,
        "cosmeticFilters": view.stats.cosmetic_filters,
        "error": view.stats.error,
    })
}

fn status(c: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    let (scratch, background) = (c.config.scratch, c.config.background);
    let state = crate::updater::with(scratch, background, |updater| updater.state());
    Ok(json!({
        "platform": platform(),
        "updates": updates_row(&state, crate::updater::build_configured()),
        "adBlocker": blocker_row(c.content_blocker_view().as_ref()),
        "syncCopy": ardia_ui::settings::sync_sheets::platform_copy(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_ui::site::model::{BlockerList, BlockerStats};

    fn updater(configured: bool) -> UpdaterState {
        UpdaterState {
            configured,
            automatic_checks: false,
            automatic_downloads: false,
            can_check: true,
            session_in_progress: false,
            last_check_ms: None,
            version: "1.2.3".into(),
            display_version: "1.2.3".into(),
            channel: ardia_ui::host::UpdateChannel::Nightly,
            switch_check: None,
        }
    }

    #[test]
    fn a_scratch_instance_of_a_build_with_update_config_reports_both_lines() {
        let row = updates_row(&updater(false), true);
        assert_eq!(row["configured"], false);
        assert_eq!(row["buildConfigured"], true);
        assert_eq!(
            row["notSetUp"],
            ardia_ui::settings::updates::NOT_SET_UP,
            "this instance shows what Settings › Updates shows"
        );
        assert_eq!(row["buildNotSetUp"], Value::Null);
        assert_eq!(row["channel"], "nightly");
    }

    #[test]
    fn a_build_without_update_config_says_it_isnt_set_up() {
        let row = updates_row(&updater(false), false);
        assert_eq!(
            row["buildNotSetUp"],
            ardia_ui::settings::updates::NOT_SET_UP
        );
    }

    #[test]
    fn the_blocker_row_follows_what_greys_out_settings() {
        assert_eq!(blocker_row(None)["settingsAvailable"], false);
        let list = BlockerList {
            id: "ublock-filters".into(),
            title: "uBlock filters".into(),
            category: "ads".into(),
            enabled: true,
            default_on: true,
            filters: 10,
            failed: false,
        };
        let mut view = ContentBlockerView {
            enabled: true,
            version: "1.0".into(),
            lists: vec![list],
            allowed_hosts: Vec::new(),
            stats: BlockerStats {
                ready: false,
                enabled: true,
                network_filters: 42,
                cosmetic_filters: 7,
                error: None,
            },
        };
        assert_eq!(blocker_row(Some(&view))["settingsAvailable"], false);
        view.stats.ready = true;
        let row = blocker_row(Some(&view));
        assert_eq!(row["settingsAvailable"], true);
        assert_eq!(row["enabledLists"], 1);
        assert_eq!(row["networkFilters"], 42);
    }

    #[test]
    fn the_sync_copy_is_what_settings_renders() {
        let copy = ardia_ui::settings::sync_sheets::platform_copy();
        assert!(copy.contains(&ardia_ui::settings::sync_sheets::cloud_drive_off_title()));
        assert!(
            copy.iter()
                .any(|line| line == ardia_ui::settings::sync_sheets::OPEN_CLOUD_SETTINGS)
        );
    }
}
