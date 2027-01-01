use std::net::{IpAddr, Ipv6Addr};

const LOCAL_HOSTS: [&str; 22] = [
    "localhost",
    "localhost.localdomain",
    "local",
    "localhost4",
    "localhost4.localdomain4",
    "localhost6",
    "localhost6.localdomain6",
    "loopback",
    "broadcasthost",
    "ip6-localhost",
    "ip6-loopback",
    "ip6-localnet",
    "ip6-mcastprefix",
    "ip6-allnodes",
    "ip6-allrouters",
    "ip6-allhosts",
    "0.0.0.0",
    "127.0.0.1",
    "::1",
    "::",
    "::0",
    "0",
];

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum HostsLine {
    Skip,
    Hosts(Vec<String>),
}

fn is_sinkhole_ip(ip: &str) -> bool {
    matches!(ip, "0.0.0.0" | "127.0.0.1" | "0")
        || ip
            .parse::<Ipv6Addr>()
            .is_ok_and(|v6| v6.is_unspecified() || v6.is_loopback())
}

fn is_boilerplate_ip(ip: &str) -> bool {
    let (bare, has_zone) = match ip.split_once('%') {
        Some((bare, zone)) => {
            if zone.is_empty()
                || !zone
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            {
                return false;
            }
            (bare, true)
        }
        None => (ip, false),
    };
    bare.parse::<IpAddr>().is_ok_and(|addr| match addr {
        IpAddr::V4(v4) => !has_zone && (v4.is_broadcast() || v4.is_loopback()),
        IpAddr::V6(v6) => (!has_zone && v6.is_multicast()) || (v6.segments()[0] & 0xffc0) == 0xfe80,
    })
}

fn is_local_name(name: &str) -> bool {
    let host = name.trim_end_matches('.');
    if host.is_empty() {
        return false;
    }
    if LOCAL_HOSTS.contains(&host) || host.ends_with(".localhost") {
        return true;
    }
    host.parse::<IpAddr>()
        .is_ok_and(|addr| addr.is_loopback() || addr.is_unspecified())
}

fn is_valid_host(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..")
        && host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}

pub(crate) fn parse_line(line: &str) -> Option<HostsLine> {
    let ws = line.find([' ', '\t'])?;
    let ip = &line[..ws];
    let sinkhole = is_sinkhole_ip(ip);
    let boilerplate = !sinkhole && is_boilerplate_ip(ip);
    if !sinkhole && !boilerplate {
        return None;
    }
    let body = line[ws..].split('#').next().unwrap_or("");
    let mut hosts = Vec::new();
    let mut saw_token = false;
    for raw in body.split([' ', '\t']).filter(|s| !s.is_empty()) {
        saw_token = true;
        let lower = raw.to_ascii_lowercase();
        if is_local_name(&lower) {
            continue;
        }
        if !sinkhole {
            return None;
        }
        let host = lower.strip_suffix('.').unwrap_or(&lower);
        if !is_valid_host(host) {
            return None;
        }
        hosts.push(host.to_owned());
    }
    if hosts.is_empty() {
        return saw_token.then_some(HostsLine::Skip);
    }
    Some(HostsLine::Hosts(hosts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_standard_local_entries_across_ips_cases_dots_and_comments() {
        let sinkholes = [
            "0.0.0.0",
            "127.0.0.1",
            "::",
            "::0",
            "::1",
            "0",
            "0:0:0:0:0:0:0:1",
            "0:0:0:0:0:0:0:0",
        ];
        let boilerplate_ips = [
            "255.255.255.255",
            "127.0.1.1",
            "fe80::1%lo0",
            "fe80::1%en0.1",
            "ff00::0",
            "ff02::1",
            "ff02::2",
            "ff02::3",
        ];
        let separators = [" ", "\t", "   "];
        let suffixes = ["", ".", "..", " # note", " ## note"];
        for ip in sinkholes.into_iter().chain(boilerplate_ips) {
            for name in LOCAL_HOSTS {
                for variant in [name.to_owned(), name.to_ascii_uppercase()] {
                    for sep in separators {
                        for suffix in suffixes {
                            let line = format!("{ip}{sep}{variant}{suffix}");
                            assert_eq!(parse_line(&line), Some(HostsLine::Skip), "{line:?}");
                        }
                    }
                }
            }
        }
        assert_eq!(parse_line("0.0.0.0 sub.LOCALHOST."), Some(HostsLine::Skip));
        assert_eq!(
            parse_line("127.0.0.1 localhost localhost.localdomain # all local"),
            Some(HostsLine::Skip)
        );
    }

    #[test]
    fn keeps_real_hosts_on_sinkhole_ips_and_rejects_invalid_shapes() {
        assert_eq!(
            parse_line("0.0.0.0 Track.IO."),
            Some(HostsLine::Hosts(vec!["track.io".into()]))
        );
        assert_eq!(
            parse_line("0.0.0.0 localhost a.example\tb.example # ads"),
            Some(HostsLine::Hosts(vec![
                "a.example".into(),
                "b.example".into(),
            ]))
        );
        assert_eq!(
            parse_line("0.0.0.0 localhost.example.com"),
            Some(HostsLine::Hosts(vec!["localhost.example.com".into()]))
        );
        for non_hosts in [
            "127.0.0.1##.ad",
            "127.0.0.1 ##.ad",
            "0.0.0.0 #@#.ad",
            "127.0.0.1\t#?#.ad",
            "fe80::1% localhost",
            "fe80::1%a/b localhost",
            "255.255.255.255 ads.example",
            "127.0.1.1 ads.example",
            "fe80::1%lo0 ads.example",
            "ff02::1 ads.example",
            "0.0.0.0\u{00a0}track.io",
            "0.0.0.0 \u{212a}ing.example",
            "0.0.0.0 track.io..",
            "0.0.0.0 bad..example",
            "0.0.0.0 .",
            "0.0.0.0 bad_host",
            "255.255.255.255 # comment only",
        ] {
            assert_eq!(parse_line(non_hosts), None, "{non_hosts:?}");
        }
    }
}
