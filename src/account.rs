use crate::server::{self, Resource, headers, read_json, with_token};
use keyring::{Entry, Error};
use reqwest::{
    blocking::{Client, RequestBuilder, Response},
    header::ACCEPT,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufReader, Read},
    path::Path,
    time::{Duration, Instant},
};
use uuid::Uuid;

const PINS: &str = "https://plex.tv/api/v2/pins";
const USER: &str = "https://plex.tv/api/v2/user";
const HOME: &str = "https://plex.tv/api/home/users";
const RESOURCES: &str =
    "https://clients.plex.tv/api/v2/resources?includeHttps=1&includeRelay=1&includeIPv6=1";
const VAULT_ERROR: &str =
    "Le Gestionnaire d’identification Windows est inaccessible. Vérifiez votre session Windows.";
const EXPIRED: &str = "L’autorisation a expiré. Relancez la connexion à Plex.";
const INVALID_PIN: &str = "Code de connexion Plex incorrect.";
const INVALID_PROFILE: &str = "Plex n’a pas confirmé le profil. Rechargez les profils.";
const ENTER_PIN: &str = "Saisissez les quatre chiffres du code PIN de ce profil.";
const REJECTED: &str = "Profil refusé. Vérifiez le code PIN et les autorisations du profil.";
const LIMIT: u64 = 1024 * 1024;

pub enum Access {
    Login,
    Profiles(Vec<Value>),
    Servers(Vec<Resource>),
}

// Only the credential returned by a successful Home switch may be remembered.
// The PIN itself never leaves the switch request.
#[derive(Deserialize, Serialize)]
struct SavedProfile {
    account: u64,
    profile: u64,
    token: String,
}

pub struct Account {
    pub client: Client,
    pub device: String,
    // The device authorization and the selected Home session are distinct.
    token: Option<String>,
    selected: Option<String>,
    pub profile_id: Option<u64>,
    pub profile_protected: bool,
    pub profile_restricted: bool,
    pub profile_remembered: bool,
    pin: Option<Pending>,
    #[cfg(test)]
    test_base: Option<String>,
}
struct Pending {
    id: u64,
    deadline: Instant,
    // A poll can finish while the user is cancelling. Only the matching UI
    // confirmation may move this temporary authorization into Windows.
    staged: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewPin {
    id: u64,
    code: String,
    expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct Profile {
    #[serde(rename = "@id")]
    id: u64,
    #[serde(rename = "@title")]
    title: String,
    #[serde(rename = "@protected")]
    protected: bool,
    #[serde(default, rename = "@restricted")]
    restricted: bool,
}

#[derive(Deserialize)]
struct Home {
    #[serde(rename = "User", alias = "user")]
    users: Vec<Profile>,
}

#[derive(Deserialize)]
struct Switched {
    #[serde(rename = "@id")]
    id: u64,
    #[serde(rename = "@authenticationToken")]
    token: String,
    #[serde(default, rename = "@restricted")]
    restricted: bool,
}

impl Profile {
    fn descriptor(&self) -> Value {
        json!({"id":self.id.to_string(),"title":self.title,"protected":self.protected})
    }

    fn validate_pin(&self, pin: &str) -> Result<(), String> {
        if self.protected && (pin.len() != 4 || !pin.bytes().all(|b| b.is_ascii_digit())) {
            return Err(ENTER_PIN.into());
        }
        if !self.protected && !pin.is_empty() {
            return Err(INVALID_PROFILE.into());
        }
        Ok(())
    }
}

fn restricted(user: &Value) -> bool {
    let flag = &user["restricted"];
    flag == true || flag == 1 || flag == "1" || flag == "true"
}

// Only skip switching when Plex explicitly confirms a single, unprotected
// account outside a Home. A failed users request is never an unlock.
fn standalone(user: &Value) -> Option<Profile> {
    if user["home"] != false
        || user["homeSize"].as_u64().is_some_and(|size| size > 1)
        || user["protected"] != false
        || !(user["pin"].is_null() || user["pin"] == "")
    {
        return None;
    }
    let title = ["friendlyName", "title", "username"]
        .iter()
        .find_map(|key| user[key].as_str().filter(|s| !s.trim().is_empty()))?;
    Some(Profile {
        id: user["id"].as_u64()?,
        title: title.into(),
        protected: false,
        restricted: restricted(user),
    })
}

fn xml<T: DeserializeOwned>(response: impl Read) -> Result<T, String> {
    quick_xml::de::from_reader(BufReader::new(response.take(LIMIT)))
        .map_err(|_| INVALID_PROFILE.to_owned())
}

fn switched(response: impl Read, id: u64) -> Result<Switched, String> {
    let session: Switched = xml(response)?;
    if session.id != id || session.token.trim().is_empty() {
        return Err(INVALID_PROFILE.into());
    }
    Ok(session)
}

fn delete(entry: Entry) -> Result<(), String> {
    match entry.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(_) => Err(VAULT_ERROR.into()),
    }
}

fn new_pin(client: &Client, device: &str) -> Result<(Pending, String), String> {
    // Omitting "strong" requests the short code typed by the user at plex.tv/link.
    let now = Instant::now();
    let reply = read_json(headers(client.post(PINS), device).body(""))?;
    let pin: NewPin = serde_json::from_value(reply).map_err(|_| INVALID_PIN)?;
    if pin.id == 0 || pin.code.len() != 4 || !pin.code.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(INVALID_PIN.into());
    }
    let pending = Pending {
        id: pin.id,
        deadline: now + Duration::from_secs(pin.expires_in.unwrap_or(300).min(1800)),
        staged: None,
    };
    if pending.deadline <= Instant::now() {
        return Err(EXPIRED.into());
    }
    Ok((pending, pin.code))
}

