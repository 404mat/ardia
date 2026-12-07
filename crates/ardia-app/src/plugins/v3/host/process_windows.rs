use std::io::{Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::IO::CancelIoEx;
use windows_sys::Win32::System::JobObjects as job;
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread,
    THREAD_SUSPEND_RESUME,
};

pub const PATH_SEPARATOR: char = ';';
pub const EXTENSIONS: &[&str] = &["", ".exe", ".cmd", ".bat", ".com"];

pub struct Launch<'a> {
    pub program: &'a Path,
    pub args: &'a [String],
    pub cwd: Option<&'a Path>,
    pub env: &'a [(String, String)],
    pub pty: Option<(u16, u16)>,
}

pub struct Tree {
    job: OwnedHandle,
    child: Mutex<Option<Child>>,
    status: Mutex<Option<(Option<i32>, Option<i32>)>>,
    reaped: AtomicBool,
}

impl Tree {
    fn active(&self) -> u32 {
        let mut info: job::JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            job::QueryInformationJobObject(
                self.job.as_raw_handle(),
                job::JobObjectBasicAccountingInformation,
                (&raw mut info).cast(),
                std::mem::size_of_val(&info) as u32,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 { 0 } else { info.ActiveProcesses }
    }

    pub fn terminate(&self) {
        self.kill();
    }

    pub fn kill(&self) {
        if self.active() > 0 {
            unsafe {
                job::TerminateJobObject(self.job.as_raw_handle(), 1);
            }
        }
    }

    pub fn exited(&self) -> bool {
        self.reaped.load(Ordering::Acquire) && self.active() == 0
    }

    pub fn wait(&self) -> (Option<i32>, Option<i32>) {
        let taken = self.child.lock().take();
        if let Some(mut child) = taken {
            let outcome = child
                .wait()
                .map(|status| (status.code(), None))
                .unwrap_or((None, None));
            *self.status.lock() = Some(outcome);
            self.reaped.store(true, Ordering::Release);
        }
        self.status.lock().unwrap_or((None, None))
    }

    pub fn resize(&self, _cols: u16, _rows: u16) -> Result<(), String> {
        Err("pty processes aren't available on Windows yet".into())
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.kill();
    }
}

#[derive(Clone, Default)]
pub struct StdinWaker {
    live: Arc<Mutex<Option<usize>>>,
}

impl StdinWaker {
    pub fn wake(&self) {
        let live = self.live.lock();
        if let Some(handle) = *live {
            unsafe {
                CancelIoEx(handle as RawHandle, std::ptr::null());
            }
        }
    }
}

struct CancellableStdin {
    pipe: Option<ChildStdin>,
    closed: Arc<AtomicBool>,
    waker: StdinWaker,
}

impl CancellableStdin {
    fn new(pipe: ChildStdin, closed: Arc<AtomicBool>, waker: StdinWaker) -> Self {
        *waker.live.lock() = Some(pipe.as_raw_handle() as usize);
        CancellableStdin {
            pipe: Some(pipe),
            closed,
            waker,
        }
    }

    fn pipe(&mut self) -> std::io::Result<&mut ChildStdin> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "its stdin was closed",
            ));
        }
        self.pipe
            .as_mut()
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::BrokenPipe))
    }
}

impl Write for CancellableStdin {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.pipe()?.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.pipe()?.flush()
    }
}

impl Drop for CancellableStdin {
    fn drop(&mut self) {
        self.waker.live.lock().take();
        self.pipe.take();
    }
}

pub struct Spawned {
    pub pid: u32,
    pub stdin: Option<Box<dyn Write + Send>>,
    pub stdin_closed: Arc<AtomicBool>,
    pub stdin_waker: StdinWaker,
    pub stdout: Box<dyn Read + Send>,
    pub stderr: Option<Box<dyn Read + Send>>,
    pub tree: Tree,
}

fn create_job() -> Result<OwnedHandle, String> {
    let handle = unsafe { job::CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if handle.is_null() {
        return Err(format!(
            "couldn't create a job object ({})",
            std::io::Error::last_os_error()
        ));
    }
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut limits: job::JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = job::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let set = unsafe {
        job::SetInformationJobObject(
            handle.as_raw_handle(),
            job::JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
    };
    if set == 0 {
        return Err(format!(
            "couldn't configure the job object ({})",
            std::io::Error::last_os_error()
        ));
    }
    Ok(handle)
}

fn resume_threads(pid: u32) -> usize {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
        return 0;
    }
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
    let mut resumed = 0;
    let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == pid {
            let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            if !thread.is_null() {
                if unsafe { ResumeThread(thread) } != u32::MAX {
                    resumed += 1;
                }
                unsafe {
                    CloseHandle(thread);
                }
            }
        }
        more = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
    }
    unsafe {
        CloseHandle(snapshot);
    }
    resumed
}

pub fn spawn(launch: &Launch<'_>) -> Result<Spawned, String> {
    if launch.pty.is_some() {
        return Err("pty processes aren't available on Windows yet".into());
    }
    let tree_job = create_job()?;
    let mut command = Command::new(launch.program);
    command
        .args(launch.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    if let Some(cwd) = launch.cwd {
        command.current_dir(cwd);
    }
    for (key, value) in launch.env {
        command.env(key, value);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("it couldn't start ({error})"))?;
    let assigned =
        unsafe { job::AssignProcessToJobObject(tree_job.as_raw_handle(), child.as_raw_handle()) };
    if assigned == 0 {
        let error = std::io::Error::last_os_error();
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("couldn't hold it in a job object ({error})"));
    }
    if resume_threads(child.id()) == 0 {
        unsafe {
            job::TerminateJobObject(tree_job.as_raw_handle(), 1);
        }
        let _ = child.wait();
        return Err("couldn't resume it".into());
    }
    let stdin_closed = Arc::new(AtomicBool::new(false));
    let stdin_waker = StdinWaker::default();
    let stdin = child.stdin.take().map(|pipe| {
        Box::new(CancellableStdin::new(
            pipe,
            Arc::clone(&stdin_closed),
            stdin_waker.clone(),
        )) as Box<dyn Write + Send>
    });
    let stdout: Box<dyn Read + Send> = match child.stdout.take() {
        Some(pipe) => Box::new(pipe),
        None => Box::new(std::io::empty()),
    };
    let stderr = child
        .stderr
        .take()
        .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>);
    Ok(Spawned {
        pid: child.id(),
        stdin,
        stdin_closed,
        stdin_waker,
        stdout,
        stderr,
        tree: Tree {
            job: tree_job,
            child: Mutex::new(Some(child)),
            status: Mutex::new(None),
            reaped: AtomicBool::new(false),
        },
    })
}

pub fn is_executable(path: &Path) -> bool {
    path.is_file()
}

pub fn login_path() -> Option<String> {
    std::env::var("PATH").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn killing_the_job_ends_the_child_and_its_children() {
        let comspec =
            std::env::var("ComSpec").unwrap_or_else(|_| "C:\\Windows\\System32\\cmd.exe".into());
        let spawned = spawn(&Launch {
            program: Path::new(&comspec),
            args: &["/C".to_owned(), "ping -n 30 127.0.0.1 > NUL".to_owned()],
            cwd: None,
            env: &[],
            pty: None,
        })
        .expect("cmd starts");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while spawned.tree.active() < 2 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(spawned.tree.active() >= 1);
        spawned.tree.kill();
        let (code, _) = spawned.tree.wait();
        assert_eq!(code, Some(1));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !spawned.tree.exited() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(spawned.tree.exited(), "no process of the job is left");
    }
}
