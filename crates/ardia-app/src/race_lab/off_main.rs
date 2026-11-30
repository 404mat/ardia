use super::{Lab, LabOptions};

#[cfg(target_os = "macos")]
#[test]
fn a_download_icon_is_drawn_off_the_calling_thread_and_cached_when_ready() {
    let lab = Lab::new(LabOptions::default());
    let dir = std::env::temp_dir().join(format!("ardia-file-icon-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("report.pdf");
    std::fs::write(&file, b"%PDF-1.4").expect("file");
    let path = file.to_string_lossy().into_owned();
    assert!(
        lab.app.cached_file_icon(&path, 16.0).is_none(),
        "the first ask returns at once and draws the icon elsewhere"
    );
    lab.settle_until("the icon is drawn", |lab| {
        lab.app.cached_file_icon(&path, 16.0).is_some()
    });
    let _ = std::fs::remove_dir_all(&dir);
}

mod trash {
    use std::sync::Mutex;

    use ardia_state::Action;
    use ardia_state::downloads::{Download, DownloadState, FileIdentity, TrashRequest};

    use super::{Lab, LabOptions};

    static MOVED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn pretend_to_move(path: &str) -> bool {
        MOVED.lock().expect("moved").push(path.to_owned());
        true
    }

    fn moved(path: &str) -> bool {
        MOVED.lock().expect("moved").iter().any(|p| p == path)
    }

    fn finished(path: &str) -> Download {
        serde_json::from_value(serde_json::json!({
            "id": "trash-d1",
            "url": "https://files.example/a.zip",
            "filename": "a.zip",
            "path": path,
            "state": "finished",
            "received": 3.0,
            "total": 3.0,
            "startTime": 1000.0,
        }))
        .expect("download")
    }

    fn ask(lab: &Lab, request: TrashRequest) -> bool {
        futures::executor::block_on(lab.app.trash_download_with(request, pretend_to_move))
            .unwrap_or(false)
    }

    fn upsert(lab: &Lab, download: &Download) {
        lab.app
            .store()
            .dispatch(Action::UpsertDownload {
                download: Box::new(download.clone()),
            })
            .expect("upsert");
    }

    #[test]
    fn move_to_trash_checks_the_row_and_the_file_again_before_moving() {
        let lab = Lab::new(LabOptions::default());
        let dir = std::env::temp_dir().join(format!("ardia-trash-lab-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("a.zip").to_string_lossy().into_owned();
        std::fs::write(&path, b"abc").expect("file");
        let chosen = finished(&path);
        upsert(&lab, &chosen);
        let request = TrashRequest {
            download: chosen.clone(),
            seen: FileIdentity::of(&path).expect("seen"),
        };
        let mut again = chosen.clone();
        again.state = DownloadState::Downloading;
        upsert(&lab, &again);
        assert!(!ask(&lab, request.clone()), "the row is downloading again");
        assert!(!moved(&path));
        upsert(&lab, &chosen);
        std::fs::remove_file(&path).expect("gone");
        std::fs::write(&path, b"a different file").expect("replaced");
        assert!(!ask(&lab, request), "another file took its place");
        assert!(!moved(&path));
        let request = TrashRequest {
            download: chosen.clone(),
            seen: FileIdentity::of(&path).expect("seen"),
        };
        lab.app
            .store()
            .dispatch(Action::RemoveDownload {
                id: "trash-d1".into(),
            })
            .expect("removed");
        assert!(!ask(&lab, request.clone()), "the row is gone");
        assert!(!moved(&path));
        upsert(&lab, &chosen);
        assert!(ask(&lab, request), "the same row and file move");
        assert!(moved(&path));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

mod icons {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::{Lab, LabOptions};
    use crate::library_actions::{FILE_ICON_RETRY, MAX_FILE_ICONS, MAX_WAITING_FILE_ICONS};

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

    fn hold(open: &AtomicBool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !open.load(Ordering::Acquire) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    static QUEUE_OPEN: AtomicBool = AtomicBool::new(false);
    static QUEUE_NOW: AtomicUsize = AtomicUsize::new(0);
    static QUEUE_MOST: AtomicUsize = AtomicUsize::new(0);
    static QUEUE_DRAWN: AtomicUsize = AtomicUsize::new(0);

    fn draw_in_line(_: &str, _: f64) -> Option<Vec<u8>> {
        let now = QUEUE_NOW.fetch_add(1, Ordering::AcqRel) + 1;
        QUEUE_MOST.fetch_max(now, Ordering::AcqRel);
        hold(&QUEUE_OPEN);
        QUEUE_NOW.fetch_sub(1, Ordering::AcqRel);
        QUEUE_DRAWN.fetch_add(1, Ordering::AcqRel);
        Some(PNG.to_vec())
    }

    #[test]
    fn file_icons_draw_one_at_a_time_from_a_bounded_queue() {
        let lab = Lab::new(LabOptions::default());
        let asked = MAX_WAITING_FILE_ICONS + 24;
        let now = Instant::now();
        for n in 0..asked {
            let path = format!("/queue/{n}.pdf");
            assert!(
                lab.app
                    .file_icon_drawn_by(&path, 16.0, draw_in_line, now)
                    .is_none()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
        QUEUE_OPEN.store(true, Ordering::Release);
        lab.settle_until("the queue drains", |_| {
            QUEUE_NOW.load(Ordering::Acquire) == 0 && QUEUE_DRAWN.load(Ordering::Acquire) > 0
        });
        std::thread::sleep(Duration::from_millis(50));
        lab.settle();
        assert_eq!(
            QUEUE_MOST.load(Ordering::Acquire),
            1,
            "one icon draws at a time"
        );
        let drawn = QUEUE_DRAWN.load(Ordering::Acquire);
        assert!(
            drawn <= MAX_WAITING_FILE_ICONS + 1,
            "only the newest asks wait to be drawn: {drawn} of {asked}"
        );
        let last = format!("/queue/{}.pdf", asked - 1);
        assert_eq!(lab.app.file_icon_kept(&last, 16.0), Some(true));
        let first = "/queue/5.pdf";
        assert_eq!(
            lab.app.file_icon_kept(first, 16.0),
            None,
            "a dropped ask isn't left waiting"
        );
    }

    static FAILS_LEFT: AtomicUsize = AtomicUsize::new(1);
    static FAIL_TRIES: AtomicUsize = AtomicUsize::new(0);

    fn draw_after_one_failure(_: &str, _: f64) -> Option<Vec<u8>> {
        FAIL_TRIES.fetch_add(1, Ordering::AcqRel);
        if FAILS_LEFT.swap(0, Ordering::AcqRel) > 0 {
            return None;
        }
        Some(PNG.to_vec())
    }

    #[test]
    fn a_file_icon_that_failed_to_draw_is_tried_again_later() {
        let lab = Lab::new(LabOptions::default());
        let path = "/retry/a.pdf";
        let now = Instant::now();
        assert!(
            lab.app
                .file_icon_drawn_by(path, 16.0, draw_after_one_failure, now)
                .is_none()
        );
        lab.settle_until("the first try fails", |lab| {
            FAIL_TRIES.load(Ordering::Acquire) == 1 && lab.app.file_icons_waiting() == 0
        });
        lab.settle();
        assert!(
            lab.app
                .file_icon_drawn_by(path, 16.0, draw_after_one_failure, now)
                .is_none()
        );
        lab.settle();
        assert_eq!(
            FAIL_TRIES.load(Ordering::Acquire),
            1,
            "a failure isn't retried on every ask"
        );
        let later = Instant::now() + FILE_ICON_RETRY;
        assert!(
            lab.app
                .file_icon_drawn_by(path, 16.0, draw_after_one_failure, later)
                .is_none()
        );
        lab.settle_until("the icon is drawn on a later try", |lab| {
            lab.app.file_icon_kept(path, 16.0) == Some(true)
        });
        assert!(
            lab.app
                .file_icon_drawn_by(path, 16.0, draw_after_one_failure, later)
                .is_some()
        );
    }

    static LATE_OPEN: AtomicBool = AtomicBool::new(false);
    static LATE_STARTED: AtomicBool = AtomicBool::new(false);

    fn draw_late(path: &str, _: f64) -> Option<Vec<u8>> {
        if path.starts_with("/late/slow") {
            LATE_STARTED.store(true, Ordering::Release);
            hold(&LATE_OPEN);
        }
        Some(PNG.to_vec())
    }

    #[test]
    fn a_late_file_icon_does_not_return_after_the_cache_was_cleared() {
        let lab = Lab::new(LabOptions::default());
        let now = Instant::now();
        let mut filled = 0;
        while filled < MAX_FILE_ICONS - 1 {
            let batch = (filled..(filled + MAX_WAITING_FILE_ICONS).min(MAX_FILE_ICONS - 1))
                .map(|n| format!("/late/fill-{n}.pdf"))
                .collect::<Vec<_>>();
            for path in &batch {
                lab.app.file_icon_drawn_by(path, 16.0, draw_late, now);
            }
            lab.settle_until("a batch is drawn", |lab| {
                batch
                    .iter()
                    .all(|path| lab.app.file_icon_kept(path, 16.0) == Some(true))
            });
            filled += batch.len();
        }
        let slow = "/late/slow.pdf";
        lab.app.file_icon_drawn_by(slow, 16.0, draw_late, now);
        lab.settle_until("the slow icon is drawing", |_| {
            LATE_STARTED.load(Ordering::Acquire)
        });
        lab.app
            .file_icon_drawn_by("/late/overflow.pdf", 16.0, draw_late, now);
        assert_eq!(
            lab.app.file_icon_kept(slow, 16.0),
            None,
            "the full cache was cleared"
        );
        LATE_OPEN.store(true, Ordering::Release);
        lab.settle_until("the overflow icon is drawn", |lab| {
            lab.app.file_icon_kept("/late/overflow.pdf", 16.0) == Some(true)
        });
        assert_eq!(
            lab.app.file_icon_kept(slow, 16.0),
            None,
            "the icon that finished after the clear isn't put back"
        );
    }
}
