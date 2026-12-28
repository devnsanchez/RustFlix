//! A disposable Windows credential pair and a loopback Plex Home.
use super::*;
use std::{
    io::{BufRead, ErrorKind, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{Mutex, mpsc},
    thread,
};

#[derive(Clone, Copy)]
enum Fault {
    None,
    Offline,
    Revoked,
    ResourcesDenied,
    ChangedAccount,
    WrongUser,
    Removed,
    Unpaired,
}

fn respond(mut peer: TcpStream, fault: Fault) {
    peer.set_nonblocking(false).unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut reader = BufReader::new(&peer);
    let mut request = String::new();
    reader.read_line(&mut request).unwrap();
    let mut token = String::new();
    for line in reader.by_ref().lines() {
        let line = line.unwrap();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("x-plex-token")
        {
            token = value.trim().to_owned();
        }
    }
    let route = request.split(['?', ' ']).nth(1).unwrap();
    let (status, body) = match (token.as_str(), route, fault) {
        ("device", "/api/v2/user", Fault::Unpaired) => (401, ""),
        ("device", "/api/v2/user", Fault::ChangedAccount) => (200, r#"{"id":19,"home":true}"#),
        ("device", "/api/v2/user", _) => (200, r#"{"id":17,"home":true}"#),
        ("device", "/api/home/users", Fault::Removed) => (
            200,
            r#"<MediaContainer><User id="17" title="Owner" protected="1"/></MediaContainer>"#,
        ),
        ("device", "/api/home/users", _) => (
            200,
            r#"<MediaContainer><User id="17" title="Owner" protected="1"/><User id="18" title="Test" protected="1"/></MediaContainer>"#,
        ),
        ("device", "/api/home/users/18/switch", _) => {
            assert!(request.starts_with("POST ") && !request.contains('?'));
            let mut form = [0; 8];
            reader.read_exact(&mut form).unwrap();
            if &form == b"pin=0123" {
                (200, r#"<user id="18" authenticationToken="member"/>"#)
            } else {
                (403, "")
            }
        }
        ("member", "/api/v2/user", Fault::Offline) => (503, ""),
        ("member", "/api/v2/user", Fault::Revoked) => (401, ""),
        ("member", "/api/v2/user", Fault::WrongUser) => (200, r#"{"id":17}"#),
        ("member", "/api/v2/user", _) => (200, r#"{"id":18}"#),
        ("member", "/api/v2/resources", Fault::ResourcesDenied) => (403, ""),
        ("member", "/api/v2/resources", _) => (
            200,
            r#"[{"provides":"server","name":"NAS","clientIdentifier":"nas","accessToken":"local"}]"#,
        ),
        _ => panic!("unexpected Plex request"),
    };
    write!(
        peer,
        "HTTP/1.1 {status} Mock\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    crate::stream::finish(&peer);
}

struct TestHome {
    dir: PathBuf,
    base: String,
    fault: Mutex<Fault>,
    device: Entry,
    profile: Entry,
}

impl TestHome {
    fn open(&self, fault: Fault) -> Account {
        *self.fault.lock().unwrap() = fault;
        let mut account = Account::init(&self.dir).unwrap();
        account.test_base = Some(self.base.clone());
        account
    }

    fn remember(&self) {
        let mut account = self.open(Fault::None);
        assert!(matches!(account.restore(), Ok(Access::Profiles(_))));
        account.switch_profile("18", "0123", true).unwrap();
        assert!(account.profile_remembered);
        let saved: Value = serde_json::from_str(&self.profile.get_password().unwrap()).unwrap();
        assert_eq!(saved, json!({"account":17, "profile":18, "token":"member"}));
    }
}

impl Drop for TestHome {
    fn drop(&mut self) {
        let _ = self.device.delete_credential();
        let _ = self.profile.delete_credential();
        let _ = fs::remove_file(self.dir.join("device-id"));
        let _ = fs::remove_dir(&self.dir);
    }
}

fn with_home(run: impl FnOnce(&TestHome)) {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    let dir = std::env::temp_dir().join(format!("luma-profile-{}", Uuid::new_v4()));
    fs::create_dir(&dir).unwrap();
    let mut account = Account::init(&dir).unwrap();
    let base = format!("http://{}", socket.local_addr().unwrap());
    account.test_base = Some(base.clone());
    let device = account.credential().unwrap();
    let profile = account.profile_credential().unwrap();
    for entry in [&device, &profile] {
        // Check the disposable target before touching the Windows vault.
        #[cfg(windows)]
        {
            let target = entry
                .get_credential()
                .downcast_ref::<keyring::windows::WinCredential>()
                .unwrap();
            assert!(target.target_name.contains(&account.device));
        }
        assert!(matches!(entry.get_secret(), Err(Error::NoEntry)));
    }
    let home = TestHome {
        dir,
        base,
        fault: Mutex::new(Fault::None),
        device,
        profile,
    };
    home.device.set_password("device").unwrap();
    thread::scope(|scope| {
        let (done, stop) = mpsc::channel::<()>();
        let fault = &home.fault;
        scope.spawn(move || {
            while matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                match socket.accept() {
                    Ok((peer, _)) => respond(peer, *fault.lock().unwrap()),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(e) => panic!("{e}"),
                }
            }
        });
        run(&home);
        drop(done);
    });
}

#[test]
fn rejected_pin_and_unchecked_choice_never_persist() {
    with_home(|home| {
        let mut account = home.open(Fault::None);
        assert!(matches!(account.restore(), Ok(Access::Profiles(_))));
        assert!(account.switch_profile("18", "0000", true).is_err());
        assert!(account.profile_id.is_none());
        assert!(matches!(home.profile.get_secret(), Err(Error::NoEntry)));
        account.switch_profile("18", "0123", false).unwrap();
        assert!(matches!(home.profile.get_secret(), Err(Error::NoEntry)));
        let mut next = home.open(Fault::None);
        assert!(matches!(next.restore(), Ok(Access::Profiles(_))));
    });
}

#[test]
fn restart_revalidates_the_member_after_a_temporary_failure() {
    with_home(|home| {
        home.remember();
        let mut offline = home.open(Fault::Offline);
        assert!(offline.restore().is_err());
        assert!(offline.profile_id.is_none());
        let mut next = home.open(Fault::None);
        assert!(matches!(next.restore(), Ok(Access::Servers(s)) if s.len() == 1));
        assert_eq!(next.profile_id, Some(18));
        assert!(next.profile_protected);
        assert!(next.profile_remembered);
        assert!(matches!(next.profiles(), Ok(Access::Profiles(_))));
        assert!(!next.profile_remembered);
        assert!(matches!(home.profile.get_secret(), Err(Error::NoEntry)));
        assert!(next.servers().is_err());
        home.remember();
        let mut signed_out = home.open(Fault::None);
        signed_out.logout().unwrap();
        assert!(matches!(signed_out.restore(), Ok(Access::Login)));
        assert!(matches!(home.profile.get_secret(), Err(Error::NoEntry)));
    });
}

#[test]
fn a_stale_profile_never_unlocks_another_member_or_signs_out_the_device() {
    with_home(|home| {
        for fault in [
            Fault::Revoked,
            Fault::WrongUser,
            Fault::Removed,
            Fault::ResourcesDenied,
            Fault::ChangedAccount,
        ] {
            home.remember();
            let mut next = home.open(fault);
            assert!(matches!(next.restore(), Ok(Access::Profiles(_))));
            assert!(next.profile_id.is_none());
            assert!(matches!(home.profile.get_secret(), Err(Error::NoEntry)));
            assert!(next.paired_locally());
        }
        home.remember();
        let mut expired = home.open(Fault::Unpaired);
        assert!(matches!(expired.restore(), Ok(Access::Login)));
        assert!(!expired.paired_locally());
        assert!(matches!(home.profile.get_secret(), Err(Error::NoEntry)));
    });
}
