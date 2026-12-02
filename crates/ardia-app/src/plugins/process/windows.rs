use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation as win;
use windows_sys::Win32::Security as sec;
use windows_sys::Win32::Security::Authorization as authz;
use windows_sys::Win32::Storage::FileSystem as fs;
use windows_sys::Win32::System::IO as winio;
use windows_sys::Win32::System::JobObjects as job;
use windows_sys::Win32::System::Pipes as pipes;
use windows_sys::Win32::System::Threading as proc;

use super::{Kind, Launch, MAX_INCOMING_LINE, open_log};

pub(super) const HOST_BINARY_CANDIDATES: [&str; 1] = ["ardia-plugin-host.exe"];

const HRESULT_ALREADY_EXISTS: i32 = -2147024713;
const SE_GROUP_ENABLED: u32 = 4;
const CAPABILITY_INTERNET_CLIENT: &str = "S-1-15-3-1";
const CAPABILITY_PRIVATE_NETWORK: &str = "S-1-15-3-3";

#[link(name = "userenv")]
unsafe extern "system" {
    fn CreateAppContainerProfile(
        psz_app_container_name: *const u16,
        psz_display_name: *const u16,
        psz_description: *const u16,
        p_capabilities: *const sec::SID_AND_ATTRIBUTES,
        dw_capability_count: u32,
        pp_sid_app_container_sid: *mut sec::PSID,
    ) -> i32;
    fn DeriveAppContainerSidFromAppContainerName(
        psz_app_container_name: *const u16,
        ppsid_app_container_sid: *mut sec::PSID,
    ) -> i32;
}

fn wide_nul(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_os_nul(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

struct OwnedHandle(win::HANDLE);

unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    fn raw(&self) -> win::HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != win::INVALID_HANDLE_VALUE {
            unsafe { win::CloseHandle(self.0) };
        }
    }
}

struct EventHandle(win::HANDLE);

impl EventHandle {
    fn new_manual() -> io::Result<Self> {
        let handle = unsafe { proc::CreateEventW(null(), 1, 0, null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle))
    }

    fn raw(&self) -> win::HANDLE {
        self.0
    }

    fn reset(&self) {
        unsafe { proc::ResetEvent(self.0) };
    }
}

impl Drop for EventHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { win::CloseHandle(self.0) };
        }
    }
}

struct PipeCore {
    handle: OwnedHandle,
    closed: AtomicBool,
}

impl PipeCore {
    fn close(&self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            unsafe { winio::CancelIoEx(self.handle.raw(), null()) };
        }
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
}

pub(super) struct Transport {
    pipe: Arc<PipeCore>,
}

impl Transport {
    pub(super) fn close(&self) {
        self.pipe.close();
    }
}

pub(super) struct Writer {
    pipe: Arc<PipeCore>,
}

impl Writer {
    pub(super) fn write_within(&self, line: &[u8], deadline: Duration) -> bool {
        let Ok(event) = EventHandle::new_manual() else {
            return false;
        };
        let started = Instant::now();
        let mut rest = line;
        while !rest.is_empty() {
            if self.pipe.is_closed() {
                return false;
            }
            let left = deadline.saturating_sub(started.elapsed());
            if left.is_zero() {
                return false;
            }
            let chunk = rest.len().min(64 << 10) as u32;
            let mut ov: winio::OVERLAPPED = unsafe { std::mem::zeroed() };
            ov.hEvent = event.raw();
            event.reset();
            let mut written = 0u32;
            let ok = unsafe {
                fs::WriteFile(
                    self.pipe.handle.raw(),
                    rest.as_ptr(),
                    chunk,
                    &mut written,
                    &mut ov,
                )
            };
            if ok == 0 {
                if unsafe { win::GetLastError() } != win::ERROR_IO_PENDING {
                    return false;
                }
                let wait_ms = left.as_millis().clamp(1, u32::MAX as u128 - 1) as u32;
                let waited = unsafe { proc::WaitForSingleObject(event.raw(), wait_ms) };
                if waited != win::WAIT_OBJECT_0 {
                    unsafe { winio::CancelIoEx(self.pipe.handle.raw(), &ov) };
                    let mut ignored = 0u32;
                    unsafe {
                        winio::GetOverlappedResult(self.pipe.handle.raw(), &ov, &mut ignored, 1)
                    };
                    return false;
                }
                if unsafe {
                    winio::GetOverlappedResult(self.pipe.handle.raw(), &ov, &mut written, 0)
                } == 0
                {
                    return false;
                }
            }
            if written == 0 {
                return false;
            }
            rest = &rest[written as usize..];
        }
        true
    }
}

