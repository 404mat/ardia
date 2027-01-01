use std::sync::Arc;

use state::downloads::{Download, DownloadList, DownloadState};
use state::windows::WindowKind;
use state::{Action, BrowserState, DownloadId};
use ui::pages::downloads::{newest_draggable_download, shown_downloads};

fn row(id: &str, state: DownloadState, start_time: f64) -> Download {
    Download {
        id: DownloadId::new(id),
        url: format!("https://files.example/{id}.zip"),
        filename: format!("{id}.zip"),
        path: std::env::temp_dir()
            .join(format!("{id}.zip"))
            .to_string_lossy()
            .into_owned(),
        state,
        failure_reason: None,
        paused: false,
        dangerous: None,
        received: 0.0,
        total: 100.0,
        speed: 0.0,
        mime_type: String::new(),
        profile: None,
        off_the_record: None,
        staging: None,
        start_time: Some(start_time),
        file: None,
        tab: None,
        extra: Default::default(),
    }
}

fn row_ptr(download: &Download) -> *const Download {
    download
}

#[test]
fn a_progress_tick_shows_the_stores_own_rows_instead_of_copies() {
    let store = state::BrowserStore::in_memory(
        BrowserState::from_session(
            state::persistence::session::SessionData::fresh(Default::default()),
            0,
        ),
        state::ids::IdGen::with_launch("downloads-shared"),
    );
    let window = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .expect("window opens")
        .window
        .expect("window id");
    let upsert = |item: Download| {
        store
            .dispatch(Action::UpsertDownload {
                download: Box::new(item),
            })
            .expect("the download is listed");
    };
    upsert(row("old", DownloadState::Finished, 1_000.0));
    upsert(row("new", DownloadState::Finished, 3_000.0));
    let mut active = row("active", DownloadState::Downloading, 2_000.0);
    upsert(active.clone());
    let initial_state = store.snapshot();
    let initial_shown = shown_downloads(&initial_state, &window);
    let new_before = row_ptr(&initial_shown.items[0]);
    let active_before = row_ptr(&initial_shown.items[1]);
    let old_before = row_ptr(&initial_shown.items[2]);
    for received in [10.0, 20.0] {
        active.received = received;
        upsert(active.clone());
        let state = store.snapshot();
        let shown = shown_downloads(&state, &window);
        assert_eq!(shown.items.len(), 3);
        assert_eq!(shown.items[1].received, received);
        for (ours, stored) in shown.items.iter().zip(state.downloads.items()) {
            assert!(
                std::ptr::eq(row_ptr(ours), row_ptr(stored)),
                "{} was copied",
                stored.id
            );
        }
        assert!(std::ptr::eq(row_ptr(&shown.items[0]), new_before));
        assert!(std::ptr::eq(row_ptr(&shown.items[2]), old_before));
        assert!(!std::ptr::eq(row_ptr(&shown.items[1]), active_before));
        let newest = newest_draggable_download(&state, &window).expect("a finished download");
        assert!(std::ptr::eq(
            row_ptr(&newest),
            row_ptr(&state.downloads.items()[0])
        ));
        assert!(std::ptr::eq(row_ptr(&newest), new_before));
    }
}

#[test]
fn a_progress_tick_does_not_allocate_copies_of_unchanged_download_rows() {
    const SAVED_ROWS: usize = 200;
    const PAYLOAD_BYTES: usize = 8 * 1024;
    let url_tail = "a".repeat(PAYLOAD_BYTES);
    let payload = "b".repeat(PAYLOAD_BYTES);
    let saved = (0..SAVED_ROWS)
        .map(|i| {
            let mut item = row(
                &format!("saved-{i}"),
                DownloadState::Finished,
                1_000.0 + i as f64,
            );
            item.url = format!("https://files.example/{i}/{url_tail}");
            item.extra
                .insert("payload".into(), serde_json::Value::String(payload.clone()));
            item
        })
        .collect();
    let mut initial = BrowserState::from_session(
        state::persistence::session::SessionData::fresh(Default::default()),
        0,
    );
    initial.downloads = Arc::new(DownloadList::from_saved(saved));
    let store = state::BrowserStore::in_memory(initial, state::ids::IdGen::with_launch("dl-alloc"));
    let window = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .expect("window opens")
        .window
        .expect("window id");
    let mut active = row("active", DownloadState::Downloading, 500.0);
    store
        .dispatch(Action::UpsertDownload {
            download: Box::new(active.clone()),
        })
        .expect("the download is listed");
    let _ = shown_downloads(&store.snapshot(), &window);
    let _ = newest_draggable_download(&store.snapshot(), &window);
    for received in [10.0, 20.0] {
        active.received = received;
        store
            .dispatch(Action::UpsertDownload {
                download: Box::new(active.clone()),
            })
            .expect("the download is listed");
        let state = store.snapshot();
        let before_shown = crate::history_updates::allocated_bytes();
        let shown = shown_downloads(&state, &window);
        let shown_bytes = crate::history_updates::allocated_bytes() - before_shown;
        assert_eq!(shown.items.len(), SAVED_ROWS + 1);
        assert!(
            shown_bytes < 256 * 1024,
            "shown_downloads allocated {shown_bytes} bytes for a progress tick"
        );
        let before_drag = crate::history_updates::allocated_bytes();
        let newest = newest_draggable_download(&state, &window).expect("a finished download");
        let drag_bytes = crate::history_updates::allocated_bytes() - before_drag;
        assert!(
            drag_bytes < 1024,
            "newest_draggable_download allocated {drag_bytes} bytes"
        );
        std::hint::black_box((&shown, &newest));
    }
}
