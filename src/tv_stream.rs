//! Live, unencrypted HLS from the catalogue or a personal TNT list. Only Rust sees the
//! broadcaster's playlist and temporary URLs. mpv receives a single TS stream.
use crate::{
    relay::{Listener, Signal},
    stream,
    tv_channels::{CDN_HOSTS, CHANNELS, Channel},
};
use reqwest::{Method, StatusCode, blocking::Client, redirect};
use std::{
    io::{ErrorKind, Read, Write},
    net::TcpStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use url::Url;
use uuid::Uuid;

const PLAYLIST_LIMIT: u64 = 512 * 1024;
const SEGMENT_LIMIT: u64 = 24 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(100);
const HEADER: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";

pub struct TvStream {
    url: String,
    stop: Arc<Signal>,
}

impl TvStream {
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for TvStream {
    fn drop(&mut self) {
        // A slow CDN must never delay opening the next channel. In-flight
        // requests are bounded and the worker checks the signal before each I/O.
        self.stop.stop();
    }
}

pub(crate) fn allowed(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.fragment().is_none()
        && url.domain().is_some_and(|host| {
            host.ends_with(".vedge.infomaniak.com")
                || host.ends_with(".bct.nextradiotv.com")
                || host.ends_with(".eu.cdn-redge.media")
                || CDN_HOSTS.contains(&host)
                || CHANNELS.iter().any(|c| {
                    c.url
                        .strip_prefix("https://")
                        .and_then(|s| s.split_once('/'))
                        .is_some_and(|(source, _)| source == host)
                })
        })
}

fn resolve(base: &Url, link: &str) -> Option<Url> {
    base.join(link).ok().filter(allowed)
}

struct Live {
    first: u64,
    segments: Vec<Url>,
    interval: Duration,
}

impl Live {
    fn pending(&self, next: u64) -> impl Iterator<Item = (u64, &Url)> {
        let offset = next.saturating_sub(self.first) as usize;
        self.segments
            .iter()
            .enumerate()
            .skip(offset)
            .map(|(i, segment)| (self.first + i as u64, segment))
    }
}

enum Playlist {
    Master(Vec<Variant>),
    Media(Live),
}

struct Variant {
    url: Url,
    rate: u64,
    avc: bool,
}

// Only unquoted numeric attributes are needed. Do not treat AVERAGE-BANDWIDTH
// as BANDWIDTH or an I-frame playlist as a full video rendition.
fn bandwidth(attrs: &str) -> Option<u64> {
    attrs
        .split(',')
        .find_map(|pair| pair.trim().strip_prefix("BANDWIDTH=")?.parse().ok())
}

fn parse(base: &Url, body: &str) -> Option<Playlist> {
    let mut lines = body
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if lines.next()? != "#EXTM3U" {
        return None;
    }
    let mut variant = None;
    let mut variants = Vec::new();
    let mut duration = None;
    let mut sequence = 0u64;
    let mut segments = Vec::new();
    let mut segment = false;
    for line in lines {
        if let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            variant = Some((bandwidth(attrs)?, attrs.contains("avc1.")));
        } else if let Some(value) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            sequence = value.parse().ok()?;
        } else if let Some(value) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            duration = Some(value.parse::<u64>().ok()?.clamp(1, 16));
        } else if line.starts_with("#EXTINF:") {
            segment = true;
        } else if line.starts_with("#EXT-X-KEY:") && line != "#EXT-X-KEY:METHOD=NONE"
            || line.starts_with("#EXT-X-SESSION-KEY:")
            || line.starts_with("#EXT-X-MAP:")
            || line.starts_with("#EXT-X-BYTERANGE:")
            || line == "#EXT-X-ENDLIST"
        {
            return None;
        } else if !line.starts_with('#') {
            if let Some((rate, avc)) = variant.take() {
                if let Some(url) = resolve(base, line) {
                    variants.push(Variant { url, rate, avc });
                }
            } else if segment && segments.len() < 2048 {
                segments.push(resolve(base, line)?);
                segment = false;
            } else {
                return None;
            }
        }
    }
    if segments.is_empty() {
        variants.sort_by_key(|v| std::cmp::Reverse(v.rate));
        return (!variants.is_empty()).then_some(Playlist::Master(variants));
    }
    sequence.checked_add(segments.len() as u64)?;
    Some(Playlist::Media(Live {
        first: sequence,
        segments,
        interval: Duration::from_millis(duration? * 500),
    }))
}

struct Source {
    client: Client,
    stop: Arc<Signal>,
}

