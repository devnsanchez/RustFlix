//! End-to-end requests against a disposable loopback HTTP listener.
//! Run with cargo test requests::. No account, external server or media required.
use crate::{
    features::{self, Edit},
    library::PAGE_SIZE,
    server::Server,
};
use chrono::{Local, TimeZone};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, ErrorKind, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    thread,
    time::Duration,
};
use url::Url;

const EPG: &str = "tv.plex.providers.epg.cloud:12";
const MEDIA: &str = "server://testmachine/com.plexapp.plugins.library/library/metadata/42";
const TOKEN: &str = "fictional-credential";
const WAIT: Duration = Duration::from_secs(5);

struct Hit {
    method: String,
    url: Url,
    headers: HashMap<String, String>,
}

impl Hit {
    fn read(socket: &TcpStream) -> Self {
        socket.set_read_timeout(Some(WAIT)).unwrap();
        let mut reader = BufReader::new(socket);
        let mut first = String::new();
        reader.read_line(&mut first).unwrap();
        let mut words = first.split_whitespace();
        let method = words.next().unwrap().to_string();
        let target = words.next().unwrap();
        assert!(!target.contains(TOKEN));
        let url = Url::parse(&format!("http://127.0.0.1{target}")).unwrap();
        let mut headers = HashMap::new();
        for line in reader.lines() {
            let line = line.unwrap();
            if line.is_empty() {
                break;
            }
            let (field, value) = line.split_once(':').unwrap();
            headers.insert(field.to_ascii_lowercase(), value.trim().to_owned());
        }
        assert_eq!(headers["x-plex-token"], TOKEN);
        assert_eq!(headers["x-plex-client-identifier"], "test");
        Self {
            method,
            url,
            headers,
        }
    }
    fn check(&self, method: &str, path: &str, pairs: &[(&str, &str)]) {
        assert_eq!(self.method, method);
        assert_eq!(self.url.path(), path);
        let actual: Vec<_> = self.url.query_pairs().collect();
        assert_eq!(actual.len(), pairs.len(), "{actual:?}");
        for &(name, val) in pairs {
            assert!(
                actual.iter().any(|(k, v)| k == name && v == val),
                "{name}={val} missing from {actual:?}"
            );
        }
    }
}

type Reply = (u16, Value);
fn ok(body: Value) -> Reply {
    (200, json!({"MediaContainer":body}))
}
fn run(replies: Vec<Reply>, scenario: impl FnOnce(&mut Server)) -> Vec<Hit> {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    let mut server = Server::local(&format!("http://{}", socket.local_addr().unwrap()), TOKEN);
    let count = replies.len();
    let (done, stop) = mpsc::channel::<()>();
    let service = thread::spawn(move || {
        let mut hits = Vec::new();
        let mut replies = replies.into_iter();
        // Keep listening after the last scripted response. An unexpected mutation
        // must fail the test even if the caller ignores the response.
        while matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            let mut peer = match socket.accept() {
                Ok((s, _)) => s,
                Err(err) if err.kind() == ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(2));
                    continue;
                }
                Err(err) => panic!("{err}"),
            };
            peer.set_nonblocking(false).unwrap();
            hits.push(Hit::read(&peer));
            let (status, body) = replies.next().unwrap_or((409, Value::Null));
            let body = body.to_string();
            write!(peer,"HTTP/1.1 {status} Mock\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
            crate::stream::finish(&peer);
        }
        hits
    });
    scenario(&mut server);
    drop(done);
    let hits = service.join().unwrap();
    assert_eq!(hits.len(), count, "unexpected request count");
    hits
}

fn playlist(smart: Value) -> Reply {
    ok(
        json!({"Metadata":[{"type":"playlist","ratingKey":"7","playlistType":"video","title":"Soirée","smart":smart}]}),
    )
}

