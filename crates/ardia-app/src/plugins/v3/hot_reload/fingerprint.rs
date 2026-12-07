use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::time::UNIX_EPOCH;

pub const MAX_ENTRIES: usize = 4096;
pub const MAX_DEPTH: usize = 16;
pub const HASHED_BYTES: u64 = 256 * 1024;
pub const READ_BUDGET: u64 = 8 * 1024 * 1024;
pub const SKIPPED: &[&str] = &[".git", "node_modules", ".DS_Store", "target"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    pub len: u64,
    pub modified_ns: u128,
    pub digest: Option<u64>,
}

impl Stamp {
    fn same_as(&self, older: &Stamp) -> bool {
        let same_content = match (self.digest, older.digest) {
            (Some(now), Some(then)) => now == then,
            _ => true,
        };
        self.len == older.len && self.modified_ns == older.modified_ns && same_content
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fingerprint {
    files: BTreeMap<String, Stamp>,
    seen: usize,
    capped: bool,
    read: u64,
    budget: u64,
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn digest_reader(reader: impl Read, out: &mut Fingerprint) -> Option<u64> {
    let remaining = out.budget.saturating_sub(out.read);
    let limit = remaining.min(HASHED_BYTES + 1);
    if limit == 0 {
        return None;
    }
    let mut bytes = Vec::new();
    let finished = reader.take(limit).read_to_end(&mut bytes);
    let read = bytes.len() as u64;
    out.read += read;
    finished.ok()?;
    let unread_tail = read == limit && limit <= HASHED_BYTES;
    (read <= HASHED_BYTES && !unread_tail).then(|| fnv(&bytes))
}

fn digest_within(path: &Path, out: &mut Fingerprint) -> Option<u64> {
    if out.budget <= out.read {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    digest_reader(file, out)
}

fn stamp(path: &Path, meta: &std::fs::Metadata, out: &mut Fingerprint) -> Stamp {
    let modified_ns = meta
        .modified()
        .ok()
        .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos());
    let digest = if meta.len() <= HASHED_BYTES {
        digest_within(path, out)
    } else {
        None
    };
    Stamp {
        len: meta.len(),
        modified_ns,
        digest,
    }
}

fn budgeted(dir: &Path, out: &mut Fingerprint) -> Vec<std::fs::DirEntry> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut kept = Vec::new();
    for entry in entries {
        if out.seen >= MAX_ENTRIES {
            out.capped = true;
            break;
        }
        out.seen += 1;
        if let Ok(entry) = entry {
            kept.push(entry);
        }
    }
    kept.sort_by_key(|entry| entry.file_name());
    kept
}

fn walk(dir: &Path, prefix: &str, depth: usize, out: &mut Fingerprint) {
    if depth > MAX_DEPTH || out.capped {
        return;
    }
    for entry in budgeted(dir, out) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if SKIPPED.contains(&name) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let relative = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        if meta.is_dir() {
            walk(&path, &relative, depth + 1, out);
        } else if meta.is_file() {
            let stamped = stamp(&path, &meta, out);
            out.files.insert(relative, stamped);
        }
    }
}

impl Fingerprint {
    pub fn scan(dir: &Path) -> Fingerprint {
        Fingerprint::scan_within(dir, READ_BUDGET)
    }

    pub fn scan_within(dir: &Path, budget: u64) -> Fingerprint {
        let mut out = Fingerprint {
            budget,
            ..Fingerprint::default()
        };
        walk(dir, "", 0, &mut out);
        out
    }

    pub fn read_bytes(&self) -> u64 {
        self.read
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn capped(&self) -> bool {
        self.capped
    }

    pub fn changed_since(&self, older: &Fingerprint) -> Vec<String> {
        let mut changed: Vec<String> = self
            .files
            .iter()
            .filter(|(path, stamp)| {
                older
                    .files
                    .get(*path)
                    .is_none_or(|then| !stamp.same_as(then))
            })
            .map(|(path, _)| path.clone())
            .collect();
        changed.extend(
            older
                .files
                .keys()
                .filter(|path| !self.files.contains_key(*path))
                .cloned(),
        );
        changed.sort();
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, relative: &str, text: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn edits_additions_and_removals_show_up_by_relative_path() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "plugin.json", "{}");
        write(dir.path(), "src/panel.tsx", "a");
        write(dir.path(), "styles/page.css", "b{}");
        let before = Fingerprint::scan(dir.path());
        assert_eq!(before.len(), 3);
        assert!(
            Fingerprint::scan(dir.path())
                .changed_since(&before)
                .is_empty()
        );
        write(dir.path(), "src/panel.tsx", "b");
        write(dir.path(), "src/new.ts", "1");
        std::fs::remove_file(dir.path().join("styles/page.css")).unwrap();
        let after = Fingerprint::scan(dir.path());
        assert_eq!(
            after.changed_since(&before),
            vec!["src/new.ts", "src/panel.tsx", "styles/page.css"]
        );
    }

