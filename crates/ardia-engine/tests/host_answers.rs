#![cfg(target_os = "macos")]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ardia_engine::ContextMenuItem;
use ardia_engine::policy::ArmedPanel;
use serde_json::{Value, json};

struct Converter {
    scratch: PathBuf,
    executable: PathBuf,
}

impl Converter {
    fn build() -> Self {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos();
        let scratch =
            std::env::temp_dir().join(format!("ardia-host-answers-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&scratch).expect("scratch directory");
        let executable = scratch.join("host-answers");
        let built = Command::new("c++")
            .args([
                "-std=c++20",
                "-fobjc-arc",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-I",
            ])
            .arg(manifest.join("src/macos"))
            .arg(manifest.join("tests/host_answers.mm"))
            .args(["-framework", "Foundation", "-o"])
            .arg(&executable)
            .output()
            .expect("c++ runs");
        let converter = Self {
            scratch,
            executable,
        };
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        converter
    }

    fn seen(&self, converter: &str, answer: &Value) -> Value {
        let mut child = Command::new(&self.executable)
            .arg(converter)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("converter starts");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(answer.to_string().as_bytes())
            .expect("answer written");
        let ran = child.wait_with_output().expect("converter runs");
        assert!(
            ran.status.success(),
            "{converter}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        serde_json::from_slice(&ran.stdout).expect("converter prints JSON")
    }
}

impl Drop for Converter {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

#[test]
fn host_answers_reach_ardiacore_with_every_field_the_host_sent() {
    let converter = Converter::build();

    let items = [
        ContextMenuItem {
            id: "search".into(),
            title: "Search with Example".into(),
            replaces: Some("searchWeb".into()),
        },
        ContextMenuItem {
            id: "copy".into(),
            title: "Copy".into(),
            replaces: None,
        },
    ];
    let mut answer = serde_json::to_value(items).expect("menu items serialize");
    answer
        .as_array_mut()
        .expect("menu items are a list")
        .extend([
            json!({"id": "", "title": "x"}),
            json!({"id": "x"}),
            json!(5),
        ]);
    assert_eq!(
        converter.seen("menuItems", &answer),
        json!([
            {"id": "search", "title": "Search with Example", "replaces": "searchWeb"},
            {"id": "copy", "title": "Copy"}
        ])
    );
    assert_eq!(converter.seen("menuItems", &Value::Null), json!([]));

    let menu = json!({"item": "copy", "modifiers": {"command": true}});
    assert_eq!(converter.seen("contextMenuRun", &menu), menu);
    assert_eq!(
        converter.seen("contextMenuRun", &json!([menu])),
        Value::Null
    );

    let chose = ArmedPanel::Chose(vec!["/tmp/a.txt".into(), String::new()]).to_answer();
    assert_eq!(converter.seen("chosenPaths", &chose), json!(["/tmp/a.txt"]));
    assert_eq!(
        converter.seen("chosenPaths", &ArmedPanel::Cancel.to_answer()),
        json!([])
    );
    assert_eq!(
        converter.seen("chosenPaths", &ArmedPanel::NotArmed.to_answer()),
        Value::Null
    );
    assert_eq!(
        converter.seen(
            "chosenPaths",
            &json!({"handled": false, "paths": ["/tmp/a.txt"]})
        ),
        Value::Null
    );
}
