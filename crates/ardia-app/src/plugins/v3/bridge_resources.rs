use serde_json::{Map, Value};

use super::bridge_shim::{BACKGROUND_FILE, CONTENT_FILE, SHIM_DIR, WORKER_FILE};

pub const MAX_DECODE_ROUNDS: usize = 8;

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn decode_once(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let pair = (bytes[at] == b'%')
            .then(|| Some((hex(*bytes.get(at + 1)?)?, hex(*bytes.get(at + 2)?)?)))
            .flatten();
        match pair {
            Some((high, low)) => {
                out.push(high * 16 + low);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn normalize_resource(raw: &str) -> String {
    let mut text = raw.to_owned();
    for _ in 0..MAX_DECODE_ROUNDS {
        let next = decode_once(&text);
        if next == text {
            break;
        }
        text = next;
    }
    let mut text = text.trim().replace('\\', "/").to_ascii_lowercase();
    while text.contains("//") {
        text = text.replace("//", "/");
    }
    while text.contains("/./") {
        text = text.replace("/./", "/");
    }
    loop {
        if let Some(rest) = text.strip_prefix("./") {
            text = rest.to_owned();
        } else if let Some(rest) = text.strip_prefix('/') {
            text = rest.to_owned();
        } else {
            return text;
        }
    }
}

fn collapse_stars(pattern: &str) -> Vec<char> {
    let pattern = pattern.replace("**/", "*");
    let mut out: Vec<char> = Vec::with_capacity(pattern.len());
    for c in pattern.chars() {
        if c == '*' && out.last() == Some(&'*') {
            continue;
        }
        out.push(c);
    }
    out
}

pub fn glob_matches(pattern: &str, path: &str) -> bool {
    let pattern = collapse_stars(pattern);
    let path: Vec<char> = path.chars().collect();
    let (mut p, mut s) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while s < path.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, s));
                p += 1;
            }
            Some(c) if *c == '?' || *c == path[s] => {
                p += 1;
                s += 1;
            }
            _ => match star {
                Some((at, from)) => {
                    p = at + 1;
                    s = from + 1;
                    star = Some((at, from + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

pub fn exposes_shim(manifest: &Map<String, Value>) -> bool {
    let probes = [BACKGROUND_FILE, WORKER_FILE, CONTENT_FILE];
    manifest
        .get("web_accessible_resources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|entry| {
            entry
                .get("resources")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|resource| resource.as_str().map(normalize_resource))
        .any(|resource| {
            resource.contains(SHIM_DIR) || probes.iter().any(|probe| glob_matches(&resource, probe))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn exposes(resource: &str) -> bool {
        let manifest = json!({ "web_accessible_resources": [{ "resources": [resource], "matches": ["<all_urls>"] }] });
        exposes_shim(manifest.as_object().unwrap())
    }

    #[test]
    fn every_spelling_that_reaches_the_shim_folder_is_refused() {
        for resource in [
            "__ardia/**",
            "__ardia/**/*.js",
            "%5f%5fardia/background.js",
            "%5F%5Fardia/*",
            "%255f%255fardia/background.js",
            "./__ardia/background.js",
            "/__ARDIA/worker.js",
            "//__ardia//content.js",
            "**/background.js",
            "???????/background.js",
            "*",
            "*/*.js",
            "_?ardia/content.js",
        ] {
            assert!(exposes(resource), "{resource} must be refused");
        }
        for resource in ["images/*.png", "public/page.html", "**/*.css", "*.svg"] {
            assert!(!exposes(resource), "{resource} stays allowed");
        }
    }

    #[test]
    fn globs_follow_chromium_semantics() {
        assert!(glob_matches("*", "__ardia/background.js"));
        assert!(glob_matches("__ardia/**/*.js", "__ardia/background.js"));
        assert!(glob_matches("**/background.js", "__ardia/background.js"));
        assert!(glob_matches("a?c", "abc"));
        assert!(!glob_matches("a?c", "ac"));
        assert!(!glob_matches("*.css", "__ardia/background.js"));
        assert_eq!(normalize_resource("%2e/%5F_ARDIA"), "__ardia");
        assert_eq!(
            normalize_resource(&"%25".repeat(3)),
            normalize_resource(&"%25".repeat(3))
        );
    }

    #[test]
    fn a_classic_worker_in_a_subfolder_still_finds_its_relative_helpers() {
        let mut manifest = json!({
            "manifest_version": 3,
            "background": { "service_worker": "bg/worker.js" },
        })
        .as_object()
        .unwrap()
        .clone();
        let files =
            super::super::bridge_shim::patch_manifest(&mut manifest, "p", "companion").unwrap();
        let entry = manifest["background"]["service_worker"].as_str().unwrap();
        assert_eq!(entry, "bg/__ardia_worker.js");
        let wrapper = &files.iter().find(|(path, _)| path == entry).unwrap().1;
        assert!(wrapper.starts_with("importScripts("));
        assert!(wrapper.contains("\"/bg/worker.js\""));
        let base = url::Url::parse("chrome-extension://abcdefghijklmnopabcdefghijklmnop/").unwrap();
        let worker_url = base.join(entry).unwrap();
        assert_eq!(
            worker_url.join("./helper.js").unwrap().path(),
            "/bg/helper.js"
        );

        let mut module = json!({
            "manifest_version": 3,
            "background": { "service_worker": "./sw.js", "type": "module" },
        })
        .as_object()
        .unwrap()
        .clone();
        let files =
            super::super::bridge_shim::patch_manifest(&mut module, "p", "companion").unwrap();
        assert_eq!(module["background"]["service_worker"], "__ardia_worker.js");
        assert!(files[0].1.contains("import \"/sw.js\";"));
    }
}
