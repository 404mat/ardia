#[test]
fn a_stream_frozen_by_its_own_failed_keys_after_it_started_is_reported_and_nothing_unrelated_is() {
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
            "frozen_after_start_without_activation": "reported after start",
            "still_playing": "quiet",
            "seeked_back_and_playing": "quiet",
            "paused_after_failure": "quiet",
            "last_frames_then_frozen": "reported after start",
            "keys_replaced_during_grace": "quiet",
            "another_instance_of_the_same_system_fails": "quiet",
            "other_systems_keys_stall_after_a_refused_probe": "quiet",
            "never_started": "reported",
            "no_media": "reported",
            "clear_video_drained_after_a_refused_probe": "quiet",
        })
    );
}
