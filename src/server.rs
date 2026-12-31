use reqwest::{
    Method,
    blocking::{Client, RequestBuilder, Response},
    header::{ACCEPT, HeaderValue},
    redirect::Policy,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{error::Error, io::Read, net::Ipv4Addr, sync::mpsc, thread, time::Duration};
use url::Url;

pub const PRODUCT: &str = "RustFlix";
pub const OFFLINE: &str =
    "Connexion impossible. Vérifiez le réseau et la disponibilité du serveur.";
pub fn client() -> Result<Client, String> {
    client_builder(8)
        .build()
        .map_err(|_| "Impossible d’initialiser le réseau.".into())
}

fn client_builder(connect_seconds: u64) -> reqwest::blocking::ClientBuilder {
    Client::builder()
        .connect_timeout(Duration::from_secs(connect_seconds))
        .timeout(Duration::from_secs(30))
        .redirect(Policy::none())
}

pub fn headers(req: RequestBuilder, device: &str) -> RequestBuilder {
    req.header("X-Plex-Product", PRODUCT)
        .header("X-Plex-Version", env!("CARGO_PKG_VERSION"))
        .header("X-Plex-Platform", "Windows")
        .header("X-Plex-Device", "Windows")
        .header("X-Plex-Device-Name", "RustFlix Windows")
        .header("X-Plex-Client-Identifier", device)
        .header("X-Plex-Provides", "player")
}

pub fn with_token(req: RequestBuilder, token: &str) -> Result<RequestBuilder, String> {
    let mut value = HeaderValue::from_str(token).map_err(|_| "Session Plex invalide.")?;
    value.set_sensitive(true);
    Ok(req.header("X-Plex-Token", value))
}

pub fn checked(response: Result<Response, reqwest::Error>) -> Result<Response, String> {
    let response = response.map_err(|_| OFFLINE)?;
    match response.status().as_u16() {
        200..=299 => Ok(response),
        401 => Err("Session refusée par Plex. Déconnectez-vous puis reconnectez-vous.".into()),
        403 => Err("Plex a refusé cet accès. Vérifiez les autorisations du compte.".into()),
        404 => Err("Cet élément n’est plus disponible.".into()),
        429 => Err("Trop de requêtes. Réessayez dans quelques instants.".into()),
        code => Err(format!("Plex n’a pas pu traiter la demande (HTTP {code}).")),
    }
}

pub fn read_json(req: RequestBuilder) -> Result<Value, String> {
    let reply = checked(req.header(ACCEPT, "application/json").send())?;
    parse_json(reply)
}

pub(crate) const INVALID_JSON: &str = "Réponse Plex illisible ou trop volumineuse.";

pub(crate) fn parse_json(reply: Response) -> Result<Value, String> {
    serde_json::from_reader(std::io::BufReader::new(reply.take(16 * 1024 * 1024)))
        .map_err(|_| INVALID_JSON.into())
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Resource {
    pub name: String,
    pub client_identifier: String,
    access_token: String,
    #[serde(default)]
    pub owned: bool,
    #[serde(default)]
    presence: Option<bool>,
    #[serde(default)]
    allow_sync: bool,
    #[serde(default)]
    allow_downloads: Option<bool>,
    #[serde(default)]
    connections: Vec<Endpoint>,
    #[cfg(test)]
    #[serde(skip)]
    test_base: Option<String>,
}

#[derive(Clone, Deserialize)]
struct Endpoint {
    uri: String,
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    local: bool,
    #[serde(default)]
    relay: bool,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Route {
    Local,
    Remote,
    Relay,
}

impl Endpoint {
    fn route(&self) -> Route {
        if self.relay {
            Route::Relay
        } else if self.local {
            Route::Local
        } else {
            Route::Remote
        }
    }

    // On a retry Plex can supply the address for its own DNS name. Keep the
    // exact HTTPS URL, port, SNI, certificate checks and normal proxy policy.
    fn plex_address(&self) -> Option<(String, Ipv4Addr)> {
        let ip: Ipv4Addr = self.address.as_deref()?.parse().ok()?;
        if self.relay
            || ip.is_private() != self.local
            || ip.octets()[0] == 0
            || ip.is_loopback()
            || ip.is_link_local()
            || ip.octets()[0] >= 224
        {
            return None;
        }
        let url = Url::parse(&secure_base(&self.uri)?).ok()?;
        let host = url.domain()?;
        let (prefix, domain) = host.strip_suffix(".plex.direct")?.split_once('.')?;
        if domain.is_empty()
            || !domain.bytes().all(|c| c.is_ascii_hexdigit())
            || prefix != ip.to_string().replace('.', "-")
        {
            return None;
        }
        Some((host.to_owned(), ip))
    }
}

const MAX_PROBES: usize = 12;

fn connection_choices(endpoints: &[Endpoint]) -> Vec<(Route, String)> {
    // A NAS may advertise dozens of virtual LAN interfaces. Allocate the
    // probe budget round-robin. Only count origins we actually selected.
    let mut groups = [Route::Local, Route::Remote, Route::Relay].map(|route| {
        let bases = endpoints
            .iter()
            .filter(move |c| c.route() == route)
            .filter_map(|c| secure_base(&c.uri));
        (route, bases)
    });
    let mut choices = Vec::with_capacity(MAX_PROBES);
    loop {
        let before = choices.len();
        for (route, bases) in &mut groups {
            if let Some(base) = bases.find(|url| !choices.iter().any(|(_, seen)| seen == url)) {
                choices.push((*route, base));
                if choices.len() == MAX_PROBES {
                    return choices;
                }
            }
        }
        if choices.len() == before {
            return choices;
        }
    }
}

fn secure_base(address: &str) -> Option<String> {
    let u = Url::parse(address).ok()?;
    (u.scheme() == "https"
        && u.username().is_empty()
        && u.password().is_none()
        && u.path() == "/"
        && u.query().is_none()
        && u.fragment().is_none()
        && u.has_host())
    .then(|| u.origin().ascii_serialization())
}

#[derive(Debug)]
pub struct ConnectError {
    pub message: String,
    pub retryable: bool,
}

// Do not forward reqwest errors to the interface. They may contain private
// server URLs. A Plex response takes priority over an unreachable LAN route.
#[derive(Debug)]
enum ProbeError {
    Response(String),
    Network(&'static str),
}

fn network_error(error: &reqwest::Error) -> ProbeError {
    if error.is_timeout() {
        return ProbeError::Network("délai dépassé");
    }
    let mut cause = error.source();
    while let Some(err) = cause {
        if err.is::<native_tls::Error>() {
            return ProbeError::Network("échec TLS");
        }
        if let Some(io) = err.downcast_ref::<std::io::Error>() {
            match io.raw_os_error() {
                Some(11001..=11004) => return ProbeError::Network("échec DNS"),
                Some(10051 | 10065) => return ProbeError::Network("réseau inaccessible"),
                Some(10060) => return ProbeError::Network("délai dépassé"),
                Some(10061) => return ProbeError::Network("connexion refusée"),
                Some(10054) => return ProbeError::Network("connexion interrompue"),
                _ => {}
            }
        }
        cause = err.source();
    }
    ProbeError::Network("injoignable")
}

type Probe = (Route, Result<Server, ProbeError>);

impl Resource {
    #[cfg(test)]
    pub(crate) fn fixture(id: &str, name: &str, base: &str) -> Self {
        assert!(base.starts_with("http://127.0.0.1:"));
        let mut resource: Self = serde_json::from_value(json!({
            "clientIdentifier":id, "name":name, "accessToken":"fixture"
        }))
        .unwrap();
        resource.test_base = Some(base.into());
        resource
    }
    pub fn from_response(list: &Value) -> Result<Vec<Self>, String> {
        let mut out: Vec<Self> = list
            .as_array()
            .ok_or("Liste de serveurs Plex illisible.")?
            .iter()
            .filter(|v| {
                v["provides"]
                    .as_str()
                    .is_some_and(|p| p.split(',').any(|role| role.trim() == "server"))
            })
            .filter_map(|v| serde_json::from_value::<Self>(v.clone()).ok())
            .filter(|s| !s.client_identifier.is_empty() && !s.access_token.is_empty())
            .collect();
        out.sort_by_key(|s| !s.owned);
        Ok(out)
    }
    pub fn descriptor(&self) -> Value {
        let choices = connection_choices(&self.connections);
        let has = |kind| choices.iter().any(|(route, _)| *route == kind);
        json!({"id":self.client_identifier,"name":self.name,"owned":self.owned,
            "presence":self.presence,
            "https":{"local":has(Route::Local),"remote":has(Route::Remote),"relay":has(Route::Relay)}})
    }
    pub fn connect(
        &self,
        http: &Client,
        device: &str,
        retry: bool,
    ) -> Result<Server, ConnectError> {
        let choices = connection_choices(&self.connections);
        #[cfg(test)]
        let choices = match &self.test_base {
            Some(base) => vec![(Route::Local, base.clone())],
            None => choices,
        };
        if choices.is_empty() {
            return Err(ConnectError {
                message: "Ce serveur ne propose aucune adresse HTTPS. Vérifiez les connexions sécurisées dans Plex.".into(),
                retryable: true,
            });
        }
        let only_local = choices.iter().all(|(route, _)| *route == Route::Local);
        let http = if retry {
            let mut builder = client_builder(15);
            for endpoint in &self.connections {
                if let Some((host, ip)) = endpoint.plex_address()
                    && choices
                        .iter()
                        .any(|(_, base)| secure_base(&endpoint.uri).as_ref() == Some(base))
                {
                    builder = builder.resolve(&host, (ip, 0).into());
                }
            }
            builder.build().unwrap_or_else(|_| http.clone())
        } else {
            http.clone()
        };
        let timeout = Duration::from_secs(if retry { 20 } else { 12 });
        let (tx, rx) = mpsc::channel();
        for (route, base) in choices {
            let server = Server {
                http: http.clone(),
                base,
                device: device.into(),
                token: self.access_token.clone(),
                machine: self.client_identifier.clone(),
                owned: self.owned,
                downloads: DownloadAccess::Unconfirmed,
                route,
            };
            let tx = tx.clone();
            let (downloads, sync) = (self.allow_downloads, self.allow_sync);
            thread::spawn(move || {
                let _ = tx.send((route, server.probe(downloads, sync, timeout)));
            });
        }
        drop(tx);
        select_server(rx, only_local).map_err(|mut error| {
            if self.presence == Some(false) && error.retryable {
                error.message = format!(
                    "Plex signale que ce serveur est hors ligne. {}",
                    error.message
                );
            }
            error
        })
    }
}

fn select_server(rx: mpsc::Receiver<Probe>, only_local: bool) -> Result<Server, ConnectError> {
    let mut failure = None;
    let mut issues = std::collections::BTreeMap::new();
    let (mut best, mut server) = loop {
        match rx.recv() {
            Ok((route, Ok(server))) => break (route, server),
            // Keep a concrete Plex error even when the remaining probes time out.
            Ok((route, Err(ProbeError::Response(error)))) => {
                if failure.is_none() || route == Route::Remote {
                    failure = Some(error);
                }
            }
            Ok((route, Err(ProbeError::Network(issue)))) => {
                issues.entry(route).or_insert(issue);
            }
            Err(_) => {
                if let Some(message) = failure {
                    return Err(ConnectError {
                        message,
                        retryable: false,
                    });
                }
                let message = if only_local {
                    "Plex ne propose que des adresses locales en HTTPS. Vérifiez l’accès à distance ou le relais sur le serveur.".to_owned()
                } else {
                    let direct = issues.get(&Route::Remote).copied().unwrap_or("non proposé");
                    let relay = issues.get(&Route::Relay).copied().unwrap_or("non proposé");
                    format!(
                        "Accès distant ({direct}) · Relais Plex ({relay}). Vérifiez la disponibilité du serveur."
                    )
                };
                return Err(ConnectError {
                    message,
                    retryable: true,
                });
            }
        }
    };
    // Give direct routes a short head start over a working relay. Never wait
    // for every unreachable LAN interface before opening a remote library.
    let limit = std::time::Instant::now()
        + Duration::from_millis(if best == Route::Relay { 1500 } else { 400 });
    while best != Route::Local {
        let Ok((route, result)) =
            rx.recv_timeout(limit.saturating_duration_since(std::time::Instant::now()))
        else {
            break;
        };
        if route < best
            && let Ok(other) = result
        {
            best = route;
            server = other;
        }
    }
    Ok(server)
}

#[derive(Clone)]
pub struct Server {
    http: Client,
    base: String,
    device: String,
    token: String,
    route: Route,
    pub machine: String,
    pub owned: bool,
    downloads: DownloadAccess,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DownloadAccess {
    Profile,
    Library,
    Owner,
    Denied,
    Unconfirmed,
    Unavailable,
    Storage,
}

impl DownloadAccess {
    fn initial(owned: bool, explicit: Option<bool>, sync: bool, info: &Value) -> Self {
        if explicit == Some(false) || denies_downloads(info) {
            return Self::Denied;
        }
        if explicit == Some(true) || sync {
            return Self::Profile;
        }
        // Plex also allows the server owner to save the original source file.
        // Only the active account's verified resource establishes ownership.
        if owned {
            return Self::Owner;
        }
        Self::Unconfirmed
    }

    fn from_providers(data: &Value, machine: &str) -> Self {
        let info = &data["MediaContainer"];
        if info
            .get("machineIdentifier")
            .is_some_and(|id| id != machine)
        {
            return Self::Unavailable;
        }
        if denies_downloads(info) {
            return Self::Denied;
        }
        let Some(library) = info["MediaProvider"].as_array().and_then(|providers| {
            providers
                .iter()
                .find(|p| p["identifier"] == "com.plexapp.plugins.library")
        }) else {
            return Self::Unavailable;
        };
        if denies_downloads(library) {
            return Self::Denied;
        }
        // "protocols" advertises transport support, not permission. Plex
        // grants this user downloads via a single subscribe/download feature.
        if library["Feature"].as_array().is_some_and(|features| {
            features
                .iter()
                .any(|f| f["type"] == "subscribe" && f["flavor"] == "download")
        }) {
            Self::Library
        } else {
            Self::Unconfirmed
        }
    }

    pub fn problem(self) -> Option<&'static str> {
        Some(match self {
            Self::Profile | Self::Library | Self::Owner => return None,
            Self::Denied => {
                "Plex refuse le téléchargement pour ce profil. Vérifiez « Autoriser les téléchargements » dans les restrictions du partage."
            }
            Self::Unconfirmed => {
                "Le serveur ne signale aucun droit de téléchargement pour ce profil. Demandez au propriétaire de vérifier les restrictions du partage Plex."
            }
            Self::Unavailable => {
                "Impossible de vérifier les droits de téléchargement. Reconnectez le serveur dans les réglages."
            }
            Self::Storage => {
                "Impossible de préparer le dossier des téléchargements de ce profil sur le PC."
            }
        })
    }
}

fn denies_downloads(info: &Value) -> bool {
    let flag = &info["allowDownloads"];
    !flag.is_null() && flag != true && flag != 1 && flag != "1" && flag != "true"
}

impl Server {
    pub fn mode(&self) -> &'static str {
        match self.route {
            Route::Local => "Réseau local",
            Route::Remote => "À distance",
            Route::Relay => "Relais",
        }
    }

    pub fn is_remote(&self) -> bool {
        matches!(self.route, Route::Remote | Route::Relay)
    }

    fn probe(
        mut self,
        downloads: Option<bool>,
        sync: bool,
        timeout: Duration,
    ) -> Result<Self, ProbeError> {
        let reply = self
            .request(Method::GET, "/")
            .map_err(ProbeError::Response)?
            .header(ACCEPT, "application/json")
            .timeout(timeout)
            .send()
            .map_err(|e| network_error(&e))?;
        let info = checked(Ok(reply))
            .and_then(parse_json)
            .map_err(ProbeError::Response)?;
        let container = &info["MediaContainer"];
        if container["machineIdentifier"].as_str() != Some(&self.machine) {
            return Err(ProbeError::Response(
                "L’identité de ce serveur ne correspond pas à celle annoncée par Plex.".into(),
            ));
        }
        self.downloads = DownloadAccess::initial(self.owned, downloads, sync, container);
        Ok(self)
    }

    // Only query the selected, authenticated server. A slow or older PMS
    // must not prevent browsing, or grant access when the check fails.
    pub fn resolve_downloads(&mut self) {
        if self.downloads == DownloadAccess::Unconfirmed {
            self.downloads = self
                .request(Method::GET, "/media/providers")
                .and_then(|req| read_json(req.timeout(Duration::from_secs(5))))
                .map(|data| DownloadAccess::from_providers(&data, &self.machine))
                .unwrap_or(DownloadAccess::Unavailable);
        }
    }

    #[cfg(test)]
    pub fn local(base: &str, token: &str) -> Self {
        Self {
            http: client().unwrap(),
            base: base.into(),
            device: "test".into(),
            token: token.into(),
            route: Route::Local,
            machine: "testmachine".into(),
            owned: true,
            downloads: DownloadAccess::Profile,
        }
    }
    pub fn can_download(&self) -> bool {
        self.downloads.problem().is_none()
    }
    pub fn download_access(&self) -> DownloadAccess {
        self.downloads
    }
    pub fn restrict_downloads(&mut self, allow: bool) {
        if !allow && self.can_download() {
            self.downloads = DownloadAccess::Storage;
        }
    }
    pub fn request(&self, method: Method, path: &str) -> Result<RequestBuilder, String> {
        if !path.starts_with('/')
            || path.starts_with("//")
            || path.contains(['\\', '?', '#', '%'])
            || path.split('/').any(|p| p == ".." || p == ".")
        {
            return Err("Chemin de média invalide.".into());
        }
        with_token(
            headers(
                self.http.request(method, format!("{}{path}", self.base)),
                &self.device,
            ),
            &self.token,
        )
    }
    pub fn get(
        &self,
        path: &str,
        query: &[(&str, &str)],
        start: u32,
        size: u32,
    ) -> Result<Value, String> {
        let mut req = self.request(Method::GET, path)?.query(query);
        if size != 0 {
            req = req
                .header("X-Plex-Container-Start", start)
                .header("X-Plex-Container-Size", size);
        }
        read_json(req)
    }
    fn public_picture(&self, path: &str, width: u32) -> Option<RequestBuilder> {
        // Use the plain, redirect-disabled client. Attaching server or Home
        // credentials to the CDN request would disclose the user's session.
        let url = crate::art::public_poster(path, width)?;
        Some(self.http.get(url).timeout(Duration::from_secs(8)))
    }
    pub fn picture(
        &self,
        path: &str,
        (w, h): (u32, u32),
    ) -> Result<(&'static str, Vec<u8>), String> {
        if let Some(req) = self.public_picture(path, w) {
            return Self::read_picture(checked(req.send())?);
        }
        let photo = crate::library::valid_part_path(path)
            && path.rsplit('.').next().is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "jpeg" | "jpg" | "webp" | "png" | "heic" | "tiff" | "bmp" | "gif"
                )
            });
        if !photo && !crate::library::valid_image_path(path) {
            return Err("Illustration invalide.".into());
        }
        let (width, height) = (w.to_string(), h.to_string());
        let resized = self.request(Method::GET, "/photo/:/transcode")?.query(&[
            ("url", path),
            ("width", &width),
            ("height", &height),
            ("minSize", if photo { "0" } else { "1" }),
            ("upscale", "0"),
        ]);
        let res = checked(resized.send())
            .or_else(|_| checked(self.request(Method::GET, path)?.send()))?;
        Self::read_picture(res)
    }
    fn read_picture(res: Response) -> Result<(&'static str, Vec<u8>), String> {
        let mut image = Vec::new();
        res.take(10 * 1024 * 1024 + 1)
            .read_to_end(&mut image)
            .map_err(|_| OFFLINE)?;
        if image.len() > 10 * 1024 * 1024 {
            return Err("Image trop volumineuse.".into());
        }
        let mime = if image.starts_with(&[255, 216, 255]) {
            "image/jpeg"
        } else if image.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else if image.starts_with(b"RIFF") && image.get(8..12) == Some(b"WEBP") {
            "image/webp"
        } else {
            return Err("Image invalide.".into());
        };
        Ok((mime, image))
    }
    pub fn timeline(
        &self,
        session: &str,
        id: &str,
        state: &str,
        pos: u64,
        duration: u64,
    ) -> Result<(), String> {
        let req = self
            .request(Method::POST, "/:/timeline")?
            .header("X-Plex-Session-Identifier", session)
            .timeout(Duration::from_secs(4))
            .query(&[
                ("ratingKey", id),
                ("key", &format!("/library/metadata/{id}")),
                ("state", state),
                ("time", &pos.to_string()),
                ("duration", &duration.to_string()),
                ("identifier", "com.plexapp.plugins.library"),
            ]);
        checked(req.send())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_artwork_request_omits_session_and_device_headers() {
        let server = Server::local("http://127.0.0.1:1", "fixture");
        for url in [
            "https://metadata-static.plex.tv/a/gracenote/abc123.jpg",
            "https://images.justwatch.com/poster/285620700/s332/emily-in-paris.jpg",
        ] {
            let request = server.public_picture(url, 3840).unwrap().build().unwrap();
            assert_eq!(request.url().as_str(), url);
            assert!(request.headers().is_empty());
            assert_eq!(request.timeout(), Some(&Duration::from_secs(8)));
        }
        assert!(
            server
                .public_picture("/library/metadata/1/thumb", 3840)
                .is_none()
        );
        let source = "https://image.tmdb.org/t/p/w500/title.jpg";
        for (width, rendition) in [
            (300, "w500"),
            (640, "w780"),
            (1280, "w1280"),
            (3840, "original"),
        ] {
            let request = server
                .public_picture(source, width)
                .unwrap()
                .build()
                .unwrap();
            assert_eq!(request.url().path(), format!("/t/p/{rendition}/title.jpg"));
            assert!(request.headers().is_empty());
        }
    }

    #[test]
    fn many_lan_interfaces_cannot_hide_remote_or_relay() {
        let mut endpoints: Vec<_> = (0..24)
            .map(|n| Endpoint {
                uri: format!("https://lan-{n}.example.org:32400"),
                address: None,
                local: true,
                relay: false,
            })
            .collect();
        endpoints.extend([
            Endpoint {
                uri: "https://remote.example.org:33443".into(),
                address: None,
                local: false,
                relay: false,
            },
            Endpoint {
                uri: "https://relay.example.org".into(),
                address: None,
                local: false,
                relay: true,
            },
        ]);
        let choices = connection_choices(&endpoints);
        assert_eq!(choices.len(), MAX_PROBES);
        assert_eq!(choices[0].0, Route::Local);
        assert_eq!(
            choices[1],
            (Route::Remote, "https://remote.example.org:33443".into())
        );
        assert_eq!(
            choices[2],
            (Route::Relay, "https://relay.example.org".into())
        );

        // A duplicate listed too far down the LAN list must not consume
        // the only remote candidate before it is actually probed.
        endpoints[11].uri = endpoints[24].uri.clone();
        assert_eq!(connection_choices(&endpoints), choices);
    }

    #[test]
    fn probe_budget_counts_unique_secure_origins() {
        let endpoints: Vec<Endpoint> = serde_json::from_value(json!([
            {"uri":"https://nas.example.org:443/","local":true},
            {"uri":"https://other.example.org","local":true},
            {"uri":"https://NAS.example.org","local":true},
            {"uri":"http://remote.example.org"},
            {"uri":"https://nas.example.org"},
            {"uri":"https://relay.example.org","local":true,"relay":true}
        ]))
        .unwrap();
        assert_eq!(
            connection_choices(&endpoints),
            vec![
                (Route::Local, "https://nas.example.org".into()),
                (Route::Relay, "https://relay.example.org".into()),
                (Route::Local, "https://other.example.org".into()),
            ]
        );
    }

    #[test]
    fn direct_connection_wins_over_relay_despite_lan_errors() {
        let (tx, rx) = mpsc::channel();
        let server = Server::local("http://127.0.0.1:1", "fixture");
        tx.send((Route::Relay, Ok(server.clone()))).unwrap();
        tx.send((Route::Local, Err(ProbeError::Network("injoignable"))))
            .unwrap();
        tx.send((
            Route::Remote,
            Ok(Server {
                route: Route::Remote,
                ..server
            }),
        ))
        .unwrap();
        drop(tx);
        let selected = select_server(rx, false).unwrap();
        assert_eq!(selected.mode(), "À distance");
        assert!(selected.is_remote());
    }

    #[test]
    fn both_wan_routes_use_the_remote_buffer() {
        let mut server = Server::local("http://127.0.0.1:1", "fixture");
        assert!(!server.is_remote());
        server.route = Route::Relay;
        assert!(server.is_remote());
        assert_eq!(server.mode(), "Relais");
    }

    #[test]
    fn relay_is_used_when_direct_probes_fail() {
        let (tx, rx) = mpsc::channel();
        tx.send((Route::Remote, Err(ProbeError::Network("injoignable"))))
            .unwrap();
        tx.send((
            Route::Relay,
            Ok(Server::local("http://127.0.0.1:1", "fixture")),
        ))
        .unwrap();
        tx.send((Route::Local, Err(ProbeError::Network("injoignable"))))
            .unwrap();
        drop(tx);
        assert!(select_server(rx, false).is_ok());
    }

    #[test]
    fn failed_probes_keep_specific_errors_and_explain_lan_only() {
        let (tx, rx) = mpsc::channel();
        tx.send((
            Route::Remote,
            Err(ProbeError::Response("Accès refusé".into())),
        ))
        .unwrap();
        tx.send((Route::Local, Err(ProbeError::Network("injoignable"))))
            .unwrap();
        drop(tx);
        let error = select_server(rx, false).err().unwrap();
        assert_eq!(error.message, "Accès refusé");
        assert!(!error.retryable);
        let (tx, rx) = mpsc::channel();
        tx.send((Route::Local, Err(ProbeError::Network("injoignable"))))
            .unwrap();
        drop(tx);
        assert!(
            select_server(rx, true)
                .err()
                .unwrap()
                .message
                .contains("adresses locales")
        );
    }

    #[test]
    fn download_permission_is_explicit_and_denials_win() {
        use DownloadAccess::*;
        let yes = json!({"allowDownloads":true});
        let denied = json!({"allowDownloads":false,"allowSync":true});
        let initial = DownloadAccess::initial;
        assert_eq!(initial(false, Some(true), false, &yes), Profile);
        assert_eq!(initial(false, None, true, &json!({})), Profile);
        assert_eq!(initial(false, None, false, &yes), Unconfirmed);
        assert_eq!(
            initial(false, None, false, &json!({"allowSync":true})),
            Unconfirmed
        );
        for owned in [false, true] {
            assert_eq!(initial(owned, Some(false), true, &yes), Denied);
            assert_eq!(initial(owned, Some(true), true, &denied), Denied);
            assert_eq!(
                initial(owned, None, true, &json!({"allowDownloads":0})),
                Denied
            );
        }
        assert_eq!(initial(true, None, false, &json!({})), Owner);
        assert_eq!(initial(true, None, false, &yes), Owner);
        assert_eq!(initial(true, None, true, &json!({})), Profile);
    }

    #[test]
    fn only_a_download_subscription_on_this_servers_library_grants_shared_access() {
        use DownloadAccess::*;
        let mut data = json!({"MediaContainer":{"machineIdentifier":"abc","MediaProvider":[
            {"identifier":"tv.plex.providers.epg.cloud","Feature":[{"type":"subscribe","flavor":"download"}]},
            {"identifier":"com.plexapp.plugins.library","protocols":"stream,download",
             "Feature":[{"type":"subscribe","flavor":"record"},{"type":"content","flavor":"download"}]}
        ]}});
        let read = |v: &Value| DownloadAccess::from_providers(v, "abc");
        assert_eq!(read(&data), Unconfirmed);
        assert_eq!(read(&json!({})), Unavailable);
        data["MediaContainer"]["MediaProvider"][1]["Feature"][0]["flavor"] = json!("download");
        assert_eq!(read(&data), Library);
        assert_eq!(DownloadAccess::from_providers(&data, "xyz"), Unavailable);
        data["MediaContainer"]["allowDownloads"] = json!(false);
        assert_eq!(read(&data), Denied);
    }
    #[test]
    fn only_https_origins() {
        assert_eq!(
            secure_base("https://nas.example.com:32400/").as_deref(),
            Some("https://nas.example.com:32400")
        );
        for bad in [
            "http://nas.example.com",
            "https://user@nas.example.com",
            "https://host/path",
            "https://host/?x=1",
            "file:///foo",
        ] {
            assert!(secure_base(bad).is_none());
        }
    }
    #[test]
    fn server_tokens_stay_out_of_ui() {
        let results=Resource::from_response(&json!([
            {"name":"Non","clientIdentifier":"tv","provides":"player","accessToken":"dummy"},
            {"name":"Studio","clientIdentifier":"nas","provides":"server,player","accessToken":"secret","connections":[]}
        ])).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(
            results[0].descriptor(),
            json!({"id":"nas","name":"Studio","owned":false,"presence":null,
                "https":{"local":false,"remote":false,"relay":false}})
        );
    }

    #[test]
    fn secure_retry_only_uses_corresponding_plex_addresses() {
        let mut endpoint = Endpoint {
            uri: "https://192-168-1-8.abcd0123.plex.direct:32400".into(),
            address: Some("192.168.1.8".into()),
            local: true,
            relay: false,
        };
        assert_eq!(
            endpoint.plex_address().unwrap().1,
            Ipv4Addr::new(192, 168, 1, 8)
        );
        endpoint.relay = true;
        assert!(endpoint.plex_address().is_none());
        endpoint.relay = false;
        for uri in [
            "http://192-168-1-8.abcd0123.plex.direct:32400",
            "https://192-168-1-9.abcd0123.plex.direct:32400",
            "https://192-168-1-8.abcd0123.plex.direct.example.org",
            "https://192-168-1-8.abcd0123.plex.direct/test",
            "https://192-168-1-8.abcd0123.example.org",
        ] {
            endpoint.uri = uri.into();
            assert!(endpoint.plex_address().is_none());
        }
        endpoint.local = false;
        endpoint.uri = "https://127-0-0-1.abcd0123.plex.direct".into();
        endpoint.address = Some("127.0.0.1".into());
        assert!(endpoint.plex_address().is_none());
        endpoint.uri = "https://203-0-113-5.abcd0123.plex.direct:31400".into();
        endpoint.address = Some("203.0.113.5".into());
        assert_eq!(
            endpoint.plex_address().unwrap().1,
            Ipv4Addr::new(203, 0, 113, 5)
        );
    }

    #[test]
    fn remote_and_relay_transport_failures_are_reported_separately() {
        let (tx, rx) = mpsc::channel();
        tx.send((Route::Local, Err(ProbeError::Network("injoignable"))))
            .unwrap();
        tx.send((Route::Remote, Err(ProbeError::Network("délai dépassé"))))
            .unwrap();
        tx.send((Route::Relay, Err(ProbeError::Network("échec DNS"))))
            .unwrap();
        drop(tx);
        let result = select_server(rx, false).err().unwrap();
        assert!(result.retryable);
        assert!(result.message.contains("délai dépassé") && result.message.contains("échec DNS"));
    }
    #[test]
    fn no_alternate_origin() {
        let s = Server::local("http://127.0.0.1:1", "demo");
        for bad in [
            "//example.com",
            "/../x",
            "/a\\b",
            "https://example.com",
            "/foo?other",
            "/%2e%2e",
        ] {
            assert!(s.request(Method::GET, bad).is_err());
        }
    }
}
