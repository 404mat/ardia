use std::io::Read as _;
use std::path::Path;

use serde_json::Value;

use super::crx::{MAGIC, MAX_HEADER_BYTES, VERSION};
use super::journal::MAX_VERSION_BYTES;

pub const MAX_PACKAGE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MANIFEST: &str = "manifest.json";
const END_OF_DIRECTORY: u32 = 0x0605_4b50;
const DIRECTORY_ENTRY: u32 = 0x0201_4b50;
const LOCAL_ENTRY: u32 = 0x0403_4b50;
const END_RECORD_BYTES: usize = 22;
const LONGEST_COMMENT: usize = 0xffff;

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
    let pair = bytes.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_le_bytes([pair[0], pair[1]])))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let quad = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([quad[0], quad[1], quad[2], quad[3]]))
}

fn archive(package: &[u8]) -> Option<&[u8]> {
    if package.get(..4)? != MAGIC || u32_at(package, 4)? != VERSION {
        return None;
    }
    let header = u32_at(package, 8)?;
    if header > MAX_HEADER_BYTES {
        return None;
    }
    package.get(12usize.checked_add(usize::try_from(header).ok()?)?..)
}

fn end_record(zip: &[u8]) -> Option<usize> {
    let last = zip.len().checked_sub(END_RECORD_BYTES)?;
    let first = last.saturating_sub(LONGEST_COMMENT);
    (first..=last)
        .rev()
        .find(|at| u32_at(zip, *at) == Some(END_OF_DIRECTORY))
}

fn manifest_entry(zip: &[u8]) -> Option<(usize, usize, usize)> {
    let end = end_record(zip)?;
    let count = u16_at(zip, end + 10)?;
    let mut at = usize::try_from(u32_at(zip, end + 16)?).ok()?;
    for _ in 0..count {
        if u32_at(zip, at)? != DIRECTORY_ENTRY {
            return None;
        }
        let method = u16_at(zip, at + 10)?;
        let packed = usize::try_from(u32_at(zip, at + 20)?).ok()?;
        let name_len = u16_at(zip, at + 28)?;
        let skipped = name_len + u16_at(zip, at + 30)? + u16_at(zip, at + 32)?;
        let local = usize::try_from(u32_at(zip, at + 42)?).ok()?;
        let name = zip.get(at + 46..at + 46 + name_len)?;
        if name == MANIFEST.as_bytes() {
            return Some((method, packed, local));
        }
        at = at.checked_add(46 + skipped)?;
    }
    None
}

fn manifest_bytes(zip: &[u8]) -> Option<Vec<u8>> {
    let (method, packed, local) = manifest_entry(zip)?;
    if u32_at(zip, local)? != LOCAL_ENTRY {
        return None;
    }
    let start = local + 30 + u16_at(zip, local + 26)? + u16_at(zip, local + 28)?;
    let body = zip.get(start..start.checked_add(packed)?)?;
    let mut out = Vec::new();
    match method {
        0 => out.extend_from_slice(body),
        8 => {
            flate2::read::DeflateDecoder::new(body)
                .take(MAX_MANIFEST_BYTES + 1)
                .read_to_end(&mut out)
                .ok()?;
        }
        _ => return None,
    }
    (out.len() as u64 <= MAX_MANIFEST_BYTES).then_some(out)
}

fn normalized(version: &str) -> Option<String> {
    let parts: Option<Vec<String>> = version
        .split('.')
        .map(|part| {
            part.bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| part.parse::<u32>().ok())
                .flatten()
                .map(|number| number.to_string())
        })
        .collect();
    parts.map(|parts| parts.join("."))
}

pub fn package_version(manifest: &Value) -> Option<String> {
    let version = normalized(manifest.get("version").and_then(Value::as_str)?)?;
    (!version.is_empty() && version.len() <= MAX_VERSION_BYTES).then_some(version)
}

pub fn manifest_from_bytes(package: &[u8]) -> Option<Vec<u8>> {
    manifest_bytes(archive(package)?)
}

