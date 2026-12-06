use std::fmt;
use std::time::{Duration, Instant};

use gpui::Global;

pub const CHORD_TIMEOUT: Duration = Duration::from_millis(1200);
pub const MAX_CHORD_LEN: usize = 4;
pub const MAX_BINDINGS: usize = 4096;
pub const RECOVERY_ESCAPES: usize = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub cmd: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Stroke {
    pub mods: Mods,
    pub key: String,
}

impl Stroke {
    pub fn new(key: &str) -> Stroke {
        Stroke {
            mods: Mods::default(),
            key: key.to_owned(),
        }
    }

    pub fn parse(text: &str) -> Result<Stroke, KeymapError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(KeymapError::Invalid(text.to_owned()));
        }
        let parts: Vec<&str> = if text.len() > 1 && (text.ends_with("++") || text.ends_with("+-")) {
            let (head, tail) = text.split_at(text.len() - 1);
            let mut parts: Vec<&str> = head
                .trim_end_matches(['+', '-'])
                .split(['+', '-'])
                .collect();
            parts.push(tail);
            parts
        } else if text == "+" || text == "-" {
            vec![text]
        } else {
            text.split(['+', '-']).collect()
        };
        let (key, modifiers) = parts
            .split_last()
            .ok_or_else(|| KeymapError::Invalid(text.to_owned()))?;
        let mut mods = Mods::default();
        for modifier in modifiers {
            match modifier.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => mods.ctrl = true,
                "alt" | "option" | "opt" => mods.alt = true,
                "shift" => mods.shift = true,
                "cmd" | "command" | "super" | "meta" | "win" | "platform" => mods.cmd = true,
                "mod" | "secondary" => {
                    if cfg!(target_os = "macos") {
                        mods.cmd = true
                    } else {
                        mods.ctrl = true
                    }
                }
                _ => return Err(KeymapError::Invalid(text.to_owned())),
            }
        }
        let key = normalize_key(key).ok_or_else(|| KeymapError::Invalid(text.to_owned()))?;
        Ok(Stroke { mods, key })
    }

    pub fn from_keystroke(keystroke: &gpui::Keystroke) -> Stroke {
        let modifiers = keystroke.modifiers;
        Stroke {
            mods: Mods {
                ctrl: modifiers.control,
                alt: modifiers.alt,
                shift: modifiers.shift,
                cmd: modifiers.platform,
            },
            key: normalize_key(&keystroke.key).unwrap_or_else(|| keystroke.key.clone()),
        }
    }
}

fn normalize_key(key: &str) -> Option<String> {
    let lower = key.trim().to_ascii_lowercase();
    let named = match lower.as_str() {
        "" => return None,
        "esc" => "escape",
        "return" => "enter",
        "spacebar" | " " => "space",
        "del" => "delete",
        other => other,
    };
    (named.chars().count() <= 16 && !named.chars().any(char::is_whitespace))
        .then(|| named.to_owned())
}

impl fmt::Display for Stroke {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.mods.ctrl, "ctrl"),
            (self.mods.alt, "alt"),
            (self.mods.shift, "shift"),
            (self.mods.cmd, "cmd"),
        ] {
            if on {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(&self.key)
    }
}

pub fn parse_sequence(text: &str) -> Result<Vec<Stroke>, KeymapError> {
    let strokes: Vec<Stroke> = text
        .split_whitespace()
        .map(Stroke::parse)
        .collect::<Result<_, _>>()?;
    if strokes.is_empty() || strokes.len() > MAX_CHORD_LEN {
        return Err(KeymapError::Invalid(text.to_owned()));
    }
    Ok(strokes)
}

