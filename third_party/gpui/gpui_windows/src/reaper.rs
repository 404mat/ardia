use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{
        Arc, Once,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use gpui::{PriorityQueueReceiver, RunnableVariant};
use gpui_util::ResultExt;
use windows::{
    Win32::{
        Foundation::*,
        System::{
            LibraryLoader::{
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleHandleExW,
            },
            Ole::RevokeDragDrop,
            Threading::GetCurrentThreadId,
        },
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

#[derive(Clone)]
pub(crate) struct DialogState {
    pub(crate) closed: Arc<AtomicBool>,
    pub(crate) running: Arc<AtomicUsize>,
}

impl DialogState {
    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst) > 0
    }
}

#[derive(Default)]
struct Reaper {
    dialogs: HashMap<isize, DialogState>,
    pending: Vec<HWND>,
    orphaned_queues: Vec<PriorityQueueReceiver<RunnableVariant>>,
    window: Option<HWND>,
    retry_scheduled: bool,
}

thread_local! {
    static REAPER: RefCell<Reaper> = RefCell::default();
}

const REAPER_CLASS_NAME: PCWSTR = w!("Zed::WindowReaper");
const WM_REAPER_SWEEP: u32 = WM_USER + 1;
const REAPER_RETRY_TIMER: usize = 1;
const REAPER_RETRY_MILLISECONDS: u32 = 50;
const MAX_OWNER_CHAIN: usize = 64;

pub(crate) fn register_dialog_owner(hwnd: HWND, state: DialogState) {
    REAPER.with(|reaper| {
        reaper.borrow_mut().dialogs.insert(hwnd.0 as isize, state);
    });
}

pub(crate) fn forget_window(hwnd: HWND) {
    REAPER.with(|reaper| {
        let mut reaper = reaper.borrow_mut();
        reaper.dialogs.remove(&(hwnd.0 as isize));
        reaper.pending.retain(|pending| *pending != hwnd);
    });
}

pub(crate) fn request_destroy(hwnd: HWND) {
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return;
        }
        ShowWindow(hwnd, SW_HIDE).ok().ok();
        RevokeDragDrop(hwnd).ok();
    }
    REAPER.with(|reaper| {
        let mut reaper = reaper.borrow_mut();
        if !reaper.pending.contains(&hwnd) {
            reaper.pending.push(hwnd);
        }
    });
    post_sweep();
}

pub(crate) fn adopt_orphaned_queue(queue: PriorityQueueReceiver<RunnableVariant>) {
    REAPER.with(|reaper| reaper.borrow_mut().orphaned_queues.push(queue));
    post_sweep();
}

fn post_sweep() {
    let Some(window) = reaper_window() else {
        log::error!("GPUI windows can't be destroyed: no window reaper on this thread");
        return;
    };
    unsafe {
        PostMessageW(Some(window), WM_REAPER_SWEEP, WPARAM(0), LPARAM(0)).log_err();
    }
}

fn drop_orphaned_runnables() {
    let queues = REAPER.with(|reaper| reaper.borrow().orphaned_queues.clone());
    for mut queue in queues {
        while let Ok(Some(runnable)) = queue.try_pop() {
            drop(runnable);
        }
    }
}

fn sweep() {
    drop_orphaned_runnables();
    let pending = REAPER.with(|reaper| reaper.borrow().pending.clone());
    for hwnd in pending {
        if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            forget_window(hwnd);
            continue;
        }
        let subtree = live_owned_subtree(hwnd);
        let gpui_windows = REAPER.with(|reaper| {
            let reaper = reaper.borrow();
            subtree
                .iter()
                .filter_map(|window| {
                    reaper
                        .dialogs
                        .get(&(window.0 as isize))
                        .map(|state| (*window, state.clone()))
                })
                .collect::<Vec<_>>()
        });
        for (_, state) in &gpui_windows {
            state.close();
        }
        if gpui_windows.iter().any(|(_, state)| state.is_running()) {
            continue;
        }
        forget_window(hwnd);
        unsafe {
            for (window, _) in &gpui_windows {
                RevokeDragDrop(*window).ok();
            }
            DestroyWindow(hwnd).log_err();
        }
    }
    drop_orphaned_runnables();
    let still_pending = REAPER.with(|reaper| {
        let mut reaper = reaper.borrow_mut();
        if reaper.pending.is_empty() {
            reaper.orphaned_queues.clear();
        }
        !reaper.pending.is_empty()
    });
    schedule_retry(still_pending);
}

