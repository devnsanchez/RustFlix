//! Discover uses a person's global tagKey. A numeric server tag belongs to PMS only.
use super::{DISCOVER, Method, Value, Watchlist, art, card, json, number, server};
use crate::{credits, style::value};
use std::{cmp::Reverse, collections::BTreeMap, thread, time::Duration};

const INVALID: &str = "Filmographie Plex illisible. Réessayez dans un instant.";

fn credit_label<'a>(job: &str, role: &'a str) -> &'a str {
    match job {
        "actor" | "appeared" if !role.is_empty() => role,
        "actor" => credits::job_label("Role"),
        "appeared" => "Apparition",
        "director" => credits::job_label("Director"),
        "writer" => credits::job_label("Writer"),
        "producer" => credits::job_label("Producer"),
        "creator" => credits::job_label("Creator"),
        "music" | "composer" => credits::job_label("Composer"),
        "editor" => credits::job_label("Editor"),
        "cinematographer" => credits::job_label("Cinematographer"),
        _ => "Équipe",
    }
}

fn filmography(body: &Value) -> Result<Value, String> {
    let root = &body["MediaContainer"];
    let groups = match root.get("CreditGroup") {
        Some(Value::Array(groups)) => groups.as_slice(),
        None if number(&root["size"]) == Some(0) => &[],
        _ => return Err(INVALID.into()),
    };
    // One title can appear in several groups, and a person can play several parts.
    let mut titles = BTreeMap::<String, (Value, Vec<String>)>::new();
    let mut partial = false;
    for group in groups {
        let Some(rows) = group["Credit"].as_array() else {
            partial |= number(&group["size"]) != Some(0);
            continue;
        };
        for row in rows {
            let raw = &row["Metadata"];
            let Some(item) = card(raw, None) else {
                partial = true;
                continue;
            };
            let guid = value(&item, "id").to_ascii_lowercase();
            if raw.get("ratingKey").is_some()
                && !super::parse(&guid)
                    .is_some_and(|(_, key)| key.eq_ignore_ascii_case(value(raw, "ratingKey")))
            {
                partial = true;
                continue;
            }
            let (_, labels) = titles.entry(guid).or_insert_with(|| (item, Vec::new()));
            let label = credit_label(value(group, "type"), credits::character(row));
            if !labels.iter().any(|s| s == label) {
                labels.push(label.to_owned());
            }
        }
    }
    let mut items: Vec<_> = titles
        .into_values()
        .map(|(mut item, labels)| {
            item["credit"] = labels.join(" · ").into();
            item
        })
        .collect();
    items.sort_by_key(|item| Reverse(number(&item["year"])));
    let mut result = json!({"partial":partial});
    result["items"] = Value::Array(items);
    Ok(result)
}

fn add_profile(result: &mut Value, body: &Value, key: &str) {
    let Some([profile]) = body["MediaContainer"]["Metadata"]
        .as_array()
        .map(Vec::as_slice)
    else {
        return;
    };
    if profile.get("type").is_some_and(|kind| kind != "person")
        || profile
            .get("metadataId")
            .is_some_and(|id| !id.as_str().is_some_and(|s| s.eq_ignore_ascii_case(key)))
        || credits::person_key(profile).is_some_and(|id| !id.eq_ignore_ascii_case(key))
    {
        return;
    }
    result["bio"] = value(profile, "summary")
        .trim()
        .chars()
        .take(12_000)
        .collect::<String>()
        .into();
    result["born"] = credits::date(value(profile, "bornAt")).into();
    result["died"] = credits::date(value(profile, "diedAt")).into();
    result["birthplace"] = value(profile, "birthPlace")
        .trim()
        .chars()
        .take(256)
        .collect::<String>()
        .into();
    result["thumb"] = art::plex_poster(value(profile, "thumb")).into();
}

