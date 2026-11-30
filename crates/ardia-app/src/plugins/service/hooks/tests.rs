use super::*;
use crate::plugins::manifest::StateAccess;

#[test]
fn a_caller_needs_every_permission_the_tools_owner_holds() {
    let none = Permissions::default();
    let reader = Permissions {
        tabs: Some("read".into()),
        ..Permissions::default()
    };
    let writer = Permissions {
        tabs: Some("write".into()),
        full_urls: true,
        network: Network::Hosts(vec!["*.example.com".into()]),
        state: Some(StateAccess {
            events: vec!["tabs".into()],
            intents: vec!["tab.close".into()],
        }),
        ..Permissions::default()
    };
    assert!(missing_permissions(&none, &none).is_empty());
    assert_eq!(missing_permissions(&none, &reader), vec!["tabs"]);
    assert!(missing_permissions(&writer, &reader).is_empty());
    assert_eq!(
        missing_permissions(&reader, &writer),
        vec![
            "tabs:write",
            "fullUrls",
            "network",
            "state:tabs",
            "intent:tab.close"
        ]
    );
    let narrower = Permissions {
        network: Network::Hosts(vec!["api.example.com".into(), "*.a.example.com".into()]),
        ..Permissions::default()
    };
    let broader = Permissions {
        network: Network::Hosts(vec!["*.example.com".into()]),
        ..Permissions::default()
    };
    assert!(missing_permissions(&broader, &narrower).is_empty());
    assert_eq!(missing_permissions(&narrower, &broader), vec!["network"]);
    let any = Permissions {
        network: Network::Any,
        ..Permissions::default()
    };
    assert!(missing_permissions(&any, &broader).is_empty());
    assert_eq!(missing_permissions(&broader, &any), vec!["network"]);
}

#[test]
fn a_call_that_runs_out_of_time_is_named_as_the_old_app_named_it() {
    let tool: Map<String, Value> = serde_json::from_value(json!({ "tool": "echo" })).unwrap();
    let decide: Map<String, Value> =
        serde_json::from_value(json!({ "kind": "decide", "name": "tab.opening" })).unwrap();
    let omnibox: Map<String, Value> =
        serde_json::from_value(json!({ "kind": "omnibox", "name": "files" })).unwrap();
    assert_eq!(call_label(&tool), "echo");
    assert_eq!(call_label(&decide), "tab.opening");
    assert_eq!(call_label(&omnibox), "omnibox files");
    assert_eq!(shown_wait(Duration::from_millis(250)), "250 ms");
    assert_eq!(shown_wait(Duration::from_secs(30)), "30 s");
    assert!(is_plugin_connection(PLUGIN_CONNECTIONS + 1));
    assert!(!is_plugin_connection(7_100_000));
}

fn sidecar_service(name: &str) -> (tempfile::TempDir, Arc<PluginService>) {
    use ardia_ui::plugins::model::{ConsentOwner, PluginHost};
    let dir = tempfile::tempdir().unwrap();
    let data = std::fs::canonicalize(dir.path()).unwrap();
    let folder = data.join("config/plugins").join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("plugin.json"),
        format!(
            r#"{{"manifest":2,"name":"{name}","title":"T","sidecar":{{"run":["/bin/sh","helper.sh"]}}}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        folder.join("helper.sh"),
        "while read -r l <&3; do echo \"$l\" >> \"$HOME/got.txt\"; done\n",
    )
    .unwrap();
    let service = PluginService::new(
        crate::plugins::PluginFolders::new(data.clone(), data.join("config")),
        Arc::new(crate::plugins::CoordinatorEnv::new(std::sync::Weak::new())),
    );
    service.set_isolated(true);
    service.start();
    assert!(service.request_consent(name, ConsentOwner::Settings));
    let request = PluginHost::consent(service.as_ref()).unwrap();
    assert!(service.answer_consent(ConsentOwner::Settings, request.id, true));
    (dir, service)
}

fn running(service: &PluginService, name: &str) -> Option<(u64, u64)> {
    let state = service.state.lock();
    let entry = state.supervised.get(name)?;
    match entry.state {
        ProcessState::Running { run } => Some((entry.token, run)),
        _ => None,
    }
}

fn until(what: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !what() {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_stale_scan_never_stops_a_replacement_helper_running_the_same_copy() {
    let (_dir, service) = sidecar_service("same");
    until(|| running(&service, "same").is_some());
    let (stale_token, first_run) = running(&service, "same").unwrap();
    service.restart_plugin("same");
    until(|| running(&service, "same").is_some_and(|(_, run)| run != first_run));
    service.stop_process_if("same", Some(stale_token));
    assert!(
        running(&service, "same").is_some_and(|(token, _)| token != stale_token),
        "the replacement keeps running"
    );
    service.stop_all();
}

#[test]
fn only_a_call_dropped_before_it_went_out_gets_a_late_cancel() {
    let (_dir, service) = sidecar_service("calls");
    let mut state = service.state.lock();
    assert!(
        !dropped_before_sent(&mut state, "c-answered"),
        "a call that was answered before it was marked sent is not cancelled"
    );
    state.dropped_unsent.insert("c-dropped".into());
    assert!(dropped_before_sent(&mut state, "c-dropped"));
    assert!(state.dropped_unsent.is_empty());
    drop(state);
    service.stop_all();
}

#[test]
fn an_activation_is_not_recorded_for_a_plugin_turned_off_or_changed_meanwhile() {
    let (_dir, service) = sidecar_service("gone");
    let hash = {
        let state = service.state.lock();
        state.listings["gone"].hash.clone().unwrap()
    };
    assert_eq!(
        registration_problem(&service.state.lock(), "gone", &hash),
        None
    );
    assert_eq!(
        registration_problem(&service.state.lock(), "gone", "other"),
        Some("gone changed while it was starting.".to_owned())
    );
    assert!(service.turn_plugin_off("gone"));
    assert_eq!(
        registration_problem(&service.state.lock(), "gone", &hash),
        Some("gone was turned off.".to_owned())
    );
    service.stop_all();
}

#[test]
fn a_manifest_read_refuses_a_pipe_without_blocking_and_caps_its_size() {
    use crate::plugins::folders::{ReadProblem, read_regular_capped};
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("plugin.json");
    let path = std::ffi::CString::new(fifo.to_string_lossy().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    let (sent, read) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(read_regular_capped(&fifo, 1024));
    });
    let outcome = read
        .recv_timeout(Duration::from_secs(5))
        .expect("reading a pipe returns at once");
    assert_eq!(outcome, Err(ReadProblem::Unreadable));
    let big = dir.path().join("big.json");
    std::fs::write(&big, vec![b' '; 2048]).unwrap();
    assert_eq!(read_regular_capped(&big, 1024), Err(ReadProblem::TooLarge));
    let link = dir.path().join("link.json");
    std::os::unix::fs::symlink(&big, &link).unwrap();
    assert_eq!(
        read_regular_capped(&link, 4096),
        Err(ReadProblem::Unreadable)
    );
    assert_eq!(
        read_regular_capped(&dir.path().join("none.json"), 1024),
        Err(ReadProblem::Missing)
    );
    std::fs::write(&big, "{}").unwrap();
    assert_eq!(read_regular_capped(&big, 1024).as_deref(), Ok("{}"));
}