pub fn version_from_bytes(package: &[u8]) -> Option<String> {
    let text = manifest_from_bytes(package)?;
    package_version(&serde_json::from_slice(&text).ok()?)
}

pub fn version_from_file(path: &Path) -> Option<String> {
    let size = std::fs::metadata(path).ok()?.len();
    if size > MAX_PACKAGE_BYTES {
        return None;
    }
    version_from_bytes(&std::fs::read(path).ok()?)
}

#[cfg(test)]
pub fn zipped(manifest: &[u8], deflated: bool) -> Vec<u8> {
    use std::io::Write as _;
    let (method, body) = if deflated {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(manifest).unwrap();
        (8u16, encoder.finish().unwrap())
    } else {
        (0u16, manifest.to_vec())
    };
    let name = MANIFEST.as_bytes();
    let filler = b"bg.js";
    let mut zip = Vec::new();
    let mut directory = Vec::new();
    for (file, data, kind) in [(&filler[..], &b"1"[..], 0u16), (name, &body[..], method)] {
        let offset = zip.len() as u32;
        zip.extend_from_slice(&LOCAL_ENTRY.to_le_bytes());
        zip.extend_from_slice(&[20, 0, 0, 0]);
        zip.extend_from_slice(&kind.to_le_bytes());
        zip.extend_from_slice(&[0; 8]);
        zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(file.len() as u16).to_le_bytes());
        zip.extend_from_slice(&[0, 0]);
        zip.extend_from_slice(file);
        zip.extend_from_slice(data);
        directory.extend_from_slice(&DIRECTORY_ENTRY.to_le_bytes());
        directory.extend_from_slice(&[20, 0, 20, 0, 0, 0]);
        directory.extend_from_slice(&kind.to_le_bytes());
        directory.extend_from_slice(&[0; 8]);
        directory.extend_from_slice(&(data.len() as u32).to_le_bytes());
        directory.extend_from_slice(&(data.len() as u32).to_le_bytes());
        directory.extend_from_slice(&(file.len() as u16).to_le_bytes());
        directory.extend_from_slice(&[0; 12]);
        directory.extend_from_slice(&offset.to_le_bytes());
        directory.extend_from_slice(file);
    }
    let start = zip.len() as u32;
    zip.extend_from_slice(&directory);
    zip.extend_from_slice(&END_OF_DIRECTORY.to_le_bytes());
    zip.extend_from_slice(&[0, 0, 0, 0, 2, 0, 2, 0]);
    zip.extend_from_slice(&(directory.len() as u32).to_le_bytes());
    zip.extend_from_slice(&start.to_le_bytes());
    zip.extend_from_slice(&[0, 0]);
    zip
}

#[cfg(test)]
mod tests {
    use super::super::crx;
    use super::*;

    #[test]
    fn the_package_version_is_read_from_a_stored_or_deflated_package_manifest() {
        for deflated in [false, true] {
            let plain = zipped(br#"{"manifest_version":3,"version":"1.02.0"}"#, deflated);
            let package = crx::package(&[3; 16], &plain);
            assert_eq!(version_from_bytes(&package).as_deref(), Some("1.2.0"));
            let named = zipped(br#"{"version":"1.2","version_name":"1.2 beta"}"#, deflated);
            let package = crx::package(&[3; 16], &named);
            assert_eq!(
                version_from_bytes(&package).as_deref(),
                Some("1.2"),
                "Chromium checks the package version, never the display name"
            );
        }
    }

    #[test]
    fn a_package_without_a_readable_manifest_has_no_version() {
        assert_eq!(version_from_bytes(&crx::package(&[3; 16], b"zip")), None);
        assert_eq!(version_from_bytes(b"not a package"), None);
        let broken = zipped(b"{ not json", false);
        assert_eq!(version_from_bytes(&crx::package(&[3; 16], &broken)), None);
        let unversioned = zipped(br#"{"version":"one"}"#, true);
        assert_eq!(
            version_from_bytes(&crx::package(&[3; 16], &unversioned)),
            None
        );
    }
}