    #[test]
    fn same_length_same_instant_edits_are_still_seen_through_the_digest() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "main.ts", "aaaa");
        let before = Fingerprint::scan(dir.path());
        let file = dir.path().join("main.ts");
        let modified = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::fs::write(&file, "bbbb").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(
            Fingerprint::scan(dir.path()).changed_since(&before),
            vec!["main.ts"]
        );
    }

    #[test]
    fn dependency_and_vcs_folders_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "node_modules/x/index.js", "1");
        write(dir.path(), ".git/HEAD", "ref");
        write(dir.path(), "src/main.ts", "1");
        let prints = Fingerprint::scan(dir.path());
        assert_eq!(prints.len(), 1);
        assert!(!prints.capped());
    }

    #[test]
    fn folders_and_files_share_one_entry_budget_and_the_scan_stops_at_it() {
        let dir = tempfile::tempdir().unwrap();
        for at in 0..(MAX_ENTRIES + 40) {
            std::fs::create_dir(dir.path().join(format!("d{at:05}"))).unwrap();
        }
        write(dir.path(), "d00000/inside.ts", "1");
        let prints = Fingerprint::scan(dir.path());
        assert!(prints.capped());
        assert!(prints.seen <= MAX_ENTRIES, "{}", prints.seen);
        assert!(prints.len() <= 1);
    }

    #[test]
    fn hashing_reads_stop_at_the_aggregate_budget_whatever_the_files_claim() {
        let dir = tempfile::tempdir().unwrap();
        for at in 0..10 {
            write(dir.path(), &format!("src/f{at}.ts"), &"x".repeat(1000));
        }
        let prints = Fingerprint::scan_within(dir.path(), 2_500);
        assert_eq!(prints.len(), 10, "every file is still stamped");
        assert!(prints.read_bytes() <= 2_500, "{}", prints.read_bytes());
        let hashed = prints
            .files
            .values()
            .filter(|stamp| stamp.digest.is_some())
            .count();
        assert_eq!(hashed, 2, "only whole files inside the budget are hashed");
        let full = Fingerprint::scan(dir.path());
        assert_eq!(full.read_bytes(), 10_000);
        assert!(full.files.values().all(|stamp| stamp.digest.is_some()));
    }

    struct Breaks {
        given: usize,
        sent: usize,
    }

    impl Read for Breaks {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.sent >= self.given {
                return Err(std::io::Error::other("the disk went away"));
            }
            let now = buf.len().min(self.given - self.sent).min(7);
            buf[..now].fill(b'x');
            self.sent += now;
            Ok(now)
        }
    }

    #[test]
    fn a_read_that_fails_partway_is_charged_for_what_it_took_and_never_hashed() {
        let mut out = Fingerprint {
            budget: 1_000,
            ..Fingerprint::default()
        };
        let digest = digest_reader(Breaks { given: 40, sent: 0 }, &mut out);
        assert_eq!(digest, None, "a partial buffer is never hashed");
        assert_eq!(out.read_bytes(), 40, "every byte read counts");
        let mut spent = Fingerprint {
            budget: 1_000,
            read: 990,
            ..Fingerprint::default()
        };
        assert_eq!(
            digest_reader(
                Breaks {
                    given: 500,
                    sent: 0
                },
                &mut spent
            ),
            None
        );
        assert_eq!(spent.read_bytes(), 1_000, "the budget caps a failing read");
    }

    #[test]
    fn a_style_edit_that_spends_the_budget_leaves_unread_code_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.css", &"a".repeat(100));
        write(dir.path(), "src/main.ts", &"t".repeat(200));
        let before = Fingerprint::scan_within(dir.path(), 1_000);
        assert!(before.files.values().all(|stamp| stamp.digest.is_some()));
        write(dir.path(), "a.css", &"b".repeat(900));
        let after = Fingerprint::scan_within(dir.path(), 1_000);
        assert_eq!(after.files["src/main.ts"].digest, None);
        assert_eq!(after.changed_since(&before), vec!["a.css"]);
        assert_eq!(before.changed_since(&after), vec!["a.css"]);
    }

    #[test]
    fn a_missing_folder_scans_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Fingerprint::scan(&dir.path().join("gone")).is_empty());
    }
}