pub(super) struct Reader {
    pipe: Arc<PipeCore>,
}

impl Reader {
    pub(super) fn read_lines(self, mut on_line: impl FnMut(String)) {
        let Ok(event) = EventHandle::new_manual() else {
            return;
        };
        let mut chunk = vec![0u8; 64 << 10];
        let mut pending = Vec::new();
        let mut start = 0usize;
        let mut scanned = 0usize;
        loop {
            while let Some(offset) = pending[scanned..].iter().position(|&b| b == b'\n') {
                let end = scanned + offset;
                if end - start > MAX_INCOMING_LINE {
                    return;
                }
                let raw = &pending[start..end];
                let text = String::from_utf8_lossy(raw);
                let text = text.trim_end_matches('\r');
                if !text.is_empty() {
                    on_line(text.to_owned());
                }
                start = end + 1;
                scanned = start;
            }
            scanned = pending.len();
            if pending.len() - start > MAX_INCOMING_LINE {
                return;
            }
            if start > 0 && start * 2 >= pending.len() {
                pending.drain(..start);
                scanned -= start;
                start = 0;
            }
            if self.pipe.is_closed() {
                return;
            }
            let mut ov: winio::OVERLAPPED = unsafe { std::mem::zeroed() };
            ov.hEvent = event.raw();
            event.reset();
            let mut read = 0u32;
            let ok = unsafe {
                fs::ReadFile(
                    self.pipe.handle.raw(),
                    chunk.as_mut_ptr(),
                    chunk.len() as u32,
                    &mut read,
                    &mut ov,
                )
            };
            if ok == 0 {
                if unsafe { win::GetLastError() } != win::ERROR_IO_PENDING {
                    return;
                }
                let waited = unsafe { proc::WaitForSingleObject(event.raw(), proc::INFINITE) };
                if waited != win::WAIT_OBJECT_0 {
                    unsafe { winio::CancelIoEx(self.pipe.handle.raw(), &ov) };
                    let mut ignored = 0u32;
                    unsafe {
                        winio::GetOverlappedResult(self.pipe.handle.raw(), &ov, &mut ignored, 1)
                    };
                    return;
                }
                if unsafe { winio::GetOverlappedResult(self.pipe.handle.raw(), &ov, &mut read, 0) }
                    == 0
                {
                    return;
                }
            }
            if read == 0 {
                return;
            }
            pending.extend_from_slice(&chunk[..read as usize]);
        }
    }
}

fn open_pipe_pair() -> io::Result<(Arc<PipeCore>, OwnedHandle)> {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let id = SEQ.fetch_add(1, Ordering::Relaxed);
    let name = wide_nul(&format!(
        "\\\\.\\pipe\\LOCAL\\ardia-plugin-{}-{id}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let server = unsafe {
        pipes::CreateNamedPipeW(
            name.as_ptr(),
            fs::PIPE_ACCESS_DUPLEX | fs::FILE_FLAG_OVERLAPPED | fs::FILE_FLAG_FIRST_PIPE_INSTANCE,
            pipes::PIPE_TYPE_BYTE | pipes::PIPE_READMODE_BYTE | pipes::PIPE_WAIT,
            1,
            64 << 10,
            64 << 10,
            0,
            null(),
        )
    };
    if server == win::INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let server = OwnedHandle(server);
    let connect_event = EventHandle::new_manual()?;
    let mut ov: winio::OVERLAPPED = unsafe { std::mem::zeroed() };
    ov.hEvent = connect_event.raw();
    let connected = unsafe { pipes::ConnectNamedPipe(server.raw(), &mut ov) };
    let pending = connected == 0 && unsafe { win::GetLastError() } == win::ERROR_IO_PENDING;
    let sa = sec::SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<sec::SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: 1,
    };
    let client = unsafe {
        fs::CreateFileW(
            name.as_ptr(),
            fs::FILE_GENERIC_READ | fs::FILE_GENERIC_WRITE,
            0,
            &sa,
            fs::OPEN_EXISTING,
            fs::FILE_FLAG_OVERLAPPED,
            null_mut(),
        )
    };
    if client == win::INVALID_HANDLE_VALUE {
        let error = io::Error::last_os_error();
        if pending {
            unsafe { winio::CancelIoEx(server.raw(), &ov) };
            let mut ignored = 0u32;
            unsafe { winio::GetOverlappedResult(server.raw(), &ov, &mut ignored, 1) };
        }
        return Err(error);
    }
    let client = OwnedHandle(client);
    if pending {
        let mut ignored = 0u32;
        if unsafe { winio::GetOverlappedResult(server.raw(), &ov, &mut ignored, 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok((
        Arc::new(PipeCore {
            handle: server,
            closed: AtomicBool::new(false),
        }),
        client,
    ))
}

struct FreeSidGuard(sec::PSID);

impl Drop for FreeSidGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { sec::FreeSid(self.0) };
        }
    }
}

