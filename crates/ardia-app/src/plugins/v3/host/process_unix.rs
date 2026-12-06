use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

pub const PATH_SEPARATOR: char = ':';
pub const EXTENSIONS: &[&str] = &[""];
pub const LOGIN_PATH_TIMEOUT: Duration = Duration::from_secs(3);
const PATH_MARK: &str = "__ARDIA_LOGIN_PATH__";
const WATCHDOG: &str =
    "while kill -0 \"$1\" 2>/dev/null; do sleep 1; done; kill -KILL -- \"-$2\" 2>/dev/null";

pub struct Launch<'a> {
    pub program: &'a Path,
    pub args: &'a [String],
    pub cwd: Option<&'a Path>,
    pub env: &'a [(String, String)],
    pub pty: Option<(u16, u16)>,
}

pub struct Tree {
    pgid: libc::pid_t,
    child: Mutex<Option<Child>>,
    status: Mutex<Option<(Option<i32>, Option<i32>)>>,
    reaped: AtomicBool,
    gone: AtomicBool,
    watchdog: Mutex<Option<Child>>,
    pty: Option<OwnedFd>,
}

impl Tree {
    pub fn pgid(&self) -> i32 {
        self.pgid
    }

    fn group_alive(&self) -> bool {
        if self.gone.load(Ordering::Acquire) {
            return false;
        }
        let alive = unsafe { libc::killpg(self.pgid, 0) } == 0;
        if !alive && self.reaped.load(Ordering::Acquire) {
            self.gone.store(true, Ordering::Release);
        }
        alive
    }

    fn signal(&self, signal: libc::c_int) {
        if self.group_alive() {
            unsafe {
                libc::killpg(self.pgid, signal);
            }
        }
    }

    pub fn terminate(&self) {
        self.signal(libc::SIGTERM);
        if self.pty.is_some() {
            self.signal(libc::SIGHUP);
        }
    }

    pub fn kill(&self) {
        self.signal(libc::SIGKILL);
        if let Some(mut watchdog) = self.watchdog.lock().take() {
            let _ = watchdog.kill();
            let _ = watchdog.wait();
        }
    }

    pub fn exited(&self) -> bool {
        self.reaped.load(Ordering::Acquire) && !self.group_alive()
    }

    pub fn wait(&self) -> (Option<i32>, Option<i32>) {
        let taken = self.child.lock().take();
        if let Some(mut child) = taken {
            let outcome = child
                .wait()
                .map(|status| (status.code(), status.signal()))
                .unwrap_or((None, None));
            *self.status.lock() = Some(outcome);
            self.reaped.store(true, Ordering::Release);
        }
        self.status.lock().unwrap_or((None, None))
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        let Some(master) = self.pty.as_ref() else {
            return Err("only a pty process can be resized".into());
        };
        set_size(master, cols, rows)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.kill();
    }
}

pub struct Spawned {
    pub pid: u32,
    pub stdin: Option<Box<dyn Write + Send>>,
    pub stdout: Box<dyn Read + Send>,
    pub stderr: Option<Box<dyn Read + Send>>,
    pub tree: Tree,
}

fn cloexec(fd: libc::c_int) {
    unsafe {
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
    }
}

fn last_error(doing: &str) -> String {
    format!("couldn't {doing} ({})", std::io::Error::last_os_error())
}

#[cfg(target_os = "macos")]
fn open_pair() -> Result<(OwnedFd, OwnedFd), String> {
    let mut master: libc::c_int = -1;
    let mut slave: libc::c_int = -1;
    let opened = unsafe {
        libc::openpty(
            &raw mut master,
            &raw mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut::<libc::termios>(),
            std::ptr::null_mut::<libc::winsize>(),
        )
    };
    if opened != 0 {
        return Err(last_error("open a pty"));
    }
    Ok(unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) })
}

