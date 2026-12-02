use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use url::{Host, Url};

pub const MAX_REDIRECTS: usize = 5;
pub const MAX_RESPONSE_BYTES: usize = 700 * 1024;
pub const LOOPBACK_FOR_TESTS: &str = "127.0.0.1";
const MAX_ALLOWED_HOSTS: usize = 256;
const BLOCKED_NAMES: [&str; 5] = [
    "localhost",
    "metadata",
    "metadata.google.internal",
    "metadata.goog",
    "instance-data",
];
const BLOCKED_SUFFIXES: [&str; 6] = [
    ".localhost",
    ".local",
    ".internal",
    ".home.arpa",
    ".in-addr.arpa",
    ".ip6.arpa",
];
const CROSS_ORIGIN_SAFE_HEADERS: [&str; 5] = [
    "accept",
    "accept-language",
    "content-language",
    "content-type",
    "user-agent",
];
const REDIRECT_STATUSES: [u16; 5] = [301, 302, 303, 307, 308];

pub type Resolve<'a> = &'a (dyn Fn(&str, u16, Duration) -> Option<Vec<IpAddr>> + Sync);

pub const TIMEOUT_MS: std::ops::RangeInclusive<u64> = 1000..=60_000;
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
pub const MAX_IN_FLIGHT: usize = 8;

pub struct InFlight(Arc<AtomicUsize>);

impl InFlight {
    pub fn take(count: &Arc<AtomicUsize>) -> Option<Arc<InFlight>> {
        count
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n < MAX_IN_FLIGHT).then_some(n + 1)
            })
            .ok()?;
        Some(Arc::new(InFlight(Arc::clone(count))))
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn timeout_of(given: Option<&serde_json::Value>) -> Result<Duration, String> {
    let Some(given) = given else {
        return Ok(DEFAULT_TIMEOUT);
    };
    given
        .as_u64()
        .or_else(|| {
            given
                .as_f64()
                .filter(|ms| ms.fract() == 0.0 && *ms >= 0.0)
                .map(|ms| ms as u64)
        })
        .filter(|ms| TIMEOUT_MS.contains(ms))
        .map(Duration::from_millis)
        .ok_or_else(|| {
            format!(
                "timeoutMs is a whole number from {} to {}.",
                TIMEOUT_MS.start(),
                TIMEOUT_MS.end()
            )
        })
}