struct LocalSidGuard(sec::PSID);

impl Drop for LocalSidGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { win::LocalFree(self.0.cast()) };
        }
    }
}

fn app_container_name(plugin_name: &str) -> String {
    let cleaned: String = plugin_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(36)
        .collect();
    format!("Ardia.Plugin.{cleaned}")
}

fn ensure_app_container_sid(plugin_name: &str) -> Result<FreeSidGuard, String> {
    let name = wide_nul(&app_container_name(plugin_name));
    let display = wide_nul(&format!("Ardia Plugin ({plugin_name})"));
    let desc = wide_nul("Ardia sandboxed plugin container");
    let mut sid: sec::PSID = null_mut();
    let hr = unsafe {
        CreateAppContainerProfile(
            name.as_ptr(),
            display.as_ptr(),
            desc.as_ptr(),
            null(),
            0,
            &mut sid,
        )
    };
    if hr >= 0 && !sid.is_null() {
        return Ok(FreeSidGuard(sid));
    }
    if hr == HRESULT_ALREADY_EXISTS {
        let derived = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) };
        if derived >= 0 && !sid.is_null() {
            return Ok(FreeSidGuard(sid));
        }
        return Err(format!(
            "couldn't derive AppContainer SID (0x{:08x})",
            derived as u32
        ));
    }
    Err(format!(
        "couldn't create AppContainer profile (0x{:08x})",
        hr as u32
    ))
}

fn parse_sid(text: &str) -> Result<LocalSidGuard, String> {
    let wide = wide_nul(text);
    let mut sid: sec::PSID = null_mut();
    if unsafe { authz::ConvertStringSidToSidW(wide.as_ptr(), &mut sid) } == 0 || sid.is_null() {
        return Err(format!(
            "couldn't parse capability SID {text} ({})",
            io::Error::last_os_error()
        ));
    }
    Ok(LocalSidGuard(sid))
}