#[cfg(not(target_os = "macos"))]
fn open_pair() -> Result<(OwnedFd, OwnedFd), String> {
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    let master = unsafe { libc::posix_openpt(flags) };
    if master < 0 {
        return Err(last_error("open a pty"));
    }
    let master = unsafe { OwnedFd::from_raw_fd(master) };
    if unsafe { libc::grantpt(master.as_raw_fd()) } != 0
        || unsafe { libc::unlockpt(master.as_raw_fd()) } != 0
    {
        return Err(last_error("unlock the pty"));
    }
    let mut name = [0 as libc::c_char; 128];
    if unsafe { libc::ptsname_r(master.as_raw_fd(), name.as_mut_ptr(), name.len()) } != 0 {
        return Err(last_error("name the pty"));
    }
    let slave = unsafe { libc::open(name.as_ptr(), flags) };
    if slave < 0 {
        return Err(last_error("open the pty's terminal"));
    }
    Ok((master, unsafe { OwnedFd::from_raw_fd(slave) }))
}

fn set_size(master: &OwnedFd, cols: u16, rows: u16) -> Result<(), String> {
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let done = unsafe {
        libc::ioctl(
            master.as_raw_fd(),
            libc::TIOCSWINSZ as _,
            &size as *const libc::winsize,
        )
    };
    if done == 0 {
        Ok(())
    } else {
        Err(last_error("resize it"))
    }
}

fn open_pty(cols: u16, rows: u16) -> Result<(OwnedFd, OwnedFd), String> {
    let (master, slave) = open_pair()?;
    cloexec(master.as_raw_fd());
    cloexec(slave.as_raw_fd());
    set_size(&master, cols, rows)?;
    Ok((master, slave))
}

fn dup_file(fd: &OwnedFd) -> Result<File, String> {
    fd.try_clone()
        .map(File::from)
        .map_err(|error| format!("couldn't share the pty ({error})"))
}

