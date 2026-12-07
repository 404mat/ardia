use serde_json::{Value, json};

use super::contributions::valid_match;

pub const MATCHER_JS: &str = r#"((rules, href) => {
  let url;
  try { url = new URL(href); } catch (error) { return false; }
  const scheme = url.protocol.slice(0, -1);
  const host = url.hostname.toLowerCase();
  const port = url.port || (scheme === "https" ? "443" : scheme === "http" ? "80" : "");
  const path = url.pathname + url.search;
  const glob = (parts, text) => {
    if (parts.length === 1) return text === parts[0];
    const last = parts[parts.length - 1];
    if (!text.startsWith(parts[0]) || !text.endsWith(last)) return false;
    const end = text.length - last.length;
    let at = parts[0].length;
    if (end < at) return false;
    for (let index = 1; index < parts.length - 1; index++) {
      const found = text.indexOf(parts[index], at);
      if (found < 0 || found + parts[index].length > end) return false;
      at = found + parts[index].length;
    }
    return true;
  };
  return rules.some((rule) => {
    if (rule.scheme === "*" ? scheme !== "http" && scheme !== "https" : scheme !== rule.scheme) return false;
    if (!rule.anyHost && host !== rule.host && !(rule.sub && host.endsWith("." + rule.host))) return false;
    if (rule.port !== null && port !== rule.port) return false;
    return glob(rule.path, path);
  });
})"#;

pub fn compile(pattern: &str) -> Option<Value> {
    if !valid_match(pattern) {
        return None;
    }
    let (scheme, rest) = pattern.split_once("://")?;
    let slash = rest.find('/')?;
    let (authority, path) = rest.split_at(slash);
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, "*")) => (host, None),
        Some((host, port)) => (host, Some(port.to_owned())),
        None => (authority, None),
    };
    let host = host.to_ascii_lowercase();
    let (any_host, sub, host) = if host == "*" {
        (true, false, String::new())
    } else if let Some(domain) = host.strip_prefix("*.") {
        (false, true, domain.to_owned())
    } else {
        (false, false, host)
    };
    let parts: Vec<&str> = path.split('*').collect();
    Some(json!({
        "scheme": scheme,
        "anyHost": any_host,
        "sub": sub,
        "host": host,
        "port": port,
        "path": parts,
    }))
}

pub fn compiled(patterns: &[String]) -> Value {
    Value::Array(
        patterns
            .iter()
            .filter_map(|pattern| compile(pattern))
            .collect(),
    )
}

fn literal(value: &Value) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "[]".into())
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

pub fn test_js(include: &[String], exclude: &[String]) -> String {
    format!(
        "((match, href) => match({}, href) && !match({}, href))({MATCHER_JS}, String(location.href).split(\"#\")[0])",
        literal(&compiled(include)),
        literal(&compiled(exclude)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::v3::contributions::MAX_MATCH_STARS;

    #[test]
    fn match_patterns_compile_to_literal_segments() {
        assert_eq!(
            compile("https://*.example.com:8080/a/*/b").unwrap(),
            json!({ "scheme": "https", "anyHost": false, "sub": true, "host": "example.com", "port": "8080", "path": ["/a/", "/b"] })
        );
        assert_eq!(
            compile("*://*/*").unwrap(),
            json!({ "scheme": "*", "anyHost": true, "sub": false, "host": "", "port": null, "path": ["/", ""] })
        );
        assert!(compile("file:///*").is_none());
        let heavy = format!("https://example.com/{}", "*a".repeat(MAX_MATCH_STARS + 1));
        assert!(compile(&heavy).is_none(), "star-heavy patterns are refused");
    }

    #[test]
    fn the_page_guard_never_builds_a_backtracking_regex() {
        let js = test_js(
            &["https://*.example.com:8443/*".to_owned()],
            &["https://*.example.com/private/*".to_owned()],
        );
        assert!(!js.contains("RegExp") && !js.contains(".*"));
        assert!(js.contains("indexOf") && js.contains("\"8443\""));
        assert!(js.contains("/private/"));
    }
}
