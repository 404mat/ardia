use ardia_state::sync::SyncDoc;
use ardia_state::sync_engine::IndexMap;
use ardia_state::sync_engine::sync_core::SyncKeys;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::model::{Entry, Listed, SetupId, Sgen};

pub const FORMAT: u64 = 1;
pub const CURRENT: &str = "CURRENT";
pub const LOCK: &str = "LOCK";
pub const SNAPSHOT: &str = "snapshot.nns";

pub fn gen_dir(generation: u64) -> String {
    format!("g{generation}")
}

pub fn frame_name(n: u64) -> String {
    format!("f{n:06}.nns")
}

pub fn parse_gen_dir(name: &str) -> Option<u64> {
    name.strip_prefix('g')?.parse().ok()
}

pub fn hash_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Serialize, Deserialize)]
struct Current {
    v: u64,
    #[serde(rename = "gen")]
    generation: u64,
}

pub fn encode_current(generation: u64) -> Vec<u8> {
    serde_json::to_vec(&Current {
        v: FORMAT,
        generation,
    })
    .unwrap_or_default()
}

pub fn decode_current(bytes: &[u8]) -> Option<u64> {
    let current: Current = serde_json::from_slice(bytes).ok()?;
    (current.v <= FORMAT).then_some(current.generation)
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    h: String,
    s: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SnapshotHeader {
    pub v: u64,
    pub kind: String,
    #[serde(rename = "gen")]
    pub generation: u64,
    pub setup: Option<SetupId>,
    pub device: Option<String>,
    pub doc: Value,
    #[serde(default)]
    pub effects: Vec<Listed>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct FrameHeader {
    pub v: u64,
    pub kind: String,
    #[serde(rename = "gen")]
    pub generation: u64,
    pub n: u64,
    pub prev: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Listed>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acks: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct StoredScope {
    pub sgen: Sgen,
    pub state: Value,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct SnapshotBody {
    pub clock: Option<String>,
    pub scopes: IndexMap<String, StoredScope>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct FrameBody {
    pub clock: Option<String>,
    pub entries: Vec<Entry>,
}

pub fn doc_value(doc: &SyncDoc) -> Value {
    doc.to_value()
}

pub fn doc_of(value: &Value) -> SyncDoc {
    SyncDoc::from_value(value)
}

fn file_id(generation: u64, n: u64, header: &str) -> String {
    format!(
        "sync-store/{generation}/{n}/{}",
        hash_hex(header.as_bytes())
    )
}

fn seal(keys: &SyncKeys, id: &str, payload: &[u8]) -> Option<String> {
    keys.seal_local(payload, id)
        .ok()
        .map(|sealed| base64::engine::general_purpose::STANDARD.encode(sealed))
}

fn open(keys: &SyncKeys, id: &str, sealed: &str) -> Option<Vec<u8>> {
    let data = base64::engine::general_purpose::STANDARD
        .decode(sealed)
        .ok()?;
    keys.open_local(&data, id).ok().map(|plain| plain.to_vec())
}

pub struct Encoded {
    pub bytes: Vec<u8>,
}

pub fn encode<H: Serialize, B: Serialize>(
    header: &H,
    generation: u64,
    n: u64,
    body: Option<(&B, &SyncKeys)>,
) -> Option<Encoded> {
    let h = serde_json::to_string(header).ok()?;
    let s = match body {
        Some((body, keys)) => {
            let payload = serde_json::to_vec(body).ok()?;
            Some(seal(keys, &file_id(generation, n, &h), &payload)?)
        }
        None => None,
    };
    let bytes = serde_json::to_vec(&Envelope { h, s }).ok()?;
    Some(Encoded { bytes })
}

pub struct Decoded<H> {
    pub header: H,
    pub header_text: String,
    pub sealed: Option<String>,
}

pub fn decode<H: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Option<Decoded<H>> {
    let envelope: Envelope = serde_json::from_slice(bytes).ok()?;
    let header: H = serde_json::from_str(&envelope.h).ok()?;
    Some(Decoded {
        header,
        header_text: envelope.h,
        sealed: envelope.s,
    })
}

pub enum Body<B> {
    Absent,
    Open(B),
    Unreadable,
}

pub fn open_body<B: for<'de> Deserialize<'de>>(
    keys: &SyncKeys,
    generation: u64,
    n: u64,
    header_text: &str,
    sealed: Option<&str>,
) -> Body<B> {
    let Some(sealed) = sealed else {
        return Body::Absent;
    };
    match open(keys, &file_id(generation, n, header_text), sealed)
        .and_then(|plain| serde_json::from_slice::<B>(&plain).ok())
    {
        Some(body) => Body::Open(body),
        None => Body::Unreadable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(seed: u8) -> SyncKeys {
        SyncKeys::new(&[seed; 32])
    }

    #[test]
    fn a_body_opens_only_under_its_own_header_position_and_key() {
        let header = FrameHeader {
            v: FORMAT,
            kind: "frame".into(),
            generation: 3,
            n: 2,
            prev: "p".into(),
            doc: None,
            effects: Vec::new(),
            acks: Vec::new(),
        };
        let body = FrameBody {
            clock: Some("c".into()),
            entries: vec![Entry::Drop {
                scope: "app".into(),
            }],
        };
        let k = keys(1);
        let file = encode(&header, 3, 2, Some((&body, &k))).unwrap();
        let read: Decoded<FrameHeader> = decode(&file.bytes).unwrap();
        let sealed = read.sealed.as_deref();
        assert!(matches!(
            open_body::<FrameBody>(&k, 3, 2, &read.header_text, sealed),
            Body::Open(b) if b.clock.as_deref() == Some("c")
        ));
        assert!(matches!(
            open_body::<FrameBody>(&k, 3, 3, &read.header_text, sealed),
            Body::Unreadable
        ));
        let other = read.header_text.replace("\"prev\":\"p\"", "\"prev\":\"q\"");
        assert!(matches!(
            open_body::<FrameBody>(&k, 3, 2, &other, sealed),
            Body::Unreadable
        ));
        assert!(matches!(
            open_body::<FrameBody>(&keys(2), 3, 2, &read.header_text, sealed),
            Body::Unreadable
        ));
    }

    #[test]
    fn current_names_a_generation_and_refuses_a_newer_format() {
        assert_eq!(decode_current(&encode_current(7)), Some(7));
        assert_eq!(decode_current(br#"{"v":2,"gen":7}"#), None);
        assert_eq!(decode_current(b"{\"v\":1,"), None);
        assert_eq!(frame_name(12), "f000012.nns");
        assert_eq!(parse_gen_dir("g12"), Some(12));
        assert_eq!(parse_gen_dir("legacy-1"), None);
    }
}