fn grant_sid_access(path: &Path, sid: sec::PSID, rights: u32, inherit: bool) -> Result<(), String> {
    let wide = wide_os_nul(path.as_os_str());
    let mut old_dacl: *mut sec::ACL = null_mut();
    let mut sd: sec::PSECURITY_DESCRIPTOR = null_mut();
    let read = unsafe {
        authz::GetNamedSecurityInfoW(
            wide.as_ptr(),
            authz::SE_FILE_OBJECT,
            sec::DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut old_dacl,
            null_mut(),
            &mut sd,
        )
    };
    if read != 0 {
        return Err(format!(
            "couldn't read ACL on {} (error {read})",
            path.display()
        ));
    }
    let ea = authz::EXPLICIT_ACCESS_W {
        grfAccessPermissions: rights,
        grfAccessMode: authz::GRANT_ACCESS,
        grfInheritance: if inherit {
            sec::SUB_CONTAINERS_AND_OBJECTS_INHERIT
        } else {
            sec::NO_INHERITANCE
        },
        Trustee: authz::TRUSTEE_W {
            pMultipleTrustee: null_mut(),
            MultipleTrusteeOperation: authz::NO_MULTIPLE_TRUSTEE,
            TrusteeForm: authz::TRUSTEE_IS_SID,
            TrusteeType: authz::TRUSTEE_IS_UNKNOWN,
            ptstrName: sid.cast(),
        },
    };
    let mut new_dacl: *mut sec::ACL = null_mut();
    let merged = unsafe { authz::SetEntriesInAclW(1, &ea, old_dacl, &mut new_dacl) };
    if !sd.is_null() {
        unsafe { win::LocalFree(sd) };
    }
    if merged != 0 {
        return Err(format!(
            "couldn't update ACL for {} (error {merged})",
            path.display()
        ));
    }
    let applied = unsafe {
        authz::SetNamedSecurityInfoW(
            wide.as_ptr(),
            authz::SE_FILE_OBJECT,
            sec::DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            new_dacl,
            null_mut(),
        )
    };
    if !new_dacl.is_null() {
        unsafe { win::LocalFree(new_dacl.cast()) };
    }
    if applied != 0 {
        return Err(format!(
            "couldn't apply ACL on {} (error {applied})",
            path.display()
        ));
    }
    Ok(())
}

fn create_job(kind: Kind) -> Result<OwnedHandle, String> {
    let handle = unsafe { job::CreateJobObjectW(null(), null()) };
    if handle.is_null() {
        return Err(format!(
            "couldn't create job object ({})",
            io::Error::last_os_error()
        ));
    }
    let handle = OwnedHandle(handle);
    let mut extended: job::JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    extended.BasicLimitInformation.LimitFlags =
        job::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | job::JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    if kind == Kind::Script {
        extended.BasicLimitInformation.LimitFlags |= job::JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        extended.BasicLimitInformation.ActiveProcessLimit = 1;
    }
    if unsafe {
        job::SetInformationJobObject(
            handle.raw(),
            job::JobObjectExtendedLimitInformation,
            (&raw const extended).cast(),
            std::mem::size_of_val(&extended) as u32,
        )
    } == 0
    {
        return Err(format!(
            "couldn't configure job limits ({})",
            io::Error::last_os_error()
        ));
    }
    let ui = job::JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: job::JOB_OBJECT_UILIMIT_DESKTOP
            | job::JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
            | job::JOB_OBJECT_UILIMIT_EXITWINDOWS
            | job::JOB_OBJECT_UILIMIT_GLOBALATOMS
            | job::JOB_OBJECT_UILIMIT_HANDLES
            | job::JOB_OBJECT_UILIMIT_READCLIPBOARD
            | job::JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
            | job::JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    };
    if unsafe {
        job::SetInformationJobObject(
            handle.raw(),
            job::JobObjectBasicUIRestrictions,
            (&raw const ui).cast(),
            std::mem::size_of_val(&ui) as u32,
        )
    } == 0
    {
        return Err(format!(
            "couldn't configure job UI limits ({})",
            io::Error::last_os_error()
        ));
    }
    Ok(handle)
}

fn quote_arg(arg: &str, out: &mut String) {
    let needs_quotes = arg.is_empty() || arg.chars().any(|c| c == ' ' || c == '\t' || c == '"');
    if !needs_quotes {
        out.push_str(arg);
        return;
    }
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            for _ in 0..(backslashes * 2 + 1) {
                out.push('\\');
            }
            out.push('"');
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                out.push('\\');
            }
            backslashes = 0;
            out.push(ch);
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
}

fn build_command_line(program: &str, arguments: &[String]) -> Vec<u16> {
    let mut line = String::new();
    quote_arg(program, &mut line);
    for arg in arguments {
        line.push(' ');
        quote_arg(arg, &mut line);
    }
    wide_nul(&line)
}

