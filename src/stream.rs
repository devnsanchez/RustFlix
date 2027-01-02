//! One short-lived loopback URL per playback. Only Rust talks to Plex.
use crate::{
    library::valid_part_path,
    relay::{Listener, Signal},
    server::Server,
};
use reqwest::{Method, StatusCode, blocking::Response, header};
use std::{
    io::{self, Read, Write},
    net::{Shutdown, TcpStream},
    sync::{Arc, Weak},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use uuid::Uuid;

const MAX_RESUMES: usize = 4;

// A single GET can carry an entire film. Limit bursts on distant routes
// without penalizing a later interruption after healthy playback.
#[derive(Default)]
struct Resumes {
    recent: [Option<Instant>; MAX_RESUMES],
}

impl Resumes {
    fn allow(&mut self, remote: bool, now: Instant) -> bool {
        if let Some(oldest) = self.recent[0]
            && (!remote || now.duration_since(oldest) < Duration::from_secs(60))
        {
            return false;
        }
        self.recent.rotate_left(1);
        self.recent[MAX_RESUMES - 1] = Some(now);
        true
    }
}

pub struct Stream {
    url: String,
    stop: Arc<Signal>,
    listener: Option<JoinHandle<()>>,
}

struct Relay {
    server: Server,
    path: String,
    host: String,
    route: String,
}

// Never splice two versions of a film. Only a known byte interval and a
// validator suitable for If-Range allow a retry on the same connection.
#[derive(PartialEq)]
pub(crate) struct Segment {
    pub(crate) first: u64,
    pub(crate) last: u64,
    pub(crate) total: u64,
    pub(crate) validator: header::HeaderValue,
}

impl Segment {
    pub(crate) fn identify(status: StatusCode, headers: &header::HeaderMap) -> Option<Self> {
        let single = |name| {
            let mut values = headers.get_all(name).iter();
            let value = values.next()?;
            values.next().is_none().then_some(value)
        };
        if headers.contains_key(header::TRANSFER_ENCODING)
            || (headers.contains_key(header::CONTENT_ENCODING)
                && single(header::CONTENT_ENCODING)? != "identity")
        {
            return None;
        }
        let validator = if headers.contains_key(header::ETAG) {
            let tag = single(header::ETAG)?;
            let inner = tag.to_str().ok()?.strip_prefix('"')?.strip_suffix('"')?;
            if inner.bytes().any(|b| b <= b' ' || b == b'"') {
                return None;
            }
            tag
        } else {
            // A recent Last-Modified can cover multiple revisions in a second.
            let date = |v: &header::HeaderValue| {
                chrono::DateTime::parse_from_rfc2822(v.to_str().ok()?).ok()
            };
            let modified = single(header::LAST_MODIFIED)?;
            if (date(single(header::DATE)?)? - date(modified)?).num_seconds() < 60 {
                return None;
            }
            modified
        };
        let number = |s: &str| {
            if s.bytes().all(|b| b.is_ascii_digit()) {
                s.parse::<u64>().ok()
            } else {
                None
            }
        };
        let length = number(single(header::CONTENT_LENGTH)?.to_str().ok()?)?;
        let (first, last, total) = match status {
            StatusCode::OK if !headers.contains_key(header::CONTENT_RANGE) => {
                (0, length.checked_sub(1)?, length)
            }
            StatusCode::PARTIAL_CONTENT => {
                let range = single(header::CONTENT_RANGE)?
                    .to_str()
                    .ok()?
                    .strip_prefix("bytes ")?;
                let (bounds, total) = range.split_once('/')?;
                let (first, last) = bounds.split_once('-')?;
                (number(first)?, number(last)?, number(total)?)
            }
            _ => return None,
        };
        if first > last || last >= total || last - first + 1 != length {
            return None;
        }
        Some(Self {
            first,
            last,
            total,
            validator: validator.clone(),
        })
    }
}

impl Stream {
    pub fn open(server: Server, path: String) -> Result<Self, String> {
        if !valid_part_path(&path) {
            return Err("Le chemin du fichier Plex est invalide.".into());
        }
        let failed = |_| "Impossible de démarrer le relais de lecture local.".to_owned();
        let (listener, host, stop) = Listener::bind().map_err(failed)?;
        let route = format!("/{}", Uuid::new_v4());
        let url = format!("http://{host}{route}");
        let relay = Arc::new(Relay {
            server,
            path,
            host,
            route,
        });
        let worker = thread::Builder::new()
            .name("lecture-locale".into())
            .spawn(move || relay.listen(listener))
            .map_err(failed)?;
        Ok(Self {
            url,
            stop,
            listener: Some(worker),
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.stop();
        if let Some(worker) = self.listener.take() {
            let _ = worker.join();
        }
    }
}

impl Relay {
    fn listen(self: Arc<Self>, mut listener: Listener) {
        // The listener owns each socket, so stopping playback releases it even
        // if the worker is waiting for the next chunk from a slow server.
        let mut clients: Vec<Arc<TcpStream>> = Vec::new();
        while let Ok(Some(socket)) =
            listener.accept(|| clients.retain(|peer| Arc::weak_count(peer) > 0))
        {
            // A seek can start a new connection before the previous one ends.
            if clients.len() >= 8 {
                continue;
            }
            let socket = Arc::new(socket);
            let peer = Arc::downgrade(&socket);
            clients.push(socket);
            let relay = Arc::clone(&self);
            let signal = listener.signal();
            let _ = thread::Builder::new()
                .name("flux-plex".into())
                .spawn(move || {
                    // Disconnects are normal when seeking or closing the player.
                    if relay.serve(&peer).is_ok()
                        && let Some(socket) = peer.upgrade()
                    {
                        finish(&socket);
                    }
                    // Release the socket even if no further requests arrive.
                    drop(peer);
                    signal.wake();
                });
        }
        // Interrupt writes even if the player is paused with a full input buffer.
        // In-flight Plex reads are bounded separately by the blocking client's timeout.
        for socket in clients {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }

    fn serve(&self, peer: &Weak<TcpStream>) -> io::Result<()> {
        let local = || peer.upgrade().ok_or(io::ErrorKind::BrokenPipe);
        let socket = local()?;
        socket.set_nodelay(true)?;
        let (method, range) = match parse(&socket, &self.host, &self.route) {
            Ok(request) => request,
            Err(status) => return reject(&socket, status),
        };
        drop(socket);
        let head = method == Method::HEAD;
        let Ok(mut request) = self.server.request(method, &self.path) else {
            return reject(&*local()?, StatusCode::BAD_GATEWAY);
        };
        if let Some(range) = range {
            request = request.header(header::RANGE, range);
        }
        // A per-request deadline would also interrupt a healthy feature-length film.
        let Ok(mut response) = request.header(header::ACCEPT_ENCODING, "identity").send() else {
            return reject(&*local()?, StatusCode::BAD_GATEWAY);
        };
        let status = response.status();
        let unsatisfied = status == StatusCode::RANGE_NOT_SATISFIABLE;
        if !matches!(status, StatusCode::OK | StatusCode::PARTIAL_CONTENT) && !unsatisfied {
            return reject(&*local()?, StatusCode::BAD_GATEWAY);
        }

        // Never forward cookies, redirects, Plex-specific headers or error bodies.
        let mut headers = Vec::with_capacity(256);
        write!(
            headers,
            "HTTP/1.1 {status}\r\nConnection: close\r\nCache-Control: no-store\r\n"
        )?;
        for field in [
            header::ACCEPT_RANGES,
            header::CONTENT_RANGE,
            header::CONTENT_TYPE,
            header::CONTENT_LENGTH,
        ] {
            if unsatisfied && field != header::CONTENT_RANGE {
                continue;
            }
            if let Some(value) = response.headers().get(&field) {
                write!(headers, "{field}: ")?;
                headers.extend_from_slice(value.as_bytes());
                headers.extend_from_slice(b"\r\n");
            }
        }
        if unsatisfied {
            headers.extend_from_slice(b"Content-Length: 0\r\n");
        }
        headers.extend_from_slice(b"\r\n");
        (&*local()?).write_all(&headers)?;
        if !head && !unsatisfied {
            let mut chunk = [0; 65536];
            let mut expected = response.content_length();
            let mut sent = 0;
            let mut resumes = Resumes::default();
            let mut waited = false;
            loop {
                let failure = match response.read(&mut chunk) {
                    Ok(0) if expected.is_some_and(|len| sent < len) => {
                        io::ErrorKind::UnexpectedEof.into()
                    }
                    Ok(0) => break,
                    Ok(n) => {
                        (&*local()?).write_all(&chunk[..n])?;
                        sent += n as u64;
                        waited = false;
                        continue;
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => e,
                };
                // Every replacement must itself make progress. Never retry
                // a local write, a stopped session or a changed revision.
                if sent == 0 || peer.strong_count() == 0 {
                    return Err(failure);
                }
                // A blocking body read expires after 30 s. Without a usable
                // validator we cannot splice another response. Give the same
                // connection one more read interval, only for a remote stall.
                if !waited
                    && self.server.is_remote()
                    && read_timed_out(&failure)
                    && Segment::identify(response.status(), response.headers()).is_none()
                {
                    waited = true;
                    continue;
                }
                if !resumes.allow(self.server.is_remote(), Instant::now()) {
                    return Err(failure);
                }
                response = self.resume(response, sent).ok_or(failure)?;
                // The new Content-Range already incorporates the previous
                // offset. Count bytes relative to this response from now on.
                expected = response.content_length();
                sent = 0;
            }
            // Without a length, the player needs EOF to consume the response.
            // Send it before finish() waits for the client to disconnect.
            if !response.headers().contains_key(header::CONTENT_LENGTH) {
                local()?.shutdown(Shutdown::Write)?;
            }
        }
        Ok(())
    }

    fn resume(&self, original: Response, sent: u64) -> Option<Response> {
        let mut rest = Segment::identify(original.status(), original.headers())?;
        drop(original);
        rest.first = rest.first.checked_add(sent)?;
        if rest.first > rest.last {
            return None;
        }
        let reply = self
            .server
            .request(Method::GET, &self.path)
            .ok()?
            .header(header::ACCEPT_ENCODING, "identity")
            .header(header::RANGE, format!("bytes={}-{}", rest.first, rest.last))
            .header(header::IF_RANGE, rest.validator.clone())
            .send()
            .ok()?;
        (reply.status() == StatusCode::PARTIAL_CONTENT
            && Segment::identify(reply.status(), reply.headers())? == rest)
            .then_some(reply)
    }
}

fn read_timed_out(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::TimedOut
        || error
            .get_ref()
            .and_then(|e| e.downcast_ref::<reqwest::Error>())
            .is_some_and(reqwest::Error::is_timeout)
}

// Give the client time to consume the final bytes before closing the socket.
// Immediate close can reset short HTTP responses on Windows loopback.
pub(crate) fn finish(mut socket: &TcpStream) {
    if socket
        .set_read_timeout(Some(Duration::from_millis(750)))
        .is_ok()
    {
        let _ = socket.read(&mut [0]);
    }
    let _ = socket.shutdown(Shutdown::Write);
}

pub(crate) fn reject(mut socket: &TcpStream, status: StatusCode) -> io::Result<()> {
    write!(
        socket,
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    )
}

pub(crate) fn parse(
    mut socket: &TcpStream,
    host: &str,
    route: &str,
) -> Result<(Method, Option<String>), StatusCode> {
    let bad = StatusCode::BAD_REQUEST;
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut buffer = [0; 8192];
    let mut filled = 0;
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or(StatusCode::REQUEST_TIMEOUT)?;
        socket.set_read_timeout(Some(remaining)).map_err(|_| bad)?;
        let n = socket.read(&mut buffer[filled..]).map_err(|_| bad)?;
        if n == 0 {
            return Err(bad);
        }
        filled += n;
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut request = httparse::Request::new(&mut headers);
        if request
            .parse(&buffer[..filled])
            .map_err(|_| bad)?
            .is_partial()
        {
            continue;
        }
        if request.path != Some(route) {
            return Err(StatusCode::NOT_FOUND);
        }
        let method = match request.method {
            Some("GET") => Method::GET,
            Some("HEAD") => Method::HEAD,
            _ => return Err(StatusCode::METHOD_NOT_ALLOWED),
        };
        let mut valid_host = false;
        let mut range = None;
        for field in request.headers {
            if field.name.eq_ignore_ascii_case("host") {
                if valid_host || field.value != host.as_bytes() {
                    return Err(bad);
                }
                valid_host = true;
            } else if field.name.eq_ignore_ascii_case("range") {
                let value = std::str::from_utf8(field.value).map_err(|_| bad)?;
                let (from, to) = value
                    .strip_prefix("bytes=")
                    .and_then(|v| v.split_once('-'))
                    .ok_or(bad)?;
                if range.is_some()
                    || (from.is_empty() && to.is_empty())
                    || !from.bytes().chain(to.bytes()).all(|b| b.is_ascii_digit())
                {
                    return Err(bad);
                }
                range = Some(value.to_owned());
            }
        }
        return valid_host.then_some((method, range)).ok_or(bad);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::blocking::Client;
    use std::io::{BufRead, BufReader};
    use std::net::{Ipv4Addr, TcpListener};
    use std::sync::mpsc;

    const PART: &str = "/library/parts/42/123/file.mkv";
    const WAIT: Duration = Duration::from_secs(5);

    fn client() -> Client {
        Client::builder().no_proxy().timeout(WAIT).build().unwrap()
    }

    fn read_headers(reader: &mut impl BufRead) -> String {
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert!(reader.read_line(&mut headers).unwrap() > 0);
        }
        headers
    }

    fn upstream_listener() -> TcpListener {
        TcpListener::bind((std::net::Ipv6Addr::LOCALHOST, 0))
            .or_else(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
            .unwrap()
    }

    fn mock_source(reply: &'static str) -> (Server, JoinHandle<String>) {
        let listener = upstream_listener();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = Server::local(&base, "fictional");
        let worker = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(WAIT)).unwrap();
            let request = read_headers(&mut BufReader::new(&socket));
            let reply = reply.replacen("\r\n", "\r\nConnection: close\r\n", 1);
            socket.write_all(reply.as_bytes()).unwrap();
            socket.shutdown(Shutdown::Write).unwrap();
            finish(&socket);
            request.to_ascii_lowercase()
        });
        (server, worker)
    }

    fn mock(reply: &'static str) -> (Stream, JoinHandle<String>) {
        let (server, worker) = mock_source(reply);
        (Stream::open(server, PART.into()).unwrap(), worker)
    }

    #[test]
    #[ignore = "Loopback benchmark: run alone in release mode"]
    fn bench_relay_range() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let stream = Stream::open(Server::local(&base, "fictional"), PART.into()).unwrap();
        let worker = thread::spawn(move || {
            for _ in 0..110 {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(WAIT)).unwrap();
                let headers = read_headers(&mut BufReader::new(&socket));
                assert!(headers.to_ascii_lowercase().contains("range: bytes=3-5"));
                socket
                    .write_all(
                        concat!(
                            "HTTP/1.1 206 Partial Content\r\nConnection: close\r\n",
                            "Content-Range: bytes 3-5/6\r\nContent-Length: 3\r\n\r\ndef"
                        )
                        .as_bytes(),
                    )
                    .unwrap();
                finish(&socket);
            }
        });
        let client = client();
        let mut samples = Vec::new();
        for i in 0..110 {
            let start = Instant::now();
            let reply = client
                .get(stream.url())
                .header("range", "bytes=3-5")
                .send()
                .unwrap();
            assert_eq!(reply.status(), 206);
            assert_eq!(reply.bytes().unwrap(), "def");
            if i >= 10 {
                samples.push(start.elapsed());
            }
        }
        worker.join().unwrap();
        samples.sort_unstable();
        println!(
            "range p50={:?} p95={:?} p99={:?} max={:?}",
            samples[49], samples[94], samples[98], samples[99]
        );
    }

    #[test]
    fn seeking_forwards_only_the_range() {
        let (stream, upstream) = mock(concat!(
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 3-5/6\r\n",
            "Content-Length: 3\r\nAccept-Ranges: bytes\r\nContent-Type: video/mp4\r\n",
            "Set-Cookie: x=fictional\r\nX-Plex-Token: fictional\r\n\r\ndef"
        ));
        assert!(stream.url().starts_with("http://127.0.0.1:"));
        assert!(!stream.url().contains("fictional"));
        let reply = client()
            .get(stream.url())
            .header("range", "bytes=3-5")
            .header("X-Plex-Token", "ignored")
            .send()
            .unwrap();
        assert_eq!(reply.status(), 206);
        assert_eq!(reply.headers()["content-range"], "bytes 3-5/6");
        assert_eq!(reply.headers()["accept-ranges"], "bytes");
        assert_eq!(reply.headers()["content-type"], "video/mp4");
        assert!(!reply.headers().contains_key("set-cookie"));
        assert!(!reply.headers().contains_key("x-plex-token"));
        assert_eq!(reply.text().unwrap(), "def");
        let request = upstream.join().unwrap();
        assert!(request.starts_with(&format!("get {PART} http/1.1")));
        assert!(request.contains("range: bytes=3-5"));
        assert!(request.contains("x-plex-token: fictional"));
        assert!(!request.contains("ignored"));
    }

    fn accept_request(listener: &TcpListener) -> (TcpStream, String) {
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + WAIT;
        let socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(2))
                }
                Err(e) => panic!("missing request: {e}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(WAIT)).unwrap();
        let request = read_headers(&mut BufReader::new(&socket));
        (socket, request.to_ascii_lowercase())
    }

    #[test]
    fn interrupted_playback_resumes_only_the_exact_remaining_bytes() {
        for (start, tail, expected) in [
            (
                0,
                "206 Partial Content\r\nContent-Range: bytes 2-4/5\r\nETag: \"v1\"",
                true,
            ),
            (
                3,
                "206 Partial Content\r\nContent-Range: bytes 5-7/20\r\nETag: \"v1\"",
                true,
            ),
            (
                4_294_967_295_u64,
                "206 Partial Content\r\nContent-Range: bytes 4294967297-4294967299/5000000000\r\nETag: \"v1\"",
                true,
            ),
            (
                3,
                "206 Partial Content\r\nContent-Range: bytes 5-7/20\r\nETag: \"v2\"",
                false,
            ),
            (
                3,
                "206 Partial Content\r\nContent-Range: bytes 4-6/20\r\nETag: \"v1\"",
                false,
            ),
            (
                3,
                "206 Partial Content\r\nContent-Range: bytes 5-7/21\r\nETag: \"v1\"",
                false,
            ),
            (3, "200 OK\r\nETag: \"v1\"", false),
        ] {
            let listener = upstream_listener();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let stream = Stream::open(Server::local(&base, "fictional"), PART.into()).unwrap();
            let (received, prefix) = mpsc::channel();
            let upstream = thread::spawn(move || {
                let first = match start {
                    0 => "200 OK",
                    3 => "206 Partial Content\r\nContent-Range: bytes 3-7/20",
                    _ => {
                        "206 Partial Content\r\nContent-Range: bytes 4294967295-4294967299/5000000000"
                    }
                };
                let send = |status: &str, body: &str, size: usize| {
                    let (mut socket, request) = accept_request(&listener);
                    write!(socket, "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {size}\r\n\r\n{body}").unwrap();
                    if body.len() < size {
                        // Cut the upstream socket only once the player has
                        // actually consumed the prefix we want to resume.
                        prefix.recv_timeout(WAIT).unwrap();
                        socket.shutdown(Shutdown::Write).unwrap();
                    }
                    finish(&socket);
                    request
                };
                send(&format!("{first}\r\nETag: \"v1\""), "ab", 5);
                let request = send(tail, "cde", 3);
                assert!(request.contains("if-range: \"v1\""));
                assert!(request.contains(&format!("range: bytes={}-{}", start + 2, start + 4)));
            });
            let mut request = client().get(stream.url());
            if start != 0 {
                request = request.header(header::RANGE, format!("bytes={start}-{}", start + 4));
            }
            let mut reply = request.send().unwrap();
            assert!(!reply.headers().contains_key(header::ETAG));
            let mut body = vec![0; 2];
            reply.read_exact(&mut body).unwrap();
            assert_eq!(body, b"ab");
            received.send(()).unwrap();
            let result = reply.read_to_end(&mut body);
            upstream.join().unwrap();
            if expected {
                result.unwrap();
                assert_eq!(body, b"abcde");
            } else {
                assert!(result.is_err());
                assert_eq!(body, b"ab");
            }
        }
    }

    #[test]
    fn remote_resume_limit_slides_across_long_playback_without_allowing_bursts() {
        let start = Instant::now();
        let mut remote = Resumes::default();
        for minute in 0..=120 {
            let now = start + Duration::from_secs(minute * 60);
            assert!(remote.allow(true, now));
        }
        let hour_two = start + Duration::from_secs(7200);
        for offset in [10, 20, 30] {
            assert!(remote.allow(true, hour_two + Duration::from_secs(offset)));
        }
        assert!(!remote.allow(true, hour_two + Duration::from_secs(59)));
        assert!(remote.allow(true, hour_two + Duration::from_secs(60)));
        assert!(!remote.allow(true, hour_two + Duration::from_secs(61)));
        assert!(remote.allow(true, hour_two + Duration::from_secs(70)));

        let mut local = Resumes::default();
        for _ in 0..MAX_RESUMES {
            assert!(local.allow(false, start));
        }
        assert!(!local.allow(false, hour_two));
    }

    #[test]
    fn repeated_cuts_require_progress_same_file_and_a_bounded_retry_count() {
        const DATA: &str = "abcdefghijk";
        for (pieces, changed, expected) in [
            (&[2, 1, 8][..], false, "abcdefghijk"),
            (&[2, 1, 4, 2, 2], false, "abcdefghijk"),
            (&[2, 1, 4, 2, 1], false, "abcdefghij"), // fifth cut
            (&[2, 0], false, "ab"),                  // no progress
            (&[2, 1, 8], true, "abc"),               // changed on second retry
        ] {
            let listener = upstream_listener();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let stream = Stream::open(Server::local(&base, "fictional"), PART.into()).unwrap();
            let (received, prefix) = mpsc::channel();
            let upstream = thread::spawn(move || {
                let mut offset = 0;
                for (i, &size) in pieces.iter().enumerate() {
                    let (mut socket, request) = accept_request(&listener);
                    let first = 3 + offset;
                    assert!(request.contains(&format!("range: bytes={first}-13\r\n")));
                    if i != 0 {
                        assert!(request.contains("if-range: \"v1\""));
                    }
                    let tag = if changed && i == 2 { "v2" } else { "v1" };
                    let rest = &DATA[offset..];
                    write!(
                        socket,
                        "HTTP/1.1 206 Partial Content\r\nConnection: close\r\n\
                        Content-Range: bytes {first}-13/20\r\nETag: \"{tag}\"\r\n\
                        Content-Length: {}\r\n\r\n{}",
                        rest.len(),
                        &rest[..size]
                    )
                    .unwrap();
                    if size > 0 && size < rest.len() {
                        prefix.recv_timeout(WAIT).unwrap();
                    }
                    socket.shutdown(Shutdown::Write).unwrap();
                    finish(&socket);
                    offset += size;
                }
                listener
            });
            let mut reply = client()
                .get(stream.url())
                .header(header::RANGE, "bytes=3-13")
                .send()
                .unwrap();
            let mut body = Vec::new();
            for &size in pieces {
                if size == 0 || body.len() + size == DATA.len() {
                    break;
                }
                let pos = body.len();
                body.resize(pos + size, 0);
                reply.read_exact(&mut body[pos..]).unwrap();
                received.send(()).unwrap();
            }
            let result = reply.read_to_end(&mut body);
            assert_eq!(result.is_ok(), expected == DATA, "{pieces:?} {result:?}");
            assert_eq!(body, expected.as_bytes());
            let listener = upstream.join().unwrap();
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
        }
    }

    #[test]
    fn a_timed_out_read_can_continue_on_the_same_unvalidated_response() {
        let listener = upstream_listener();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (resume, wait) = mpsc::channel();
        let upstream = thread::spawn(move || {
            let (mut socket, _) = accept_request(&listener);
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nab")
                .unwrap();
            wait.recv_timeout(WAIT).unwrap();
            socket.write_all(b"cd").unwrap();
            finish(&socket);
        });
        // The client timeout applies to each blocking read, not the whole film.
        let mut reply = Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(500))
            .build()
            .unwrap()
            .get(url)
            .send()
            .unwrap();
        let mut bytes = [0; 4];
        reply.read_exact(&mut bytes[..2]).unwrap();
        assert!(read_timed_out(&reply.read(&mut bytes[2..]).unwrap_err()));
        resume.send(()).unwrap();
        reply.read_exact(&mut bytes[2..]).unwrap();
        assert_eq!(&bytes, b"abcd");
        drop(reply);
        upstream.join().unwrap();
    }

    #[test]
    fn ambiguous_sources_are_never_combined() {
        use header::*;
        let mut h = HeaderMap::new();
        h.insert(CONTENT_LENGTH, HeaderValue::from_static("50"));
        let identified = |headers: &HeaderMap| Segment::identify(StatusCode::OK, headers).is_some();
        assert!(!identified(&h));
        h.insert(
            LAST_MODIFIED,
            HeaderValue::from_static("Wed, 21 Oct 2015 07:28:00 GMT"),
        );
        assert!(!identified(&h));
        h.insert(
            DATE,
            HeaderValue::from_static("Wed, 21 Oct 2015 07:28:03 GMT"),
        );
        assert!(!identified(&h));
        h.insert(
            DATE,
            HeaderValue::from_static("Wed, 21 Oct 2015 07:30:00 GMT"),
        );
        assert!(identified(&h));
        h.insert(ETAG, HeaderValue::from_static("W/\"v1\""));
        assert!(!identified(&h));
        h.insert(ETAG, HeaderValue::from_static("\"v1\""));
        assert!(identified(&h));
        h.append(ETAG, HeaderValue::from_static("\"v2\""));
        assert!(!identified(&h));
        h.remove(ETAG);
        h.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        assert!(!identified(&h));
        h.remove(CONTENT_ENCODING);
        for range in [
            "bytes 1-50/*",
            "bytes 9-5/20",
            "bytes 0-48/50",
            "bytes 0-49/49",
            "bytes 0-18446744073709551615/18446744073709551615",
        ] {
            h.insert(CONTENT_RANGE, HeaderValue::from_static(range));
            assert!(Segment::identify(StatusCode::PARTIAL_CONTENT, &h).is_none());
        }
    }

    #[test]
    fn close_delimited_response_signals_eof_before_waiting_for_client() {
        let (server, upstream) = mock_source(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nend\r\n0\r\n\r\n",
        );
        let listener = upstream_listener();
        let host = listener.local_addr().unwrap();
        let mut socket = TcpStream::connect(host).unwrap();
        socket.set_read_timeout(Some(WAIT)).unwrap();
        let peer = Arc::new(listener.accept().unwrap().0);
        write!(socket, "GET /stream HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let relay = Relay {
            server,
            path: PART.into(),
            host: host.to_string(),
            route: "/stream".into(),
        };
        // Keep both sockets open without ever calling finish(). Only serve()
        // can send EOF, independent of how fast Windows delivers the FIN.
        relay.serve(&Arc::downgrade(&peer)).unwrap();
        let mut client = BufReader::new(socket);
        assert!(read_headers(&mut client).starts_with("HTTP/1.1 200"));
        let mut body = [0; 3];
        client.read_exact(&mut body).unwrap();
        assert_eq!(&body, b"end");
        assert_eq!(client.read(&mut body).unwrap(), 0);
        drop(peer);
        drop(client);
        upstream.join().unwrap();
    }

    #[test]
    fn head_and_invalid_requests() {
        let (stream, upstream) = mock("HTTP/1.1 200 OK\r\nContent-Length: 600\r\n\r\n");
        let client = client();
        let url = stream.url();
        assert_eq!(
            client.get(format!("{url}/other")).send().unwrap().status(),
            404
        );
        assert_eq!(client.post(url).send().unwrap().status(), 405);
        assert_eq!(
            client
                .get(url)
                .header("host", "example.com")
                .send()
                .unwrap()
                .status(),
            400
        );
        assert_eq!(
            client
                .get(url)
                .header("range", "bytes=1-,9-")
                .send()
                .unwrap()
                .status(),
            400
        );
        let reply = client.head(url).send().unwrap();
        assert_eq!(reply.status(), 200);
        assert_eq!(reply.headers()["content-length"], "600");
        assert!(reply.bytes().unwrap().is_empty());
        assert!(upstream.join().unwrap().starts_with("head "));
    }

    #[test]
    fn does_not_relay_error_bodies_or_redirects() {
        let (stream, upstream) = mock(
            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */6\r\nContent-Length: 6\r\n\r\nsecret",
        );
        let reply = client()
            .get(stream.url())
            .header("range", "bytes=9-")
            .send()
            .unwrap();
        assert_eq!(reply.status(), 416);
        assert_eq!(reply.headers()["content-range"], "bytes */6");
        assert!(reply.bytes().unwrap().is_empty());
        upstream.join().unwrap();
        let (stream, upstream) =
            mock("HTTP/1.1 302 Found\r\nLocation: /secret\r\nContent-Length: 0\r\n\r\n");
        let reply = client().get(stream.url()).send().unwrap();
        assert_eq!(reply.status(), 502);
        assert!(!reply.headers().contains_key("location"));
        upstream.join().unwrap();
    }

    #[test]
    fn streams_before_eof_and_closes_during_a_stalled_read() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let stream = Stream::open(Server::local(&base, "dummy"), PART.into()).unwrap();
        let (tx, rx) = mpsc::channel();
        let upstream = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(WAIT)).unwrap();
            read_headers(&mut BufReader::new(&socket));
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2000000000\r\n\r\nab")
                .unwrap();
            rx.recv_timeout(WAIT).unwrap();
        });
        let url = reqwest::Url::parse(stream.url()).unwrap();
        let host = format!("127.0.0.1:{}", url.port().unwrap());
        let mut socket = TcpStream::connect(&host).unwrap();
        socket.set_read_timeout(Some(WAIT)).unwrap();
        write!(
            socket,
            "GET {} HTTP/1.1\r\nHost: {host}\r\n\r\n",
            url.path()
        )
        .unwrap();
        let mut reply = BufReader::new(socket);
        assert!(read_headers(&mut reply).starts_with("HTTP/1.1 200"));
        let mut first = [0; 2];
        reply.read_exact(&mut first).unwrap();
        assert_eq!(&first, b"ab");
        drop(stream);
        match reply.read(&mut first) {
            Ok(0) => {}
            Err(error) if error.kind() == io::ErrorKind::ConnectionReset => {}
            other => panic!("expected a closed socket, got {other:?}"),
        }
        tx.send(()).unwrap();
        upstream.join().unwrap();
    }
}
