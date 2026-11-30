use std::collections::BTreeSet;
use std::path::PathBuf;

use regex::Regex;

pub const NOT_ON_MAC: &[(&str, &str)] = &[];

pub const STILL_TO_PORT: &[&str] = &[
    "airTraffic.addRule",
    "airTraffic.moveRule",
    "airTraffic.removeRule",
    "airTraffic.rules",
    "airTraffic.setFallback",
    "airTraffic.test",
    "airTraffic.updateRule",
    "autofill.prompts",
    "autofill.respond",
    "devtools.attach",
    "devtools.batch",
    "devtools.causeChainFunction",
    "devtools.clearLogpoint",
    "devtools.detach",
    "devtools.issues",
    "devtools.logpoint",
    "devtools.logpoints",
    "devtools.perfInsight",
    "devtools.perfTrace",
    "devtools.send",
    "devtools.sessions",
    "devtools.stackTrace",
    "devtools.styles",
    "favicons.get",
    "files.armDownload",
    "files.armUpload",
    "files.arms",
    "files.disarm",
    "littleArdia.close",
    "littleArdia.open",
    "littleArdia.toMain",
    "offscreen",
    "passwords.prompts",
    "passwords.respond",
    "permissions.prompts",
    "permissions.respond",
    "sharedFolders.list",
    "spaces.list",
    "tabGroups.list",
    "tabs.click",
    "tabs.diagnostics",
    "tabs.hitTest",
    "tabs.input",
    "tabs.screenshot",
    "tabs.snapshot",
    "tabs.waitSettled",
    "windows.close",
    "windows.create",
    "windows.focus",
    "windows.geometry",
    "windows.get",
    "windows.merge",
    "windows.setFrame",
    "windows.setFullScreen",
    "windows.setLayout",
    "windows.setMaximized",
    "windows.switchProfile",
];

fn old_sources() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/browser/src/state/automation")
}

pub fn old_methods() -> BTreeSet<String> {
    let spec = Regex::new(r#"\bname:\s*"([^"]+)"\s*,\s*mutates:"#).expect("spec pattern");
    let core = Regex::new(r#"\bcore\(\s*"([^"]+)""#).expect("core pattern");
    let dir = old_sources();
    let entries = std::fs::read_dir(&dir).unwrap_or_else(|e| {
        panic!(
            "the old app's socket sources at {} can't be read: {e}",
            dir.display()
        )
    });
    let mut names = BTreeSet::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let file = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if !file.ends_with(".ts") || file.contains(".test.") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        for pattern in [&spec, &core] {
            for found in pattern.captures_iter(&text) {
                names.insert(found[1].to_owned());
            }
        }
    }
    names
}

pub fn port_methods() -> BTreeSet<String> {
    crate::control_protocol::CATALOG
        .iter()
        .map(|spec| spec.name.to_owned())
        .chain(super::table::methods().map(|m| m.name.to_owned()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_old_socket_method_is_answered_or_listed_with_a_reason() {
        let old = old_methods();
        assert!(
            old.len() > 150,
            "only {} methods read from the old app",
            old.len()
        );
        let port = port_methods();
        let skipped: BTreeSet<&str> = NOT_ON_MAC.iter().map(|(name, _)| *name).collect();
        let pending: BTreeSet<&str> = STILL_TO_PORT.iter().copied().collect();
        let missing: Vec<&String> = old
            .iter()
            .filter(|name| {
                !port.contains(*name)
                    && !skipped.contains(name.as_str())
                    && !pending.contains(name.as_str())
            })
            .collect();
        assert!(
            missing.is_empty(),
            "the port answers unknown_method for {missing:?}"
        );
        let done: Vec<&&str> = pending
            .iter()
            .filter(|name| port.contains(**name))
            .collect();
        assert!(
            done.is_empty(),
            "{done:?} are answered now; take them out of STILL_TO_PORT"
        );
        let stale: Vec<&&str> = pending
            .iter()
            .chain(skipped.iter())
            .filter(|name| !old.contains(**name))
            .collect();
        assert!(stale.is_empty(), "{stale:?} aren't old socket methods");
        for (name, reason) in NOT_ON_MAC {
            assert!(
                !reason.trim().is_empty(),
                "{name} is skipped without a reason"
            );
            assert!(
                !port.contains(*name),
                "{name} is answered, so it isn't skipped"
            );
        }
    }

    #[test]
    fn every_table_method_is_an_old_socket_method() {
        let dir = old_sources();
        let mut sources = String::new();
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "ts") {
                sources.push_str(&std::fs::read_to_string(&path).unwrap_or_default());
            }
        }
        for method in super::super::table::methods() {
            assert!(
                sources.contains(&format!("\"{}\"", method.name)),
                "{} isn't an old socket method",
                method.name
            );
        }
    }
}