fn schedule_retry(needed: bool) {
    let Some(window) = reaper_window() else {
        return;
    };
    let scheduled = REAPER.with(|reaper| reaper.borrow().retry_scheduled);
    if needed == scheduled {
        return;
    }
    unsafe {
        if needed {
            if SetTimer(
                Some(window),
                REAPER_RETRY_TIMER,
                REAPER_RETRY_MILLISECONDS,
                None,
            ) == 0
            {
                log::error!("GPUI windows whose dialogs are still open can't wait for them");
                return;
            }
        } else {
            KillTimer(Some(window), REAPER_RETRY_TIMER).ok();
        }
    }
    REAPER.with(|reaper| reaper.borrow_mut().retry_scheduled = needed);
}

fn owner_chain_reaches(window: HWND, owner: HWND) -> bool {
    let mut current = window;
    for _ in 0..MAX_OWNER_CHAIN {
        if current == owner {
            return true;
        }
        match unsafe { GetWindow(current, GW_OWNER) } {
            Ok(next) if !next.is_invalid() && next != current => current = next,
            _ => return false,
        }
    }
    true
}

fn live_owned_subtree(root: HWND) -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, windows: LPARAM) -> BOOL {
        let windows = unsafe { &mut *(windows.0 as *mut Vec<HWND>) };
        windows.push(hwnd);
        true.into()
    }
    let mut thread_windows = Vec::<HWND>::new();
    let listed = unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(collect),
            LPARAM(&mut thread_windows as *mut Vec<HWND> as isize),
        )
    };
    if !listed.as_bool() && thread_windows.is_empty() {
        log::warn!(
            "listing this thread's windows failed; treating every registered window as owned"
        );
        let registered =
            REAPER.with(|reaper| reaper.borrow().dialogs.keys().copied().collect::<Vec<_>>());
        thread_windows = registered
            .into_iter()
            .map(|hwnd| HWND(hwnd as *mut core::ffi::c_void))
            .collect();
    }
    let mut subtree = vec![root];
    subtree.extend(
        thread_windows
            .into_iter()
            .filter(|window| *window != root && owner_chain_reaches(*window, root)),
    );
    subtree
}

fn reaper_window() -> Option<HWND> {
    if let Some(window) = REAPER.with(|reaper| reaper.borrow().window)
        && unsafe { IsWindow(Some(window)) }.as_bool()
    {
        return Some(window);
    }
    register_reaper_class();
    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            REAPER_CLASS_NAME,
            None,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(module_instance()),
            None,
        )
    }
    .log_err()?;
    REAPER.with(|reaper| {
        let mut reaper = reaper.borrow_mut();
        reaper.window = Some(window);
        reaper.retry_scheduled = false;
    });
    Some(window)
}

fn module_instance() -> HINSTANCE {
    let mut module = HMODULE::default();
    let address = register_reaper_class as *const () as *const u16;
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(address),
            &mut module,
        )
        .ok();
    }
    module.into()
}

fn register_reaper_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let class = WNDCLASSW {
            lpfnWndProc: Some(reaper_procedure),
            lpszClassName: REAPER_CLASS_NAME,
            hInstance: module_instance(),
            ..Default::default()
        };
        unsafe { RegisterClassW(&class) };
    });
}

unsafe extern "system" fn reaper_procedure(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_REAPER_SWEEP => {
            sweep();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == REAPER_RETRY_TIMER => {
            sweep();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