fn build_environment_block(env: &[(String, String)], handle: win::HANDLE) -> Vec<u16> {
    let mut entries: Vec<(String, String)> = env
        .iter()
        .filter(|(k, _)| !k.eq_ignore_ascii_case("ARDIA_PLUGIN_HANDLE"))
        .cloned()
        .collect();
    entries.push(("ARDIA_PLUGIN_HANDLE".into(), (handle as usize).to_string()));
    entries.sort_by_key(|a| a.0.to_ascii_uppercase());
    let mut block: Vec<u16> = Vec::new();
    for (k, v) in entries {
        block.extend(k.encode_utf16());
        block.push(b'=' as u16);
        block.extend(v.encode_utf16());
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

fn open_nul_inheritable() -> io::Result<OwnedHandle> {
    let name = wide_nul("NUL");
    let sa = sec::SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<sec::SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: 1,
    };
    let handle = unsafe {
        fs::CreateFileW(
            name.as_ptr(),
            fs::FILE_GENERIC_READ,
            fs::FILE_SHARE_READ | fs::FILE_SHARE_WRITE,
            &sa,
            fs::OPEN_EXISTING,
            0,
            null_mut(),
        )
    };
    if handle == win::INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(OwnedHandle(handle))
}

#[derive(Clone)]
pub(super) struct Control {
    job: Arc<OwnedHandle>,
    terminated: Arc<AtomicBool>,
}

impl Control {
    fn kill_now(&self) {
        if !self.terminated.swap(true, Ordering::AcqRel) {
            unsafe { job::TerminateJobObject(self.job.raw(), 1) };
        }
    }

    pub(super) fn terminate(&self, grace: Duration) {
        if grace.is_zero() {
            self.kill_now();
            return;
        }
        let control = self.clone();
        crate::counted::schedule_under("plugin-terminate", grace, move || {
            control.kill_now();
        });
    }
}

pub(super) struct Waiter {
    process: OwnedHandle,
    control: Control,
}

impl Waiter {
    pub(super) fn wait(self) -> (Option<i32>, Option<i32>) {
        unsafe { proc::WaitForSingleObject(self.process.raw(), proc::INFINITE) };
        let mut code = 0u32;
        let exit_code = if unsafe { proc::GetExitCodeProcess(self.process.raw(), &mut code) } != 0 {
            Some(code as i32)
        } else {
            None
        };
        self.control.kill_now();
        (exit_code, None)
    }
}

pub(super) struct Spawned {
    pub(super) pid: u32,
    pub(super) transport: Transport,
    pub(super) writer: Writer,
    pub(super) reader: Reader,
    pub(super) control: Control,
    pub(super) waiter: Waiter,
}

fn under_system_root(path: &Path) -> bool {
    let Some(root) = std::env::var_os("SYSTEMROOT") else {
        return false;
    };
    let root = root.to_string_lossy().to_ascii_lowercase();
    let target = path.to_string_lossy().to_ascii_lowercase();
    let root = root.trim_end_matches(['\\', '/']);
    target == root
        || target
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with(['\\', '/']))
}

