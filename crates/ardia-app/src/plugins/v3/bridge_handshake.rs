use std::io::{ErrorKind, Read, Write};

use sha2::{Digest, Sha256};
use tungstenite::handshake::server::Request;

use super::super::staging::valid_extension_id;
use super::{MAX_MESSAGE_BYTES, MAX_QUEUE_BYTES};

pub fn fresh_token() -> String {
    let mut hasher = Sha256::new();
    for _ in 0..3 {
        hasher.update(uuid::Uuid::new_v4().as_bytes());
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn same_secret(expected: &str, given: &str) -> bool {
    let expected = expected.as_bytes();
    let given = given.as_bytes();
    let mut differs = expected.len() ^ given.len();
    for (index, byte) in expected.iter().enumerate() {
        differs |= usize::from(byte ^ given.get(index).copied().unwrap_or(0));
    }
    differs == 0
}

pub fn extension_origin(origin: Option<&str>) -> Option<String> {
    let id = origin?.strip_prefix("chrome-extension://")?;
    valid_extension_id(id).then(|| id.to_owned())
}

pub fn handshake_refusal(request: &Request, port: u16) -> Option<&'static str> {
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
    };
    if header("host") != Some(format!("127.0.0.1:{port}").as_str()) {
        return Some("wrong host");
    }
    if extension_origin(header("origin")).is_none() {
        return Some("only a Chrome extension may connect");
    }
    None
}

pub fn socket_config() -> tungstenite::protocol::WebSocketConfig {
    tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES))
        .max_write_buffer_size(MAX_QUEUE_BYTES)
}

pub struct Patient<S>(pub S);

impl<S: Read> Read for Patient<S> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf).map_err(|error| match error.kind() {
            ErrorKind::TimedOut => std::io::Error::from(ErrorKind::WouldBlock),
            _ => error,
        })
    }
}

impl<S: Write> Write for Patient<S> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

#[allow(clippy::result_large_err)]
pub fn handshake<S, C>(
    stream: S,
    callback: C,
    open: impl Fn() -> bool,
) -> Option<tungstenite::WebSocket<Patient<S>>>
where
    S: Read + Write,
    C: tungstenite::handshake::server::Callback,
{
    let mut attempt =
        tungstenite::accept_hdr_with_config(Patient(stream), callback, Some(socket_config()));
    loop {
        match attempt {
            Ok(socket) => return Some(socket),
            Err(tungstenite::HandshakeError::Interrupted(mid)) if open() => {
                attempt = mid.handshake();
            }
            Err(_) => return None,
        }
    }
}