pub fn status_text(status: u16) -> String {
    let named = match status {
        100 => Some("continue"),
        101 => Some("switching protocols"),
        200 => Some("no error"),
        201 => Some("created"),
        202 => Some("accepted"),
        203 => Some("non-authoritative information"),
        204 => Some("no content"),
        205 => Some("reset content"),
        206 => Some("partial content"),
        300 => Some("multiple choices"),
        301 => Some("moved permanently"),
        302 => Some("found"),
        303 => Some("see other"),
        304 => Some("not modified"),
        305 => Some("needs proxy"),
        307 => Some("temporarily redirected"),
        400 => Some("bad request"),
        401 => Some("unauthorized"),
        402 => Some("payment required"),
        403 => Some("forbidden"),
        404 => Some("not found"),
        405 => Some("method not allowed"),
        406 => Some("unacceptable"),
        407 => Some("proxy authentication required"),
        408 => Some("request timed out"),
        409 => Some("conflict"),
        410 => Some("no longer exists"),
        411 => Some("length required"),
        412 => Some("precondition failed"),
        413 => Some("request too large"),
        414 => Some("requested URL too long"),
        415 => Some("unsupported media type"),
        416 => Some("requested range not satisfiable"),
        417 => Some("expectation failed"),
        500 => Some("internal server error"),
        501 => Some("unimplemented"),
        502 => Some("bad gateway"),
        503 => Some("service unavailable"),
        504 => Some("gateway timed out"),
        505 => Some("unsupported version"),
        _ => None,
    };
    named
        .unwrap_or(match status {
            100..=199 => "informational",
            200..=299 => "success",
            300..=399 => "redirected",
            400..=499 => "client error",
            600 => "",
            _ => "server error",
        })
        .to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hop {
    pub url: Url,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

pub fn normalized_host(host: &str) -> String {
    let mut lowered = host.to_ascii_lowercase();
    if lowered.starts_with('[') && lowered.ends_with(']') {
        lowered = lowered[1..lowered.len() - 1].to_owned();
    }
    while lowered.ends_with('.') {
        lowered.pop();
    }
    lowered
}

pub fn host_allowed(host: &str, allowed: &[String]) -> bool {
    let host = normalized_host(host);
    if host.is_empty() {
        return false;
    }
    allowed.iter().take(MAX_ALLOWED_HOSTS).any(|entry| {
        let trimmed = entry.trim();
        if trimmed == "*" {
            return true;
        }
        let rule = normalized_host(trimmed);
        if let Some(apex) = rule.strip_prefix("*.") {
            return !apex.is_empty()
                && !apex.contains('*')
                && host.len() > apex.len() + 1
                && host.ends_with(&format!(".{apex}"));
        }
        !rule.is_empty() && !rule.contains('*') && rule == host
    })
}

pub fn blocked_v4(ip: Ipv4Addr) -> bool {
    let b = ip.octets();
    match (b[0], b[1], b[2]) {
        (0, _, _) | (10, _, _) | (127, _, _) => true,
        (100, 64..=127, _) => true,
        (169, 254, _) => true,
        (172, 16..=31, _) => true,
        (192, 0, 0) | (192, 0, 2) | (192, 88, 99) | (192, 168, _) => true,
        (198, 18..=19, _) | (198, 51, 100) | (203, 0, 113) => true,
        _ => b[0] >= 224,
    }
}

pub fn blocked_v6(ip: Ipv6Addr) -> bool {
    let b = ip.octets();
    let embedded = |from: usize| Ipv4Addr::new(b[from], b[from + 1], b[from + 2], b[from + 3]);
    if b.iter().all(|x| *x == 0) {
        return true;
    }
    if b[..15].iter().all(|x| *x == 0) && b[15] == 1 {
        return true;
    }
    if b[..10].iter().all(|x| *x == 0) && b[10] == 0xff && b[11] == 0xff {
        return blocked_v4(embedded(12));
    }
    if b[..12].iter().all(|x| *x == 0) {
        return true;
    }
    if b[..4] == [0x00, 0x64, 0xff, 0x9b] {
        return if b[4..12].iter().all(|x| *x == 0) {
            blocked_v4(embedded(12))
        } else {
            true
        };
    }
    if b[..2] == [0x20, 0x02] {
        return blocked_v4(embedded(2));
    }
    if b[..4] == [0x20, 0x01, 0x0d, 0xb8] || b[..4] == [0x20, 0x01, 0x00, 0x00] {
        return true;
    }
    if b[0] & 0xfe == 0xfc {
        return true;
    }
    if b[0] == 0xfe && (b[1] & 0xc0 == 0x80 || b[1] & 0xc0 == 0xc0) {
        return true;
    }
    b[0] == 0xff
}

pub fn blocked_ip(ip: IpAddr, allow_loopback: bool) -> bool {
    if allow_loopback && ip == IpAddr::V4(Ipv4Addr::LOCALHOST) {
        return false;
    }
    match ip {
        IpAddr::V4(v4) => blocked_v4(v4),
        IpAddr::V6(v6) => blocked_v6(v6),
    }
}

pub fn blocked_name(host: &str) -> bool {
    let host = normalized_host(host);
    BLOCKED_NAMES.contains(&host.as_str()) || BLOCKED_SUFFIXES.iter().any(|s| host.ends_with(s))
}

fn literal(url: &Url) -> Option<IpAddr> {
    match url.host()? {
        Host::Ipv4(v4) => Some(IpAddr::V4(v4)),
        Host::Ipv6(v6) => Some(IpAddr::V6(v6)),
        Host::Domain(_) => None,
    }
}

fn host_text(url: &Url) -> String {
    match literal(url) {
        Some(ip) => ip.to_string(),
        None => normalized_host(url.host_str().unwrap_or_default()),
    }
}

pub fn check(url: &Url, allowed: &[String], allow_loopback: bool) -> Result<(), String> {
    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return Err("only https addresses can be fetched".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("the address carries a user name or password".into());
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err("the address has no host".into());
    }
    let host = host_text(url);
    if scheme == "http" && !(allow_loopback && host == LOOPBACK_FOR_TESTS) {
        return Err(
            "only https addresses can be fetched; plain http would send the request unencrypted"
                .into(),
        );
    }
    if !host.bytes().all(|b| b > 0x20 && b < 0x7f) {
        return Err("the host isn't ASCII; send an international name as punycode (xn--)".into());
    }
    if blocked_name(&host) {
        return Err(format!("{host} is a local or internal name"));
    }
    if literal(url).is_some_and(|ip| blocked_ip(ip, allow_loopback)) {
        return Err(format!(
            "{host} is a private, loopback or link-local address"
        ));
    }
    if !host_allowed(&host, allowed) {
        return Err(format!("{host} isn't in this plugin's allowed hosts"));
    }
    Ok(())
}

pub fn vetted(
    url: &Url,
    resolved: Option<Vec<IpAddr>>,
    allow_loopback: bool,
) -> Result<Vec<IpAddr>, String> {
    let host = host_text(url);
    if let Some(ip) = literal(url) {
        return if blocked_ip(ip, allow_loopback) {
            Err(format!(
                "{host} is a private, loopback or link-local address"
            ))
        } else {
            Ok(vec![ip])
        };
    }
    let mut found: Vec<IpAddr> = Vec::new();
    for ip in resolved.unwrap_or_default() {
        if !found.contains(&ip) {
            found.push(ip);
        }
    }
    if found.is_empty() {
        return Err(format!("{host} couldn't be found"));
    }
    if found.iter().any(|ip| blocked_ip(*ip, allow_loopback)) {
        return Err(format!(
            "{host} points at a private, loopback or link-local address"
        ));
    }
    Ok(found)
}

pub fn resolve_within(
    within: Duration,
    slot: Arc<InFlight>,
    lookup: impl FnOnce() -> Option<Vec<IpAddr>> + Send + 'static,
) -> Option<Vec<IpAddr>> {
    let (found, wait) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("plugin-dns".into())
        .spawn(move || {
            let _slot = slot;
            let _ = found.send(lookup());
        })
        .ok()?;
    wait.recv_timeout(within).ok().flatten()
}

pub fn system_resolve(
    host: &str,
    port: u16,
    within: Duration,
    slot: &Arc<InFlight>,
) -> Option<Vec<IpAddr>> {
    let host = host.to_owned();
    resolve_within(within, Arc::clone(slot), move || {
        (host.as_str(), port)
            .to_socket_addrs()
            .ok()
            .map(|addrs| addrs.map(|a| a.ip()).collect())
    })
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && host_text(a) == host_text(b)
        && a.port_or_known_default() == b.port_or_known_default()
}

pub fn redirect(hop: &Hop, status: u16, location: Option<&str>) -> Result<Hop, String> {
    let location = location
        .filter(|l| !l.is_empty())
        .ok_or("it redirected without an address")?;
    if location.len() > 8192 {
        return Err("it redirected to an address that isn't valid".into());
    }
    let mut target = hop
        .url
        .join(location)
        .map_err(|_| "it redirected to an address that isn't valid".to_owned())?;
    target.set_fragment(None);
    if hop.url.scheme() == "https" && target.scheme() != "https" {
        return Err("it redirected from https to an address that isn't secure".into());
    }
    let becomes_get = (status == 303 && hop.method != "HEAD")
        || ((status == 301 || status == 302) && hop.method == "POST");
    let same = same_origin(&hop.url, &target);
    if !becomes_get && hop.body.as_ref().is_some_and(|b| !b.is_empty()) && !same {
        return Err(
            "it redirected to another origin and would have sent the request body there".into(),
        );
    }
    let headers = hop
        .headers
        .iter()
        .filter(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            (same || CROSS_ORIGIN_SAFE_HEADERS.contains(&lower.as_str()))
                && !(becomes_get && lower == "content-type")
        })
        .cloned()
        .collect();
    Ok(Hop {
        url: target,
        method: if becomes_get {
            "GET".into()
        } else {
            hop.method.clone()
        },
        headers,
        body: if becomes_get { None } else { hop.body.clone() },
    })
}

fn send_hop(hop: &Hop, addresses: &[IpAddr], remaining: Duration) -> Result<Answer, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("the request couldn't be made ({e})"))?;
    let port = hop.url.port_or_known_default().unwrap_or(443);
    let mut builder = reqwest::Client::builder()
        .use_rustls_tls()
        .redirect_policy(reqwest::redirect::Policy::none())
        .no_proxy()
        .http1_only()
        .pool_max_idle_per_host(0)
        .timeout(remaining);
    if let Some(Host::Domain(domain)) = hop.url.host() {
        let pinned: Vec<SocketAddr> = addresses
            .iter()
            .map(|ip| SocketAddr::new(*ip, port))
            .collect();
        builder = builder.resolve_to_addrs(domain, &pinned);
    }
    let client = builder
        .build()
        .map_err(|e| format!("the request couldn't be made ({e})"))?;
    let method = reqwest::Method::from_bytes(hop.method.as_bytes())
        .map_err(|_| "the request couldn't be made".to_owned())?;
    let mut request = client.request(method, hop.url.clone());
    let mut named: Vec<String> = Vec::new();
    for (name, value) in &hop.headers {
        named.push(name.to_ascii_lowercase());
        request = request.header(name.as_str(), value.as_str());
    }
    if !named.iter().any(|n| n == "user-agent") {
        request = request.header("user-agent", "Ardia");
    }
    if !named.iter().any(|n| n == "accept") {
        request = request.header("accept", "*/*");
    }
    request = request.header("accept-encoding", "identity");
    if let Some(body) = &hop.body {
        request = request.body(body.clone());
    }
    runtime.block_on(async move {
        let mut response = request.send().await.map_err(describe)?;
        let status = response.status().as_u16();
        let mut headers: BTreeMap<String, String> = BTreeMap::new();
        for (name, value) in response.headers() {
            let Ok(value) = value.to_str() else {
                continue;
            };
            headers
                .entry(name.as_str().to_ascii_lowercase())
                .and_modify(|joined| {
                    joined.push_str(", ");
                    joined.push_str(value);
                })
                .or_insert_with(|| value.to_owned());
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(describe)? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_RESPONSE_BYTES {
                return Err(format!(
                    "the answer is over {} KB",
                    MAX_RESPONSE_BYTES / 1024
                ));
            }
        }
        Ok(Answer {
            status,
            url: String::new(),
            headers,
            body,
        })
    })
}

