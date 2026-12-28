//! Plex's progressive HTTP mode. Only the MKV byte stream reaches libmpv.
//! Seek at startup on the server. Player timestamps start at zero, so the
//! caller adds the original offset when reporting the playback timeline.
use crate::{
    server::{self, Server},
    stream::{finish, parse, reject},
};
use reqwest::{Method, StatusCode, blocking::RequestBuilder};
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    sync::{Arc, Mutex, Weak},
    thread::{self, JoinHandle},
    time::Duration,
};
use uuid::Uuid;

const START: &str = "/video/:/transcode/universal/start.mkv";
const STOP: &str = "/video/:/transcode/universal/stop";
const PROFILE: &str = concat!(
    "add-transcode-target(type=videoProfile&context=streaming&protocol=http",
    "&container=mkv&videoCodec=h264&audioCodec=aac&subtitleCodec=srt&replace=true)"
);
const LOCAL_ERROR: &str = "Impossible d’ouvrir le relais de conversion local.";
const MKV: [u8; 4] = [0x1a, 0x45, 0xdf, 0xa3];
const HEADERS: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: video/x-matroska\r\n\
    Accept-Ranges: none\r\nTransfer-Encoding: chunked\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n";

enum Source {
    Video { id: u64, bitrate: u32, offset: u64 },
    Live(Uuid),
}

struct Session {
    server: Server,
    id: String,
}

impl Session {
    fn request(&self, endpoint: &str) -> Result<RequestBuilder, String> {
        // Same identifier for new and legacy PMS session parameter names.
        Ok(self
            .server
            .request(Method::GET, endpoint)?
            .header("X-Plex-Session-Identifier", &self.id)
            .query(&[("transcodeSessionId", &self.id), ("session", &self.id)]))
    }

    fn start(&self, source: Source) -> Result<RequestBuilder, String> {
        let request = self
            .request(START)?
            .header("X-Plex-Client-Profile-Name", "generic")
            .header("X-Plex-Client-Profile-Extra", PROFILE)
            .header("Accept-Encoding", "identity")
            .query(&[("protocol", "http"), ("directPlay", "0"), ("copyts", "0")]);
        Ok(match source {
            Source::Video {
                id,
                bitrate,
                offset,
            } => {
                let rate = bitrate.to_string();
                let time = format!("{}.{:03}", offset / 1000, offset % 1000);
                let resolution = if bitrate == 2000 {
                    "1280x720"
                } else {
                    "1920x1080"
                };
                request.query(&[
                    ("path", format!("/library/metadata/{id}").as_str()),
                    ("offset", &time),
                    ("directStream", "0"),
                    ("directStreamAudio", "0"),
                    ("mediaIndex", "-1"),
                    ("partIndex", "-1"),
                    ("videoBitrate", &rate),
                    ("maxVideoBitrate", &rate),
                    ("videoResolution", resolution),
                    ("subtitles", "embedded"),
                    ("advancedSubtitles", "text"),
                ])
            }
            Source::Live(uuid) => request.query(&[
                ("path", format!("/livetv/sessions/{uuid}").as_str()),
                ("mediaIndex", "0"),
                ("partIndex", "0"),
                ("directStream", "1"),
                ("directStreamAudio", "1"),
                ("subtitles", "none"),
            ]),
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Some PMS versions release a progressive session on disconnect,
        // others also accept the explicit stop. Never stop another client.
        if let Ok(request) = self.request(STOP) {
            // A sleeping NAS must not delay closing the window or playing
            // the next item. The request keeps the HTTP client alive.
            let _ = thread::Builder::new()
                .name("fin-conversion".into())
                .spawn(move || {
                    let _ = request.timeout(Duration::from_secs(3)).send();
                });
        }
    }
}

#[derive(Default)]
struct Local {
    stopped: bool,
    socket: Option<Arc<TcpStream>>,
}

pub struct Transcode {
    session: Session,
    url: String,
    local: Arc<Mutex<Local>>,
    worker: JoinHandle<()>,
}

pub fn open(server: Server, id: &str, bitrate: u32, offset: u64) -> Result<Transcode, String> {
    if !matches!(bitrate, 2000 | 4000 | 8000) {
        return Err("Choisis un débit de 2, 4 ou 8 Mbit/s.".into());
    }
    let id = id
        .parse::<u64>()
        .ok()
        .filter(|&value| value != 0 && value.to_string() == id)
        .ok_or("Identifiant vidéo Plex invalide.")?;
    begin(
        server,
        Source::Video {
            id,
            bitrate,
            offset,
        },
    )
}

/// The DVR tune endpoint returns the session UUID in Metadata[0].Media[0].uuid.
pub fn open_live(server: Server, uuid: &str) -> Result<Transcode, String> {
    let session = Uuid::try_parse(uuid)
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or("Session TV Plex invalide.")?;
    begin(server, Source::Live(session))
}

fn begin(server: Server, source: Source) -> Result<Transcode, String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| LOCAL_ERROR)?;
    listener.set_nonblocking(true).map_err(|_| LOCAL_ERROR)?;
    let host = listener.local_addr().map_err(|_| LOCAL_ERROR)?.to_string();
    let route = format!("/{}.mkv", Uuid::new_v4());
    let url = format!("http://{host}{route}");
    let session = Session {
        server,
        id: Uuid::new_v4().to_string(),
    };
    // Exactly one upstream request, even if libmpv first probes with HEAD.
    // No whole-request timeout. The server client limits each individual read.
    let mut response = server::checked(session.start(source)?.send())?;
    let mut magic = [0; 4];
    if response.read_exact(&mut magic).is_err() || magic != MKV {
        return Err(
            "Le serveur Plex n’a pas fourni de flux MKV. Vérifie le transcodage sur ce serveur."
                .into(),
        );
    }
    let local = Arc::new(Mutex::new(Local::default()));
    let state = Arc::clone(&local);
    let worker = thread::Builder::new()
        .name("conversion-plex".into())
        .spawn(move || {
            let _ = serve(
                listener,
                &host,
                &route,
                &state,
                magic.as_slice().chain(response),
            );
        })
        .map_err(|_| LOCAL_ERROR)?;
    Ok(Transcode {
        session,
        url,
        local,
        worker,
    })
}

