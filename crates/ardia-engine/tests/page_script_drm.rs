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
            "last_frames_then_waiting_for_key": "reported after start",
            "frozen_after_start_without_activation": "reported after start",
            "clear_video_drained_after_a_refused_probe": "quiet",
            "clear_video_drained_without_activation": "quiet",
            "other_systems_keys_stall_after_a_refused_probe": "quiet",
            "never_started": "reported",
            "retried_refusals_never_started": "reported within the retries",
            "no_media": "reported",
        })
    );
}