fn describe(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "it timed out".into()
    } else if error.is_connect() {
        "the server couldn't be reached".into()
    } else {
        "the request failed".into()
    }
}

pub fn fetch(
    first: Hop,
    allowed: &[String],
    allow_loopback: bool,
    timeout: Duration,
    resolve: Resolve,
) -> Result<Answer, String> {
    check(&first.url, allowed, allow_loopback)?;
    let deadline = Instant::now() + timeout;
    let mut hop = first;
    let mut redirects = 0;
    loop {
        let host = host_text(&hop.url);
        let port = hop.url.port_or_known_default().unwrap_or(443);
        let resolved = if literal(&hop.url).is_some() {
            None
        } else {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .filter(|d| !d.is_zero())
                .ok_or("it timed out")?;
            let found = resolve(&host, port, remaining);
            if found.is_none() && Instant::now() >= deadline {
                return Err("it timed out".into());
            }
            found
        };
        let addresses = vetted(&hop.url, resolved, allow_loopback).map_err(|reason| {
            if redirects > 0 {
                format!("it redirected to an address it may not reach: {reason}")
            } else {
                reason
            }
        })?;
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or("it timed out")?;
        let mut answer = send_hop(&hop, &addresses, remaining)?;
        if !REDIRECT_STATUSES.contains(&answer.status) {
            answer.url = hop.url.to_string();
            return Ok(answer);
        }
        redirects += 1;
        let next = redirect(
            &hop,
            answer.status,
            answer.headers.get("location").map(String::as_str),
        )?;
        if redirects > MAX_REDIRECTS {
            return Err(format!("it redirected more than {MAX_REDIRECTS} times"));
        }
        check(&next.url, allowed, allow_loopback)
            .map_err(|reason| format!("it redirected to an address it may not reach: {reason}"))?;
        hop = next;
    }
}