fn json_body(response: Response) -> Result<Value, String> {
    serde_json::from_reader(BufReader::new(response.take(LIMIT)))
        .map_err(|_| "Réponse Plex illisible.".into())
}

fn poll(client: &Client, device: &str, id: u64) -> Result<Option<String>, String> {
    let response = headers(client.get(format!("{PINS}/{id}")), device)
        .header(ACCEPT, "application/json")
        .timeout(Duration::from_secs(8))
        .send();
    if response
        .as_ref()
        .is_ok_and(|r| matches!(r.status().as_u16(), 404 | 410))
    {
        return Err(EXPIRED.into());
    }
    let data = json_body(server::checked(response)?)?;
    if data["id"] != id
        || data["clientIdentifier"]
            .as_str()
            .is_some_and(|s| s != device)
    {
        return Err(INVALID_PIN.into());
    }
    if data["expiresIn"].as_i64().is_some_and(|t| t <= 0) {
        return Err(EXPIRED.into());
    }
    Ok(data["authToken"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned))
}

impl Account {
    pub fn init(dir: &Path) -> Result<Self, String> {
        let path = dir.join("device-id");
        let device = match fs::read_to_string(&path)
            .ok()
            .and_then(|d| Uuid::parse_str(d.trim()).ok())
        {
            Some(d) => d.to_string(),
            None => {
                let d = Uuid::new_v4().to_string();
                fs::write(path, &d).map_err(|_| "Impossible de créer l’identifiant du lecteur.")?;
                d
            }
        };
        Ok(Self {
            client: server::client()?,
            device,
            token: None,
            selected: None,
            profile_id: None,
            profile_protected: false,
            profile_restricted: false,
            profile_remembered: false,
            pin: None,
            #[cfg(test)]
            test_base: None,
        })
    }
    fn credential(&self) -> Result<Entry, String> {
        let username = if cfg!(test) {
            self.device.as_str()
        } else {
            "plex.tv"
        };
        Entry::new("Luma-Plex-Windows", username).map_err(|_| VAULT_ERROR.into())
    }
    fn profile_credential(&self) -> Result<Entry, String> {
        Entry::new("Luma-Plex-Windows-Profile", &self.device).map_err(|_| VAULT_ERROR.into())
    }
    fn endpoint(&self, url: &str) -> String {
        #[cfg(test)]
        if let Some(base) = &self.test_base {
            return format!("{base}/{}", url.splitn(4, '/').nth(3).unwrap());
        }
        url.to_owned()
    }
    fn lock_profile(&mut self) {
        self.selected = None;
        self.profile_id = None;
        self.profile_protected = false;
        self.profile_restricted = false;
        self.profile_remembered = false;
    }
    // PIN protection and content restrictions are independent. Refresh both
    // from Plex on every switch or resume, without persisting either flag.
    fn select_profile(&mut self, user: &Profile, token: String, restricted: bool) {
        self.selected = Some(token);
        self.profile_id = Some(user.id);
        self.profile_protected = user.protected;
        self.profile_restricted = user.restricted || restricted;
    }
    pub fn paired_locally(&self) -> bool {
        self.credential()
            .ok()
            .and_then(|e| e.get_password().ok())
            .is_some_and(|s| !s.is_empty())
    }
    pub fn restore(&mut self) -> Result<Access, String> {
        self.cancel();
        self.token = None;
        self.lock_profile();
        let token = match self.credential()?.get_password() {
            Ok(s) => s,
            Err(Error::NoEntry) => {
                delete(self.profile_credential()?)?;
                return Ok(Access::Login);
            }
            Err(_) => return Err(VAULT_ERROR.into()),
        };
        // Only a 401 from the user endpoint invalidates a saved authorization.
        // A temporary network error must not sign the device out.
        let response = with_token(
            headers(self.client.get(self.endpoint(USER)), &self.device),
            &token,
        )?
        .header(ACCEPT, "application/json")
        .send();
        if response.as_ref().is_ok_and(|r| r.status() == 401) {
            self.logout()?;
            return Ok(Access::Login);
        }
        let account = json_body(server::checked(response)?)?;
        self.token = Some(token);
        let (users, _) = self.home(&account)?;
        let entry = self.profile_credential()?;
        let saved = match entry.get_password() {
            Ok(data) => serde_json::from_str::<SavedProfile>(&data).ok(),
            Err(Error::NoEntry) => return Ok(Access::choices(&users)),
            Err(Error::BadEncoding(_)) => None,
            Err(_) => return Err(VAULT_ERROR.into()),
        };
        if let Some(saved) = saved
            && account["id"] == saved.account
            && let Some(user) = users.iter().find(|u| u.id == saved.profile && u.protected)
            && !saved.token.trim().is_empty()
            && let Some(identity) = self.resume_request(USER, &saved.token)?
            && identity["id"] == saved.profile
            && let Some(list) = self.resume_request(RESOURCES, &saved.token)?
        {
            let servers = Resource::from_response(&list)?;
            self.select_profile(user, saved.token, restricted(&identity));
            self.profile_remembered = true;
            return Ok(Access::Servers(servers));
        }
        // A stale Home session must not sign the device out.
        delete(entry)?;
        Ok(Access::choices(&users))
    }
    fn resume_request(&self, url: &str, token: &str) -> Result<Option<Value>, String> {
        let Ok(request) = with_token(
            headers(self.client.get(self.endpoint(url)), &self.device),
            token,
        ) else {
            return Ok(None);
        };
        let response = request.header(ACCEPT, "application/json").send();
        if response
            .as_ref()
            .is_ok_and(|r| matches!(r.status().as_u16(), 401 | 403))
        {
            return Ok(None);
        }
        // Keep the saved session on transport errors, rate limits and outages.
        server::parse_json(server::checked(response)?).map(Some)
    }
    pub fn begin(&mut self) -> Result<String, String> {
        self.cancel();
        self.lock_profile();
        let (pending, code) = new_pin(&self.client, &self.device)?;
        self.pin = Some(pending);
        Ok(code)
    }
    pub fn cancel(&mut self) {
        self.pin = None;
    }
    pub fn check(&mut self) -> Result<bool, String> {
        let pin = self.pin.as_mut().ok_or(EXPIRED)?;
        if pin.deadline <= Instant::now() {
            self.cancel();
            return Err(EXPIRED.into());
        }
        if pin.staged.is_some() {
            return Ok(true);
        }
        let result = poll(&self.client, &self.device, pin.id);
        if pin.deadline <= Instant::now() || result.as_ref().is_err_and(|e| e == EXPIRED) {
            self.cancel();
            return Err(EXPIRED.into());
        }
        pin.staged = result?;
        Ok(pin.staged.is_some())
    }

