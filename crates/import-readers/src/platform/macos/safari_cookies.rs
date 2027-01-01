use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use crate::chromium_secrets::Cookie;
use crate::plist::COCOA_EPOCH_SECONDS;

const MAX_FILE_SIZE: u64 = 512 << 20;
const HEADER_SIZE: usize = 56;
const DAMAGED: &str = "Safari's cookie file is damaged";

pub fn file(home: &Path) -> Option<PathBuf> {
    [
        "Library/Containers/com.apple.Safari/Data/Library/Cookies/Cookies.binarycookies",
        "Library/Cookies/Cookies.binarycookies",
    ]
    .iter()
    .map(|relative| home.join(relative))
    .find(|path| path.is_file())
}

pub fn load(home: &Path, now_ms: f64) -> Result<Vec<Cookie>, String> {
    let path = file(home).ok_or("No Safari cookies")?;
    let (file, meta) = match crate::opened_file::open(&path, crate::opened_file::Links::Follow) {
        crate::opened_file::Opened::File(file, meta) => (file, meta),
        crate::opened_file::Opened::Missing => return Err("No Safari cookies".into()),
        crate::opened_file::Opened::Failed(e) => {
            return Err(format!("Couldn't read Cookies.binarycookies: {e}"));
        }
    };
    if !meta.is_file() {
        return Err("No Safari cookies".into());
    }
    if meta.len() > MAX_FILE_SIZE {
        return Err("Cookies.binarycookies is too large".into());
    }
    let bytes = Zeroizing::new(
        crate::read_opened(file, MAX_FILE_SIZE)
            .map_err(|_| "Couldn't read Cookies.binarycookies whole")?,
    );
    parse(&bytes, now_ms)
}

fn be32(p: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(p.get(at..at + 4)?.try_into().ok()?) as usize)
}

fn le32(p: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(p.get(at..at + 4)?.try_into().ok()?) as usize)
}

fn le_f64(p: &[u8], at: usize) -> Option<f64> {
    Some(f64::from_le_bytes(p.get(at..at + 8)?.try_into().ok()?))
}

fn string(c: &[u8], field: usize) -> Option<&[u8]> {
    let offset = le32(c, field)?;
    if offset < HEADER_SIZE || offset >= c.len() {
        return None;
    }
    let end = offset + c[offset..].iter().position(|b| *b == 0)?;
    Some(&c[offset..end])
}

fn cocoa_ms(seconds: f64) -> Option<f64> {
    (seconds.is_finite() && seconds != 0.0)
        .then_some((seconds + COCOA_EPOCH_SECONDS) * 1000.0)
        .and_then(crate::bounded_timestamp_ms)
}

fn page(page: &[u8], now_ms: f64, out: &mut Vec<Cookie>) -> Option<()> {
    if page.len() < 8 || page[..4] != [0, 0, 1, 0] {
        return None;
    }
    let count = le32(page, 4)?;
    if count > (page.len() - 8) / 4 {
        return None;
    }
    let mut used = 8 + 4 * count;
    for i in 0..count {
        let start = le32(page, 8 + 4 * i)?;
        if start < used || start > page.len().checked_sub(HEADER_SIZE)? {
            return None;
        }
        let size = le32(page, start)?;
        if size < HEADER_SIZE || size > page.len() - start {
            return None;
        }
        used = start + size;
        let c = &page[start..start + size];
        let flags = le32(c, 8)?;
        let has_port = le32(c, 12)? != 0;
        let text = |field| string(c, field).map(|s| String::from_utf8_lossy(s).into_owned());
        let domain = text(16)?;
        let name = text(20)?;
        let path = text(24)?;
        let value = string(c, 28)?;
        let raw_expires = le_f64(c, 40)?;
        let expires = cocoa_ms(raw_expires);
        let created = cocoa_ms(le_f64(c, 48)?);
        let port = if has_port {
            i64::from(*c.get(56)?) | (i64::from(*c.get(57)?) << 8)
        } else {
            -1
        };
        if domain.is_empty() || (name.is_empty() && value.is_empty()) {
            continue;
        }
        if expires.is_some_and(|at| at <= now_ms)
            || (expires.is_none()
                && raw_expires < 0.0
                && (raw_expires + COCOA_EPOCH_SECONDS) * 1000.0 <= now_ms)
        {
            continue;
        }
        out.push(Cookie {
            domain,
            name,
            value: Zeroizing::new(String::from_utf8_lossy(value).into_owned()),
            path: if path.is_empty() { "/".into() } else { path },
            created,
            expires,
            last_access: None,
            secure: flags & 1 != 0,
            http_only: flags & 4 != 0,
            same_site: "unspecified",
            priority: "medium",
            source_scheme: "unset",
            source_port: port,
            partition: None,
        });
    }
    Some(())
}

