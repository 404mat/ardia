pub fn is_web_authority_scheme(scheme: &str) -> bool {
    ["http", "https", "ws", "wss", "ftp"]
        .iter()
        .any(|s| scheme.eq_ignore_ascii_case(s))
}

pub fn trim_scheme_separators<'a>(scheme: &str, rest: &'a str) -> &'a str {
    if is_web_authority_scheme(scheme) {
        rest.trim_start_matches(['/', '\\'])
    } else {
        rest
    }
}

fn split_at_any<'a>(rest: &'a str, stops: &[char]) -> (&'a str, &'a str) {
    rest.find(stops)
        .and_then(|at| rest.split_at_checked(at))
        .unwrap_or((rest, ""))
}

pub fn split_authority(rest: &str) -> (&str, &str) {
    split_at_any(rest, &['/', '\\', '?', '#'])
}

pub fn split_scheme_authority<'a>(scheme: &str, rest: &'a str) -> (&'a str, &'a str) {
    let trimmed = trim_scheme_separators(scheme, rest);
    if is_web_authority_scheme(scheme) || scheme.eq_ignore_ascii_case("file") {
        split_authority(trimmed)
    } else {
        split_at_any(trimmed, &['/', '?', '#'])
    }
}