pub(super) fn launch(launch: &Launch) -> Result<Spawned, String> {
    let spec = &launch.sandbox;
    let sid = ensure_app_container_sid(&launch.name)?;
    let rx = fs::FILE_GENERIC_READ | fs::FILE_GENERIC_EXECUTE;
    let rw = fs::FILE_GENERIC_READ | fs::FILE_GENERIC_WRITE;
    grant_sid_access(Path::new(&spec.plugin), sid.0, rx, true)?;
    let launched_path = Path::new(&launch.launched);
    if !under_system_root(launched_path) {
        grant_sid_access(launched_path, sid.0, rx, false)?;
    }
    if spec.kind == Kind::Program {
        grant_sid_access(Path::new(&spec.data), sid.0, rw, true)?;
    }
    let mut cap_guards: Vec<LocalSidGuard> = Vec::new();
    if spec.kind == Kind::Program && spec.network {
        cap_guards.push(parse_sid(CAPABILITY_INTERNET_CLIENT)?);
        cap_guards.push(parse_sid(CAPABILITY_PRIVATE_NETWORK)?);
    }
    let mut cap_attrs: Vec<sec::SID_AND_ATTRIBUTES> = cap_guards
        .iter()
        .map(|guard| sec::SID_AND_ATTRIBUTES {
            Sid: guard.0,
            Attributes: SE_GROUP_ENABLED,
        })
        .collect();
    let mut sec_caps = sec::SECURITY_CAPABILITIES {
        AppContainerSid: sid.0,
        Capabilities: if cap_attrs.is_empty() {
            null_mut()
        } else {
            cap_attrs.as_mut_ptr()
        },
        CapabilityCount: cap_attrs.len() as u32,
        Reserved: 0,
    };
    let (pipe, client_pipe) = open_pipe_pair().map_err(|e| format!("no channel ({e})"))?;
    let log = open_log(&launch.log).map_err(|e| format!("its log couldn't be opened ({e})"))?;
    let log_handle = log.as_raw_handle() as win::HANDLE;
    if unsafe {
        win::SetHandleInformation(
            log_handle,
            win::HANDLE_FLAG_INHERIT,
            win::HANDLE_FLAG_INHERIT,
        )
    } == 0
    {
        return Err(format!(
            "couldn't share plugin log ({})",
            io::Error::last_os_error()
        ));
    }
    let nul = open_nul_inheritable().map_err(|e| format!("couldn't open NUL ({e})"))?;
    let mut inherited = [client_pipe.raw(), log_handle, nul.raw()];
    let mut attr_size = 0usize;
    unsafe {
        proc::InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut attr_size);
    }
    if attr_size == 0 {
        return Err(format!(
            "couldn't size process attribute list ({})",
            io::Error::last_os_error()
        ));
    }
    let mut attr_buf = vec![0u64; attr_size.div_ceil(std::mem::size_of::<u64>())];
    let attr_list = attr_buf.as_mut_ptr() as proc::LPPROC_THREAD_ATTRIBUTE_LIST;
    if unsafe { proc::InitializeProcThreadAttributeList(attr_list, 2, 0, &mut attr_size) } == 0 {
        return Err(format!(
            "couldn't initialize process attribute list ({})",
            io::Error::last_os_error()
        ));
    }
    struct AttrGuard(proc::LPPROC_THREAD_ATTRIBUTE_LIST);
    impl Drop for AttrGuard {
        fn drop(&mut self) {
            unsafe { proc::DeleteProcThreadAttributeList(self.0) };
        }
    }
    let _attr_guard = AttrGuard(attr_list);
    if unsafe {
        proc::UpdateProcThreadAttribute(
            attr_list,
            0,
            proc::PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            inherited.as_mut_ptr().cast(),
            std::mem::size_of_val(&inherited),
            null_mut(),
            null(),
        )
    } == 0
    {
        return Err(format!(
            "couldn't set inherited handle list ({})",
            io::Error::last_os_error()
        ));
    }
    if unsafe {
        proc::UpdateProcThreadAttribute(
            attr_list,
            0,
            proc::PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
            (&raw mut sec_caps).cast(),
            std::mem::size_of_val(&sec_caps),
            null_mut(),
            null(),
        )
    } == 0
    {
        return Err(format!(
            "couldn't set AppContainer security capabilities ({})",
            io::Error::last_os_error()
        ));
    }
    let job_handle = Arc::new(create_job(spec.kind)?);
    let mut startup: proc::STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    startup.StartupInfo.cb = std::mem::size_of::<proc::STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = proc::STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = nul.raw();
    startup.StartupInfo.hStdOutput = log_handle;
    startup.StartupInfo.hStdError = log_handle;
    startup.lpAttributeList = attr_list;
    let app_name = wide_nul(&launch.launched);
    let mut cmd_line = build_command_line(&launch.launched, &launch.arguments);
    let cwd = wide_os_nul(launch.cwd.as_os_str());
    let env_block = build_environment_block(&launch.env, client_pipe.raw());
    let mut info: proc::PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let created = unsafe {
        proc::CreateProcessW(
            app_name.as_ptr(),
            cmd_line.as_mut_ptr(),
            null(),
            null(),
            1,
            proc::CREATE_SUSPENDED
                | proc::CREATE_NO_WINDOW
                | proc::EXTENDED_STARTUPINFO_PRESENT
                | proc::CREATE_UNICODE_ENVIRONMENT,
            env_block.as_ptr().cast(),
            cwd.as_ptr(),
            &startup.StartupInfo,
            &mut info,
        )
    };
    drop(client_pipe);
    drop(nul);
    drop(log);
    if created == 0 {
        return Err(format!(
            "it couldn't start ({})",
            io::Error::last_os_error()
        ));
    }
    let process = OwnedHandle(info.hProcess);
    let thread = OwnedHandle(info.hThread);
    if unsafe { job::AssignProcessToJobObject(job_handle.raw(), process.raw()) } == 0 {
        let error = io::Error::last_os_error();
        unsafe { proc::TerminateProcess(process.raw(), 1) };
        return Err(format!("couldn't assign plugin to job object ({error})"));
    }
    if unsafe { proc::ResumeThread(thread.raw()) } == u32::MAX {
        let error = io::Error::last_os_error();
        unsafe { job::TerminateJobObject(job_handle.raw(), 1) };
        return Err(format!("couldn't resume plugin process ({error})"));
    }
    drop(thread);
    let control = Control {
        job: job_handle,
        terminated: Arc::new(AtomicBool::new(false)),
    };
    Ok(Spawned {
        pid: info.dwProcessId,
        transport: Transport {
            pipe: Arc::clone(&pipe),
        },
        writer: Writer {
            pipe: Arc::clone(&pipe),
        },
        reader: Reader { pipe },
        control: control.clone(),
        waiter: Waiter { process, control },
    })
}