impl Source {
    fn new(stop: Arc<Signal>) -> Option<Self> {
        // Separate client, no Plex headers, credentials, cookies or referrer.
        let client = Client::builder()
            .https_only(true)
            .no_proxy()
            .referer(false)
            .redirect(redirect::Policy::custom(|attempt| {
                if attempt.previous().len() < 5 && allowed(attempt.url()) {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12))
            .build()
            .ok()?;
        Some(Self { client, stop })
    }

    fn fetch(&self, url: &Url, limit: u64) -> Option<(Url, Vec<u8>)> {
        if self.stop.is_stopped() || !allowed(url) {
            return None;
        }
        let response = self.client.get(url.clone()).send().ok()?;
        if response.status() != StatusCode::OK
            || response.content_length().is_some_and(|n| n > limit)
        {
            return None;
        }
        let final_url = response.url().clone();
        let mut bytes = Vec::new();
        let mut body = response.take(limit + 1);
        let mut chunk = [0; 32 * 1024];
        while !self.stop.is_stopped() {
            let n = body.read(&mut chunk).ok()?;
            if n == 0 {
                return (bytes.len() as u64 <= limit).then_some((final_url, bytes));
            }
            bytes.extend_from_slice(&chunk[..n]);
        }
        None
    }

    fn playlist(&self, url: &Url) -> Option<Playlist> {
        let (base, bytes) = self.fetch(url, PLAYLIST_LIMIT)?;
        parse(&base, std::str::from_utf8(&bytes).ok()?)
    }

    fn start(&self, url: Url, check_avc: bool) -> Option<(Url, Live, Vec<u8>)> {
        let mut current = url;
        for _ in 0..3 {
            let variants = match self.playlist(&current)? {
                Playlist::Media(live) => {
                    let index = live.segments.len().saturating_sub(2);
                    let first = self.retry_segment(&live.segments[index])?;
                    return Some((current, live, first));
                }
                Playlist::Master(variants) => variants,
            };
            if !check_avc || variants.len() == 1 {
                current = variants.into_iter().next()?.url;
                continue;
            }
            // Some live AVC renditions omit the parameter sets needed to
            // start mid-programme. Try lower rates before opening the relay.
            for v in variants.into_iter().take(5) {
                let Some(Playlist::Media(live)) = self.playlist(&v.url) else {
                    continue;
                };
                let index = live.segments.len().saturating_sub(2);
                let Some(first) = self.retry_segment(&live.segments[index]) else {
                    continue;
                };
                if !v.avc || avc_parameters(&first) {
                    return Some((v.url, live, first));
                }
            }
            return None;
        }
        None
    }

    fn segment(&self, url: &Url) -> Option<Vec<u8>> {
        let (_, bytes) = self.fetch(url, SEGMENT_LIMIT)?;
        valid_ts(&bytes).then_some(bytes)
    }

    fn retry_segment(&self, url: &Url) -> Option<Vec<u8>> {
        self.segment(url).or_else(|| {
            self.wait(Duration::from_millis(350))?;
            self.segment(url)
        })
    }

    fn wait(&self, delay: Duration) -> Option<()> {
        let until = Instant::now() + delay;
        while !self.stop.is_stopped() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Some(());
            }
            thread::sleep(left.min(POLL));
        }
        None
    }

    fn serve(&self, mut socket: TcpStream, url: Url, mut live: Live, mut next: u64) -> Option<()> {
        let mut last_packet = Instant::now();
        let mut missing = None;
        loop {
            // Sequence numbers, unlike signed URLs, survive playlist refreshes.
            // A pause or slow connection can let the live window move past us.
            for (number, segment) in live.pending(next) {
                let Some(data) = self.retry_segment(segment) else {
                    if self.stop.is_stopped() || last_packet.elapsed() > Duration::from_secs(40) {
                        return None;
                    }
                    // Retry with fresh signed links before stepping over a hole.
                    if missing == Some(number)
                        && number + 1 < live.first + live.segments.len() as u64
                    {
                        next = number + 1;
                        continue;
                    }
                    missing = Some(number);
                    break;
                };
                missing = None;
                send(&mut socket, &data, &self.stop)?;
                next = number + 1;
                last_packet = Instant::now();
            }
            loop {
                self.wait(live.interval)?;
                if last_packet.elapsed() > Duration::from_secs(40) {
                    return None;
                }
                if let Some(Playlist::Media(refreshed)) = self.playlist(&url) {
                    live = refreshed;
                    break;
                }
            }
        }
    }
}