    pub fn confirm_pairing(&mut self) -> Result<(), String> {
        let token = self
            .pin
            .take()
            .filter(|pin| pin.deadline > Instant::now())
            .and_then(|pin| pin.staged)
            .ok_or(EXPIRED)?;
        self.lock_profile();
        delete(self.profile_credential()?)?;
        self.credential()?
            .set_password(&token)
            .map_err(|_| VAULT_ERROR)?;
        self.token = Some(token);
        Ok(())
    }

    fn authorized(&self, request: RequestBuilder) -> Result<RequestBuilder, String> {
        with_token(
            headers(request, &self.device),
            self.token.as_deref().ok_or("Connectez-vous à Plex.")?,
        )
    }

    fn home(&self, user: &Value) -> Result<(Vec<Profile>, bool), String> {
        if let Some(profile) = standalone(user) {
            return Ok((vec![profile], true));
        }
        let response = server::checked(
            self.authorized(self.client.get(self.endpoint(HOME)))?
                .header(ACCEPT, "application/xml")
                .send(),
        )?;
        let home: Home = xml(response)?;
        if home.users.is_empty() {
            return Err(INVALID_PROFILE.into());
        }
        Ok((home.users, false))
    }

    pub fn profiles(&mut self) -> Result<Access, String> {
        self.lock_profile();
        delete(self.profile_credential()?)?;
        let account = read_json(self.authorized(self.client.get(self.endpoint(USER)))?)?;
        let (users, _) = self.home(&account)?;
        Ok(Access::choices(&users))
    }