#[cfg(test)]
mod tests {
    use super::super::{SandboxSpec, helper_environment, resolved, spawn};
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn windows_command_line_quotes_spaces_and_quotes() {
        let mut out = String::new();
        quote_arg(r#"C:\Program Files\Ardia\host.exe"#, &mut out);
        assert_eq!(out, r#""C:\Program Files\Ardia\host.exe""#);
        out.clear();
        quote_arg(r#"a"b\"#, &mut out);
        assert_eq!(out, r#""a\"b\\""#);
    }

    #[test]
    fn windows_plugin_host_runs_inside_appcontainer_over_named_pipe() {
        let Some(exe) = super::super::host_binary() else {
            assert!(std::env::var_os("ARDIA_REQUIRE_PLUGIN_HOST").is_none());
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let config = base.join("config");
        let plugin = config.join("plugins").join("notes");
        let app = base.join("app");
        let data = app.join("PluginData").join("notes");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::create_dir_all(data.join("home")).unwrap();
        std::fs::create_dir_all(data.join("tmp")).unwrap();
        std::fs::write(
            plugin.join("main.js"),
            br#"__ardiaBridge.onLine(line => __ardiaBridge.send(line));
__ardiaBridge.send(JSON.stringify({ id: 1, method: "hello" }));"#,
        )
        .unwrap();
        let real = |p: &Path| resolved(p).unwrap();
        let launch = Launch {
            name: "notes".into(),
            sandbox: SandboxSpec {
                home: real(base),
                config: real(&config),
                app_data: real(&app),
                plugin: real(&plugin),
                data: real(&data),
                program: real(&exe),
                network: false,
                kind: Kind::Script,
            },
            launched: real(&exe),
            cwd: plugin,
            arguments: vec!["host".into(), "--entry".into(), "main.js".into()],
            env: helper_environment("notes", &data),
            log: data.join("plugin.log"),
        };
        let (lines, input) = mpsc::channel();
        let (exit, exited) = mpsc::channel();
        let running = spawn(
            &launch,
            |_| true,
            move |line| {
                let _ = lines.send(line);
            },
            move |code, signal| {
                let _ = exit.send((code, signal));
            },
        )
        .unwrap();
        let first = input.recv_timeout(Duration::from_secs(10));
        let response = r#"{"id":1,"result":"acknowledged"}"#;
        assert!(running.send(response));
        let echo = input.recv_timeout(Duration::from_secs(10));
        running.close();
        running.terminate(Duration::ZERO);
        let details = || std::fs::read_to_string(&launch.log).unwrap_or_default();
        let first: serde_json::Value =
            serde_json::from_str(&first.unwrap_or_else(|error| panic!("{error}: {}", details())))
                .unwrap();
        assert_eq!(first["method"], "hello");
        assert_eq!(
            echo.unwrap_or_else(|error| panic!("{error}: {}", details())),
            response
        );
        assert!(exited.recv_timeout(Duration::from_secs(10)).is_ok());
    }
}
