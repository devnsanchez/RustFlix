//! Exercise the actual service, loopback relay, libmpv, timeline and queue together.
use crate::{
    app::{Service, Source, Update, View},
    player::PlaybackOptions,
    queue::Queue,
    server::Server,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowThreadProcessId, IsWindowVisible,
};

fn silence() -> Vec<u8> {
    // Two seconds of signed 16-bit mono silence at 44100 Hz.
    let bytes = 176400_u32;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + bytes).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(44100_u32.to_le_bytes());
    wav.extend(88200_u32.to_le_bytes());
    wav.extend(2_u16.to_le_bytes());
    wav.extend(16_u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(bytes.to_le_bytes());
    wav.resize(44 + bytes as usize, 0);
    wav
}

#[derive(Debug)]
struct Progress {
    session: String,
    id: u64,
    state: String,
    time: u64,
    duration: u64,
}

#[derive(Default)]
struct Trace {
    titles: Vec<(String, bool)>,
    files: Vec<String>,
    timeline: Vec<Progress>,
    windows: Vec<usize>,
}

fn episode(index: u64) -> Value {
    let id = (20 + index).to_string();
    json!({
        "type":"episode", "ratingKey":id, "title":format!("Partie {index}"),
        "parentRatingKey":"20", "grandparentRatingKey":"19", "grandparentTitle":"Horizon",
        "parentIndex":1, "index":index, "duration":2000,
        "Media":[{"Part":[{"key":format!("/library/parts/{id}/file.mp4"),"duration":2000}]}]
    })
}

fn metadata(id: &str) -> String {
    let rows = match id {
        "19/children" => {
            json!([{"type":"season","ratingKey":"20","parentRatingKey":"19","index":1}])
        }
        "20/children" => json!([episode(1), episode(2), episode(3)]),
        "22" => json!([episode(2)]),
        "23" => json!([episode(3)]),
        _ => {
            let media = match id {
                "12" | "13" => {
                    json!({"Part":[{"key":format!("/library/parts/{id}/file.wav")}]})
                }
                "14" => json!({"duration":4000,"Part":[
                    {"key":"/library/parts/41/file.wav","duration":2000},
                    {"key":"/library/parts/42/file.wav","duration":2000}
                ]}),
                _ => panic!("Unexpected metadata ID {id}"),
            };
            json!([{"type":"track","ratingKey":id,"Media":[media]}])
        }
    };
    json!({"MediaContainer":{"Metadata":rows}}).to_string()
}

