use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use super::{
    alive, copies_a_runner, copies_a_runner_reading, digest, is_really_at, launched_from_ardia,
    on_a_local_drive, pinned_image, resolve, search_path_folders, token_of,
};
use crate::control_peer::{
    ControlPeer, PeerToken, Policy, Signer, Verdict, WINDOWS_ERROR_CANT_ACCESS_FILE,
    WINDOWS_ERROR_CANT_RESOLVE_FILENAME, WINDOWS_ERROR_INVALID_REPARSE_DATA,
    WINDOWS_ERROR_REPARSE_TAG_INVALID, WINDOWS_ERROR_REPARSE_TAG_MISMATCH,
    WINDOWS_ERROR_SYMLINK_CLASS_DISABLED, WINDOWS_ERROR_UNTRUSTED_MOUNT_POINT,
};

struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn system(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").expect("the Windows folder");
    PathBuf::from(root).join("System32").join(name)
}

fn run_copy(of: &str, at: &Path, args: &[&str]) -> (Program, PeerToken) {
    std::fs::copy(system(of), at).unwrap();
    let mut command = Command::new(at);
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null());
    let child = crate::spawn::spawn(&mut command).unwrap();
    let token = token_of(child.id()).expect("a running program has a token");
    (Program(child), token)
}

const WAITING: &[&str] = &["waiting"];

fn seen(token: &PeerToken) -> ControlPeer {
    resolve(token, &|| false)
}

fn hash_of(path: &Path) -> String {
    digest(&mut std::fs::File::open(path).unwrap(), &|| false).unwrap()
}

#[test]
fn a_windows_program_is_keyed_by_the_hash_of_the_file_it_runs_and_rings_until_approved() {
    let dir = tempfile::tempdir().unwrap();
    let agent = dir.path().join("agent.exe");
    let (_program, token) = run_copy("findstr.exe", &agent, WAITING);
    let peer = seen(&token);
    assert_eq!(peer.name(), "agent.exe");
    assert_eq!(peer.signer, Signer::Unchecked);
    assert_eq!(peer.cdhash, Some(hash_of(&agent)));
    let key = peer.approval_key().expect("a key");
    let policy = Policy::default();
    assert_eq!(
        policy.verdict(&peer, &[], 0.0),
        Verdict::Ask(Some(key.clone()))
    );
    let approval = peer.approval(&key, 0.0, None);
    assert_eq!(
        policy.verdict(&peer, &[approval], 0.0),
        Verdict::Approved(key)
    );
    assert!(!launched_from_ardia(&token));
}

#[test]
fn a_file_put_where_a_running_windows_program_was_never_lends_it_its_identity() {
    let dir = tempfile::tempdir().unwrap();
    let agent = dir.path().join("agent.exe");
    let moved = dir.path().join("moved.exe");
    let (_program, token) = run_copy("findstr.exe", &agent, WAITING);
    let own_hash = hash_of(&agent);
    std::fs::rename(&agent, &moved).unwrap();
    std::fs::copy(system("where.exe"), &agent).unwrap();
    let stolen = hash_of(&agent);
    let peer = seen(&token);
    assert_ne!(peer.cdhash, Some(stolen));
    assert!(peer.cdhash.is_none_or(|hash| hash == own_hash));
}