fn valid_ts(bytes: &[u8]) -> bool {
    let (packets, tail) = bytes.as_chunks::<188>();
    packets.len() >= 3
        && tail.is_empty()
        && packets
            .iter()
            .all(|packet| packet[0] == 0x47 && packet[3] & 0xc0 == 0)
}

// Look for Annex B SPS and PPS NAL units. The two reference bits vary by encoder.
fn avc_parameters(bytes: &[u8]) -> bool {
    let mut sps = false;
    for window in bytes.windows(4) {
        if window[..3] == [0, 0, 1] && window[3] & 0xe0 != 0 && window[3] < 128 {
            match window[3] & 31 {
                7 => sps = true,
                8 if sps => return true,
                _ => {}
            }
        }
    }
    false
}

// mpv can stop reading for as long as a live channel is paused. Wait for
// buffer space without replaying bytes or blocking cancellation.
fn send(socket: &mut impl Write, mut data: &[u8], stop: &Signal) -> Option<()> {
    while !data.is_empty() {
        if stop.is_stopped() {
            return None;
        }
        match socket.write(data) {
            Ok(0) => return None,
            Ok(n) => data = &data[n..],
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                ) => {}
            Err(_) => return None,
        }
    }
    Some(())
}

fn connect(mut listener: Listener, host: &str, route: &str) -> Option<TcpStream> {
    while let Ok(Some(mut socket)) = listener.accept(|| {}) {
        socket
            .set_write_timeout(Some(Duration::from_secs(1)))
            .ok()?;
        match stream::parse(&socket, host, route) {
            Ok((Method::HEAD, _)) => {
                let _ = socket.write_all(HEADER);
            }
            Ok((Method::GET, _)) => return Some(socket),
            Err(status) => {
                let _ = stream::reject(&socket, status);
            }
            _ => {}
        }
        stream::finish(&socket);
    }
    None
}