    fn switch_request(&self, id: u64, pin: &str) -> Result<RequestBuilder, String> {
        // Plex Home accepts an HTTPS form. Keep the PIN out of the URL.
        Ok(self
            .authorized(
                self.client
                    .post(format!("{}/{id}/switch", self.endpoint(HOME))),
            )?
            .header(ACCEPT, "application/xml")
            .form(&[("pin", pin)]))
    }

    pub fn switch_profile(&mut self, id: &str, pin: &str, remember: bool) -> Result<(), String> {
        self.lock_profile();
        // Re-check the current membership and PIN flag even when the device
        // previously used this profile. A UI-supplied id alone is not authority.
        let account = read_json(self.authorized(self.client.get(self.endpoint(USER)))?)?;
        let (users, standalone) = self.home(&account)?;
        let user = users
            .iter()
            .find(|p| p.id.to_string() == id)
            .ok_or(INVALID_PROFILE)?;
        user.validate_pin(pin)?;
        if standalone {
            delete(self.profile_credential()?)?;
            self.select_profile(user, self.token.clone().ok_or(INVALID_PROFILE)?, false);
            return Ok(());
        }
        let reply = self.switch_request(user.id, pin)?.send();
        if reply
            .as_ref()
            .is_ok_and(|r| matches!(r.status().as_u16(), 400 | 401 | 403 | 422))
        {
            return Err(REJECTED.into());
        }
        let session = switched(server::checked(reply)?, user.id)?;
        let entry = self.profile_credential()?;
        if remember && user.protected {
            let saved = SavedProfile {
                account: account["id"].as_u64().ok_or(INVALID_PROFILE)?,
                profile: user.id,
                token: session.token.clone(),
            };
            let data = serde_json::to_string(&saved).map_err(|_| VAULT_ERROR)?;
            entry.set_password(&data).map_err(|_| VAULT_ERROR)?;
            self.profile_remembered = true;
        } else {
            delete(entry)?;
        }
        self.select_profile(user, session.token, session.restricted);
        Ok(())
    }

    pub fn watchlist(&self) -> Option<std::sync::Arc<crate::watchlist::Watchlist>> {
        // The Home profile can differ from both the device owner and the
        // user that owns a shared server. Never fall back to either token.
        self.profile_id?;
        Some(std::sync::Arc::new(crate::watchlist::Watchlist::new(
            self.client.clone(),
            self.device.clone(),
            self.selected.clone()?,
        )))
    }

