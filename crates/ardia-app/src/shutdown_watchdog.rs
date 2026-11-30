use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

const UNARMED: u8 = 0;
const PENDING: u8 = 1;
const DONE: u8 = 2;
const FIRED: u8 = 3;

static STATE: AtomicU8 = AtomicU8::new(UNARMED);

pub fn arm(deadline: Instant, exit_code: i32) -> bool {
    if STATE
        .compare_exchange(UNARMED, PENDING, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return false;
    }
    let carried = crate::counted::carried();
    std::thread::Builder::new()
        .name("ardia-shutdown-watchdog".into())
        .spawn(move || {
            let _counting = carried.enter();
            loop {
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                std::thread::sleep(deadline - now);
            }
            if STATE
                .compare_exchange(PENDING, FIRED, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                unsafe { libc::_exit(exit_code) }
            }
        })
        .is_ok()
}

pub fn finished_by(deadline: Instant) -> bool {
    if Instant::now() > deadline {
        return false;
    }
    match STATE.compare_exchange(PENDING, DONE, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => true,
        Err(state) => state != FIRED,
    }
}

pub fn armed() -> bool {
    STATE.load(Ordering::Acquire) != UNARMED
}
