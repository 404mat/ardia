use state::sync::SyncDoc;

use super::super::store::Head;

pub fn lasting(doc: &SyncDoc) -> SyncDoc {
    SyncDoc {
        last_synced_at: None,
        clock: None,
        ..doc.clone()
    }
}

pub fn same_lasting(a: &SyncDoc, b: &SyncDoc) -> bool {
    let SyncDoc {
        enabled,
        folder,
        device_id,
        clock: _,
        types,
        profiles,
        last_synced_at: _,
        setup_at,
        joining,
        extra,
    } = a;
    *enabled == b.enabled
        && *folder == b.folder
        && *device_id == b.device_id
        && *types == b.types
        && *profiles == b.profiles
        && *setup_at == b.setup_at
        && *joining == b.joining
        && *extra == b.extra
}

pub(super) fn doc_changed_lastingly(meta: &SyncDoc, head: &Head) -> bool {
    let clock_unsaved =
        meta.clock != head.doc.clock && meta.clock.as_deref() != head.clock.as_deref();
    !same_lasting(meta, &head.doc) || clock_unsaved
}
