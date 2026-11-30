#![allow(missing_docs)]

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const FRAME_TAP_ENV: &str = "ARDIA_FRAME_TAP";
pub const BACKGROUND_ENV: &str = "ARDIA_BACKGROUND";
pub const DRAW_HIDDEN_ENV: &str = "ARDIA_DRAW_HIDDEN";

static FRAME_TAP_DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
static DRAWS_HIDDEN: OnceLock<bool> = OnceLock::new();

pub fn frame_tap_dir() -> Option<&'static Path> {
    FRAME_TAP_DIR
        .get_or_init(|| {
            frame_tap_dir_from(
                std::env::var_os(FRAME_TAP_ENV).as_deref(),
                std::env::var_os(BACKGROUND_ENV).as_deref(),
            )
        })
        .as_deref()
}

pub fn films_hidden_windows() -> bool {
    frame_tap_dir().is_some()
}

pub fn draws_hidden_windows() -> bool {
    *DRAWS_HIDDEN.get_or_init(|| {
        films_hidden_windows()
            || draws_hidden_from(
                std::env::var_os(DRAW_HIDDEN_ENV).as_deref(),
                std::env::var_os(BACKGROUND_ENV).as_deref(),
            )
    })
}

pub fn frame_tap_dir_from(tap: Option<&OsStr>, background: Option<&OsStr>) -> Option<PathBuf> {
    let tap = tap.filter(|tap| !tap.is_empty())?;
    switched_on(background).then(|| PathBuf::from(tap))
}

pub fn draws_hidden_from(draw: Option<&OsStr>, background: Option<&OsStr>) -> bool {
    is_one(draw) && is_one(background)
}

fn is_one(value: Option<&OsStr>) -> bool {
    value.and_then(OsStr::to_str) == Some("1")
}

fn switched_on(value: Option<&OsStr>) -> bool {
    value
        .and_then(OsStr::to_str)
        .map(str::trim)
        .is_some_and(|value| !matches!(value, "" | "0" | "false" | "no"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tap: Option<&str>, background: Option<&str>) -> Option<PathBuf> {
        frame_tap_dir_from(tap.map(OsStr::new), background.map(OsStr::new))
    }

    #[test]
    fn the_tap_is_off_unless_both_switches_are_set() {
        assert_eq!(dir(None, None), None);
        assert_eq!(dir(None, Some("1")), None);
        assert_eq!(dir(Some(""), Some("1")), None);
        assert_eq!(dir(Some("/tmp/film"), None), None);
        for off in ["", "0", "false", "no"] {
            assert_eq!(dir(Some("/tmp/film"), Some(off)), None, "{off:?}");
        }
        assert_eq!(
            dir(Some("/tmp/film"), Some("1")),
            Some(PathBuf::from("/tmp/film"))
        );
    }

    #[test]
    fn hidden_windows_draw_only_in_a_background_instance_that_asks() {
        let draws = |draw: Option<&str>, background: Option<&str>| {
            draws_hidden_from(draw.map(OsStr::new), background.map(OsStr::new))
        };
        assert!(!draws(None, None));
        assert!(!draws(Some("1"), None));
        assert!(!draws(None, Some("1")));
        for off in ["", "0", "false", "False", "no", "yes", "true", " 1", "typo"] {
            assert!(!draws(Some(off), Some("1")), "{off:?}");
            assert!(!draws(Some("1"), Some(off)), "{off:?}");
        }
        assert!(draws(Some("1"), Some("1")));
    }

    #[test]
    fn the_test_process_runs_without_the_tap() {
        if std::env::var_os(FRAME_TAP_ENV).is_none() {
            assert!(!films_hidden_windows());
        }
        if std::env::var_os(FRAME_TAP_ENV).is_none() && std::env::var_os(DRAW_HIDDEN_ENV).is_none()
        {
            assert!(!draws_hidden_windows());
        }
    }
}
