use crate::model::Millis;

pub type Hlc = String;

const WALL_DIGITS: usize = 9;
const COUNTER_DIGITS: usize = 4;
const COUNTER_MAX: u64 = 36u64.pow(COUNTER_DIGITS as u32) - 1;
pub const MAX_AHEAD_MS: Millis = 24 * 60 * 60 * 1000;

fn base36(mut n: u64) -> String {
    if n == 0 {
        return "0".to_owned();
    }
    let mut digits = Vec::new();
    while n > 0 {
        let d = (n % 36) as u8;
        digits.push(if d < 10 { b'0' + d } else { b'a' + d - 10 });
        n /= 36;
    }
    digits.reverse();
    String::from_utf8(digits).unwrap_or_default()
}

fn parse36(text: &str) -> u64 {
    let mut n: u64 = 0;
    for c in text.chars() {
        let Some(d) = c.to_digit(36) else { break };
        n = n.saturating_mul(36).saturating_add(u64::from(d));
    }
    n
}

pub fn format_hlc(wall: Millis, counter: u64, device: &str) -> Hlc {
    format!(
        "{:0>w$}.{:0>c$}.{device}",
        base36(wall.max(0) as u64),
        base36(counter),
        w = WALL_DIGITS,
        c = COUNTER_DIGITS
    )
}

fn fixed_digits(text: &str, len: usize) -> Option<u64> {
    (text.len() == len
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase()))
    .then(|| parse36(text))
}

fn parse_hlc(h: &str) -> Option<(u64, u64)> {
    let mut parts = h.splitn(3, '.');
    let wall = fixed_digits(parts.next()?, WALL_DIGITS)?;
    let counter = fixed_digits(parts.next()?, COUNTER_DIGITS)?;
    parts.next()?;
    Some((wall, counter))
}

pub fn is_hlc(h: &str) -> bool {
    parse_hlc(h).is_some()
}

pub fn hlc_wall(h: &str) -> Millis {
    let end = h
        .char_indices()
        .nth(WALL_DIGITS)
        .map_or(h.len(), |(i, _)| i);
    parse36(&h[..end]) as Millis
}

#[derive(Clone, Debug)]
pub struct Clock {
    wall: u64,
    counter: u64,
    device: String,
    now: fn() -> Millis,
}

impl Clock {
    pub fn new(device: &str, last: Option<&str>) -> Clock {
        Clock::with_now(device, last, crate::store::now_ms)
    }

