//! A temporary profile store and a Plex server which only identifies as "a".
use super::*;
use std::{
    fs,
    io::{BufRead, BufReader, ErrorKind, Write},
    net::TcpListener,
    time::Duration,
};

fn with_server(run: impl FnOnce(&Path, &str)) {
    let dir = std::env::temp_dir().join(format!("luma-servers-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&dir).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    thread::scope(|scope| {
        let (done, stop) = mpsc::channel::<()>();
        scope.spawn(move || {
            while matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                let mut peer = match listener.accept() {
                    Ok((socket, _)) => socket,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(e) => panic!("{e}"),
                };
                peer.set_nonblocking(false).unwrap();
                peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut lines = BufReader::new(&peer).lines();
                let request = lines.next().unwrap().unwrap();
                let body = match request.split([' ', '?']).nth(1).unwrap() {
                    "/" => r#"{"MediaContainer":{"machineIdentifier":"a"}}"#,
                    "/media/providers" => r#"{"MediaContainer":{"machineIdentifier":"a","MediaProvider":[{"identifier":"com.plexapp.plugins.library","Feature":[{"type":"subscribe","flavor":"download"}]}]}}"#,
                    "/library/sections" => r#"{"MediaContainer":{"Directory":[]}}"#,
                    path => panic!("unexpected route {path}"),
                };
                assert!(lines.any(|line| line.unwrap().is_empty()));
                write!(
                    peer,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                crate::stream::finish(&peer);
            }
        });
        run(&dir, &base);
        drop(done);
    });
    fs::remove_dir_all(dir).unwrap();
}

fn backend(dir: &Path, profile: u64) -> Backend {
    let mut account = Account::init(dir).unwrap();
    account.profile_id = Some(profile);
    account.profile_protected = true;
    Backend {
        account,
        data: dir.into(),
        servers: Vec::new(),
    }
}

fn connect(id: &str, remember: bool) -> Job {
    Job::Connect {
        id: id.into(),
        remember,
    }
}

#[test]
fn shared_downloads_use_the_active_profile_and_keep_pin_protection() {
    with_server(|dir, base| {
        let mut worker = backend(dir, 41);
        let resource = Resource::fixture("a", "Salon", base);
        let Update::Online(server, info, root, _) = worker.server_choices(Ok(vec![resource]), true)
        else {
            panic!("expected an online library")
        };
        assert!(!server.owned && server.can_download());
        assert_eq!(info["downloadAccess"], "library");
        assert!(info["downloadError"].is_null());
        assert_eq!(root.unwrap(), dir.join("Downloads").join("41_a"));
        assert!(!worker.marker().exists());
    });
}

#[test]
fn remembers_only_the_verified_server_of_the_current_profile() {
    with_server(|dir, base| {
        let a = Resource::fixture("a", "Salon", base);
        let b = Resource::fixture("b", "Salon", base);
        let mut first = backend(dir, 41);
        let choices = first.server_choices(Ok(vec![a.clone(), b.clone()]), true);
        assert!(matches!(choices, Update::Servers { error: None, .. }));
        let login = first.run(connect("a", true)).unwrap();
        assert!(matches!(login, Update::Online(_, info, _, _) if info["serverRemembered"] == true));
        let saved: Value =
            serde_json::from_slice(&fs::read(PreferredServers::path(dir)).unwrap()).unwrap();
        assert_eq!(saved, json!({"41":"a"}));
        assert!(!first.marker().exists());

        let renamed = Resource::fixture("a", "Studio", base);
        let list = || Ok(vec![b.clone(), renamed.clone()]);
        for _ in 0..2 {
            let mut next = backend(dir, 41);
            let opened = next.access(Access::Servers(list().unwrap())).unwrap();
            assert!(matches!(opened, Update::Online(s, info, _, _)
                if s.machine == "a" && info["name"] == "Studio" && info["serverRemembered"] == true));
        }
        let mut next = backend(dir, 41);
        let manual = next.server_choices(list(), false);
        assert!(matches!(manual, Update::Servers { rows, error: None, .. }
            if rows[1]["remembered"] == true && rows[0]["remembered"] == false));
        let missing = next.server_choices(Ok(vec![b.clone()]), true);
        assert!(matches!(missing, Update::Servers { rows, .. } if rows.len() == 1));
        let other = backend(dir, 42).server_choices(list(), true);
        assert!(matches!(other, Update::Servers { rows, error: None, .. }
            if rows.iter().all(|row| row["remembered"] == false)));
        assert!(matches!(
            next.server_choices(list(), true),
            Update::Online(..)
        ));
        assert!(matches!(next.run(Job::Logout), Ok(Update::Login)));
        assert!(!PreferredServers::path(dir).exists());
    });
}

#[test]
fn rejects_a_different_machine_and_allows_toggling_the_connected_server() {
    with_server(|dir, base| {
        let list = || {
            Ok(vec![
                Resource::fixture("a", "Salon", base),
                Resource::fixture("b", "NAS", base),
            ])
        };
        let mut app = backend(dir, 8);
        app.server_choices(list(), false);
        let rejected = app.run(connect("b", true));
        assert!(matches!(
            rejected,
            Err(_) | Ok(Update::Servers { error: Some(_), .. })
        ));
        let unchanged = app.server_choices(list(), true);
        assert!(
            matches!(unchanged, Update::Servers { rows, error: None, .. }
            if rows.iter().all(|row| row["remembered"] == false))
        );
        assert!(
            matches!(app.run(connect("a", false)), Ok(Update::Online(_, info, _, _))
            if info["serverRemembered"] == false)
        );
        for enabled in [true, false] {
            let job = Job::RememberServer {
                id: "a".into(),
                enabled,
            };
            assert!(
                matches!(app.run(job), Ok(Update::ServerRemembered(state)) if state == enabled)
            );
            let next = backend(dir, 8).server_choices(list(), true);
            assert_eq!(matches!(next, Update::Online(..)), enabled);
        }
    });
}

#[test]
fn only_server_opens_at_login_but_explicit_change_always_shows_the_picker() {
    with_server(|dir, base| {
        let list = || Ok(vec![Resource::fixture("a", "Salon", base)]);
        let mut app = backend(dir, 41);
        assert!(matches!(
            app.server_choices(list(), true),
            Update::Online(..)
        ));
        assert!(matches!(app.server_choices(list(), false),
            Update::Servers {rows, error: None, ..} if rows.len() == 1));
        assert!(!PreferredServers::path(dir).exists());
    });
}