impl Transcode {
    pub fn url(&self) -> &str {
        &self.url
    }
    pub fn session_id(&self) -> &str {
        &self.session.id
    }
}

impl Drop for Transcode {
    fn drop(&mut self) {
        let mut state = self.local.lock().unwrap_or_else(|e| e.into_inner());
        state.stopped = true;
        if let Some(socket) = state.socket.take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
        // Do not block on a stalled upstream read. Dropping session sends stop,
        // and the worker cannot obtain the local socket again.
        self.worker.thread().unpark();
    }
}

fn serve(
    listener: TcpListener,
    host: &str,
    route: &str,
    local: &Mutex<Local>,
    response: impl Read,
) -> io::Result<()> {
    loop {
        if local.lock().unwrap_or_else(|e| e.into_inner()).stopped {
            return Ok(());
        }
        let (socket, _) = match listener.accept() {
            Ok(client) => client,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::park_timeout(Duration::from_millis(15));
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        socket.set_nonblocking(false)?;
        let socket = Arc::new(socket);
        {
            let mut state = local.lock().unwrap_or_else(|e| e.into_inner());
            if state.stopped {
                return Ok(());
            }
            state.socket = Some(Arc::clone(&socket));
        }
        let result = match parse(&socket, host, route) {
            Err(status) => reject(&socket, status),
            Ok((Method::HEAD, _)) => (&*socket).write_all(HEADERS),
            // A progressive stream is not a byte-addressable file. Some
            // readers send an open or bounded range starting at zero on
            // their first request. Respond with the whole stream and 200.
            Ok((_, Some(range))) if !range.starts_with("bytes=0-") => {
                reject(&socket, StatusCode::RANGE_NOT_SATISFIABLE)
            }
            Ok(_) => {
                drop(listener);
                let peer = Arc::downgrade(&socket);
                drop(socket);
                let result = forward(&peer, response);
                let socket = local
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .socket
                    .take();
                if result.is_ok()
                    && let Some(socket) = socket
                {
                    finish(&socket);
                }
                return result;
            }
        };
        if result.is_ok() {
            finish(&socket);
        }
        local.lock().unwrap_or_else(|e| e.into_inner()).socket = None;
    }
}

fn forward(peer: &Weak<TcpStream>, mut response: impl Read) -> io::Result<()> {
    let local = || peer.upgrade().ok_or(io::ErrorKind::BrokenPipe);
    (&*local()?).write_all(HEADERS)?;
    // One bounded buffer for the HTTP chunk size, payload and final CRLF.
    let mut chunk = [0; 8 + 65536 + 2];
    loop {
        let n = response.read(&mut chunk[8..8 + 65536])?;
        if n == 0 {
            return (&*local()?).write_all(b"0\r\n\r\n");
        }
        write!(&mut chunk[..8], "{n:06x}\r\n")?;
        chunk[8 + n..10 + n].copy_from_slice(b"\r\n");
        (&*local()?).write_all(&chunk[..10 + n])?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::blocking::Client;
    use std::{
        collections::HashMap,
        io::{BufRead, BufReader},
        sync::mpsc,
        time::Instant,
    };
    use url::Url;

    fn client() -> Client {
        Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
    }

    fn incoming(listener: &TcpListener) -> (TcpStream, String) {
        listener.set_nonblocking(true).unwrap();
        let start = Instant::now();
        let socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e)
                    if e.kind() == io::ErrorKind::WouldBlock
                        && start.elapsed() < Duration::from_secs(5) =>
                {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("missing Plex request: {e}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&socket);
        let mut request = String::new();
        while !request.ends_with("\r\n\r\n") {
            assert!(reader.read_line(&mut request).unwrap() > 0);
        }
        (socket, request)
    }

    // The test server only accepts the start and stop requests. A HEAD probe
    // or a rejected range on the local side must not start another encoder.
    fn mock(bytes: Vec<u8>) -> (Server, JoinHandle<(String, String)>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = Server::local(&base, "fictional");
        let worker = thread::spawn(move || {
            let reply = |body: &[u8]| {
                let (mut socket, request) = incoming(&listener);
                write!(socket, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\nX-Plex-Token: fictional\r\n\r\n", body.len()).unwrap();
                socket.write_all(body).unwrap();
                finish(&socket);
                request
            };
            (reply(&bytes), reply(&[]))
        });
        (server, worker)
    }

    fn parameters(request: &str, endpoint: &str, session: &str) -> HashMap<String, String> {
        let raw = request.split_ascii_whitespace().nth(1).unwrap();
        let url = Url::parse(&format!("http://example.com{raw}")).unwrap();
        assert_eq!(url.path(), endpoint);
        assert!(!raw.contains("fictional"));
        let headers = request.to_ascii_lowercase();
        assert!(headers.contains("x-plex-token: fictional\r\n"));
        assert!(headers.contains(&format!("x-plex-session-identifier: {session}\r\n")));
        let args: HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(args["session"], session);
        assert_eq!(args["transcodeSessionId"], session);
        args
    }

    #[test]
    fn progressive_mkv_has_one_private_stream_and_one_stop() {
        let mut bytes = MKV.to_vec();
        bytes.extend((0..175_000).map(|i| (i % 251) as u8));
        let (server, calls) = mock(bytes.clone());
        let stream = open(server, "258", 4000, 90_508).unwrap();
        let session = stream.session_id().to_owned();
        assert!(Uuid::parse_str(&session).is_ok());
        let url = stream.url();
        assert!(url.starts_with("http://127.0.0.1:"));
        assert!(!url.contains("fictional") && !url.contains(&session) && !url.contains('?'));
        let client = client();
        assert_eq!(client.head(url).send().unwrap().status(), 200);
        assert_eq!(
            client.get(format!("{url}?other")).send().unwrap().status(),
            404
        );
        assert_eq!(
            client
                .get(url)
                .header("Range", "bytes=5-")
                .send()
                .unwrap()
                .status(),
            416
        );
        let reply = client.get(url).header("Range", "bytes=0-").send().unwrap();
        assert_eq!(reply.status(), 200);
        assert_eq!(reply.headers()["accept-ranges"], "none");
        assert!(!reply.headers().contains_key("X-Plex-Token"));
        assert_eq!(reply.bytes().unwrap().as_ref(), bytes);
        drop(stream);
        let (start, stop) = calls.join().unwrap();
        let args = parameters(&start, START, &session);
        assert_eq!(args["path"], "/library/metadata/258");
        assert_eq!(args["protocol"], "http");
        assert_eq!(args["offset"], "90.508");
        assert_eq!(args["maxVideoBitrate"], "4000");
        assert_eq!(args["videoBitrate"], "4000");
        assert_eq!(args["directPlay"], "0");
        assert_eq!(args["directStream"], "0");
        assert!(start.contains(PROFILE));
        parameters(&stop, STOP, &session);
    }

    #[test]
    fn live_uses_the_tuned_dvr_id_but_releases_only_its_transcode() {
        let uuid = Uuid::new_v4().to_string();
        let (server, calls) = mock(MKV.to_vec());
        let stream = open_live(server, &uuid).unwrap();
        let session = stream.session_id().to_owned();
        assert_ne!(session, uuid);
        drop(stream);
        let (start, stop) = calls.join().unwrap();
        let args = parameters(&start, START, &session);
        assert_eq!(args["path"], format!("/livetv/sessions/{uuid}"));
        assert!(!args.contains_key("offset"));
        assert!(!stop.contains(&uuid));
        parameters(&stop, STOP, &session);
    }

    #[test]
    fn shutdown_does_not_wait_for_a_stalled_encoder_or_stop_response() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = Server::local(&base, "fictional");
        let (release, hold) = mpsc::channel();
        let (notify, stop_sent) = mpsc::channel();
        let worker = thread::spawn(move || {
            let (mut media, _) = incoming(&listener);
            media
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000000\r\n\r\n")
                .unwrap();
            media.write_all(&MKV).unwrap();
            let (_stop, request) = incoming(&listener);
            notify.send(request).unwrap();
            // No media payload and no reply to the stop request until after drop.
            hold.recv_timeout(Duration::from_secs(5)).unwrap();
        });
        let stream = open(server, "53", 8000, 4000).unwrap();
        let session = stream.session_id().to_owned();
        let mut response = client().get(stream.url()).send().unwrap();
        let mut first = [0; 4];
        response.read_exact(&mut first).unwrap();
        assert_eq!(first, MKV);
        let now = Instant::now();
        drop(stream);
        assert!(now.elapsed() < Duration::from_secs(1));
        let request = stop_sent.recv_timeout(Duration::from_secs(3)).unwrap();
        parameters(&request, STOP, &session);
        assert!(response.read_exact(&mut first).is_err());
        release.send(()).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn a_playlist_is_never_passed_to_the_player() {
        let (server, calls) = mock(b"#EXTM3U\nhttps://example.com/stream.ts".to_vec());
        assert!(open(server, "22", 2000, 0).is_err());
        let (start, stop) = calls.join().unwrap();
        assert!(start.contains("videoResolution=1280x720"));
        assert!(stop.starts_with(&format!("GET {STOP}?")));
    }

    #[test]
    fn arbitrary_sources_and_quality_values_are_rejected() {
        let server = Server::local("http://127.0.0.1:1", "fictional");
        for id in ["0", "-1", "1/../../2", "2?x=3", "https://example.com"] {
            assert!(open(server.clone(), id, 2000, 0).is_err());
            assert!(open_live(server.clone(), id).is_err());
        }
        assert!(open(server, "22", 9999, 0).is_err());
    }

    #[test]
    #[ignore = "Requires ffmpeg.exe. Generates silent MKV in memory. No Plex account or UI."]
    fn ffmpeg_decodes_progressive_loopback() {
        use std::{os::windows::process::CommandExt, process::Command};
        let run = |args: &[&str]| {
            let result = Command::new("ffmpeg.exe")
                .creation_flags(0x08000000)
                .args(["-nostdin", "-hide_banner", "-loglevel", "error"])
                .args(args)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            result.stdout
        };
        let mkv = run(&[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=128x72:rate=12",
            "-t",
            "1",
            "-c:v",
            "libx264",
            "-an",
            "-f",
            "matroska",
            "pipe:1",
        ]);
        let (server, calls) = mock(mkv);
        let stream = open(server, "39", 8000, 0).unwrap();
        let pixels = run(&[
            "-i",
            stream.url(),
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        assert_eq!(pixels.len(), 128 * 72 * 3 * 12);
        drop(stream);
        calls.join().unwrap();
    }
}
