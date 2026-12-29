//! One short-lived loopback URL per playback. Only Rust talks to Plex.
use crate::{
    library::valid_part_path,
    relay::{Listener, Signal},
    server::Server,
};
use reqwest::{Method, StatusCode, header};
use std::{
    io::{self, Read, Write},
    net::{Shutdown, TcpStream},
    sync::{Arc, Weak},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use uuid::Uuid;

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
            loop {
                let n = response.read(&mut chunk)?;
                if n == 0 {
                    break;
                }
                (&*local()?).write_all(&chunk[..n])?;
            }
        }
        Ok(())
    }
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

    fn mock(reply: &'static str) -> (Stream, JoinHandle<String>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let stream = Stream::open(Server::local(&base, "fictional"), PART.into()).unwrap();
        let worker = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(WAIT)).unwrap();
            let request = read_headers(&mut BufReader::new(&socket));
            let reply = reply.replacen("\r\n", "\r\nConnection: close\r\n", 1);
            socket.write_all(reply.as_bytes()).unwrap();
            finish(&socket);
            request.to_ascii_lowercase()
        });
        (stream, worker)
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