    pub fn servers(&self) -> Result<Vec<Resource>, String> {
        let token = self
            .selected
            .as_deref()
            .ok_or("Choisissez un profil Plex.")?;
        Resource::from_response(&read_json(with_token(
            headers(self.client.get(self.endpoint(RESOURCES)), &self.device),
            token,
        )?)?)
    }
    pub fn logout(&mut self) -> Result<(), String> {
        self.token = None;
        self.lock_profile();
        self.cancel();
        let profile = self.profile_credential().and_then(delete);
        self.credential().and_then(delete).and(profile)
    }
}

impl Access {
    fn choices(users: &[Profile]) -> Self {
        Self::Profiles(users.iter().map(Profile::descriptor).collect())
    }
}

#[cfg(test)]
#[path = "../qa/profile_login.rs"]
mod profile_login;

#[cfg(test)]
mod tests {
    use super::*;

    fn test_account() -> Account {
        Account {
            client: server::client().unwrap(),
            device: Uuid::new_v4().to_string(),
            token: None,
            selected: None,
            profile_id: None,
            profile_protected: false,
            profile_restricted: false,
            profile_remembered: false,
            pin: None,
            test_base: None,
        }
    }

    #[test]
    fn expired_and_cancelled_requests_are_not_polled() {
        let mut account = test_account();
        account.pin = Some(Pending {
            id: 1,
            deadline: Instant::now(),
            staged: None,
        });
        assert_eq!(account.check(), Err(EXPIRED.into()));
        assert!(account.pin.is_none());
        account.pin = Some(Pending {
            id: 1,
            deadline: Instant::now() + Duration::from_secs(60),
            staged: None,
        });
        account.cancel();
        assert_eq!(account.check(), Err(EXPIRED.into()));
    }

    #[test]
    fn cancelling_after_a_successful_poll_discards_the_provisional_token() {
        let mut account = test_account();
        account.pin = Some(Pending {
            id: 1,
            deadline: Instant::now() + Duration::from_secs(60),
            staged: Some("temporary-fixture".into()),
        });
        assert_eq!(account.check(), Ok(true));
        assert!(account.token.is_none());
        account.cancel();
        assert!(account.pin.is_none());
        assert_eq!(account.confirm_pairing(), Err(EXPIRED.into()));
        assert!(account.token.is_none());
        assert!(account.selected.is_none());
    }

    #[test]
    fn account_authorization_alone_never_exposes_servers() {
        let mut account = test_account();
        account.token = Some("fixture".into());
        assert!(account.servers().is_err());
        assert!(account.watchlist().is_none());
        account.profile_id = Some(42);
        assert!(account.watchlist().is_none());
        account.selected = Some("profile-fixture".into());
        assert!(account.watchlist().is_some());
        account.lock_profile();
        assert!(account.watchlist().is_none());
    }

    #[test]
    fn opening_the_selector_locks_the_previous_profile_even_on_error() {
        let mut account = test_account();
        account.selected = Some("fixture".into());
        assert!(account.profiles().is_err());
        assert!(account.servers().is_err());
        account.selected = Some("fixture".into());
        assert!(account.switch_profile("42", "", false).is_err());
        assert!(account.servers().is_err());
    }

    #[test]
    fn only_a_confirmed_unprotected_solo_account_skips_the_switch() {
        let solo = json!({"id":41,"title":"Studio","home":false,"homeSize":1,"protected":false});
        assert_eq!(
            standalone(&solo).unwrap().descriptor(),
            json!({"id":"41","title":"Studio","protected":false})
        );
        for (field, value) in [
            ("home", json!(true)),
            ("homeSize", json!(3)),
            ("protected", json!(true)),
            ("protected", Value::Null),
            ("pin", json!("present")),
        ] {
            let mut other = solo.clone();
            other[field] = value;
            assert!(standalone(&other).is_none());
        }
    }