pub fn sequence_label(strokes: &[Stroke]) -> String {
    strokes
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReservedKey {
    SafeMode,
    EscapeRecovery,
}

pub fn safe_mode_stroke() -> Stroke {
    Stroke {
        mods: Mods {
            ctrl: true,
            alt: true,
            shift: true,
            cmd: false,
        },
        key: "s".to_owned(),
    }
}

pub fn reserved(stroke: &Stroke) -> Option<ReservedKey> {
    (*stroke == safe_mode_stroke()).then_some(ReservedKey::SafeMode)
}

#[derive(Clone, Debug, Default)]
pub struct RecoveryWatch {
    escapes: usize,
    last_escape: Option<Instant>,
}

impl RecoveryWatch {
    pub fn note(&mut self, stroke: &Stroke, now: Instant, window: Duration) -> Option<ReservedKey> {
        if let Some(key) = reserved(stroke) {
            self.escapes = 0;
            self.last_escape = None;
            return Some(key);
        }
        if stroke.key != "escape" || stroke.mods != Mods::default() {
            self.escapes = 0;
            self.last_escape = None;
            return None;
        }
        let streak = self
            .last_escape
            .is_some_and(|at| now.saturating_duration_since(at) <= window);
        self.escapes = if streak { self.escapes + 1 } else { 1 };
        self.last_escape = Some(now);
        if self.escapes >= RECOVERY_ESCAPES {
            self.escapes = 0;
            self.last_escape = None;
            return Some(ReservedKey::EscapeRecovery);
        }
        None
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyLayer {
    #[default]
    Plugin,
    PluginOverride,
    User,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct When {
    terms: Vec<(bool, String)>,
}

impl When {
    pub fn parse(text: &str) -> Result<When, KeymapError> {
        let mut terms = Vec::new();
        for raw in text.split("&&") {
            let raw = raw.trim();
            let (positive, name) = match raw.strip_prefix('!') {
                Some(name) => (false, name.trim()),
                None => (true, raw),
            };
            let valid = !name.is_empty()
                && name.len() <= 64
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_');
            if !valid {
                return Err(KeymapError::Invalid(text.to_owned()));
            }
            terms.push((positive, name.to_owned()));
        }
        Ok(When { terms })
    }

    pub fn matches(&self, contexts: &[&str]) -> bool {
        self.terms
            .iter()
            .all(|(positive, name)| contexts.contains(&name.as_str()) == *positive)
    }

    fn specificity(&self) -> usize {
        self.terms.len()
    }

    fn can_overlap(&self, other: &When) -> bool {
        !self.terms.iter().any(|(positive, name)| {
            other.terms.iter().any(|(other_positive, other_name)| {
                name == other_name && positive != other_positive
            })
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginBinding {
    pub owner: String,
    pub command: String,
    pub keys: Vec<Stroke>,
    pub when: Option<When>,
    pub layer: KeyLayer,
    pub priority: i32,
}

impl PluginBinding {
    pub fn new(
        owner: impl Into<String>,
        command: impl Into<String>,
        keys: &str,
    ) -> Result<PluginBinding, KeymapError> {
        Ok(PluginBinding {
            owner: owner.into(),
            command: command.into(),
            keys: parse_sequence(keys)?,
            when: None,
            layer: KeyLayer::Plugin,
            priority: 0,
        })
    }

    pub fn when(mut self, when: &str) -> Result<PluginBinding, KeymapError> {
        self.when = Some(When::parse(when)?);
        Ok(self)
    }

    pub fn layer(mut self, layer: KeyLayer) -> PluginBinding {
        self.layer = layer;
        self
    }

    pub fn priority(mut self, priority: i32) -> PluginBinding {
        self.priority = priority;
        self
    }

    fn active(&self, contexts: &[&str]) -> bool {
        self.when.as_ref().is_none_or(|when| when.matches(contexts))
    }

    fn rank(&self) -> (KeyLayer, i32, usize) {
        (
            self.layer,
            self.priority,
            self.when.as_ref().map_or(0, When::specificity),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeymapError {
    Invalid(String),
    Reserved(ReservedKey),
    Full,
}

impl fmt::Display for KeymapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeymapError::Invalid(text) => write!(f, "{text:?} is not a valid key binding"),
            KeymapError::Reserved(key) => write!(f, "{key:?} is reserved by Ardia"),
            KeymapError::Full => write!(f, "too many plugin key bindings"),
        }
    }
}

impl std::error::Error for KeymapError {}

#[must_use = "a keymap handle removes its binding only when passed to unregister"]
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct KeymapHandle(u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyOutcome {
    Run { owner: String, command: String },
    Pending,
    Unmatched,
    Reserved(ReservedKey),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyConflict {
    pub keys: String,
    pub winner: (String, String),
    pub shadowed: Vec<(String, String)>,
    pub prefix: bool,
}

#[derive(Default)]
pub struct PluginKeymapRegistry {
    bindings: Vec<(u64, PluginBinding)>,
    next: u64,
    pending: Vec<Stroke>,
    pending_since: Option<Instant>,
    pending_contexts: Vec<String>,
    recovery: RecoveryWatch,
    timeout: Option<Duration>,
}

impl Global for PluginKeymapRegistry {}

impl PluginKeymapRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_timeout(timeout: Duration) -> Self {
        PluginKeymapRegistry {
            timeout: Some(timeout),
            ..Self::default()
        }
    }

    fn timeout(&self) -> Duration {
        self.timeout.unwrap_or(CHORD_TIMEOUT)
    }

    pub fn len(&self) -> usize {
        self.bindings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    pub fn register(&mut self, binding: PluginBinding) -> Result<KeymapHandle, KeymapError> {
        if let Some(key) = binding.keys.iter().find_map(reserved) {
            return Err(KeymapError::Reserved(key));
        }
        if self.bindings.len() >= MAX_BINDINGS {
            return Err(KeymapError::Full);
        }
        self.next += 1;
        self.bindings.push((self.next, binding));
        self.cancel();
        Ok(KeymapHandle(self.next))
    }

    pub fn unregister(&mut self, handle: KeymapHandle) -> bool {
        let before = self.bindings.len();
        self.bindings.retain(|(id, _)| *id != handle.0);
        self.cancel();
        self.bindings.len() != before
    }

    pub fn unregister_owner(&mut self, owner: &str) -> usize {
        let before = self.bindings.len();
        self.bindings.retain(|(_, binding)| binding.owner != owner);
        self.cancel();
        before - self.bindings.len()
    }

    pub fn pending(&self) -> &[Stroke] {
        &self.pending
    }

    pub fn cancel(&mut self) {
        self.pending.clear();
        self.pending_since = None;
        self.pending_contexts.clear();
    }

    fn best<'a>(
        &'a self,
        contexts: &[&str],
        keys: &[Stroke],
        exact: bool,
    ) -> Option<&'a PluginBinding> {
        self.bindings
            .iter()
            .filter(|(_, binding)| binding.active(contexts))
            .filter(|(_, binding)| {
                if exact {
                    binding.keys == keys
                } else {
                    binding.keys.len() > keys.len() && binding.keys.starts_with(keys)
                }
            })
            .max_by(|(a_id, a), (b_id, b)| a.rank().cmp(&b.rank()).then(b_id.cmp(a_id)))
            .map(|(_, binding)| binding)
    }

    fn run(binding: &PluginBinding) -> KeyOutcome {
        KeyOutcome::Run {
            owner: binding.owner.clone(),
            command: binding.command.clone(),
        }
    }

    pub fn tick(&mut self, now: Instant) -> Option<KeyOutcome> {
        let since = self.pending_since?;
        if now.saturating_duration_since(since) < self.timeout() {
            return None;
        }
        let keys = std::mem::take(&mut self.pending);
        let contexts = std::mem::take(&mut self.pending_contexts);
        self.pending_since = None;
        let contexts: Vec<&str> = contexts.iter().map(String::as_str).collect();
        Some(
            self.best(&contexts, &keys, true)
                .map_or(KeyOutcome::Unmatched, Self::run),
        )
    }

    pub fn feed(&mut self, stroke: Stroke, contexts: &[&str], now: Instant) -> Vec<KeyOutcome> {
        let timeout = self.timeout();
        if let Some(key) = self.recovery.note(&stroke, now, timeout) {
            self.cancel();
            return vec![KeyOutcome::Reserved(key)];
        }
        let mut out = Vec::new();
        if let Some(timed_out) = self.tick(now) {
            out.push(timed_out);
        }
        let mut keys = std::mem::take(&mut self.pending);
        keys.push(stroke.clone());
        if self.best(contexts, &keys, false).is_some() {
            self.pending = keys;
            self.pending_since = Some(now);
            self.pending_contexts = contexts.iter().map(|c| (*c).to_owned()).collect();
            out.push(KeyOutcome::Pending);
            return out;
        }
        self.pending_since = None;
        self.pending_contexts.clear();
        if let Some(binding) = self.best(contexts, &keys, true) {
            out.push(Self::run(binding));
            return out;
        }
        if keys.len() > 1 {
            let lone = [stroke];
            if self.best(contexts, &lone, false).is_some() {
                self.pending = lone.to_vec();
                self.pending_since = Some(now);
                self.pending_contexts = contexts.iter().map(|c| (*c).to_owned()).collect();
                out.push(KeyOutcome::Pending);
                return out;
            }
            if let Some(binding) = self.best(contexts, &lone, true) {
                out.push(Self::run(binding));
                return out;
            }
        }
        out.push(KeyOutcome::Unmatched);
        out
    }

    pub fn conflicts(&self) -> Vec<KeyConflict> {
        let mut out: Vec<KeyConflict> = Vec::new();
        for (index, (_, binding)) in self.bindings.iter().enumerate() {
            let rivals: Vec<&(u64, PluginBinding)> = self
                .bindings
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .map(|(_, entry)| entry)
                .filter(|(_, other)| {
                    let overlap = match (&binding.when, &other.when) {
                        (Some(a), Some(b)) => a.can_overlap(b),
                        _ => true,
                    };
                    overlap
                        && (other.keys == binding.keys
                            || (other.keys.len() > binding.keys.len()
                                && other.keys.starts_with(&binding.keys)))
                })
                .collect();
            if rivals.is_empty() {
                continue;
            }
            let exact: Vec<&(u64, PluginBinding)> = rivals
                .iter()
                .copied()
                .filter(|(_, other)| other.keys == binding.keys)
                .collect();
            let keys = sequence_label(&binding.keys);
            if exact.is_empty() {
                out.push(KeyConflict {
                    keys,
                    winner: (binding.owner.clone(), binding.command.clone()),
                    shadowed: rivals
                        .iter()
                        .map(|(_, other)| (other.owner.clone(), other.command.clone()))
                        .collect(),
                    prefix: true,
                });
                continue;
            }
            if out
                .iter()
                .any(|conflict| !conflict.prefix && conflict.keys == keys)
            {
                continue;
            }
            let mut all: Vec<&(u64, PluginBinding)> = exact;
            all.push(&self.bindings[index]);
            all.sort_by(|(a_id, a), (b_id, b)| b.rank().cmp(&a.rank()).then(a_id.cmp(b_id)));
            let (_, winner) = all[0];
            out.push(KeyConflict {
                keys,
                winner: (winner.owner.clone(), winner.command.clone()),
                shadowed: all[1..]
                    .iter()
                    .map(|(_, other)| (other.owner.clone(), other.command.clone()))
                    .collect(),
                prefix: false,
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(
        registry: &mut PluginKeymapRegistry,
        keys: &str,
        contexts: &[&str],
        now: Instant,
    ) -> Vec<KeyOutcome> {
        let mut out = Vec::new();
        for stroke in keys.split_whitespace() {
            out.extend(registry.feed(Stroke::parse(stroke).unwrap(), contexts, now));
        }
        out
    }

    #[test]
    fn strokes_parse_with_either_separator_and_normalise_names() {
        assert_eq!(
            Stroke::parse("cmd+shift+a").unwrap(),
            Stroke::parse("Cmd-Shift-A").unwrap()
        );
        assert_eq!(Stroke::parse("esc").unwrap().key, "escape");
        assert_eq!(Stroke::parse("ctrl++").unwrap().key, "+");
        assert_eq!(parse_sequence("g t").unwrap().len(), 2);
        assert!(parse_sequence("a b c d e").is_err());
        assert!(Stroke::parse("hyper+a").is_err());
        assert!(When::parse("Editor && !").is_err());
    }

    #[test]
    fn the_safe_mode_chord_is_never_bindable_or_shadowed() {
        let mut registry = PluginKeymapRegistry::new();
        assert_eq!(
            registry.register(PluginBinding::new("p", "x", "g ctrl+alt+shift+s").unwrap()),
            Err(KeymapError::Reserved(ReservedKey::SafeMode))
        );
        let _ = registry
            .register(PluginBinding::new("p", "x", "g t").unwrap())
            .unwrap();
        let now = Instant::now();
        assert_eq!(
            press(&mut registry, "g", &[], now),
            vec![KeyOutcome::Pending]
        );
        assert_eq!(
            registry.feed(safe_mode_stroke(), &[], now),
            vec![KeyOutcome::Reserved(ReservedKey::SafeMode)]
        );
        assert!(registry.pending().is_empty());
    }
}