fn link_folder(link: &Path, to: &Path) {
    let made = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .args([link, to])
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

#[test]
fn a_file_reached_through_a_swapped_folder_never_stands_in_for_a_program() {
    let dir = tempfile::tempdir().unwrap();
    let folder = |name: &str| dir.path().join(name);
    let approved = folder("approved").join("agent.exe");
    std::fs::create_dir(folder("approved")).unwrap();
    std::fs::copy(system("where.exe"), &approved).unwrap();
    let file = std::fs::File::open(&approved).unwrap();
    assert!(is_really_at(&file, &approved));
    link_folder(&folder("swapped"), &folder("approved"));
    let through = folder("swapped").join("agent.exe");
    let file = std::fs::File::open(&through).unwrap();
    assert!(!is_really_at(&file, &through));

    let copy = folder("approved").join("running.exe");
    let (_program, _) = run_copy("findstr.exe", &copy, WAITING);
    let mut command = Command::new(folder("swapped").join("running.exe"));
    command
        .args(WAITING)
        .stdin(Stdio::piped())
        .stdout(Stdio::null());
    let started = Program(crate::spawn::spawn(&mut command).unwrap());
    let peer = seen(&token_of(started.0.id()).unwrap());
    assert_eq!(peer.cdhash, Some(hash_of(&copy)), "{peer:?}");
}

#[test]
fn a_program_file_cannot_be_moved_or_written_while_it_is_checked() {
    let dir = tempfile::tempdir().unwrap();
    let agent = dir.path().join("agent.exe");
    let (_program, token) = run_copy("findstr.exe", &agent, WAITING);
    let pinned = pinned_image(token.pid() as u32).expect("the image");
    assert!(std::fs::rename(&agent, dir.path().join("moved.exe")).is_err());
    drop(pinned);
    std::fs::rename(&agent, dir.path().join("moved.exe")).unwrap();
}

#[test]
fn a_renamed_copy_of_a_windows_shell_can_only_be_allowed_once() {
    let dir = tempfile::tempdir().unwrap();
    let agent = dir.path().join("agent.exe");
    let (_program, token) = run_copy("cmd.exe", &agent, &["/k"]);
    let hash = hash_of(&agent);
    let size = std::fs::metadata(&agent).unwrap().len();
    let folders = || [system("")];
    assert!(copies_a_runner(folders(), size, &hash, &|| false).unwrap());
    assert!(!copies_a_runner(folders(), size, "c0ffee", &|| false).unwrap());
    let asked = std::cell::Cell::new(0);
    let leaves_after_three = || asked.replace(asked.get() + 1) >= 3;
    assert!(copies_a_runner(folders(), u64::MAX, &hash, &leaves_after_three).is_err());
    assert_eq!(asked.get(), 4, "the scan ends as soon as the program left");
    let peer = seen(&token);
    assert_eq!(peer.name(), "agent.exe");
    assert_eq!(peer.approval_key(), None);
}

#[test]
fn a_blocked_path_junction_is_skipped_while_later_runners_and_unexpected_errors_still_apply() {
    use windows_sys::Win32::Foundation::{
        ERROR_CANT_ACCESS_FILE, ERROR_CANT_RESOLVE_FILENAME, ERROR_INVALID_NAME,
        ERROR_INVALID_REPARSE_DATA, ERROR_REPARSE_TAG_INVALID, ERROR_REPARSE_TAG_MISMATCH,
        ERROR_SYMLINK_CLASS_DISABLED, ERROR_UNTRUSTED_MOUNT_POINT,
    };
    assert_eq!(
        WINDOWS_ERROR_UNTRUSTED_MOUNT_POINT,
        ERROR_UNTRUSTED_MOUNT_POINT as i32
    );
    assert_eq!(
        WINDOWS_ERROR_SYMLINK_CLASS_DISABLED,
        ERROR_SYMLINK_CLASS_DISABLED as i32
    );
    assert_eq!(
        WINDOWS_ERROR_CANT_ACCESS_FILE,
        ERROR_CANT_ACCESS_FILE as i32
    );
    assert_eq!(
        WINDOWS_ERROR_CANT_RESOLVE_FILENAME,
        ERROR_CANT_RESOLVE_FILENAME as i32
    );
    assert_eq!(
        WINDOWS_ERROR_INVALID_REPARSE_DATA,
        ERROR_INVALID_REPARSE_DATA as i32
    );
    assert_eq!(
        WINDOWS_ERROR_REPARSE_TAG_INVALID,
        ERROR_REPARSE_TAG_INVALID as i32
    );
    assert_eq!(
        WINDOWS_ERROR_REPARSE_TAG_MISMATCH,
        ERROR_REPARSE_TAG_MISMATCH as i32
    );
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let blocked = dir.path().join("junction");
    let shell = system("cmd.exe");
    let size = std::fs::metadata(&shell).unwrap().len();
    let hash = hash_of(&shell);
    for code in [
        ERROR_UNTRUSTED_MOUNT_POINT,
        ERROR_SYMLINK_CLASS_DISABLED,
        ERROR_CANT_ACCESS_FILE,
        ERROR_CANT_RESOLVE_FILENAME,
        ERROR_INVALID_REPARSE_DATA,
        ERROR_REPARSE_TAG_INVALID,
        ERROR_REPARSE_TAG_MISMATCH,
    ] {
        let skipped = copies_a_runner_reading(
            [blocked.clone(), empty.clone()],
            size,
            &hash,
            &|| false,
            |folder| {
                if folder == blocked.as_path() {
                    Err(io::Error::from_raw_os_error(code as i32))
                } else {
                    std::fs::read_dir(folder)
                }
            },
        );
        assert!(!skipped.unwrap(), "code {code} aborted an empty scan");
        let found = copies_a_runner_reading(
            [blocked.clone(), system("")],
            size,
            &hash,
            &|| false,
            |folder| {
                if folder == blocked.as_path() {
                    Err(io::Error::from_raw_os_error(code as i32))
                } else {
                    std::fs::read_dir(folder)
                }
            },
        );
        assert!(found.unwrap(), "code {code} hid a later runner");
    }
    let invalid = copies_a_runner_reading([blocked.clone()], size, &hash, &|| false, |_| {
        Err::<std::fs::ReadDir, _>(io::Error::from_raw_os_error(ERROR_INVALID_NAME as i32))
    })
    .unwrap_err();
    assert_eq!(invalid.raw_os_error(), Some(ERROR_INVALID_NAME as i32));
    assert!(
        copies_a_runner_reading([blocked], size, &hash, &|| false, |_| {
            Err::<std::fs::ReadDir, _>(io::Error::other("read failed"))
        })
        .is_err()
    );
    assert!(
        copies_a_runner_reading([empty], size, &hash, &|| false, |folder| {
            std::fs::read_dir(folder)
                .map(|entries| entries.chain([Err(io::Error::other("entry failed"))]))
        })
        .is_err()
    );
}

#[test]
fn a_windows_program_that_ended_or_whose_pid_was_reused_is_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let agent = dir.path().join("agent.exe");
    let (program, token) = run_copy("findstr.exe", &agent, WAITING);
    assert!(alive(&token));
    let mut other = token;
    other.0[7] ^= 1;
    assert!(!alive(&other));
    assert_eq!(seen(&other), ControlPeer::unknown(token.pid()));
    drop(program);
    assert!(!alive(&token));
    assert_eq!(seen(&token), ControlPeer::unknown(token.pid()));
    assert_eq!(token_of(0), None);
}

