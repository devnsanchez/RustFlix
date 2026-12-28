//! Optional features load only when requested. All routes stay on the selected server.
use crate::{
    library::{PAGE_SIZE, checked},
    server::{self, Server},
    style::{num, rows, value},
};
use chrono::{Local, TimeZone};
use reqwest::{Method, blocking::RequestBuilder};
use serde_json::{Value, json};

const PROVIDER: &str = "com.plexapp.plugins.library";
pub enum Edit {
    Watch(String, bool),
    Rate(String, u8),
    Create(String, String, bool),
    Add(String, String),
    Rename(String, String),
    Delete(String),
    Remove(String, String),
    Scan(String),
}
fn name(text: &str) -> Result<&str, String> {
    let s = text.trim();
    if s.is_empty() || s.chars().count() > 100 || s.chars().any(char::is_control) {
        Err("Nom de liste invalide.".into())
    } else {
        Ok(s)
    }
}
fn item_uri(s: &Server, id: &str) -> Result<String, String> {
    if s.machine.is_empty()
        || !s
            .machine
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return Err("Identifiant du serveur invalide.".into());
    }
    Ok(format!(
        "server://{}/{PROVIDER}/library/metadata/{}",
        s.machine,
        checked(id)?
    ))
}
impl Edit {
    fn request(&self, s: &Server) -> Result<RequestBuilder, String> {
        let media = |path: &str, id: &str| -> Result<RequestBuilder, String> {
            Ok(s.request(Method::PUT, path)?
                .query(&[("identifier", PROVIDER), ("key", checked(id)?)]))
        };
        Ok(match self {
            Self::Watch(id, played) => media(
                if *played {
                    "/:/scrobble"
                } else {
                    "/:/unscrobble"
                },
                id,
            )?,
            Self::Rate(id, rating) if *rating <= 10 => {
                media("/:/rate", id)?.query(&[("rating", rating)])
            }
            Self::Rate(..) => return Err("Note invalide.".into()),
            Self::Create(title, id, audio) => s.request(Method::POST, "/playlists")?.query(&[
                ("title", name(title)?),
                ("type", if *audio { "audio" } else { "video" }),
                ("smart", "0"),
                ("uri", &item_uri(s, id)?),
            ]),
            Self::Add(list, id) => s
                .request(Method::PUT, &format!("/playlists/{}/items", checked(list)?))?
                .query(&[("uri", item_uri(s, id)?)]),
            Self::Rename(list, title) => s
                .request(Method::PUT, &format!("/playlists/{}", checked(list)?))?
                .query(&[("title", name(title)?)]),
            Self::Delete(list) => {
                s.request(Method::DELETE, &format!("/playlists/{}", checked(list)?))?
            }
            Self::Remove(list, row) => s.request(
                Method::DELETE,
                &format!("/playlists/{}/items/{}", checked(list)?, checked(row)?),
            )?,
            Self::Scan(id) if s.owned => s.request(
                Method::POST,
                &format!("/library/sections/{}/refresh", checked(id)?),
            )?,
            Self::Scan(_) => return Err("Analyse réservée au propriétaire.".into()),
        })
    }
    pub fn send(&self, s: &Server) -> Result<&'static str, String> {
        let request = self.request(s)?;
        // Adding to a smart playlist would replace its generator. Never edit it this way.
        if let Self::Add(list, _) | Self::Remove(list, _) = self {
            let data = s.get(&format!("/playlists/{list}"), &[], 0, 0)?;
            let playlist = &data["MediaContainer"]["Metadata"][0];
            if (!playlist["ratingKey"].is_null() && field(playlist, "ratingKey") != *list)
                || !(playlist["smart"] == false
                    || playlist["smart"] == 0
                    || playlist["smart"] == "0")
            {
                return Err("Choisissez une liste classique et modifiable.".into());
            }
        }
        server::checked(request.send())?;
        Ok(match self {
            Self::Watch(_, true) => "Marqué comme vu.",
            Self::Watch(_, false) => "Marqué comme non vu.",
            Self::Rate(..) => "Note enregistrée.",
            Self::Create(..) => "Liste créée avec ce titre.",
            Self::Add(..) => "Titre ajouté à la liste.",
            Self::Remove(..) => "Titre retiré de la liste.",
            Self::Delete(..) => "Liste supprimée.",
            Self::Rename(..) => "Liste renommée.",
            Self::Scan(..) => "Analyse demandée au serveur.",
        })
    }
}