pub fn loopback_allowed(isolated: bool, allowed: &[String]) -> bool {
    isolated && allowed.iter().any(|h| h == LOOPBACK_FOR_TESTS)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct Server {
        port: u16,
        hits: Arc<AtomicUsize>,
        seen: Arc<parking_lot::Mutex<Vec<String>>>,
    }

    fn serve(answer: impl Fn(u16) -> String + Send + Sync + 'static) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let (counted, logged) = (hits.clone(), seen.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    return;
                };
                counted.fetch_add(1, Ordering::SeqCst);
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                logged.lock().push(head.to_ascii_lowercase());
                let _ = stream.write_all(answer(port).as_bytes());
            }
        });
        Server { port, hits, seen }
    }

    fn found(location: String) -> impl Fn(u16) -> String + Send + Sync + 'static {
        move |_| {
            format!(
                "HTTP/1.1 302 Found\r\nlocation: {location}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            )
        }
    }

    fn fine(_: u16) -> String {
        "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok"
            .into()
    }

    fn get(url: &str, headers: &[(&str, &str)]) -> Hop {
        Hop {
            url: Url::parse(url).unwrap(),
            method: "GET".into(),
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            body: None,
        }
    }

    fn loopback() -> Vec<String> {
        vec![LOOPBACK_FOR_TESTS.to_owned()]
    }

    fn no_dns(_: &str, _: u16, _: Duration) -> Option<Vec<IpAddr>> {
        None
    }

    #[test]
    fn a_lookup_that_outlives_the_deadline_times_out_and_holds_its_slot() {
        let count = Arc::new(AtomicUsize::new(0));
        let slot = InFlight::take(&count).unwrap();
        let resolve = move |_: &str, _: u16, within: Duration| {
            resolve_within(within, Arc::clone(&slot), || {
                std::thread::sleep(Duration::from_secs(3));
                Some(vec!["93.184.216.34".parse().unwrap()])
            })
        };
        let started = Instant::now();
        let refused = fetch(
            get("https://slow.example/", &[]),
            &["slow.example".to_owned()],
            false,
            Duration::from_millis(300),
            &resolve,
        )
        .unwrap_err();
        assert_eq!(refused, "it timed out");
        assert!(
            started.elapsed() < Duration::from_millis(1500),
            "{:?}",
            started.elapsed()
        );
        drop(resolve);
        assert_eq!(count.load(Ordering::SeqCst), 1);
        while count.load(Ordering::SeqCst) != 0 {
            assert!(started.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn fetches_in_flight_are_capped_and_timeouts_checked() {
        let count = Arc::new(AtomicUsize::new(0));
        let held: Vec<_> = (0..MAX_IN_FLIGHT)
            .map(|_| InFlight::take(&count).unwrap())
            .collect();
        assert!(InFlight::take(&count).is_none());
        drop(held);
        assert!(InFlight::take(&count).is_some());
        assert_eq!(timeout_of(None), Ok(DEFAULT_TIMEOUT));
        assert_eq!(
            timeout_of(Some(&serde_json::json!(1000))),
            Ok(Duration::from_secs(1))
        );
        for bad in [
            serde_json::json!(999),
            serde_json::json!(60_001),
            serde_json::json!(1500.5),
            serde_json::json!("5000"),
        ] {
            assert_eq!(
                timeout_of(Some(&bad)),
                Err("timeoutMs is a whole number from 1000 to 60000.".to_owned())
            );
        }
        assert_eq!(status_text(200), "no error");
        assert_eq!(status_text(404), "not found");
        assert_eq!(status_text(599), "server error");
    }

    #[test]
    fn status_text_reads_as_foundation_describes_each_status() {
        let named: &[(u16, &str)] = &[
            (100, "continue"),
            (101, "switching protocols"),
            (200, "no error"),
            (201, "created"),
            (202, "accepted"),
            (203, "non-authoritative information"),
            (204, "no content"),
            (205, "reset content"),
            (206, "partial content"),
            (300, "multiple choices"),
            (301, "moved permanently"),
            (302, "found"),
            (303, "see other"),
            (304, "not modified"),
            (305, "needs proxy"),
            (307, "temporarily redirected"),
            (400, "bad request"),
            (401, "unauthorized"),
            (402, "payment required"),
            (403, "forbidden"),
            (404, "not found"),
            (405, "method not allowed"),
            (406, "unacceptable"),
            (407, "proxy authentication required"),
            (408, "request timed out"),
            (409, "conflict"),
            (410, "no longer exists"),
            (411, "length required"),
            (412, "precondition failed"),
            (413, "request too large"),
            (414, "requested URL too long"),
            (415, "unsupported media type"),
            (416, "requested range not satisfiable"),
            (417, "expectation failed"),
            (500, "internal server error"),
            (501, "unimplemented"),
            (502, "bad gateway"),
            (503, "service unavailable"),
            (504, "gateway timed out"),
            (505, "unsupported version"),
        ];
        for status in 0..=999u16 {
            let expected = match named.iter().find(|(code, _)| *code == status) {
                Some((_, text)) => *text,
                None => match status {
                    100..=199 => "informational",
                    200..=299 => "success",
                    300..=399 => "redirected",
                    400..=499 => "client error",
                    600 => "",
                    _ => "server error",
                },
            };
            assert_eq!(status_text(status), expected, "{status}");
        }
        assert_eq!(status_text(429), "client error");
        assert_eq!(status_text(413), "request too large");
        assert_eq!(status_text(308), "redirected");
    }

    const WAIT: Duration = Duration::from_secs(10);

    fn hostile_corpus() -> Vec<String> {
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/security/hostile-inputs.mjs");
        let program = "const { pathToFileURL } = await import('node:url'); \
            const corpus = await import(pathToFileURL(process.argv[1]).href); \
            process.stdout.write(JSON.stringify(corpus.HOSTILE_STRINGS.map((entry) => [...Buffer.from(String(entry.value), 'utf8')])));";
        let output = std::process::Command::new("node")
            .args(["--input-type=module", "-e", program])
            .arg(std::fs::canonicalize(script).expect("the shared hostile corpus is here"))
            .output()
            .expect("node reads the shared hostile corpus");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bytes: Vec<Vec<u8>> = serde_json::from_slice(&output.stdout).expect("json");
        bytes
            .into_iter()
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .collect()
    }

    #[test]
    fn the_shared_hostile_corpus_never_reaches_a_request_unchecked() {
        let any = vec!["*".to_owned()];
        let corpus = hostile_corpus();
        assert!(corpus.len() > 20);
        for value in &corpus {
            for raw in [
                format!("https://{value}/"),
                format!("https://a.example/{value}"),
                value.clone(),
            ] {
                let Ok(url) = Url::parse(&raw) else {
                    continue;
                };
                if check(&url, &any, false).is_ok() {
                    let host = host_text(&url);
                    assert!(
                        host.bytes().all(|b| b > 0x20 && b < 0x7f) && !blocked_name(&host),
                        "{raw:?} reached a request with host {host:?}"
                    );
                    assert!(!url.as_str().contains(['\r', '\n', '\0']), "{raw:?}");
                }
                let hop = get("https://a.example/", &[]);
                if let Ok(next) = redirect(&hop, 302, Some(value)) {
                    assert_eq!(next.url.scheme(), "https", "{value:?}");
                    assert!(!next.url.as_str().contains(['\r', '\n', '\0']), "{value:?}");
                }
            }
        }
    }

    #[test]
    fn private_hosts_and_names_are_refused() {
        let any = vec!["*".to_owned()];
        for url in [
            "https://10.0.0.1/",
            "https://169.254.169.254/latest",
            "https://[::1]/",
            "https://[::ffff:127.0.0.1]/",
            "https://[fc00::1]/",
            "https://[fe80::1]/",
            "https://100.64.0.1/",
            "https://0.0.0.0/",
            "https://0x7f.1/",
            "https://localhost/",
            "https://printer.local/",
            "https://metadata.google.internal/",
            "https://user:pw@example.com/",
            "http://example.com/",
            "http://127.0.0.1/",
            "ftp://example.com/",
        ] {
            assert!(
                check(&Url::parse(url).unwrap(), &any, false).is_err(),
                "{url} was allowed"
            );
        }
        assert!(check(&Url::parse("https://example.com/").unwrap(), &any, false).is_ok());
        assert!(
            check(
                &Url::parse("http://127.0.0.1:9/").unwrap(),
                &loopback(),
                true
            )
            .is_ok()
        );
        assert!(
            check(
                &Url::parse("http://127.0.0.2:9/").unwrap(),
                &loopback(),
                true
            )
            .is_err()
        );
        assert!(host_allowed("a.example.com", &["*.example.com".into()]));
        assert!(!host_allowed("example.com", &["*.example.com".into()]));
        assert!(!host_allowed("badexample.com", &["*.example.com".into()]));
    }

    #[test]
    fn names_that_resolve_to_private_addresses_are_refused() {
        let url = Url::parse("https://evil.test/").unwrap();
        let public: IpAddr = "93.184.216.34".parse().unwrap();
        let private: IpAddr = "10.0.0.5".parse().unwrap();
        assert_eq!(vetted(&url, Some(vec![public]), false), Ok(vec![public]));
        assert!(vetted(&url, Some(vec![public, private]), false).is_err());
        assert!(vetted(&url, Some(vec!["127.0.0.1".parse().unwrap()]), false).is_err());
        assert!(vetted(&url, Some(Vec::new()), false).is_err());
        let resolve = |_: &str, _: u16, _: Duration| Some(vec![private]);
        let refused = fetch(
            get("https://evil.test/", &[]),
            &["evil.test".to_owned()],
            false,
            WAIT,
            &resolve,
        )
        .unwrap_err();
        assert!(refused.contains("private"), "{refused}");
    }

    #[test]
    fn loopback_is_reachable_only_in_an_isolated_instance() {
        let server = serve(fine);
        let url = format!("http://127.0.0.1:{}/", server.port);
        assert!(fetch(get(&url, &[]), &loopback(), false, WAIT, &no_dns).is_err());
        assert_eq!(server.hits.load(Ordering::SeqCst), 0);
        assert!(!loopback_allowed(false, &loopback()));
        assert!(!loopback_allowed(true, &["*".to_owned()]));
        assert!(loopback_allowed(true, &loopback()));
        let answer = fetch(get(&url, &[]), &loopback(), true, WAIT, &no_dns).unwrap();
        assert_eq!((answer.status, answer.body), (200, b"ok".to_vec()));
    }

    #[test]
    fn every_redirect_hop_is_checked_before_it_is_followed() {
        let next = serve(fine);
        for location in [
            format!("http://localhost:{}/", next.port),
            "http://10.0.0.1/".to_owned(),
            "http://169.254.169.254/latest/meta-data".to_owned(),
            format!("http://[::1]:{}/", next.port),
            format!("http://127.0.0.2:{}/", next.port),
            "https://elsewhere.example/".to_owned(),
        ] {
            let first = serve(found(location.clone()));
            let url = format!("http://127.0.0.1:{}/", first.port);
            let refused = fetch(get(&url, &[]), &loopback(), true, WAIT, &no_dns).unwrap_err();
            assert!(
                refused.starts_with("it redirected"),
                "{location}: {refused}"
            );
            assert_eq!(first.hits.load(Ordering::SeqCst), 1);
        }
        assert_eq!(next.hits.load(Ordering::SeqCst), 0);
        let looping = serve(|port| found(format!("http://127.0.0.1:{port}/again"))(port));
        let url = format!("http://127.0.0.1:{}/", looping.port);
        let refused = fetch(get(&url, &[]), &loopback(), true, WAIT, &no_dns).unwrap_err();
        assert!(refused.contains("more than 5"), "{refused}");
        assert_eq!(looping.hits.load(Ordering::SeqCst), MAX_REDIRECTS + 1);
    }

    #[test]
    fn an_allowed_redirect_drops_credentials_across_origins() {
        let next = serve(fine);
        let first = serve(found(format!("http://127.0.0.1:{}/landed", next.port)));
        let url = format!("http://127.0.0.1:{}/", first.port);
        let answer = fetch(
            get(
                &url,
                &[
                    ("Authorization", "Bearer secret"),
                    ("Accept-Language", "en"),
                ],
            ),
            &loopback(),
            true,
            WAIT,
            &no_dns,
        )
        .unwrap();
        assert_eq!(answer.status, 200);
        assert_eq!(answer.url, format!("http://127.0.0.1:{}/landed", next.port));
        assert!(first.seen.lock()[0].contains("authorization: bearer secret"));
        let landed = next.seen.lock()[0].clone();
        assert!(!landed.contains("authorization"), "{landed}");
        assert!(landed.contains("accept-language: en"), "{landed}");
    }

    #[test]
    fn answers_over_the_limit_are_refused() {
        let big = serve(|_| {
            let body = "x".repeat(MAX_RESPONSE_BYTES + 1);
            format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
        });
        let url = format!("http://127.0.0.1:{}/", big.port);
        let refused = fetch(get(&url, &[]), &loopback(), true, WAIT, &no_dns).unwrap_err();
        assert!(refused.contains("700 KB"), "{refused}");
    }

    #[test]
    fn a_body_never_follows_a_redirect_to_another_origin() {
        let hop = Hop {
            url: Url::parse("https://a.example/").unwrap(),
            method: "PUT".into(),
            headers: Vec::new(),
            body: Some(b"data".to_vec()),
        };
        assert!(redirect(&hop, 307, Some("https://b.example/")).is_err());
        let same = redirect(&hop, 307, Some("/other")).unwrap();
        assert_eq!(same.body.as_deref(), Some(&b"data"[..]));
        let post = Hop {
            method: "POST".into(),
            ..hop.clone()
        };
        let got = redirect(&post, 302, Some("https://b.example/")).unwrap();
        assert_eq!((got.method.as_str(), got.body), ("GET", None));
        assert!(redirect(&hop, 302, Some("http://a.example/")).is_err());
    }
}
