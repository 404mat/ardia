use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cli::LaunchConfig;

pub const LOCK_FILE: &str = "ardia.lock";
pub const HAND_OFF_WAIT: Duration = Duration::from_secs(15);
pub const QUEUED_LINK_LIFETIME: Duration = Duration::from_secs(10 * 60);
pub const MAX_QUEUED_LINKS: usize = 64;
pub const MAX_QUEUE_FILES: usize = 64;
pub const MAX_QUEUE_FILE: u64 = 1024 * 1024;
pub const QUEUED_LINKS: &str = "launch_queued_links";
const QUEUE_VERSION: u64 = 1;

pub fn queue_in(cache_root: &Path, data_dir: &Path) -> PathBuf {
    cache_root.join(format!(
        "launch-links-{}",
        crate::adopt::data_dir_key(data_dir)
    ))
}

pub fn launch_queue(data_dir: &Path) -> Option<PathBuf> {
    crate::adopt::cache_root(&|name| std::env::var(name).ok()).map(|root| queue_in(&root, data_dir))
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default()
}

pub fn enqueue(queue: &Path, urls: &[String]) -> io::Result<PathBuf> {
    std::fs::create_dir_all(queue)?;
    let name = format!("{:020}-{}.json", now_ms(), uuid::Uuid::new_v4().simple());
    let file = queue.join(&name);
    let staging = queue.join(format!(".{name}.tmp"));
    let kept: Vec<&String> = urls.iter().take(MAX_QUEUED_LINKS).collect();
    let body = serde_json::to_vec(&serde_json::json!({
        "version": QUEUE_VERSION,
        "queuedAt": now_ms() as u64,
        "urls": kept,
    }))?;
    if body.len() as u64 > MAX_QUEUE_FILE {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            "these links are too long to keep for the running Ardia",
        ));
    }
    std::fs::write(&staging, body)
        .and_then(|()| std::fs::rename(&staging, &file))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&staging);
        })?;
    Ok(file)
}

pub fn claim_queued(file: &Path) -> Option<Vec<String>> {
    let bytes = crate::sync_engine::store::durable::read_regular_capped(file, MAX_QUEUE_FILE)
        .ok()
        .flatten();
    std::fs::remove_file(file).ok()?;
    let saved: serde_json::Value = serde_json::from_slice(&bytes?).ok()?;
    let fresh = saved["queuedAt"].as_u64().is_some_and(|at| {
        let now = now_ms();
        let at = u128::from(at);
        at <= now && now - at < QUEUED_LINK_LIFETIME.as_millis()
    });
    (saved["version"].as_u64() == Some(QUEUE_VERSION) && fresh).then(|| {
        saved["urls"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|url| url.as_str().map(str::to_owned))
            .take(MAX_QUEUED_LINKS)
            .collect()
    })
}

fn queued_files(queue: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(queue) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "json")
                && path
                    .file_name()
                    .is_some_and(|name| !name.to_string_lossy().starts_with('.'))
        })
        .take(MAX_QUEUE_FILES * 4)
        .collect();
    files.sort();
    files
}

pub fn take_queued(queue: &Path) -> Vec<String> {
    queued_files(queue)
        .iter()
        .take(MAX_QUEUE_FILES)
        .filter_map(|file| claim_queued(file))
        .flatten()
        .collect()
}

pub fn discard_queued(queue: &Path) {
    for file in queued_files(queue) {
        let _ = std::fs::remove_file(file);
    }
}

pub fn deliver_queued(data_dir: &Path, coordinator: &crate::coordinator::AppCoordinator) {
    let Some(queue) = launch_queue(data_dir) else {
        return;
    };
    let urls = take_queued(&queue);
    if urls.is_empty() {
        return;
    }
    log::info!(
        "opening {} links another launch left while this one was starting",
        urls.len()
    );
    ardia_telemetry::counts::add(QUEUED_LINKS, urls.len() as u64);
    coordinator.queue_urls(urls);
}

#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
    path: PathBuf,
}

impl InstanceLock {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[derive(Debug)]
pub enum Claim {
    Ours(InstanceLock),
    Taken { pid: Option<u32> },
}

pub fn claim(data_dir: &Path) -> io::Result<Claim> {
    std::fs::create_dir_all(data_dir)?;
    let path = data_dir.join(LOCK_FILE);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(&path).map_err(|problem| {
        #[cfg(unix)]
        if problem.raw_os_error() == Some(libc::ELOOP) {
            return io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is a link, so it can't be the lock", path.display()),
            );
        }
        problem
    })?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{} isn't a regular file, so it can't be the lock",
                path.display()
            ),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{} has other names, so it can't be the lock",
                    path.display()
                ),
            ));
        }
    }
    match file.try_lock() {
        Ok(()) => {
            file.set_len(0)?;
            file.seek(SeekFrom::Start(0))?;
            writeln!(file, "{}", std::process::id())?;
            file.flush()?;
            Ok(Claim::Ours(InstanceLock { _file: file, path }))
        }
        Err(TryLockError::WouldBlock) => {
            let mut text = String::new();
            let _ = file.read_to_string(&mut text);
            Ok(Claim::Taken {
                pid: text.trim().parse().ok(),
            })
        }
        Err(TryLockError::Error(problem)) => Err(problem),
    }
}