#[test]
fn create_rename_and_delete_only_the_requested_playlist() {
    let hits = run(vec![ok(json!({})); 4], |s| {
        Edit::Create("  Été & montagne + amis  ".into(), "42".into(), false)
            .send(s)
            .unwrap();
        Edit::Create("Jazz".into(), "42".into(), true)
            .send(s)
            .unwrap();
        Edit::Rename("7".into(), "Séries #1 / 2".into())
            .send(s)
            .unwrap();
        Edit::Delete("7".into()).send(s).unwrap();
    });
    for (hit, name, kind) in [
        (&hits[0], "Été & montagne + amis", "video"),
        (&hits[1], "Jazz", "audio"),
    ] {
        hit.check(
            "POST",
            "/playlists",
            &[
                ("title", name),
                ("type", kind),
                ("smart", "0"),
                ("uri", MEDIA),
            ],
        );
    }
    hits[2].check("PUT", "/playlists/7", &[("title", "Séries #1 / 2")]);
    hits[3].check("DELETE", "/playlists/7", &[]);
}

#[test]
fn classical_playlist_accepts_boolean_or_numeric_smart_flag() {
    for plain in [json!(false), json!(0), json!("0")] {
        let hits = run(vec![playlist(plain), ok(json!({}))], |s| {
            Edit::Add("7".into(), "42".into()).send(s).unwrap();
        });
        hits[0].check("GET", "/playlists/7", &[]);
        hits[1].check("PUT", "/playlists/7/items", &[("uri", MEDIA)]);
    }
}

#[test]
fn remove_requires_a_classical_playlist_and_uses_the_row_id() {
    let hits = run(
        vec![
            playlist(json!(false)),
            ok(json!({})),
            playlist(json!(true)),
            ok(json!({"Metadata":[{"smart":false,"type":"playlist","ratingKey":"88"}]})),
        ],
        |s| {
            Edit::Remove("7".into(), "91".into()).send(s).unwrap();
            assert!(Edit::Remove("7".into(), "91".into()).send(s).is_err());
            assert!(Edit::Add("7".into(), "42".into()).send(s).is_err());
        },
    );
    hits[0].check("GET", "/playlists/7", &[]);
    hits[1].check("DELETE", "/playlists/7/items/91", &[]);
    hits[2].check("GET", "/playlists/7", &[]);
    hits[3].check("GET", "/playlists/7", &[]);
}

#[test]
fn no_generator_replacement_for_smart_unknown_or_inaccessible_lists() {
    for reply in [
        playlist(json!(true)),
        playlist(json!(1)),
        playlist(json!("1")),
        ok(json!({"Metadata":[{"type":"playlist","ratingKey":"7"}]})),
        ok(json!({"Metadata":[]})),
        (403, json!({"error":"private-body"})),
    ] {
        let hits = run(vec![reply], |s| {
            let err = Edit::Add("7".into(), "42".into()).send(s).unwrap_err();
            assert!(!err.contains("private-body"));
        });
        hits[0].check("GET", "/playlists/7", &[]);
    }
}

#[test]
fn mark_played_clear_played_rate_and_scan() {
    let hits = run(vec![ok(json!({})); 5], |s| {
        Edit::Watch("42".into(), true).send(s).unwrap();
        Edit::Watch("42".into(), false).send(s).unwrap();
        Edit::Rate("42".into(), 10).send(s).unwrap();
        Edit::Rate("42".into(), 0).send(s).unwrap();
        Edit::Scan("3".into()).send(s).unwrap();
    });
    let target = [("identifier", "com.plexapp.plugins.library"), ("key", "42")];
    hits[0].check("PUT", "/:/scrobble", &target);
    hits[1].check("PUT", "/:/unscrobble", &target);
    for (hit, score) in [(&hits[2], "10"), (&hits[3], "0")] {
        hit.check("PUT", "/:/rate", &[target[0], target[1], ("rating", score)]);
    }
    hits[4].check("POST", "/library/sections/3/refresh", &[]);
}

