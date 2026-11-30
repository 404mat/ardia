use std::collections::{BTreeMap, BTreeSet};

use super::model::Head;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken {
    pub invariant: u8,
    pub detail: String,
}

impl Broken {
    pub fn new(invariant: u8, detail: impl Into<String>) -> Broken {
        Broken {
            invariant,
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for Broken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invariant {}: {}", self.invariant, self.detail)
    }
}

pub fn links_are_whole(head: &Head) -> Result<(), Broken> {
    let mut sync_ids = BTreeSet::new();
    for (profile, link) in &head.doc.profiles {
        if !sync_ids.insert(link.sync_id.clone()) {
            return Err(Broken::new(
                7,
                format!("two links to {} ({profile})", link.sync_id),
            ));
        }
    }
    if head.locked || !head.enabled() {
        return Ok(());
    }
    let wanted: BTreeMap<String, Option<String>> = head
        .doc
        .profiles
        .values()
        .map(|link| {
            (
                format!("p:{}", link.sync_id),
                link.extra
                    .get("scopeGen")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
            )
        })
        .collect();
    for (scope, sgen) in &wanted {
        let held = head.sgens.get(scope);
        match (held, sgen) {
            (None, _) if !head.scopes.contains_key(scope) => {}
            (Some(held), Some(sgen)) if held != sgen => {
                return Err(Broken::new(
                    7,
                    format!("{scope}'s link names {sgen} but its scope is {held}"),
                ));
            }
            _ => {}
        }
    }
    for scope in head.scopes.keys() {
        if scope.starts_with("p:") && !wanted.contains_key(scope) {
            return Err(Broken::new(7, format!("{scope} has no link")));
        }
        if !head.sgens.contains_key(scope) {
            return Err(Broken::new(7, format!("{scope} has no scope generation")));
        }
    }
    Ok(())
}

pub fn setup_matches_device(head: &Head) -> Result<(), Broken> {
    if head.setup.is_some() != head.device.is_some() {
        return Err(Broken::new(6, "a setup without a device, or the reverse"));
    }
    if head.setup.is_none() && !head.scopes.is_empty() {
        return Err(Broken::new(9, "sync is off but scopes are still held"));
    }
    if head.doc.enabled && head.setup.is_none() {
        return Err(Broken::new(6, "the doc is on but no setup is committed"));
    }
    Ok(())
}

pub fn after_commit(head: &Head) -> Result<(), Broken> {
    setup_matches_device(head)?;
    links_are_whole(head)
}