pub fn hand_off(config: &LaunchConfig, pid: Option<u32>) -> i32 {
    hand_off_with(
        config,
        pid,
        HAND_OFF_WAIT,
        launch_queue(&config.data_dir).as_deref(),
    )
}

pub fn hand_off_with(
    config: &LaunchConfig,
    pid: Option<u32>,
    wait: Duration,
    queue: Option<&Path>,
) -> i32 {
    let who = pid.map_or_else(
        || "Another Ardia".to_owned(),
        |pid| format!("Another Ardia (pid {pid})"),
    );
    let folder = config.data_dir.display();
    #[cfg(unix)]
    if config.ipc {
        match forward(&config.socket_path(), &config.open_urls, wait) {
            Ok(opened) if opened == config.open_urls.len() => {
                match opened {
                    0 => println!("{who} is already running with {folder}."),
                    1 => println!("{who} is running with {folder}, so it opened the link."),
                    _ => {
                        println!("{who} is running with {folder}, so it opened the {opened} links.")
                    }
                }
                return 0;
            }
            Ok(opened) => {
                eprintln!(
                    "{who} is running with {folder}, but it opened only {opened} of {} links.",
                    config.open_urls.len()
                );
                return 1;
            }
            Err(problem) => {
                log::warn!("the running Ardia didn't answer: {problem}");
                if let Some(code) = leave_for_later(config, queue, &who) {
                    return code;
                }
            }
        }
    }
    eprintln!("{who} is already using {folder}. Quit it first, or pass --data-dir to run another.");
    1
}

#[cfg(unix)]
fn leave_for_later(config: &LaunchConfig, queue: Option<&Path>, who: &str) -> Option<i32> {
    let queue = queue.filter(|_| !config.open_urls.is_empty())?;
    let file = match enqueue(queue, &config.open_urls) {
        Ok(file) => file,
        Err(problem) => {
            log::warn!("couldn't keep the links for the running Ardia: {problem}");
            return None;
        }
    };
    if std::os::unix::net::UnixStream::connect(config.socket_path()).is_ok()
        && let Some(urls) = claim_queued(&file)
    {
        return match forward(&config.socket_path(), &urls, Duration::from_secs(2)) {
            Ok(opened) if opened == urls.len() => Some(0),
            _ => None,
        };
    }
    let folder = config.data_dir.display();
    match config.open_urls.len() {
        1 => println!(
            "{who} is still starting with {folder}; it will open the link when it's ready."
        ),
        n => println!(
            "{who} is still starting with {folder}; it will open the {n} links when it's ready."
        ),
    }
    Some(0)
}

