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
