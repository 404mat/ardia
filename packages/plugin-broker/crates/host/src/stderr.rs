use crate::platform::stderr_io;

pub fn make_nonblocking() -> bool {
    stderr_io::make_nonblocking()
}

fn with_newline(text: &str, wait: bool) {
    stderr_io::write_all(text.as_bytes(), wait);
    if !text.ends_with('\n') {
        stderr_io::write_all(b"\n", wait);
    }
}

pub fn log(text: &str) {
    with_newline(text, true);
}

pub fn note(text: &str) {
    with_newline(text, false);
}

pub fn last_words(message: &'static str) {
    let mut line = [0u8; 256];
    let prefix = b"[ardia] ";
    let body = message.as_bytes();
    let length = (prefix.len() + body.len() + 1).min(line.len());
    line[..prefix.len()].copy_from_slice(prefix);
    let room = length - prefix.len() - 1;
    line[prefix.len()..prefix.len() + room].copy_from_slice(&body[..room]);
    line[length - 1] = b'\n';
    stderr_io::last_words(&line[..length]);
}
