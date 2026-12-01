#[test]
fn every_drm_offer_is_tied_to_the_element_whose_keys_or_playback_failed() {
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
            "frozen_after_start_by_key_status": "reported after start",
            "still_playing": "quiet",
            "seeked_back_and_playing": "quiet",
            "paused_after_failure": "quiet",
            "paused_failure_then_resumes_into_a_stall": "reported after start",
            "failure_before_first_frame_then_a_second_of_frames": "reported after start",
            "last_frames_then_frozen": "reported after start",
            "keys_replaced": "quiet",
            "retry_succeeds": "quiet",
            "fresh_failure_near_the_end_of_a_watch": "reported after start",
            "source_changed": "quiet",
            "unused_session_fails_while_a_clear_video_stalls": "quiet",
            "decode_error_on_unrelated_clear_media": "quiet",
            "another_instance_of_the_same_system_fails": "quiet",
            "other_systems_keys_stall_after_a_refused_probe": "quiet",
            "clear_video_drained_after_a_refused_probe": "quiet",
            "encrypted_video_without_keys_after_a_refused_probe": "reported",
            "user_activated_refusal_on_a_page_with_no_media": "reported",
            "frozen_after_start_without_activation": "reported after start",
        })
    );
}