#[test]
fn invalid_actions_and_admin_operations_never_leave_the_process() {
    run(vec![], |s| {
        s.owned = false;
        for edit in [
            Edit::Watch("../1".into(), true),
            Edit::Rate("1".into(), 11),
            Edit::Scan("1".into()),
            Edit::Rename("1".into(), " ".into()),
            Edit::Add("2?x=3".into(), "44".into()),
            Edit::Delete("1#x".into()),
            Edit::Remove("1".into(), "2/3".into()),
            Edit::Create("a".repeat(101), "42".into(), false),
        ] {
            assert!(edit.send(s).is_err());
        }
        assert!(features::activity(s, false, 0).is_err());
        assert!(features::channels(s, "tv.plex.providers.epg.cloud:3/..", 0).is_err());
        assert!(features::guide(s, EPG, "../bad", 0).is_err());
        assert!(features::tune(s, EPG, "6.1?session=1").is_err());
    });
}

#[test]
fn sessions_and_paged_history_expose_only_the_intended_fields() {
    let live = ok(json!({"Metadata":[
        {"title":"Le port","grandparentTitle":"En voyage","viewOffset":48300,"duration":60000,
        "Player":{"state":"paused","product":"RustFlix","address":"private-address"},
        "TranscodeSession":{"key":"private-key"},"User":{"title":"private-user"}},
        {"title":"Le train","Player":{"state":"buffering","product":"Salon"}}
    ]}));
    let viewed_at = 1_700_000_000;
    let history = ok(
        json!({"offset":PAGE_SIZE,"totalSize":PAGE_SIZE+2,"Metadata":[
            {"title":"Le soir","viewedAt":viewed_at,"accountID":"private-account","deviceID":"private-device"}
        ]}),
    );
    let hits = run(vec![live, history], |s| {
        let live = features::activity(s, false, 0).unwrap();
        assert_eq!(live["total"], 2);
        let first = &live["items"][0];
        assert_eq!(first["title"], "Le port");
        assert_eq!(first["show"], "En voyage");
        assert_eq!(first["offset"], 48300);
        assert_eq!(first["duration"], 60000);
        assert_eq!(first["transcode"], true);
        assert_eq!(first["info"], "RustFlix · Pause");
        assert_eq!(live["items"][1]["info"], "Salon · Chargement");
        assert_eq!(live["items"][1]["transcode"], false);
        assert!(!live.to_string().contains("private-"));
        let history = features::activity(s, true, PAGE_SIZE).unwrap();
        assert_eq!(history["total"], PAGE_SIZE + 2);
        assert_eq!(history["next"], PAGE_SIZE + 1);
        assert_eq!(
            history["items"][0]["info"],
            Local
                .timestamp_opt(viewed_at, 0)
                .unwrap()
                .format("%d/%m/%Y · %H:%M")
                .to_string()
        );
        assert!(!history.to_string().contains("private-"));
    });
    hits[0].check("GET", "/status/sessions", &[]);
    hits[1].check(
        "GET",
        "/status/sessions/history/all",
        &[("sort", "viewedAt:desc")],
    );
    for header in ["x-plex-container-start", "x-plex-container-size"] {
        assert_eq!(hits[1].headers[header], PAGE_SIZE.to_string());
    }
}