    #[test]
    fn home_protection_is_explicit_and_profile_data_is_minimal() {
        let data = br#"<MediaContainer><User id="17" title="Studio" protected="0"/>
          <User id="18" title="A &amp; B" protected="1" email="private@example.com" authenticationToken="private"/>
        </MediaContainer>"#;
        let home: Home = xml(data.as_slice()).unwrap();
        assert_eq!(home.users.len(), 2);
        assert_eq!(
            home.users[1].descriptor(),
            json!({"id":"18","title":"A & B","protected":true})
        );
        assert!(home.users[0].validate_pin("").is_ok());
        for invalid in ["", "12", "00000", "abcd", "١٢٣٤"] {
            assert_eq!(home.users[1].validate_pin(invalid), Err(ENTER_PIN.into()));
        }
        assert!(home.users[1].validate_pin("0123").is_ok());
        let unknown = br#"<MediaContainer><User id="1" title="X"/></MediaContainer>"#;
        assert!(xml::<Home>(unknown.as_slice()).is_err());
    }

    #[test]
    fn content_restrictions_follow_the_selected_profile_independently_of_pin() {
        let data = br#"<MediaContainer>
            <User id="17" title="Studio" protected="0" restricted="1"/>
            <User id="18" title="Salon" protected="1"/>
        </MediaContainer>"#;
        let home: Home = xml(data.as_slice()).unwrap();
        let mut account = test_account();
        account.select_profile(&home.users[0], "fixture".into(), false);
        assert!(account.profile_restricted);
        assert!(!account.profile_protected);
        assert_eq!(
            home.users[0].descriptor(),
            json!({"id":"17","title":"Studio","protected":false})
        );
        account.lock_profile();
        assert!(!account.profile_restricted);
        account.select_profile(&home.users[1], "fixture".into(), false);
        assert!(!account.profile_restricted);
        assert!(account.profile_protected);
        let solo = json!({"id":19,"title":"Solo","home":false,"protected":false,"restricted":true});
        assert!(standalone(&solo).unwrap().restricted);
        let identity = json!({"id":18,"restricted":1});
        account.select_profile(&home.users[1], "fixture".into(), restricted(&identity));
        assert!(account.profile_restricted);
    }

    #[test]
    fn switch_requires_the_requested_identity_and_a_fresh_token() {
        let data = br#"<user id="18" authenticationToken="profileToken"/>"#;
        let session = switched(data.as_slice(), 18).unwrap();
        assert_eq!(session.token, "profileToken");
        assert!(!session.restricted);
        let limited = br#"<user id="18" restricted="1" authenticationToken="fixture"/>"#;
        assert!(switched(limited.as_slice(), 18).unwrap().restricted);
        assert!(switched(data.as_slice(), 17).is_err());
        assert!(switched(br#"<user id="18"/>"#.as_slice(), 18).is_err());
        assert!(switched(br#"<user id="18" authenticationToken=""/>"#.as_slice(), 18).is_err());
        assert!(switched(b"<errors/>".as_slice(), 18).is_err());
    }

    #[test]
    fn profile_pin_and_token_never_enter_the_url() {
        let mut account = test_account();
        account.token = Some("fixture".into());
        let request = account.switch_request(33, "0123").unwrap().build().unwrap();
        assert_eq!(
            request.url().as_str(),
            "https://plex.tv/api/home/users/33/switch"
        );
        assert_eq!(request.method(), reqwest::Method::POST);
        assert_eq!(request.body().unwrap().as_bytes().unwrap(), b"pin=0123");
        assert!(request.headers()["X-Plex-Token"].is_sensitive());
    }

    #[test]
    #[ignore = "Contacts Plex with a temporary identifier; no browser, sign-in or stored token"]
    fn check_unclaimed_pin() {
        let mut account = test_account();
        let code = account.begin().unwrap();
        assert_eq!(code.len(), 4);
        assert!(code.bytes().all(|b| b.is_ascii_alphanumeric()));
        let pin = account.pin.as_ref().unwrap();
        assert!(
            poll(&account.client, &account.device, pin.id)
                .unwrap()
                .is_none()
        );
        account.cancel();
        assert!(account.token.is_none());
    }
}
