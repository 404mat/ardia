#![cfg(unix)]

use std::cell::RefCell;

use ardia_plugin_host::host::{cloexec_nonblocking, close_pipe, wake_pipe_with};

fn is_open(fd: i32) -> bool {
    unsafe { libc::fcntl(fd, libc::F_GETFD) != -1 }
}

#[test]
fn a_wake_pipe_whose_setup_fails_closes_both_ends() {
    let seen = RefCell::new(Vec::new());
    let made = wake_pipe_with(|fd| {
        seen.borrow_mut().push(fd);
        seen.borrow().len() < 2
    });
    assert!(made.is_none());
    let seen = seen.into_inner();
    assert_eq!(seen.len(), 2);
    for fd in seen {
        assert!(!is_open(fd), "fd {fd} was left open");
    }

    let pipe = wake_pipe_with(cloexec_nonblocking).expect("a wake pipe");
    for fd in pipe {
        assert!(is_open(fd));
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        assert!(
            flags >= 0 && flags & libc::O_NONBLOCK != 0,
            "fd {fd} isn't non-blocking"
        );
        assert!(unsafe { libc::fcntl(fd, libc::F_GETFD) } & libc::FD_CLOEXEC != 0);
    }
    close_pipe(&pipe);
    for fd in pipe {
        assert!(!is_open(fd));
    }
}

#[test]
fn a_flag_read_that_fails_is_not_written_back() {
    assert!(!cloexec_nonblocking(-1));
}