#[cfg(unix)]
fn connect_patiently(socket: &Path, wait: Duration) -> io::Result<std::os::unix::net::UnixStream> {
    use std::os::unix::net::UnixStream;
    use std::time::Instant;

    let deadline = Instant::now() + wait;
    loop {
        match UnixStream::connect(socket) {
            Ok(stream) => return Ok(stream),
            Err(problem)
                if Instant::now() < deadline
                    && matches!(
                        problem.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    ) =>
            {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(problem) => return Err(problem),
        }
    }
}

#[cfg(unix)]
pub fn forward(socket: &Path, urls: &[String], wait: Duration) -> io::Result<usize> {
    use std::io::BufRead;

    use serde_json::{Value, json};

    let stream = connect_patiently(socket, wait)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = io::BufReader::new(stream.try_clone()?);
    let mut writer = stream;
    let mut ask = |id: usize, method: &str, params: Value| -> io::Result<()> {
        writeln!(
            writer,
            "{}",
            json!({ "id": id, "method": method, "params": params })
        )?;
        let mut line = String::new();
        let limit = crate::ipc::socket::MAX_LINE as u64;
        if (&mut reader).take(limit).read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the running Ardia hung up",
            ));
        }
        let reply: Value = serde_json::from_str(&line)
            .map_err(|problem| io::Error::new(io::ErrorKind::InvalidData, problem))?;
        let Some(error) = reply.get("error") else {
            return Ok(());
        };
        if error.get("message").and_then(Value::as_str)
            == Some(crate::control_protocol::NO_ANSWER_IN_TIME)
        {
            log::info!("the running Ardia is still starting, so the link opens once it's ready");
            return Ok(());
        }
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("the running Ardia refused");
        Err(io::Error::other(message.to_owned()))
    };
    let mut opened = 0;
    for (index, url) in urls.iter().enumerate() {
        match ask(index, "open_url", json!({ "url": url })) {
            Ok(()) => opened += 1,
            Err(problem) => log::warn!("a link didn't open in the running Ardia: {problem}"),
        }
    }
    Ok(opened)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_instance_holds_a_data_folder() {
        let dir = tempfile::tempdir().unwrap();
        let first = match claim(dir.path()).unwrap() {
            Claim::Ours(lock) => lock,
            Claim::Taken { .. } => panic!("an empty folder is free"),
        };
        assert_eq!(first.path(), dir.path().join(LOCK_FILE));
        match claim(dir.path()).unwrap() {
            Claim::Taken { pid } => assert_eq!(pid, Some(std::process::id())),
            Claim::Ours(_) => panic!("a second instance can't share the folder"),
        }
        drop(first);
        assert!(
            matches!(claim(dir.path()).unwrap(), Claim::Ours(_)),
            "the folder frees up on exit"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_lock_file_is_refused_and_its_target_kept() {
        let dir = tempfile::tempdir().unwrap();
        let sentinel = dir.path().join("sentinel");
        std::fs::write(&sentinel, b"keep me").unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::os::unix::fs::symlink(&sentinel, data.join(LOCK_FILE)).unwrap();
        let refused = claim(&data).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{refused}");
        assert_eq!(std::fs::read(&sentinel).unwrap(), b"keep me");
        std::fs::remove_file(data.join(LOCK_FILE)).unwrap();
        std::fs::hard_link(&sentinel, data.join(LOCK_FILE)).unwrap();
        let refused = claim(&data).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{refused}");
        assert_eq!(
            std::fs::read(&sentinel).unwrap(),
            b"keep me",
            "a second name for a file is refused too"
        );
        std::fs::remove_file(data.join(LOCK_FILE)).unwrap();
        std::fs::create_dir(data.join(LOCK_FILE)).unwrap();
        assert!(claim(&data).is_err(), "a folder can't be the lock either");
    }

    #[cfg(unix)]
    #[test]
    fn links_from_a_launch_while_the_first_is_still_deciding_wait_for_it() {
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        let parsed = crate::cli::parse(
            [
                "ardia".into(),
                "--data-dir".into(),
                data.path().as_os_str().to_owned(),
                "https://example.com/a".into(),
                "https://example.com/b".into(),
            ],
            &|_| None,
        );
        let crate::cli::CliOutcome::Run(config) = parsed else {
            panic!("no launch config");
        };
        assert!(config.ipc);
        let code = hand_off_with(&config, Some(1), Duration::from_millis(200), Some(&queue));
        assert_eq!(
            code, 0,
            "the links wait for the running Ardia instead of being lost"
        );
        assert_eq!(
            take_queued(&queue),
            ["https://example.com/a", "https://example.com/b"]
        );
        assert!(
            take_queued(&queue).is_empty(),
            "each link is delivered once"
        );
        assert!(
            !queue.starts_with(data.path()),
            "the queue lives outside the profile"
        );
    }

    #[test]
    fn a_queued_link_is_claimed_once_and_stale_or_foreign_files_are_dropped() {
        let cache = tempfile::tempdir().unwrap();
        let queue = cache.path().join("launch-links-x");
        let file = enqueue(&queue, &["https://example.com".to_owned()]).unwrap();
        assert_eq!(
            claim_queued(&file),
            Some(vec!["https://example.com".to_owned()])
        );
        assert_eq!(claim_queued(&file), None, "already claimed");
        std::fs::write(
            queue.join("00000000000000000001-old.json"),
            serde_json::json!({"version": 1, "queuedAt": 1, "urls": ["https://old.example"]})
                .to_string(),
        )
        .unwrap();
        std::fs::write(
            queue.join("00000000000000000002-other.json"),
            serde_json::json!({"version": 2, "queuedAt": now_ms() as u64, "urls": ["https://x.example"]})
                .to_string(),
        )
        .unwrap();
        assert!(take_queued(&queue).is_empty());
        assert!(std::fs::read_dir(&queue).unwrap().next().is_none());
        enqueue(&queue, &["https://example.com".to_owned()]).unwrap();
        discard_queued(&queue);
        assert!(take_queued(&queue).is_empty(), "a refused start drops them");
    }
}