#[test]
fn hashing_stops_when_the_caller_leaves_and_never_reads_a_network_drive() {
    let own = std::env::current_exe().unwrap();
    let mut file = std::fs::File::open(&own).unwrap();
    assert_eq!(digest(&mut file, &|| true), None);
    assert!(on_a_local_drive(&own));
    assert!(!on_a_local_drive(Path::new(r"\\server\share\agent.exe")));
    assert!(!on_a_local_drive(Path::new("agent.exe")));
    let me = token_of(std::process::id()).unwrap();
    assert!(launched_from_ardia(&me));
}

#[test]
fn a_stray_closing_quote_does_not_hide_later_runner_folders() {
    let folders = |path: &str| search_path_folders(OsStr::new(path));
    assert_eq!(
        folders(r#"C:\Tools";D:\Programs;E:\bin"#),
        [r"C:\Tools", r"D:\Programs", r"E:\bin"].map(PathBuf::from)
    );
    assert_eq!(
        folders(r#"C:\A";D:\B";E:\C"#),
        [r"C:\A", r"D:\B", r"E:\C"].map(PathBuf::from)
    );
    assert_eq!(
        folders(r#"C:\A;D:\B""#),
        [r"C:\A", r"D:\B"].map(PathBuf::from)
    );
    assert_eq!(
        folders(r#""C:\Tools;D:\bin"#),
        [r"C:\Tools", r"D:\bin"].map(PathBuf::from)
    );
    assert_eq!(
        folders(r#"C:\Bad";\\?\D:\bin"#),
        [r"C:\Bad", r"\\?\D:\bin"].map(PathBuf::from)
    );
    assert_eq!(
        folders(r#"C:\Bad";\\.\C:\Tools;D:\bin"#),
        [r"C:\Bad", r"\\.\C:\Tools", r"D:\bin"].map(PathBuf::from)
    );
    for (input, expected) in [
        (
            r#""C:\Tools;More";D:\bin"#,
            &[r"C:\Tools;More", r"D:\bin"][..],
        ),
        (
            r#"C:\Tools";"D:\Program Files;v2\bin";E:\bin"#,
            &[r"C:\Tools", r"D:\Program Files;v2\bin", r"E:\bin"],
        ),
        (
            r#"C:\A";\\server\share;E:\bin"#,
            &[r"C:\A", r"\\server\share", r"E:\bin"],
        ),
        (r#"C:\Tools";v2"\bin"#, &[r"C:\Tools;v2\bin"]),
        (r#"C:\Tools\";v2"\bin"#, &[r"C:\Tools\;v2\bin"]),
        (r#"C:\Tools\"v1;"\bin"#, &[r"C:\Tools\v1;\bin"]),
        (r#""C:\Tools;\\nested\bin""#, &[r"C:\Tools;\\nested\bin"]),
        (r#""C:\Tools;\\.\bin""#, &[r"C:\Tools;\\.\bin"]),
        (
            r#"C:\Bad";""D:\Tools;v2";E:\bin"#,
            &[r"C:\Bad", r"D:\Tools;v2", r"E:\bin"],
        ),
        (
            r#"C:\Bad";C:\Windows\System32";relative";E:\bin"#,
            &[r"C:\Bad", r"C:\Windows\System32", r"E:\bin"],
        ),
    ] {
        let parsed = folders(input);
        assert!(
            parsed
                .iter()
                .all(|folder| !folder.to_string_lossy().contains('"')),
            "quote leaked in {parsed:?} for {input:?}"
        );
        for wanted in expected {
            assert!(
                parsed.contains(&PathBuf::from(wanted)),
                "missing {wanted} in {parsed:?} for {input:?}"
            );
        }
    }
    let mut expected_first: Vec<u16> = r"C:\Tools".encode_utf16().collect();
    expected_first.push(0xD800);
    let mut wide = expected_first.clone();
    wide.extend(r#"";D:\bin"#.encode_utf16());
    let path = OsString::from_wide(&wide);
    assert_eq!(
        search_path_folders(&path),
        vec![
            PathBuf::from(OsString::from_wide(&expected_first)),
            PathBuf::from(r"D:\bin"),
        ]
    );
}

#[test]
fn a_shell_after_a_stray_quote_still_blocks_a_remembered_approval() {
    let dir = tempfile::tempdir().unwrap();
    let tools = dir.path().join("tools");
    let quoted_semi = dir.path().join("app;v2");
    let later = dir.path().join("later");
    std::fs::create_dir(&tools).unwrap();
    std::fs::create_dir(&quoted_semi).unwrap();
    std::fs::create_dir(&later).unwrap();

    let shell = tools.join("cmd.exe");
    std::fs::write(&shell, b"test runner").unwrap();
    let path = OsString::from(format!(r#"{}";{}"#, dir.path().display(), tools.display()));
    let folders = || {
        search_path_folders(&path)
            .into_iter()
            .filter(|folder| on_a_local_drive(folder))
    };
    let size = std::fs::metadata(&shell).unwrap().len();
    assert!(copies_a_runner(folders(), size, &hash_of(&shell), &|| false).unwrap());
    assert!(!copies_a_runner(folders(), size, "c0ffee", &|| false).unwrap());

    let semi_shell = quoted_semi.join("cmd.exe");
    let later_shell = later.join("powershell.exe");
    std::fs::write(&semi_shell, b"semi runner").unwrap();
    std::fs::write(&later_shell, b"later runner").unwrap();
    let combined = OsString::from(format!(
        r#"{}";"{}";{}"#,
        dir.path().display(),
        quoted_semi.display(),
        later.display()
    ));
    let combined_folders = || {
        search_path_folders(&combined)
            .into_iter()
            .filter(|folder| on_a_local_drive(folder))
    };
    let semi_size = std::fs::metadata(&semi_shell).unwrap().len();
    let later_size = std::fs::metadata(&later_shell).unwrap().len();
    assert!(
        copies_a_runner(
            combined_folders(),
            semi_size,
            &hash_of(&semi_shell),
            &|| false
        )
        .unwrap()
    );
    assert!(
        copies_a_runner(
            combined_folders(),
            later_size,
            &hash_of(&later_shell),
            &|| false
        )
        .unwrap()
    );
    assert!(!copies_a_runner(combined_folders(), semi_size, "c0ffee", &|| false).unwrap());

    let double_open_dir = tempfile::tempdir().unwrap();
    let double_open_semi = double_open_dir.path().join("app;v2");
    let double_open_later = double_open_dir.path().join("later");
    std::fs::create_dir(&double_open_semi).unwrap();
    std::fs::create_dir(&double_open_later).unwrap();
    let double_open_shell = double_open_semi.join("cmd.exe");
    std::fs::write(&double_open_shell, b"double open runner").unwrap();
    let double_open_path = OsString::from(format!(
        r#"{}";""{}";{}"#,
        double_open_dir.path().display(),
        double_open_semi.display(),
        double_open_later.display()
    ));
    let double_open_folders = || {
        search_path_folders(&double_open_path)
            .into_iter()
            .filter(|folder| on_a_local_drive(folder))
    };
    let double_open_size = std::fs::metadata(&double_open_shell).unwrap().len();
    assert!(
        copies_a_runner(
            double_open_folders(),
            double_open_size,
            &hash_of(&double_open_shell),
            &|| false
        )
        .unwrap()
    );
    assert!(
        !copies_a_runner(double_open_folders(), double_open_size, "c0ffee", &|| false).unwrap()
    );

    let partial_root = tempfile::tempdir().unwrap();
    let partial_dir = partial_root.path().join("tools;v2").join("bin");
    std::fs::create_dir_all(&partial_dir).unwrap();
    let partial_shell = partial_dir.join("cmd.exe");
    std::fs::write(&partial_shell, b"partial quoted runner").unwrap();
    let partial_path = OsString::from(format!(
        r#"{}\tools";v2"\bin"#,
        partial_root.path().display()
    ));
    assert!(search_path_folders(&partial_path).contains(&partial_dir));
    let partial_folders = || {
        search_path_folders(&partial_path)
            .into_iter()
            .filter(|folder| on_a_local_drive(folder))
    };
    let partial_size = std::fs::metadata(&partial_shell).unwrap().len();
    assert!(
        copies_a_runner(
            partial_folders(),
            partial_size,
            &hash_of(&partial_shell),
            &|| false
        )
        .unwrap()
    );
    assert!(!copies_a_runner(partial_folders(), partial_size, "c0ffee", &|| false).unwrap());

    let double_sep_root = tempfile::tempdir().unwrap();
    let double_sep_dir = double_sep_root
        .path()
        .join("tools;")
        .join("nested")
        .join("bin");
    std::fs::create_dir_all(&double_sep_dir).unwrap();
    let double_sep_shell = double_sep_dir.join("cmd.exe");
    std::fs::write(&double_sep_shell, b"double sep runner").unwrap();
    let double_sep_path = OsString::from(format!(
        r#""{}\tools;\\nested\bin""#,
        double_sep_root.path().display()
    ));
    let expected_double_sep = PathBuf::from(format!(
        r"{}\tools;\\nested\bin",
        double_sep_root.path().display()
    ));
    assert!(search_path_folders(&double_sep_path).contains(&expected_double_sep));
    let double_sep_folders = || {
        search_path_folders(&double_sep_path)
            .into_iter()
            .filter(|folder| on_a_local_drive(folder))
    };
    let double_sep_size = std::fs::metadata(&double_sep_shell).unwrap().len();
    assert!(
        copies_a_runner(
            double_sep_folders(),
            double_sep_size,
            &hash_of(&double_sep_shell),
            &|| false
        )
        .unwrap()
    );
    assert!(!copies_a_runner(double_sep_folders(), double_sep_size, "c0ffee", &|| false).unwrap());

    let stray_root = tempfile::tempdir().unwrap();
    let stray_bad = stray_root.path().join("bad");
    let stray_runner_dir = stray_root.path().join("system32");
    let stray_later = stray_root.path().join("later");
    std::fs::create_dir(&stray_bad).unwrap();
    std::fs::create_dir(&stray_runner_dir).unwrap();
    std::fs::create_dir(&stray_later).unwrap();
    let stray_shell = stray_runner_dir.join("cmd.exe");
    std::fs::write(&stray_shell, b"balanced stray runner").unwrap();
    let stray_path = OsString::from(format!(
        r#"{}";{}";relative";{}"#,
        stray_bad.display(),
        stray_runner_dir.display(),
        stray_later.display()
    ));
    assert!(search_path_folders(&stray_path).contains(&stray_runner_dir));
    let stray_folders = || {
        search_path_folders(&stray_path)
            .into_iter()
            .filter(|folder| on_a_local_drive(folder))
    };
    let stray_size = std::fs::metadata(&stray_shell).unwrap().len();
    assert!(
        copies_a_runner_reading(
            stray_folders(),
            stray_size,
            &hash_of(&stray_shell),
            &|| false,
            |folder| std::fs::read_dir(folder),
        )
        .unwrap()
    );
    assert!(
        !copies_a_runner_reading(stray_folders(), stray_size, "c0ffee", &|| false, |folder| {
            std::fs::read_dir(folder)
        })
        .unwrap()
    );
}
