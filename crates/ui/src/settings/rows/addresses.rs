pub fn keep_active_site_of(typed: &str) -> String {
    let text = typed.trim();
    let (scheme, rest) = match text.find("://") {
        Some(at)
            if at > 0
                && text[..at]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
                && text[..1].chars().all(|c| c.is_ascii_alphabetic()) =>
        {
            (text[..at + 3].to_lowercase(), &text[at + 3..])
        }
        _ => (String::new(), text),
    };
    let rest = if scheme.is_empty() {
        rest
    } else {
        state::omnibox::url::trim_scheme_separators(scheme.trim_end_matches("://"), rest)
    };
    let (host, tail) = state::omnibox::url::split_authority(rest);
    let tail = if tail == "/" || tail == "\\" {
        ""
    } else {
        tail
    };
    format!("{scheme}{}{tail}", host.to_lowercase())
}

pub fn keep_active_site_valid(site: &str) -> bool {
    if site.is_empty() || site.chars().any(char::is_whitespace) || site.contains('\\') {
        return false;
    }
    let (authority, _) = match site.split_once("://") {
        Some((scheme, rest)) => state::omnibox::url::split_scheme_authority(scheme, rest),
        None => state::omnibox::url::split_authority(site),
    };
    let host = authority.split(':').next().unwrap_or("");
    let host = host.trim_start_matches("[*.]").trim_start_matches("*.");
    !host.is_empty()
        && (host.contains('.') || host == "localhost")
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._".contains(c) || !c.is_ascii())
}

pub fn custom_new_tab_url(typed: &str) -> Option<String> {
    state::new_tab_home::home_address(typed)
}
