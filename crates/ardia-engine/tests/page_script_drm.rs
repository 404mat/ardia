#[test]
fn a_protected_stream_that_freezes_after_it_started_is_reported_once_its_grace_runs_out() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let ran = std::process::Command::new("node")
        .arg(manifest.join("tests/page_script_drm.mjs"))
        .arg(manifest.join("src/page_script.js"))
        .output()
        .expect("node runs the page script");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let reports: serde_json::Value = serde_json::from_slice(&ran.stdout).expect("json");
    assert_eq!(
        reports,
        serde_json::json!({
            "frozen_after_start": "reported after start",
            "still_playing": "quiet",
            "seeked_back_and_playing": "quiet",
            "paused_after_refusal": "quiet",
            "clear_video_buffering_after_a_refused_probe": "quiet",
            "never_started": "reported",
            "no_media": "reported",
            "frozen_after_start_without_activation": "reported after start",
            "still_playing_without_activation": "quiet",
            "clear_video_buffering_without_activation": "quiet",
        })
    );
}