pub fn parse(p: &[u8], now_ms: f64) -> Result<Vec<Cookie>, String> {
    (|| {
        if p.len() < 8 || &p[..4] != b"cook" {
            return None;
        }
        let pages = be32(p, 4)?;
        if pages > (p.len() - 8) / 4 {
            return None;
        }
        let mut start = 8 + 4 * pages;
        let mut out = Vec::new();
        for i in 0..pages {
            let size = be32(p, 8 + 4 * i)?;
            if size > p.len() - start {
                return None;
            }
            page(&p[start..start + size], now_ms, &mut out)?;
            start += size;
        }
        Some(out)
    })()
    .ok_or_else(|| DAMAGED.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    #[test]
    fn safari_binary_cookies_read_like_the_old_importer() {
        let cookies = load(&fixture("home"), state::store::now_ms() as f64).unwrap();
        let names: Vec<&str> = cookies.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["dc", "hc", "both"]);
        assert_eq!(cookies[0].domain, ".apple.example");
        assert_eq!(cookies[0].value.as_str(), "domain-cookie");
        assert!(cookies[0].secure && !cookies[0].http_only);
        assert_eq!(cookies[0].created, Some(1_788_220_800_000.0));
        assert_eq!(cookies[1].path, "/path");
        assert_eq!(cookies[1].source_port, 8443);
        assert!(cookies[1].http_only && !cookies[1].secure);
        assert_eq!(cookies[2].value.as_str(), "v\"al\\ue");
    }

    #[test]
    fn damaged_cookie_files_are_refused() {
        for name in [
            "bad-magic",
            "truncated",
            "bad-offset",
            "page-count",
            "no-nul",
        ] {
            let bytes = std::fs::read(fixture(&format!("misc/binarycookies/{name}.binarycookies")))
                .unwrap();
            assert!(parse(&bytes, 0.0).is_err(), "{name}");
        }
        let good = std::fs::read(fixture(
            "home/Library/Containers/com.apple.Safari/Data/Library/Cookies/Cookies.binarycookies",
        ))
        .unwrap();
        for cut in [0, 4, 8, 20] {
            assert!(parse(&good[..cut], 0.0).is_err(), "prefix {cut}");
        }
    }

    fn binary_cookies(records: &[(&str, &str, &str, &str, f64, f64)]) -> Vec<u8> {
        let mut page = Vec::new();
        page.extend_from_slice(&[0, 0, 1, 0]);
        page.extend_from_slice(&(records.len() as u32).to_le_bytes());
        let offsets_pos = page.len();
        page.resize(offsets_pos + 4 * records.len(), 0);
        for (i, &(domain, name, path, value, expires, created)) in records.iter().enumerate() {
            let start = page.len() as u32;
            page[offsets_pos + 4 * i..offsets_pos + 4 * i + 4]
                .copy_from_slice(&start.to_le_bytes());
            let mut record = vec![0u8; HEADER_SIZE];
            let mut push_cstr = |field: usize, text: &str| {
                let offset = record.len() as u32;
                record[field..field + 4].copy_from_slice(&offset.to_le_bytes());
                record.extend_from_slice(text.as_bytes());
                record.push(0);
            };
            push_cstr(16, domain);
            push_cstr(20, name);
            push_cstr(24, path);
            push_cstr(28, value);
            let size = record.len() as u32;
            record[0..4].copy_from_slice(&size.to_le_bytes());
            record[40..48].copy_from_slice(&expires.to_le_bytes());
            record[48..56].copy_from_slice(&created.to_le_bytes());
            page.extend_from_slice(&record);
        }
        let mut file = Vec::new();
        file.extend_from_slice(b"cook");
        file.extend_from_slice(&1u32.to_be_bytes());
        file.extend_from_slice(&(page.len() as u32).to_be_bytes());
        file.extend_from_slice(&page);
        file
    }

    #[test]
    fn pre_2001_expiries_are_skipped_and_session_zero_is_preserved() {
        let now_ms = 1_700_000_000_000.0;
        let bytes = binary_cookies(&[
            (
                "example.com",
                "unix_epoch",
                "/",
                "v",
                -COCOA_EPOCH_SECONDS,
                -1.0,
            ),
            ("example.com", "year_2000", "/", "v", -1.0, 100.0),
            ("example.com", "underflow", "/", "v", -1e308, 100.0),
            ("example.com", "ancient", "/", "v", -1e16, 100.0),
            ("example.com", "neg_inf", "/", "v", f64::NEG_INFINITY, 100.0),
            ("example.com", "session", "/", "v", 0.0, -1.0),
            ("example.com", "neg_zero_session", "/", "v", -0.0, 0.0),
        ]);
        let cookies = parse(&bytes, now_ms).unwrap();
        let names: Vec<&str> = cookies.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["session", "neg_zero_session"]);
        assert_eq!(cookies[0].expires, None);
        assert_eq!(
            cookies[0].created,
            Some((COCOA_EPOCH_SECONDS - 1.0) * 1000.0)
        );
        assert_eq!(cookies[1].expires, None);
        assert_eq!(cookies[1].created, None);
        assert_eq!(cocoa_ms(-COCOA_EPOCH_SECONDS), Some(0.0));
        assert_eq!(cocoa_ms(0.0), None);
        assert_eq!(cocoa_ms(-0.0), None);

        let at_epoch = parse(&bytes, 0.0).unwrap();
        let epoch_names: Vec<&str> = at_epoch.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(epoch_names, ["year_2000", "session", "neg_zero_session"]);
        assert_eq!(
            at_epoch[0].expires,
            Some((COCOA_EPOCH_SECONDS - 1.0) * 1000.0)
        );
        assert_eq!(at_epoch[1].expires, None);
        assert_eq!(at_epoch[2].expires, None);
    }

    #[test]
    fn overflowing_and_non_finite_timestamps_do_not_leak_infinity() {
        let now_ms = 1_700_000_000_000.0;
        let bytes = binary_cookies(&[
            ("example.com", "overflow_exp", "/", "v", 1e308, 1e308),
            ("example.com", "bounded_exp", "/", "v", 1e16, -1e16),
            (
                "example.com",
                "pos_inf",
                "/",
                "v",
                f64::INFINITY,
                f64::INFINITY,
            ),
            ("example.com", "nan", "/", "v", f64::NAN, f64::NAN),
        ]);
        let cookies = parse(&bytes, now_ms).unwrap();
        assert_eq!(cookies.len(), 4);
        for cookie in &cookies {
            assert_eq!(cookie.expires, None, "{}", cookie.name);
            assert_eq!(cookie.created, None, "{}", cookie.name);
            let wire = cookie.wire();
            assert!(wire.get("expires").is_none(), "{}", cookie.name);
            assert!(wire.get("created").is_none(), "{}", cookie.name);
        }
    }
}