#[test]
fn live_tv_resolves_provider_grid_key_and_channel_number_separately() {
    let now = Local::now();
    let ts = now.timestamp();
    let session = "c602ef96-94ab-4c79-a3bd-5b301f362e84";
    let providers = ok(json!({"MediaProvider":[
        {"identifier":"com.plexapp.plugins.library"},
        {"identifier":EPG,"title":"Mon tuner","epgSource":"cloud"},
        {"identifier":"tv.plex.providers.epg.xmltv:17"},
        {"identifier":"tv.plex.providers.epg.cloud:2/extra"}
    ]}));
    let channels = ok(json!({"Channel":[
        {"id":"channel-a","gridKey":"grid-73","vcn":"6.1","title":"Montagne","isHd":"1"},
        {"id":"channel-b","gridKey":"grid-74","vcn":12,"title":"Rivière","isHd":1},
        {"id":"bad/target","vcn":"../12"}
    ]}));
    let guide = ok(json!({"Metadata":[
        {"title":"Ancien","Media":[{"beginsAt":ts-1200,"endsAt":ts-900}]},
        {"title":"En direct","grandparentTitle":"Nature","Media":[{"beginsAt":ts-3600,"endsAt":ts-1800},{"beginsAt":ts-60,"endsAt":ts+1200}]},
        {"title":"Ensuite","Media":[{"beginsAt":ts+1200,"endsAt":ts+3000}]},
        {"title":"Absent","Media":[]}
    ]}));
    let tune = ok(json!({"Metadata":[{"live":true,"Media":[{"uuid":session}]}]}));
    let hits = run(vec![providers, channels, guide, tune], |s| {
        let choices = features::tuners(s).unwrap();
        let choices = choices["items"].as_array().unwrap();
        assert_eq!(choices.len(), 2);
        let source = choices[0]["id"].as_str().unwrap();
        assert_eq!(source, EPG);
        let stations = features::channels(s, source, 0).unwrap();
        assert_eq!(stations["total"], 2);
        let one = &stations["items"][0];
        assert_eq!(one["title"], "Montagne");
        assert_eq!(one["hd"], true);
        assert_eq!(stations["items"][1]["number"], "12");
        assert_eq!(stations["items"][1]["hd"], true);
        let programs = features::guide(s, source, one["key"].as_str().unwrap(), 0).unwrap();
        assert_eq!(programs["total"], 2);
        assert_eq!(programs["items"][0]["title"], "En direct");
        assert_eq!(programs["items"][0]["show"], "Nature");
        assert_eq!(programs["items"][0]["now"], true);
        assert_eq!(
            programs["items"][0]["time"],
            Local
                .timestamp_opt(ts - 60, 0)
                .unwrap()
                .format("%H:%M")
                .to_string()
        );
        assert_eq!(programs["items"][1]["now"], false);
        assert_eq!(
            features::tune(s, source, one["number"].as_str().unwrap()).unwrap(),
            session
        );
    });
    hits[0].check("GET", "/media/providers", &[]);
    hits[1].check("GET", &format!("/{EPG}/lineups/dvr/channels"), &[]);
    let day = hits[2]
        .url
        .query_pairs()
        .find(|(k, _)| k == "date")
        .unwrap()
        .1
        .into_owned();
    assert!(
        [now, Local::now()]
            .iter()
            .any(|date| date.format("%Y-%m-%d").to_string() == day)
    );
    hits[2].check(
        "GET",
        &format!("/{EPG}/grid"),
        &[("channelGridKey", "grid-73"), ("date", &day)],
    );
    hits[3].check("POST", "/livetv/dvrs/12/channels/6.1/tune", &[]);
}

#[test]
fn missing_tuner_failed_tune_and_rejected_mutation_stay_errors() {
    let hits = run(
        vec![
            ok(json!({"MediaProvider":[]})),
            ok(json!({"Metadata":[{"Media":[{"uuid":"not-a-session"}]}]})),
            (500, json!({"error":"private-tuner"})),
            (403, json!({"error":"private-credentials"})),
        ],
        |s| {
            assert!(features::tuners(s).is_err());
            assert!(features::tune(s, EPG, "2.1").is_err());
            let err = features::tune(s, EPG, "2.1").unwrap_err();
            assert!(!err.contains("private-tuner"));
            let err = Edit::Watch("42".into(), true).send(s).unwrap_err();
            assert!(!err.contains("private-credentials"));
        },
    );
    hits[0].check("GET", "/media/providers", &[]);
    for hit in &hits[1..3] {
        hit.check("POST", "/livetv/dvrs/12/channels/2.1/tune", &[]);
    }
    assert_eq!(hits[3].method, "PUT");
}
