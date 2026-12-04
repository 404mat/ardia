use std::cell::Cell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::time::{Duration, Instant};

use super::*;

thread_local! { static PORT: Cell<Option<u16>> = const { Cell::new(None) }; }

pub(super) fn active() -> bool {
    PORT.get().is_some()
}

pub(super) fn redirect(url: Url) -> Url {
    let Some(port) = PORT.get() else { return url };
    let mut local = Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    local.set_path(url.path());
    local.set_query(url.query());
    local
}

fn server(replies: Vec<(u16, String)>, run: impl FnOnce()) -> Vec<(String, Vec<u8>)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    PORT.set(Some(listener.local_addr().unwrap().port()));
    let responder = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut requests = Vec::new();
        for (status, body) in replies {
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error)
                        if error.kind() == io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("missing fake Drive request: {error}"),
                }
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut headers = String::new();
            loop {
                let from = headers.len();
                assert!(reader.read_line(&mut headers).unwrap() > 0);
                if &headers[from..] == "\r\n" {
                    break;
                }
            }
            let length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse().unwrap())
                })
                .unwrap_or(0);
            let mut request_body = vec![0; length];
            reader.read_exact(&mut request_body).unwrap();
            requests.push((headers, request_body));
            write!(
                stream,
                "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        requests
    });
    run();
    PORT.set(None);
    responder.join().unwrap()
}

#[test]
fn renewal_verifies_the_account_before_caching_the_token() {
    let directory = tempfile::tempdir().unwrap();
    let own = Credentials::for_directory(directory.path(), "expected");
    let other = Credentials::for_directory(directory.path(), "other");
    let token = r#"{"access_token":"renewed","token_type":"Bearer","expires_in":3600}"#;
    let account = r#"{"user":{"permissionId":"expected"}}"#;
    let requests = server(
        vec![
            (200, token.into()),
            (200, account.into()),
            (200, token.into()),
            (200, account.into()),
        ],
        || {
            let at = Instant::now() + Duration::from_secs(5);
            assert_eq!(own.token(at).unwrap().as_str(), "renewed");
            assert_eq!(own.token(at).unwrap().as_str(), "renewed");
            assert!(matches!(other.token(at), Err(Problem::Access)));
            assert!(matches!(other.token(at), Err(Problem::Access)));
        },
    );
    for pair in requests.as_chunks::<2>().0 {
        assert!(pair[0].0.starts_with("POST /token "));
        assert!(
            std::str::from_utf8(&pair[0].1)
                .unwrap()
                .contains("grant_type=refresh_token&refresh_token=refresh-test")
        );
        assert!(pair[1].0.starts_with("GET /drive/v3/about?"));
        assert!(
            pair[1]
                .0
                .to_ascii_lowercase()
                .contains("authorization: bearer renewed\r\n")
        );
    }
}

#[test]
fn ambiguous_upload_reuses_the_sealed_body_and_confirms_the_exact_file() {
    let directory = tempfile::tempdir().unwrap();
    let name = "ardia-sync-v1.root.aaaaaaaaaaaaaaaaaaaaaaaaaa.chain";
    let row = json!({"id":"upload", "name": name, "size":"3", "mimeType":BINARY, "md5Checksum":"900150983cd24fb0d6963f7d28e17f72"});
    let requests = server(
        vec![
            (
                200,
                r#"{"access_token":"renewed","token_type":"Bearer","expires_in":3600}"#.into(),
            ),
            (200, r#"{"user":{"permissionId":"account"}}"#.into()),
            (200, r#"{"ids":["upload"]}"#.into()),
            (503, String::new()),
            (409, String::new()),
            (200, row.to_string()),
        ],
        || {
            Drive::new(Credentials::for_directory(directory.path(), "account"))
                .create(name, b"abc")
                .unwrap()
        },
    );
    assert!(
        requests[2]
            .0
            .starts_with("GET /drive/v3/files/generateIds?")
    );
    assert!(requests[3].0.starts_with("POST /upload/drive/v3/files?"));
    assert_eq!(requests[3].0.lines().next(), requests[4].0.lines().next());
    assert_eq!(requests[3].1, requests[4].1);
    let body = std::str::from_utf8(&requests[3].1).unwrap();
    assert!(body.contains(r#""id":"upload""#));
    assert!(body.contains("\r\n\r\nabc\r\n"));
    assert!(requests[5].0.starts_with("GET /drive/v3/files/upload?"));
}

#[test]
fn deferred_scopes_get_the_next_budget_in_order() {
    let directory = tempfile::tempdir().unwrap();
    let credentials = Credentials::for_directory(directory.path(), "account");
    let first = Drive::new(credentials.clone());
    first.begin_read();
    for _ in 0..24 {
        assert!(first.admit_read("app", "file", 1));
    }
    assert!(!first.admit_read("profile-one", "file", 1));
    assert!(!first.admit_read("profile-two", "file", 1));

    let second = Drive::new(credentials.clone());
    second.begin_read();
    assert!(!second.admit_read("app", "file", 1));
    for _ in 0..24 {
        assert!(second.admit_read("profile-one", "file", 1));
    }
    second.finish_read("profile-one");
    assert!(!second.admit_read("profile-two", "file", 1));

    let third = Drive::new(credentials);
    third.begin_read();
    assert!(!third.admit_read("app", "file", 1));
    assert!(third.admit_read("profile-two", "file", 1));
}