pub(crate) fn code(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        && !matches!(s, "." | "..")
}
pub(crate) fn provider(id: &str) -> bool {
    let Some((kind, device)) = id.rsplit_once(':') else {
        return false;
    };
    matches!(
        kind,
        "tv.plex.providers.epg.cloud"
            | "tv.plex.providers.epg.xmltv"
            | "tv.plex.providers.epg.custom"
    ) && checked(device).is_ok()
}
fn field(v: &Value, key: &str) -> String {
    v[key]
        .as_u64()
        .map(|n| n.to_string())
        .unwrap_or_else(|| value(v, key).to_owned())
}
fn slice(items: Vec<Value>, start: u32) -> Value {
    let total = items.len();
    let end = start as usize + PAGE_SIZE as usize;
    json!({"total":total,"next":(end<total).then_some(end),"items":items.into_iter().skip(start as usize).take(PAGE_SIZE as usize).collect::<Vec<_>>()})
}
pub fn tuners(s: &Server) -> Result<Value, String> {
    let data = s.get("/media/providers", &[], 0, 0)?;
    let choices:Vec<_>=rows(&data["MediaContainer"]["MediaProvider"]).iter().filter_map(|p|{
        let id=value(p,"identifier");
        if !provider(id){return None}
        let title=value(p,"title");
        Some(json!({"id":id,"title":if title.is_empty(){"TV en direct"}else{title},"source":value(p,"epgSource")}))
    }).take(24).collect();
    if choices.is_empty() {
        return Err(
            "Aucun tuner TV accessible. Vérifiez le DVR du serveur et les droits du profil.".into(),
        );
    }
    Ok(json!({"total":choices.len(),"items":choices}))
}
pub fn channels(s: &Server, id: &str, start: u32) -> Result<Value, String> {
    if !provider(id) {
        return Err("Tuner non reconnu.".into());
    }
    let body = s.get(&format!("/{id}/lineups/dvr/channels"), &[], 0, 0)?;
    let items=rows(&body["MediaContainer"]["Channel"]).iter().filter_map(|c|{
        let number=field(c,"vcn");
        let key=value(c,"gridKey");
        let tune=if code(&number){&number}else{value(c,"id")};
        if !code(tune){return None}
        Some(json!({"number":tune,"title":value(c,"title"),"hd":c["isHd"]=="1"|| c["isHd"]==true || c["isHd"]==1,"key":key}))
    }).collect();
    Ok(slice(items, start))
}
fn local_time(time: i64, format: &str) -> String {
    Local
        .timestamp_opt(time, 0)
        .single()
        .map(|t| t.format(format).to_string())
        .unwrap_or_default()
}
pub fn guide(s: &Server, id: &str, channel: &str, start: u32) -> Result<Value, String> {
    if !provider(id) || !code(channel) {
        return Err("Programme indisponible pour cette chaîne.".into());
    }
    let now = Local::now();
    let date = now.format("%Y-%m-%d").to_string();
    let data = s.get(
        &format!("/{id}/grid"),
        &[("channelGridKey", channel), ("date", &date)],
        0,
        0,
    )?;
    let items=rows(&data["MediaContainer"]["Metadata"]).iter().flat_map(|p|rows(&p["Media"]).iter().map(move|m|(p,m))).filter_map(|(p,m)|{
        let begins=m["beginsAt"].as_i64()?;
        let ends=m["endsAt"].as_i64()?;
        if ends<=now.timestamp(){return None}
        Some(json!({"time":local_time(begins,"%H:%M"),"title":value(p,"title"),"show":value(p,"grandparentTitle"),"now":begins<=now.timestamp()}))
    }).collect();
    Ok(slice(items, start))
}
pub fn tune(s: &Server, source: &str, channel: &str) -> Result<String, String> {
    if !provider(source) || !code(channel) {
        return Err("Chaîne invalide.".into());
    }
    let (_, dvr) = source.rsplit_once(':').unwrap();
    let data = server::read_json(
        s.request(
            Method::POST,
            &format!("/livetv/dvrs/{dvr}/channels/{channel}/tune"),
        )?
        .body(""),
    )?;
    let result = value(&data["MediaContainer"]["Metadata"][0]["Media"][0], "uuid");
    uuid::Uuid::parse_str(result)
        .map(|id| id.to_string())
        .map_err(|_| "Le tuner n’a pas attribué de session à cette chaîne.".into())
}
pub fn activity(s: &Server, history: bool, start: u32) -> Result<Value, String> {
    if !history && !s.owned {
        return Err("L’accès à l’activité nécessite le profil propriétaire.".into());
    }
    let data = if history {
        s.get(
            "/status/sessions/history/all",
            &[("sort", "viewedAt:desc")],
            start,
            PAGE_SIZE,
        )?
    } else {
        s.get("/status/sessions", &[], 0, 0)?
    };
    let root = &data["MediaContainer"];
    let mut list = vec![];
    for m in rows(&root["Metadata"])
        .iter()
        .take(if history { PAGE_SIZE as usize } else { 1024 })
    {
        let played = num(m, "viewedAt");
        let detail = if history && played > 0 {
            local_time(played as i64, "%d/%m/%Y · %H:%M")
        } else {
            format!(
                "{} · {}",
                value(&m["Player"], "product"),
                match value(&m["Player"], "state") {
                    "paused" => "Pause",
                    "buffering" => "Chargement",
                    _ => "Lecture",
                }
            )
        };
        list.push(json!({"title":value(m,"title"),"show":value(m,"grandparentTitle"),"info":detail,"offset":num(m,"viewOffset"),"duration":num(m,"duration"),"transcode":m["TranscodeSession"].is_object()}));
    }
    if !history {
        return Ok(slice(list, start));
    }
    let end = start as usize + list.len();
    let total = root["totalSize"].as_u64().unwrap_or(end as u64);
    Ok(
        json!({"total":total,"items":list,"next":(end>start as usize && (end as u64)<total).then_some(end)}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restricted_targets() {
        for value in ["../2", "/", "2?x=3", "..", "2#3"] {
            assert!(!code(value));
        }
        assert!(code("46.3"));
        assert!(provider("tv.plex.providers.epg.xmltv:12"));
        assert!(!provider("tv.plex.providers.epg.cloud:../../"));
        let mut s = Server::local("http://127.0.0.1:99", "test");
        assert!(Edit::Delete("../1".into()).request(&s).is_err());
        assert!(Edit::Rate("4".into(), 11).request(&s).is_err());
        s.owned = false;
        assert!(Edit::Scan("4".into()).request(&s).is_err());
        // An explicitly granted download does not grant administrative rights.
        assert!(s.can_download());
        s.restrict_downloads(false);
        assert!(!s.can_download());
    }
    #[test]
    fn user_operations_scope_and_encoding() {
        let s = Server::local("http://127.0.0.1:99", "private");
        let item = Edit::Create("Été & nuit".into(), "9".into(), true)
            .request(&s)
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(item.method(), Method::POST);
        let q = item
            .url()
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(q["title"], "Été & nuit");
        assert_eq!(
            q["uri"],
            "server://testmachine/com.plexapp.plugins.library/library/metadata/9"
        );
        assert!(!item.url().as_str().contains("private"));
        let remove = Edit::Remove("12".into(), "57".into())
            .request(&s)
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(remove.url().path(), "/playlists/12/items/57");
        let watched = Edit::Watch("3".into(), false)
            .request(&s)
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(watched.url().path(), "/:/unscrobble");
    }
}