fn visible_player(title: &str) -> usize {
    let caption: Vec<u16> = format!("{title} — RustFlix\0").encode_utf16().collect();
    let since = Instant::now();
    while since.elapsed() < Duration::from_secs(8) {
        let mut pid = 0;
        // SAFETY: caption is NUL-terminated, and pid is a valid, writable DWORD.
        // Observe only the test process. No window messages or input are sent.
        unsafe {
            let hwnd = FindWindowW(std::ptr::null(), caption.as_ptr());
            if !hwnd.is_null()
                && GetWindowThreadProcessId(hwnd, &mut pid) != 0
                && pid == std::process::id()
                && IsWindowVisible(hwnd) != 0
            {
                eprintln!("{title}: HWND {hwnd:p}");
                return hwnd as usize;
            }
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("No visible native player for {title}");
}

fn play(queue: Queue, video: Option<Vec<u8>>) -> Trace {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = Server::local(&format!("http://{address}"), "fictif");
    let observe_windows = video.is_some();
    let mock = thread::spawn(move || {
        let clip = video.unwrap_or_else(silence);
        let mut trace = Trace::default();
        for stream in listener.incoming() {
            let mut socket = stream.unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let req: Vec<_> = BufReader::new(&socket)
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .collect();
            if req[0] == "DONE" {
                break;
            }
            let url = req[0].split_whitespace().nth(1).unwrap();
            assert!(
                req.iter()
                    .any(|h| h.eq_ignore_ascii_case("x-plex-token: fictif"))
            );
            eprintln!("mock requested: {url}");
            let content;
            let path = url.split('?').next().unwrap();
            let (kind, data) = if let Some(id) = path.strip_prefix("/library/metadata/") {
                content = metadata(id);
                ("application/json", content.as_bytes())
            } else if url.starts_with("/library/parts/") {
                if req[0].starts_with("GET ") {
                    trace.files.push(path.to_owned());
                }
                let mime = if path.ends_with(".mp4") {
                    "video/mp4"
                } else {
                    "audio/wav"
                };
                (mime, clip.as_slice())
            } else {
                assert!(url.starts_with("/:/timeline?"));
                let parts = url::form_urlencoded::parse(url.split_once('?').unwrap().1.as_bytes())
                    .into_owned()
                    .collect::<std::collections::HashMap<_, _>>();
                let session = req
                    .iter()
                    .filter_map(|line| line.split_once(':'))
                    .find(|(name, _)| name.eq_ignore_ascii_case("x-plex-session-identifier"))
                    .unwrap()
                    .1
                    .trim();
                assert!(!session.is_empty());
                trace.timeline.push(Progress {
                    session: session.into(),
                    id: parts["ratingKey"].parse().unwrap(),
                    state: parts["state"].clone(),
                    time: parts["time"].parse().unwrap(),
                    duration: parts["duration"].parse().unwrap(),
                });
                ("text/plain", b"OK".as_slice())
            };
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",data.len()).unwrap();
            if !req[0].starts_with("HEAD") {
                let _ = socket.write_all(data);
            }
            socket
                .set_read_timeout(Some(Duration::from_millis(750)))
                .unwrap();
            let _ = socket.read(&mut [0]);
            let _ = socket.shutdown(std::net::Shutdown::Write);
        }
        trace
    });
    let dir = std::env::current_dir()
        .unwrap()
        .join("target")
        .join("qa")
        .join(uuid::Uuid::new_v4().simple().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let service = Service::new(&dir, &Default::default()).unwrap();
    service.play(
        Source::Remote(server),
        queue,
        PlaybackOptions {
            small_cache: true,
            ..Default::default()
        },
    );
    let mut titles = vec![];
    let mut windows = vec![];
    loop {
        match service
            .rx
            .recv_timeout(Duration::from_secs(20))
            .unwrap()
            .unwrap()
        {
            Update::Playing(name, more) => {
                eprintln!("RustFlix active: {name}");
                if observe_windows {
                    windows.push(visible_player(&name));
                }
                titles.push((name, more));
            }
            Update::End(done) => {
                assert!(done);
                break;
            }
            _ => panic!("Unexpected event"),
        }
    }
    // End arrives after the reporting thread has joined. Capture every POST,
    // including any duplicate stops, instead of closing on the first stop.
    // Keep the socket open until the loopback server has read the sentinel.
    // A close immediately after write can reset the connection on Windows.
    let mut done = TcpStream::connect(address).unwrap();
    done.write_all(b"DONE\r\n\r\n").unwrap();
    let mut trace = mock.join().unwrap();
    trace.titles = titles;
    trace.windows = windows;
    trace.files.dedup(); // mpv can request the same file more than once.
    trace
}

#[test]
#[ignore = "Requires packaged libmpv. Plays two short, silent tracks."]
fn native_playback_queue() {
    let page = json!({"items":[{"kind":"track","title":"Silence A","id":"12"},{"kind":"track","title":"Silence B","id":"13"}]});
    let trace = play(Queue::page(&View::new("playlist", "Essai"), &page), None);
    assert_eq!(
        trace.titles,
        vec![
            ("Silence A".to_owned(), true),
            ("Silence B".to_owned(), false)
        ]
    );
    let mut finished = vec![];
    for event in trace.timeline.iter().filter(|e| e.state == "stopped") {
        // mpv can estimate the duration of a non-seekable WAV within a few packets.
        assert!((1900..=2100).contains(&event.duration));
        assert_eq!(event.time, event.duration);
        finished.push(event.id);
    }
    assert_eq!(finished, vec![12, 13]);
}

#[test]
#[ignore = "Requires packaged libmpv. Plays two silent parts of one four-second title."]
fn native_playback_multipart() {
    let item = json!({"kind":"track","title":"Silence AB","id":"14","duration":4000});
    let trace = play(Queue::single(&item, true), None);
    assert_eq!(trace.titles, [("Silence AB".to_owned(), false)]);
    assert_eq!(
        trace.files,
        ["/library/parts/41/file.wav", "/library/parts/42/file.wav"]
    );
    let events = &trace.timeline;
    let (end, playing) = events.split_last().expect("missing timeline");
    assert_eq!(end.state, "stopped");
    assert_eq!(end.time, 4000);
    for event in events {
        assert_eq!(event.id, 14);
        assert_eq!(event.session, end.session);
        assert_eq!(event.duration, 4000);
    }
    assert!(playing.iter().all(|e| e.state == "playing"), "{events:?}");
    assert!(playing.first().is_some_and(|e| e.time < 2000), "{events:?}");
    assert!(playing.iter().any(|e| e.time == 2000), "{events:?}");
    assert!(
        events.windows(2).all(|pair| pair[0].time <= pair[1].time),
        "{events:?}"
    );
}

#[test]
#[ignore = "Requires FFmpeg and packaged libmpv. Plays two silent episodes in the same window."]
fn native_episode_autoplay() {
    std::fs::create_dir_all("target/qa").unwrap();
    let path = format!("target/qa/episode-{}.mp4", uuid::Uuid::new_v4());
    let encode = std::process::Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-loop",
            "1",
            "-framerate",
            "12",
            "-i",
            "assets/horizon.jpg",
            "-vf",
            "scale=640:360,format=yuv420p",
            "-t",
            "2",
            "-an",
            "-c:v",
            "libx264",
            "-threads",
            "2",
            "-movflags",
            "+faststart",
            &path,
        ])
        .output()
        .unwrap();
    assert!(
        encode.status.success(),
        "{}",
        String::from_utf8_lossy(&encode.stderr)
    );
    let clip = std::fs::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();

    let item = json!({
        "kind":"episode", "id":"22", "show":"Horizon", "title":"Partie 2",
        "showId":"19", "seasonId":"20", "season":1, "episode":2, "duration":2000
    });
    let trace = play(Queue::single(&item, false), Some(clip));
    assert_eq!(trace.titles.len(), 2, "{:?}", trace.titles);
    let [(second, true), (third, false)] = trace.titles.as_slice() else {
        panic!("Incorrect next-button state: {:?}", trace.titles);
    };
    assert!(second.contains("Partie 2") && third.contains("Partie 3"));
    assert_eq!(
        trace.windows[0], trace.windows[1],
        "the player closed and reopened"
    );
    assert_eq!(
        trace.files,
        ["/library/parts/22/file.mp4", "/library/parts/23/file.mp4"]
    );
    let stops: Vec<_> = trace
        .timeline
        .iter()
        .filter(|e| e.state == "stopped")
        .collect();
    assert_eq!(stops.len(), 2, "{:?}", trace.timeline);
    assert_ne!(stops[0].session, stops[1].session);
    for (stop, id) in stops.into_iter().zip([22, 23]) {
        assert_eq!((stop.id, stop.time, stop.duration), (id, 2000, 2000));
        assert!(trace.timeline.iter().any(|e| {
            e.id == id && e.session == stop.session && e.state == "playing" && e.time < 1000
        }));
    }
}