    pub fn with_now(device: &str, last: Option<&str>, now: fn() -> Millis) -> Clock {
        let mut clock = Clock {
            wall: 0,
            counter: 0,
            device: device.to_owned(),
            now,
        };
        if let Some(last) = last.filter(|l| !l.is_empty()) {
            clock.observe(last);
        }
        clock
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    pub fn tick(&mut self) -> Hlc {
        let t = (self.now)().max(0) as u64;
        if t > self.wall {
            self.wall = t;
            self.counter = 0;
        } else if self.counter >= COUNTER_MAX {
            self.wall += 1;
            self.counter = 0;
        } else {
            self.counter += 1;
        }
        format_hlc(self.wall as Millis, self.counter, &self.device)
    }

    pub fn at(&self, time: Millis) -> Hlc {
        format_hlc(time.min((self.now)()), 0, &self.device)
    }

    fn furthest_wall(&self) -> u64 {
        (self.now)().max(0).saturating_add(MAX_AHEAD_MS) as u64
    }

    pub fn accepts(&self, h: &str) -> bool {
        parse_hlc(h).is_some_and(|(wall, _)| wall <= self.furthest_wall())
    }

    pub fn observe(&mut self, h: &str) {
        let Some((wall, counter)) = parse_hlc(h) else {
            return;
        };
        let furthest = self.furthest_wall();
        let (wall, counter) = if wall > furthest {
            (furthest, 0)
        } else {
            (wall, counter)
        };
        if wall > self.wall || (wall == self.wall && counter > self.counter) {
            self.wall = wall;
            self.counter = counter;
        }
    }

    pub fn last(&self) -> Hlc {
        format_hlc(self.wall as Millis, self.counter, &self.device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed() -> Millis {
        1_790_000_000_000
    }

    #[test]
    fn stamps_match_the_old_format_and_order() {
        let mut clock = Clock::with_now("DEV", None, fixed);
        let a = clock.tick();
        assert_eq!(a, format!("{:0>9}.0000.DEV", base36(1_790_000_000_000)));
        assert_eq!(a.len(), 9 + 1 + 4 + 1 + 3);
        let b = clock.tick();
        assert!(b > a);
        assert_eq!(hlc_wall(&b), 1_790_000_000_000);
        let mut other = Clock::with_now("X", None, fixed);
        other.observe(&format_hlc(1_790_000_000_500, 3, "Y"));
        assert!(other.tick() > format_hlc(1_790_000_000_500, 3, "Y"));
        assert_eq!(clock.at(1_000), format_hlc(1_000, 0, "DEV"));
        assert_eq!(clock.at(i64::MAX), format_hlc(fixed(), 0, "DEV"));
        let mut maxed = Clock::with_now("D", Some(&format_hlc(fixed(), COUNTER_MAX, "D")), fixed);
        assert_eq!(maxed.tick(), format_hlc(fixed() + 1, 0, "D"));
        assert_eq!(
            parse_hlc("0mwwsalis.0000.dev").map(|p| p.0),
            Some(parse36("0mwwsalis"))
        );
    }

    fn hostile_stamps() -> Vec<String> {
        vec![
            String::new(),
            ".".into(),
            "..".into(),
            "z".repeat(64),
            format!("{}.0000.D", "z".repeat(40)),
            "zzzzzzzzz.zzzz".into(),
            "ZZZZZZZZZ.0000.D".into(),
            "0mwwsalis.zzzzz.D".into(),
            "0mwwsalis.000.D".into(),
            "-mwwsalis.0000.D".into(),
            "+mwwsalis.0000.D".into(),
            " mwwsalis.0000.D".into(),
            "0mwwsalis.0000".into(),
            "\u{0}mwwsalis.0000.D".into(),
            "٣mwwsalis.0000.D".into(),
            "0mwwsali\u{301}.0000.D".into(),
            "zzzzzzzzz.zzzz.D".into(),
            format_hlc(fixed() + MAX_AHEAD_MS + 1, 0, "D"),
            format_hlc(fixed() + 365 * 24 * 60 * 60 * 1000, 5, "D"),
        ]
    }

    #[test]
    fn hostile_stamps_never_move_the_clock_past_a_day_ahead_or_backwards() {
        let mut clock = Clock::with_now("DEV", None, fixed);
        let mut last = clock.tick();
        for h in hostile_stamps() {
            assert!(!clock.accepts(&h), "{h:?} was accepted");
            clock.observe(&h);
            let next = clock.tick();
            assert!(next > last, "{h:?} sent the clock back: {last} then {next}");
            assert!(
                hlc_wall(&next) <= fixed() + MAX_AHEAD_MS + 1,
                "{h:?} moved the clock to {next}"
            );
            last = next;
        }
        for h in hostile_stamps() {
            let restored = Clock::with_now("DEV", Some(&h), fixed);
            assert!(
                hlc_wall(&restored.last()) <= fixed() + MAX_AHEAD_MS,
                "{h:?}"
            );
        }
    }

    #[test]
    fn stamps_within_a_day_ahead_are_accepted_and_observed() {
        let mut clock = Clock::with_now("DEV", None, fixed);
        let ahead = format_hlc(fixed() + MAX_AHEAD_MS, 7, "OTHER.DEVICE");
        assert!(clock.accepts(&ahead));
        assert!(clock.accepts(&format_hlc(fixed(), 0, "")));
        clock.observe(&ahead);
        assert!(clock.tick() > ahead);
    }
}