fn watchdog(pgid: libc::pid_t) -> Option<Child> {
    Command::new("/bin/sh")
        .arg("-c")
        .arg(WATCHDOG)
        .arg("ardia-plugin-watchdog")
        .arg(std::process::id().to_string())
        .arg(pgid.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()
}

#[cfg(target_os = "linux")]
fn die_with_parent() -> std::io::Result<()> {
    if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn die_with_parent() -> std::io::Result<()> {
    Ok(())
}

pub fn spawn(launch: &Launch<'_>) -> Result<Spawned, String> {
    let mut command = Command::new(launch.program);
    command.args(launch.args);
    if let Some(cwd) = launch.cwd {
        command.current_dir(cwd);
    }
    for (key, value) in launch.env {
        command.env(key, value);
    }
    let mut pty_master = None;
    let stdin: Option<Box<dyn Write + Send>>;
    let stdout: Box<dyn Read + Send>;
    let stderr: Option<Box<dyn Read + Send>>;
    let child = match launch.pty {
        Some((cols, rows)) => {
            let (master, slave) = open_pty(cols, rows)?;
            command
                .stdin(Stdio::from(dup_file(&slave)?))
                .stdout(Stdio::from(dup_file(&slave)?))
                .stderr(Stdio::from(dup_file(&slave)?))
                .env("TERM", "xterm-256color");
            unsafe {
                command.pre_exec(|| {
                    die_with_parent()?;
                    if libc::setsid() < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if libc::ioctl(0, libc::TIOCSCTTY as _, 0) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let child = command
                .spawn()
                .map_err(|error| format!("it couldn't start ({error})"))?;
            drop(slave);
            stdin = Some(Box::new(dup_file(&master)?));
            stdout = Box::new(dup_file(&master)?);
            stderr = None;
            pty_master = Some(master);
            child
        }
        None => {
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .process_group(0);
            unsafe {
                command.pre_exec(die_with_parent);
            }
            let mut child = command
                .spawn()
                .map_err(|error| format!("it couldn't start ({error})"))?;
            stdin = child
                .stdin
                .take()
                .map(|pipe| Box::new(pipe) as Box<dyn Write + Send>);
            stdout = match child.stdout.take() {
                Some(pipe) => Box::new(pipe),
                None => Box::new(std::io::empty()),
            };
            stderr = child
                .stderr
                .take()
                .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>);
            child
        }
    };
    let pid = child.id();
    let pgid = pid as libc::pid_t;
    let guard = watchdog(pgid);
    if guard.is_none() {
        log::warn!(target: "ardia_app::plugins::v3", "couldn't start the process watchdog");
    }
    Ok(Spawned {
        pid,
        stdin,
        stdout,
        stderr,
        tree: Tree {
            pgid,
            child: Mutex::new(Some(child)),
            status: Mutex::new(None),
            reaped: AtomicBool::new(false),
            gone: AtomicBool::new(false),
            watchdog: Mutex::new(guard),
            pty: pty_master,
        },
    })
}

pub fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

fn merged(login: &str, current: &str) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for dir in login.split(':').chain(current.split(':')) {
        if !dir.is_empty() && !seen.contains(&dir) {
            seen.push(dir);
        }
    }
    seen.join(":")
}

fn ask_login_shell() -> Option<String> {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|shell| shell.starts_with('/'))
        .unwrap_or_else(|| "/bin/sh".to_owned());
    let mut child = Command::new(shell)
        .arg("-l")
        .arg("-c")
        .arg(format!("printf '\\n{PATH_MARK}%s' \"$PATH\""))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()?;
    let deadline = Instant::now() + LOGIN_PATH_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                unsafe {
                    libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
                }
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut text = String::new();
    child.stdout.take()?.read_to_string(&mut text).ok()?;
    text.rsplit_once(PATH_MARK)
        .map(|(_, path)| path.trim().to_owned())
        .filter(|path| !path.is_empty())
}

pub fn login_path() -> Option<String> {
    static LOGIN: OnceLock<Option<String>> = OnceLock::new();
    LOGIN
        .get_or_init(|| {
            let current = std::env::var("PATH").unwrap_or_default();
            if cfg!(test) || std::env::var_os("ARDIA_BACKGROUND").is_some_and(|value| value == "1")
            {
                return Some(current);
            }
            Some(match ask_login_shell() {
                Some(login) => merged(&login, &current),
                None => current,
            })
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(script: &str, pty: Option<(u16, u16)>) -> Spawned {
        spawn(&Launch {
            program: Path::new("/bin/sh"),
            args: &["-c".to_owned(), script.to_owned()],
            cwd: None,
            env: &[],
            pty,
        })
        .expect("sh starts")
    }

    fn group_gone(pgid: i32) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if unsafe { libc::killpg(pgid, 0) } != 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn killing_the_tree_ends_every_grandchild_in_its_group() {
        let spawned = run("sleep 30 & sleep 30 & echo ready; wait", None);
        let pgid = spawned.tree.pgid();
        let mut stdout = spawned.stdout;
        let mut first = [0u8; 6];
        stdout.read_exact(&mut first).unwrap();
        assert_eq!(&first, b"ready\n");
        assert!(unsafe { libc::killpg(pgid, 0) } == 0, "the group is alive");
        let tree = spawned.tree;
        tree.terminate();
        let (code, signal) = tree.wait();
        assert!(code.is_none() && signal.is_some(), "{code:?} {signal:?}");
        tree.kill();
        assert!(group_gone(pgid), "no process of the plugin's tree is left");
        assert!(tree.exited());
    }

    #[test]
    fn a_pty_process_sees_a_terminal_and_can_be_resized() {
        let spawned = run(
            "if [ -t 1 ]; then echo tty; else echo pipe; fi",
            Some((100, 30)),
        );
        let mut stdout = spawned.stdout;
        let mut seen = String::new();
        let mut buffer = [0u8; 64];
        let deadline = Instant::now() + Duration::from_secs(5);
        while !seen.contains("tty") && !seen.contains("pipe") && Instant::now() < deadline {
            match stdout.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => seen.push_str(&String::from_utf8_lossy(&buffer[..read])),
            }
        }
        assert!(seen.contains("tty"), "{seen:?}");
        assert!(spawned.tree.resize(120, 40).is_ok());
        spawned.tree.wait();
        spawned.tree.kill();
    }

    #[test]
    fn the_merged_search_path_keeps_order_and_drops_repeats() {
        assert_eq!(merged("/a:/b", "/b:/c::"), "/a:/b:/c");
    }
}
