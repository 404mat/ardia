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