impl Watchlist {
    pub(crate) fn filmography(&self, key: &str) -> Result<Value, String> {
        if key.len() != 24 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("Identifiant de personne Plex invalide.".into());
        }
        let path = format!("/library/people/{key}");
        let fetch = |path: &str, seconds| {
            let req = self
                .request(Method::GET, DISCOVER, path)?
                .timeout(Duration::from_secs(seconds));
            server::parse_json(server::checked(req.send())?)
        };
        thread::scope(|scope| {
            // The profile is optional. Give it a shorter deadline in parallel.
            let bio = thread::Builder::new().spawn_scoped(scope, || fetch(&path, 2));
            let mut result = filmography(&fetch(&format!("{path}/credits"), 8)?)?;
            if let Ok(handle) = bio
                && let Ok(Ok(body)) = handle.join()
            {
                add_profile(&mut result, &body, key);
            }
            Ok(result)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };
    const KEY: &str = "1234567890abcdefabcdefab";

    #[test]
    fn groups_merge_roles_without_confusing_the_server_with_discover() {
        let film =
            json!({"title":"Le port","ratingKey":KEY,"type":"movie","year":"2018","key":"private"});
        let show = json!({"title":"La baie","ratingKey":KEY,"type":"show","year":2024});
        let body = json!({"MediaContainer":{"CreditGroup":[
            {"type":"actor","Credit":[
                {"role":"Lou", "Metadata":film}, {"role":"Lou","Metadata":film},
                {"role":"Sam","Metadata":film}, {"role":"Alex","Metadata":show}
            ]},
            {"type":"director","Credit":[{"Metadata":film}]},
            {"type":"writer","Credit":[
                {"Metadata":{"title":"Perdu","type":"movie","ratingKey":"73"}},
                {"Metadata":{"title":"Conflit","type":"movie","guid":format!("plex://movie/{KEY}"),"ratingKey":"invalid"}}
            ]}
        ]}});
        let data = filmography(&body).unwrap();
        assert_eq!(data["items"].as_array().unwrap().len(), 2);
        assert_eq!(data["items"][0]["id"], format!("plex://show/{KEY}"));
        assert_eq!(data["items"][1]["credit"], "Lou · Sam · Réalisation");
        assert_eq!(data["partial"], true);
        assert!(!data.to_string().contains("private"));
    }

    #[test]
    fn profile_ignores_foreign_ids_and_untrusted_photos() {
        let mut data = json!({});
        let mut body = json!({"MediaContainer":{"Metadata":[{"metadataId":KEY,"type":"person",
            "summary":" Biographie ","bornAt":"1970-06-02","diedAt":"incorrect","birthPlace":"Lyon",
            "thumb":"https://example.org/private.jpg","External":[{"id":"private"}]}]}});
        add_profile(&mut data, &body, KEY);
        assert_eq!(data["bio"], "Biographie");
        assert_eq!(data["born"], "2 juin 1970");
        assert_eq!(data["birthplace"], "Lyon");
        assert!(data["died"].is_null() && data["thumb"].is_null());
        assert!(!data.to_string().contains("private"));
        body["MediaContainer"]["Metadata"][0]["metadataId"] = "different".into();
        let mut other = json!({});
        add_profile(&mut other, &body, KEY);
        assert_eq!(other, json!({}));
    }

    #[test]
    fn invalid_containers_do_not_look_like_empty_careers() {
        assert!(filmography(&json!({"MediaContainer":{}})).is_err());
        assert!(filmography(&json!({"MediaContainer":{"CreditGroup":{}}})).is_err());
        assert_eq!(
            filmography(&json!({"MediaContainer":{"size":0}})).unwrap()["items"],
            json!([])
        );
    }

    #[test]
    fn only_a_global_key_is_sent_and_a_missing_profile_does_not_hide_credits() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client =
            Watchlist::new(server::client().unwrap(), "device".into(), "fixture".into());
        client.test_base = Some(format!("http://{}", listener.local_addr().unwrap()));
        for bad in ["12", "../people/12345678901234", "1234567890abcde?abcdefab"] {
            assert!(client.filmography(bad).is_err());
        }
        let worker = thread::spawn(move || {
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&socket);
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    assert!(reader.read_line(&mut headers).unwrap() > 0);
                }
                assert!(
                    headers
                        .to_ascii_lowercase()
                        .contains("x-plex-token: fixture\r\n")
                );
                let (status, response) = if headers
                    .starts_with(&format!("GET /library/people/{KEY}/credits HTTP/1.1\r\n"))
                {
                    (
                        200,
                        json!({"MediaContainer":{"CreditGroup":[{"type":"writer","Credit":[{"Metadata":{
                            "type":"movie","ratingKey":KEY,"title":"Le port"
                        }}]}]}}),
                    )
                } else {
                    assert!(
                        headers.starts_with(&format!("GET /library/people/{KEY} HTTP/1.1\r\n"))
                    );
                    (404, Value::Null)
                };
                let body = response.to_string();
                write!(socket,"HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
                crate::stream::finish(&socket);
            }
        });
        let result = client.filmography(KEY).unwrap();
        worker.join().unwrap();
        assert_eq!(result["items"][0]["credit"], "Scénario");
        assert_eq!(result["partial"], false);
        assert!(result["bio"].is_null());
    }
}
