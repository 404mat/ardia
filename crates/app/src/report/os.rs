use std::sync::OnceLock;

pub(crate) const OS_VERSION_MAX_CHARS: usize = 64;

static CACHED_OS_LABEL: OnceLock<Option<String>> = OnceLock::new();

pub(crate) fn read_os_label_blocking() -> Option<&'static str> {
    CACHED_OS_LABEL.get_or_init(sync::host::os_label).as_deref()
}

pub(crate) fn cached_os_label() -> Option<String> {
    CACHED_OS_LABEL.get().and_then(Clone::clone)
}

pub(crate) fn current_os_version() -> String {
    let label = cached_os_label().or_else(crate::telemetry::os_version);
    format_os_version(state::platform_copy::OS_NAME, label.as_deref())
}

pub(crate) fn sanitize_os_version(text: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_ascii_graphic() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(ch);
        } else {
            pending_space = true;
        }
    }
    if out.len() <= OS_VERSION_MAX_CHARS {
        return out;
    }
    let prefix = out[..OS_VERSION_MAX_CHARS - 1].trim_end();
    if out.ends_with(')') && prefix.contains('(') && !prefix.ends_with('(') {
        return format!("{prefix})");
    }
    out[..OS_VERSION_MAX_CHARS].trim_end().to_owned()
}

pub(crate) fn format_os_version(os_name: &str, os_label: Option<&str>) -> String {
    let fallback = sanitize_os_version(os_name);
    let Some(raw) = os_label.map(sanitize_os_version).filter(|s| !s.is_empty()) else {
        return fallback;
    };
    if fallback.is_empty()
        || raw
            .to_ascii_lowercase()
            .starts_with(&fallback.to_ascii_lowercase())
    {
        raw
    } else {
        sanitize_os_version(&format!("{fallback} {raw}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_valid_short_field(value: &str) -> bool {
        !value.is_empty()
            && value.len() <= OS_VERSION_MAX_CHARS
            && value.bytes().all(|b| (0x20..=0x7e).contains(&b))
    }

    #[test]
    fn formats_macos_linux_and_windows_os_versions() {
        let cases = [
            ("macOS", Some("macOS 26.1"), "macOS 26.1"),
            ("macOS", Some("26.1"), "macOS 26.1"),
            ("macOS", None, "macOS"),
            ("macOS", Some("   "), "macOS"),
            (
                "Linux",
                Some("Linux (Ubuntu 24.04.1 LTS)"),
                "Linux (Ubuntu 24.04.1 LTS)",
            ),
            ("Linux", Some("Linux Mint 22"), "Linux Mint 22"),
            ("Linux", Some("Linux"), "Linux"),
            ("Linux", None, "Linux"),
            (
                "Linux",
                Some("Linux (Pop!_OS 24.04 — Cosmic)\n"),
                "Linux (Pop!_OS 24.04 Cosmic)",
            ),
            ("Windows", Some("Windows 11 24H2"), "Windows 11 24H2"),
            ("Windows", Some("Windows 11"), "Windows 11"),
            ("Windows", Some("Windows 10 22H2"), "Windows 10 22H2"),
            ("Windows", Some("Windows"), "Windows"),
            ("Windows", None, "Windows"),
        ];
        for (os_name, label, expected) in cases {
            let formatted = format_os_version(os_name, label);
            assert_eq!(formatted, expected, "{os_name:?} {label:?}");
            assert!(is_valid_short_field(&formatted), "{formatted:?}");
        }
    }

    #[test]
    fn clamps_long_and_non_ascii_labels_to_valid_short_fields() {
        let long = "Linux (Red Hat Enterprise Linux Server 9.4 Extremely Long Edition Name)";
        let clamped = format_os_version("Linux", Some(long));
        assert!(is_valid_short_field(&clamped), "{clamped:?}");
        assert!(clamped.starts_with("Linux ("), "{clamped:?}");
        assert!(clamped.ends_with(')'), "{clamped:?}");

        assert_eq!(format_os_version("Linux", Some("   —\t\n  ")), "Linux");
        assert_eq!(format_os_version("Windows", Some("24H2")), "Windows 24H2");
    }

    #[test]
    fn current_os_version_matches_this_platform() {
        let value = current_os_version();
        assert!(is_valid_short_field(&value), "{value:?}");
        assert!(
            value.starts_with(state::platform_copy::OS_NAME),
            "expected {value:?} to start with {}",
            state::platform_copy::OS_NAME
        );
    }
}