pub fn open(channel: &Channel, stop: &AtomicBool) -> Result<TvStream, String> {
    let failure = || "Direct indisponible. Réessayez ou choisissez une autre chaîne.".to_owned();
    let address = Url::parse(&channel.url)
        .ok()
        .filter(allowed)
        .ok_or_else(failure)?;
    let (listener, host, signal) = Listener::bind().map_err(|_| failure())?;
    let route = format!("/{}.ts", Uuid::new_v4());
    let relay = TvStream {
        url: format!("http://{host}{route}"),
        stop: signal.clone(),
    };
    let (ready, rx) = mpsc::sync_channel(1);
    let check_avc = channel.group == "TNT";
    thread::Builder::new()
        .name("direct-hls".into())
        .spawn(move || {
            let source = Source::new(signal)?;
            let (url, live, first) = source.start(address, check_avc)?;
            let index = live.segments.len().saturating_sub(2);
            ready.send(()).ok()?;
            let mut socket = connect(listener, &host, &route)?;
            socket.write_all(HEADER).ok()?;
            send(&mut socket, &first, &source.stop)?;
            drop(first);
            let next = live.first + index as u64 + 1;
            source.serve(socket, url, live, next)
        })
        .map_err(|_| failure())?;
    while !stop.load(Ordering::Acquire) {
        match rx.recv_timeout(POLL) {
            Ok(()) => return Ok(relay),
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(failure()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    Err("Lecture interrompue.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse(&CHANNELS[0].url).unwrap()
    }

    #[test]
    fn redirects_and_media_uris_stay_on_catalogue_https_hosts() {
        for channel in CHANNELS {
            assert!(
                allowed(&Url::parse(&channel.url).unwrap()),
                "{}",
                channel.id
            );
        }
        for uri in [
            "http://127.0.0.1:32400/library",
            "//[::1]/private",
            "file:///local",
            "https://notvedge.infomaniak.com/1",
            "https://invalid.example/",
            "https://edge.vedge.infomaniak.com.evil.example/",
            "https://a@edge.vedge.infomaniak.com/",
            "https://edge.vedge.infomaniak.com:9443/",
            "local#fragment",
        ] {
            assert!(resolve(&base(), uri).is_none());
        }
    }

    #[test]
    fn master_selects_best_allowed_video_and_retains_query() {
        let text = "\u{feff}#EXTM3U\r\n#EXT-X-STREAM-INF:BANDWIDTH=200\nlow.m3u8\n\
                    #EXT-X-STREAM-INF:CODECS=\"avc1,mp4a\",AVERAGE-BANDWIDTH=100,BANDWIDTH=400\n../hi.m3u8?a=1\n\
                    #EXT-X-STREAM-INF:BANDWIDTH=800\n//invalid.example/other";
        let Some(Playlist::Master(variants)) = parse(&base(), text) else {
            panic!()
        };
        assert_eq!(variants.len(), 2);
        assert_eq!(variants[0].url, base().join("../hi.m3u8?a=1").unwrap());
        assert_eq!(variants[1].url, base().join("low.m3u8").unwrap());
    }

    #[test]
    fn startup_needs_both_avc_parameter_sets() {
        assert!(!avc_parameters(b"\0\0\x01\x67test"));
        assert!(!avc_parameters(b"\0\0\x01\x07\0\0\x01\x08"));
        assert!(avc_parameters(b"\0\0\x01\x27test\0\0\0\x01\x28"));
        assert!(avc_parameters(b"\0\0\x01\x67test\0\0\x01\x68"));
    }

    #[test]
    fn live_window_skips_already_played_sequences_and_catches_up_after_a_gap() {
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:42\n\
                    #EXTINF:6.0,\n42.ts?new\n#EXT-X-DISCONTINUITY\n#EXTINF:6,\n43.ts?new";
        let Some(Playlist::Media(live)) = parse(&base(), text) else {
            panic!()
        };
        assert_eq!(live.interval, Duration::from_secs(3));
        assert_eq!(live.pending(0).count(), 2);
        assert_eq!(
            live.pending(43).next(),
            Some((43, &base().join("43.ts?new").unwrap()))
        );
        assert_eq!(live.pending(44).count(), 0);
    }

    #[test]
    fn protected_local_or_unsupported_media_never_reaches_mpv() {
        for tag in [
            "#EXT-X-KEY:METHOD=AES-128,URI=\"secret\"",
            "#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES",
            "#EXT-X-MAP:URI=\"init.mp4\"",
            "#EXT-X-BYTERANGE:123@456",
            "#EXT-X-ENDLIST",
            "#EXT-X-MEDIA-SEQUENCE:18446744073709551615",
        ] {
            let body = format!("#EXTM3U\n#EXT-X-TARGETDURATION:4\n{tag}\n#EXTINF:4,\nchunk.ts");
            assert!(parse(&base(), &body).is_none());
        }
        assert!(
            parse(
                &base(),
                "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\nfile:///local"
            )
            .is_none()
        );
        assert!(!valid_ts(b"#EXTM3U\nhttp://localhost"));
        let mut packets = [0; 188 * 3];
        for chunk in packets.chunks_mut(188) {
            chunk[0] = 0x47;
        }
        assert!(valid_ts(&packets));
        packets[3] = 0x80;
        assert!(!valid_ts(&packets));
        packets[3] = 0;
        packets[188] = 0;
        assert!(!valid_ts(&packets));
    }

    #[test]
    fn pause_resumes_at_the_next_byte_and_shutdown_interrupts_writes() {
        #[derive(Default)]
        struct Sink {
            data: Vec<u8>,
            blocked: bool,
        }
        impl Write for Sink {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                if self.data.len() == 1 && !self.blocked {
                    self.blocked = true;
                    return Err(ErrorKind::TimedOut.into());
                }
                self.data.push(data[0]);
                Ok(1)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let (_listener, _, stop) = Listener::bind().unwrap();
        let mut writer = Sink::default();
        send(&mut writer, b"abc", &stop).unwrap();
        assert!(writer.blocked);
        stop.stop();
        assert!(send(&mut writer, b"d", &stop).is_none());
        assert_eq!(writer.data, b"abc");
    }

    #[test]
    fn unauthorised_loopback_clients_do_not_consume_the_live_stream() {
        use std::io::{BufRead, BufReader};
        let (listener, host, stop) = Listener::bind().unwrap();
        let addr = host.clone();
        let worker = thread::spawn(move || connect(listener, &addr, "/test.ts"));
        for (request, status) in [("GET /other", "404"), ("HEAD /test.ts", "200")] {
            let mut socket = TcpStream::connect(&host).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            write!(socket, "{request} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
            let mut data = String::new();
            BufReader::new(socket).read_line(&mut data).unwrap();
            assert!(
                data.starts_with(&format!("HTTP/1.1 {status}")),
                "{request}: {data:?}"
            );
        }
        let mut socket = TcpStream::connect(&host).unwrap();
        write!(socket, "GET /test.ts HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let remote = worker.join().unwrap().unwrap();
        assert_eq!(remote.peer_addr().unwrap(), socket.local_addr().unwrap());
        stop.stop();
    }
}
