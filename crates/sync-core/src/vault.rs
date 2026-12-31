use crate::base32::is_tag;

pub const FILE_EXTENSION: &str = "nns";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Name {
    File(String),
    Pending(String),
    Other,
}

pub fn classify(name: &str) -> Name {
    if let Some(id) = name
        .strip_prefix('.')
        .and_then(|rest| rest.strip_suffix(".nns.icloud"))
    {
        return if is_tag(id) {
            Name::Pending(id.to_owned())
        } else {
            Name::Other
        };
    }
    match name.strip_suffix(".nns") {
        Some(id) if is_tag(id) => Name::File(id.to_owned()),
        _ => Name::Other,
    }
}

pub fn file_name(id: &str) -> String {
    format!("{id}.{FILE_EXTENSION}")
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub open: Vec<String>,
    pub pending: Vec<String>,
    pub present: Vec<String>,
}

pub fn list<'a>(names: impl IntoIterator<Item = &'a str>, known: &[&str]) -> Listing {
    let known: std::collections::HashSet<&str> = known.iter().copied().collect();
    let mut names: Vec<&str> = names.into_iter().collect();
    names.sort_unstable();
    names.dedup();
    let mut listing = Listing::default();
    let mut present = std::collections::BTreeSet::new();
    for name in names {
        match classify(name) {
            Name::Pending(id) => {
                if !known.contains(id.as_str()) {
                    listing.pending.push(id.clone());
                }
                present.insert(id);
            }
            Name::File(id) => {
                if !known.contains(id.as_str()) {
                    listing.open.push(id.clone());
                }
                present.insert(id);
            }
            Name::Other => {}
        }
    }
    listing.present = present.into_iter().collect();
    listing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_deduplicates_repeated_filenames() {
        let id = "k6s5tui52jhfei32qihguzxuui";
        let known_id = "zsiw2mzu7zuwbq7s2mwin4l3lm";
        let both_id = "3kxt2wmd3uerpyxu3p7jvb4er4";

        let repeated_files = list(
            [
                "k6s5tui52jhfei32qihguzxuui.nns",
                "k6s5tui52jhfei32qihguzxuui.nns",
                "zsiw2mzu7zuwbq7s2mwin4l3lm.nns",
                "zsiw2mzu7zuwbq7s2mwin4l3lm.nns",
            ],
            &[known_id],
        );
        assert_eq!(
            repeated_files,
            Listing {
                open: vec![id.to_owned()],
                pending: Vec::new(),
                present: vec![id.to_owned(), known_id.to_owned()],
            }
        );

        let dual_and_repeated = list(
            [
                ".3kxt2wmd3uerpyxu3p7jvb4er4.nns.icloud",
                ".3kxt2wmd3uerpyxu3p7jvb4er4.nns.icloud",
                "3kxt2wmd3uerpyxu3p7jvb4er4.nns",
                "3kxt2wmd3uerpyxu3p7jvb4er4.nns",
            ],
            &[],
        );
        assert_eq!(
            dual_and_repeated,
            Listing {
                open: vec![both_id.to_owned()],
                pending: vec![both_id.to_owned()],
                present: vec![both_id.to_owned()],
            }
        );
    }

    #[test]
    fn list_sorts_present_across_pending_and_open_entries() {
        let listing = list(
            [
                ".zsiw2mzu7zuwbq7s2mwin4l3lm.nns.icloud",
                "aaaaaaaaaaaaaaaaaaaaaaaaaa.nns",
                ".22222222222222222222222222.nns.icloud",
                "k6s5tui52jhfei32qihguzxuui.nns",
                "notatag.nns",
                ".DS_Store",
                "ccpuxwjb5kpwrzbb5rbq22h67e.nns.tmp",
            ],
            &["k6s5tui52jhfei32qihguzxuui"],
        );
        assert_eq!(
            listing,
            Listing {
                open: vec!["aaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned()],
                pending: vec![
                    "22222222222222222222222222".to_owned(),
                    "zsiw2mzu7zuwbq7s2mwin4l3lm".to_owned(),
                ],
                present: vec![
                    "22222222222222222222222222".to_owned(),
                    "aaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
                    "k6s5tui52jhfei32qihguzxuui".to_owned(),
                    "zsiw2mzu7zuwbq7s2mwin4l3lm".to_owned(),
                ],
            }
        );
    }
}
