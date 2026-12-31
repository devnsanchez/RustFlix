//! End-to-end test of the native worker and RustPilot commands using only
//! loopback HTTP, an in-memory egui context and temporary application data.
use super::*;
use serde_json::json;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
};

const MOVIE: &str = "plex://movie/5d7768ba1234567890abcdef";
const SHOW: &str = "plex://show/5d9c08641234567890abcdef";
const LIST: &str = "GET /library/sections/watchlist/all?includeCollections=1&includeExternalMedia=1&sort=watchlistedAt%3Adesc";
const CHECK_MOVIE: &str = "GET /library/metadata/5d7768ba1234567890abcdef/userState";
const ADD_MOVIE: &str = "PUT /actions/addToWatchlist?ratingKey=5d7768ba1234567890abcdef";
const REMOVE_MOVIE: &str = "PUT /actions/removeFromWatchlist?ratingKey=5d7768ba1234567890abcdef";
const FILM: &str = "GET /library/all?type=1&guid=plex%3A%2F%2Fmovie%2F5d7768ba1234567890abcdef";
const SEARCH_MOVIE: &str = "GET /library/search?query=Les+pins&limit=49&searchTypes=movies%2Ctv&searchProviders=discover&includeMetadata=1";
const INFO_MOVIE: &str = "GET /library/metadata/5d7768ba1234567890abcdef?includeUserState=1";
const MATCH_MOVIE: &str =
    "GET /library/metadata/matches?type=1&guid=imdb%3A%2F%2Ftt1234567&includeGuids=1";

fn recommendations_fixture(app: &mut Luma, ctx: &Context) {
    let m = json!({"id":"jw:tm42","kind":"movie","title":"Les pins","group":"netflix",
        "rank":1,"year":2024,"imdb":"tt1234567","summary":"Le long du rivage."});
    app.recommendations = Some((
        Instant::now(),
        json!({"netflix":[m],"updated":"Aujourd’hui"}),
    ));
    app.pilot_request(
        "catalog.open",
        &json!({"mode":"recommendations","term":"netflix"}),
        ctx,
    )
    .unwrap();
    assert!(!app.loading);
    let page = app.pilot_request("catalog.page", &json!({}), ctx).unwrap();
    assert_eq!(page["items"][0]["rank"], 1);
    assert_eq!(page["items"][0]["id"], "jw:tm42");
    let id = json!({"id":"jw:tm42"});
    assert!(app.pilot_request("player.play", &id, ctx).is_err());
    assert!(
        app.pilot_request("catalog.select", &json!({"id":"jw:tm7"}), ctx)
            .is_err()
    );
    app.pilot_request("catalog.select", &id, ctx).unwrap();
    settle(app, ctx);
    assert_eq!(app.view.mode, "recommendation");
    assert!(app.pilot_request("player.play", &id, ctx).is_err());
}

#[test]
fn recommendation_missing_on_server_can_be_saved_and_return_to_ranking() {
    let matched = json!({"Metadata":[{"type":"movie","guid":MOVIE,"title":"Les pins",
        "Guid":[{"id":"imdb://tt1234567"}],"inWatchlist":false}]});
    fixture(
        [
            (MATCH_MOVIE, 200, matched),
            (FILM, 200, json!({"size":0})),
            (ADD_MOVIE, 204, Value::Null),
        ],
        |app, ctx| {
            recommendations_fixture(app, ctx);
            assert_eq!(app.data["availability"], "missing");
            assert!(
                app.pilot_request("catalog.select", &json!({"id":"jw:tm42"}), ctx)
                    .is_err()
            );
            assert!(
                app.pilot_request("watchlist.set", &json!({"id":MOVIE,"listed":true}), ctx)
                    .is_err()
            );
            app.pilot_request("watchlist.set", &json!({"id":"jw:tm42","listed":true}), ctx)
                .unwrap();
            settle(app, ctx);
            assert!(matches!(
                app.membership,
                Membership::Known { listed: true, .. }
            ));
            app.back();
            assert_eq!(
                (app.view.mode, app.view.term.as_str()),
                ("recommendations", "netflix")
            );
            assert!(!app.loading);
            assert_eq!(app.data["items"][0]["title"], "Les pins");
            app.finish_recommendations(Err("hors ligne".into()));
            assert!(app.recommendations_retry.is_some());
            assert!(app.error.is_empty());
            assert_eq!(app.data["items"][0]["rank"], 1);
        },
    );
}

#[test]
fn recommendations_resolve_local_copy_without_playing_external_ids() {
    let movie = json!({"type":"movie","ratingKey":"37","guid":MOVIE,"title":"Les pins"});
    let matched = json!({"Metadata":[{"type":"movie","guid":MOVIE,"title":"Les pins",
        "Guid":[{"id":"imdb://tt1234567"}],"inWatchlist":true}]});
    fixture(
        [
            (MATCH_MOVIE, 200, matched),
            (FILM, 200, json!({"Metadata":[movie]})),
            ("GET /library/metadata/37", 200, json!({"Metadata":[movie]})),
            (
                CHECK_MOVIE,
                200,
                json!({"UserState":{"watchlistedAt":12345}}),
            ),
        ],
        |app, ctx| {
            recommendations_fixture(app, ctx);
            assert_eq!(app.data["availability"], "available");
            app.pilot_request("catalog.select", &json!({"id":"jw:tm42"}), ctx)
                .unwrap();
            settle(app, ctx);
            assert_eq!((app.view.mode, app.view.id.as_str()), ("detail", "37"));
            assert!(app.playing.is_empty());
        },
    );
}

#[test]
fn restricted_profiles_and_unmatched_recommendations_never_write_to_plex() {
    fixture([(MATCH_MOVIE, 200, json!({"size":0}))], |app, ctx| {
        app.info = json!({"profileRestricted":true});
        assert!(!catalog::navigation(&app.info, false).any(|(m, ..)| m == "recommendations"));
        assert!(
            app.pilot_request("catalog.open", &json!({"mode":"recommendations"}), ctx)
                .is_err()
        );
        app.info["profileRestricted"] = false.into();
        for bad in [
            json!({"term":"invalid"}),
            json!({"start":1}),
            json!({"id":"jw:tm42"}),
        ] {
            let mut args = bad;
            args["mode"] = "recommendations".into();
            assert!(app.pilot_request("catalog.open", &args, ctx).is_err());
        }
        recommendations_fixture(app, ctx);
        assert!(matches!(app.membership, Membership::Unmatched));
        assert!(
            app.pilot_request("watchlist.set", &json!({"id":"jw:tm42","listed":true}), ctx)
                .is_err()
        );
        assert!(app.data["availability"].is_null());
    });
}

#[test]
fn watchlist_actions_fit_the_native_layout_at_minimum_and_normal_width() {
    // Measure text geometry in egui memory without windows or input events.
    let dir = std::env::temp_dir().join(format!("watch-layout-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&dir).unwrap();
    let ctx = Context::default();
    let mut app = Luma::initial(&ctx, dir.clone()).unwrap();
    app.screen = Screen::Library;
    app.info = json!({"sections":[{"id":"1","kind":"movie","title":"Films"},{"id":"2","kind":"show","title":"Séries"}]});
    for width in [820., 979., 980., 1150., 1280., 1920.] {
        for mode in ["detail", "children", "watchlist", "discover"] {
            app.view = View::new(mode, "Test");
            app.data = Arc::new(match mode {
                "detail" => {
                    json!({"title":"En mer","kind":"movie","id":"37","offset":12345,"duration":60000})
                }
                "children" => json!({"items":[{"kind":"season","id":"38","title":"Saison 1"}]}),
                _ => json!({"total":1,"items":[{"kind":"movie","title":"En mer","id":MOVIE}]}),
            });
            app.membership = Membership::Known {
                guid: MOVIE.into(),
                listed: false,
            };
            let input = RawInput {
                screen_rect: Some(area(0., 0., width, 566.)),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    app.catalog(ui, ui.max_rect());
                });
            });
            let actions = output
                .shapes
                .iter()
                .filter_map(|s| {
                    let Shape::Text(t) = &s.shape else {
                        return None;
                    };
                    let text = t.galley.text();
                    if t.pos.y < 72.
                        || !matches!(
                            text,
                            "Ajouter à la Watchlist" | "Watchlist" | "Retirer" | "Depuis le début"
                        )
                    {
                        return None;
                    }
                    let rect = Rect::from_min_size(t.pos, t.galley.size());
                    assert!(
                        rect.right() <= width && rect.bottom() <= 566.,
                        "{mode} {text} {rect:?}"
                    );
                    Some(rect)
                })
                .collect::<Vec<_>>();
            assert_eq!(
                actions.len(),
                if mode == "detail" { 2 } else { 1 },
                "{mode} {width}"
            );
            if actions.len() == 2 {
                assert!(!actions[0].intersects(actions[1]));
            }
            let navbar = output
                .shapes
                .iter()
                .filter_map(|s| {
                    let Shape::Text(t) = &s.shape else {
                        return None;
                    };
                    let text = t.galley.text();
                    if t.pos.y >= if width < 1000. { 120. } else { 72. }
                        || !matches!(
                            text,
                            "Accueil"
                                | "Recommandations"
                                | "Watchlist"
                                | "Parcourir"
                                | "Tout Plex"
                                | "RUSTFLIX"
                                | "Films"
                                | "Séries"
                        )
                    {
                        return None;
                    }
                    Some(Rect::from_min_size(t.pos, t.galley.size()))
                })
                .collect::<Vec<_>>();
            assert_eq!(
                navbar.len(),
                5 + usize::from(width >= 1280.) + 2 * usize::from(width >= 1150.)
            );
            for (i, label) in navbar.iter().enumerate() {
                assert!(
                    label.left() >= 0.
                        && label.right() <= width
                        && navbar[..i].iter().all(|other| !label.intersects(*other)),
                    "{width} {navbar:?}"
                );
            }
        }
    }
    drop(app);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn global_search_can_save_and_remove_a_film_without_a_server_copy() {
    let result = json!({"SearchResults":[{"id":"external","SearchResult":[
        {"Metadata":{"type":"movie","guid":MOVIE,"title":"Les pins","year":2024,"summary":"Synopsis"}}
    ]}]});
    fixture(
        [
            (SEARCH_MOVIE, 200, result.clone()),
            (
                CHECK_MOVIE,
                200,
                json!({"UserState":[{"ratingKey":"5d7768ba1234567890abcdef"}]}),
            ),
            (ADD_MOVIE, 204, Value::Null),
            (FILM, 200, json!({"size":0})),
            (SEARCH_MOVIE, 200, result),
            (CHECK_MOVIE, 200, json!({"UserState":{"watchlistedAt":17}})),
            (REMOVE_MOVIE, 204, Value::Null),
        ],
        |app, ctx| {
            app.search = "  Les pins  ".into();
            app.submit_search();
            settle(app, ctx);
            assert_eq!(app.view.mode, "discover");
            assert_eq!(app.search, "Les pins");
            let page = app.pilot_request("catalog.page", &json!({}), ctx).unwrap();
            assert_eq!(page["items"][0]["id"], MOVIE);
            assert!(app.set_watchlist(SHOW, true).is_err());
            let add = json!({"id":MOVIE,"listed":true});
            app.pilot_request("watchlist.set", &add, ctx).unwrap();
            settle(app, ctx);
            assert!(app.error.is_empty(), "{}", app.error);
            assert_eq!(app.data["items"][0]["inWatchlist"], true);
            app.set_watchlist(MOVIE, true).unwrap();
            assert!(!app.extra.editing);
            app.pilot_request("catalog.select", &json!({"id":MOVIE}), ctx)
                .unwrap();
            settle(app, ctx);
            assert!(app.error.contains("introuvable"));
            assert_eq!(app.view.mode, "discover");
            app.pilot_request(
                "catalog.search",
                &json!({"term":"Les pins","scope":"plex"}),
                ctx,
            )
            .unwrap();
            settle(app, ctx);
            app.discover_detail = Some(MOVIE.into());
            app.screen = Screen::Settings;
            app.back();
            assert!(app.screen == Screen::Library);
            assert_eq!(app.discover_detail.as_deref(), Some(MOVIE));
            app.set_watchlist(MOVIE, true).unwrap();
            settle(app, ctx);
            assert_eq!(app.data["items"][0]["inWatchlist"], true);
            app.back();
            assert_eq!(app.view.mode, "discover");
            assert!(app.discover_detail.is_none());
            app.set_watchlist(MOVIE, false).unwrap();
            settle(app, ctx);
            assert_eq!(app.data["items"][0]["inWatchlist"], false);
            assert!(app.error.is_empty(), "{}", app.error);
        },
    );
}

#[test]
fn discover_detail_keeps_the_recent_edit_and_filters_private_metadata() {
    let m = json!({"type":"movie","guid":MOVIE,"title":"Les pins"});
    let result = json!({"SearchResults":[{"id":"external","SearchResult":[{"Metadata":m}]}]});
    let info = json!({"Metadata":[{"type":"movie","guid":MOVIE,"title":"Les pins","year":2024,
        "summary":"Synopsis","inWatchlist":false,"private":"profile-fixture"}]});
    fixture(
        [(SEARCH_MOVIE, 200, result), (INFO_MOVIE, 200, info)],
        |app, ctx| {
            app.search = "Les pins".into();
            app.submit_search();
            settle(app, ctx);
            app.show_discover_item(&app.data["items"][0].clone());
            app.watchlist_changed(app.serial, MOVIE.into(), true);
            let end = Instant::now() + Duration::from_secs(8);
            while value(&app.data["items"][0], "summary").is_empty() {
                assert!(Instant::now() < end, "Missing Discover detail");
                app.messages(ctx);
                thread::sleep(Duration::from_millis(3));
            }
            let item = &app.data["items"][0];
            assert_eq!(item["inWatchlist"], true);
            assert_eq!(item["year"], 2024);
            assert!(!app.data.to_string().contains("profile-fixture"));
            let input = RawInput {
                screen_rect: Some(area(0., 0., 820., 566.)),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| app.catalog(ui, ui.max_rect()));
            });
            for expected in [
                "Retirer de la Watchlist",
                "Voir sur mon serveur",
                "Synopsis",
            ] {
                assert!(output.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text()==expected && t.pos.x + t.galley.size().x <=820.)), "{expected}");
            }
        },
    );
}

#[test]
fn a_refused_discover_write_preserves_the_page_and_never_marks_it_saved() {
    let result = json!({"SearchResults":[{"id":"external","SearchResult":[
        {"Metadata":{"type":"movie","guid":MOVIE,"title":"Les pins","inWatchlist":false}}
    ]}]});
    fixture(
        [(SEARCH_MOVIE, 200, result), (ADD_MOVIE, 403, Value::Null)],
        |app, ctx| {
            app.search = "Les pins".into();
            app.submit_search();
            settle(app, ctx);
            app.set_watchlist(MOVIE, true).unwrap();
            settle(app, ctx);
            assert!(app.error.contains("refusé"));
            assert_eq!(app.data["items"][0]["inWatchlist"], false);
            assert!(app.extra.notice.is_none());
        },
    );
}

fn settle(app: &mut Luma, ctx: &Context) {
    let end = Instant::now() + Duration::from_secs(8);
    while app.loading
        || app.extra.editing
        || matches!(app.membership, Membership::Checking)
        || app.data["availability"] == "checking"
    {
        assert!(Instant::now() < end, "Watchlist worker did not finish");
        app.messages(ctx);
        thread::sleep(Duration::from_millis(3));
    }
}

fn fixture<const N: usize>(
    replies: [(&'static str, u16, Value); N],
    run: impl FnOnce(&mut Luma, &Context),
) {
    let dir = std::env::temp_dir().join(format!("watchlist-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&dir).unwrap();
    let ctx = Context::default();
    let mut app = Luma::initial(&ctx, dir.clone()).unwrap();
    app.starting = false;
    app.screen = Screen::Library;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    app.server = Some(Server::local(&base, "pms-fixture"));
    let mut list = Watchlist::new(
        crate::server::client().unwrap(),
        "device".into(),
        "profile-fixture".into(),
    );
    list.test_base = Some(base);
    app.watchlist = Some(Arc::new(list));
    let worker = thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        for (request, status, root) in replies {
            let end = Instant::now() + Duration::from_secs(8);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < end =>
                    {
                        thread::sleep(Duration::from_millis(2))
                    }
                    Err(e) => panic!("missing request: {request}, {e}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&socket);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut headers).unwrap() > 0);
            }
            assert_eq!(
                headers.lines().next().unwrap(),
                format!("{request} HTTP/1.1")
            );
            let headers = headers.to_ascii_lowercase();
            let pms = request == FILM
                || request.ends_with("/media?excludeElements=Media")
                || (request.starts_with("GET /library/metadata/")
                    && !request.ends_with("/userState")
                    && !request.starts_with("GET /library/metadata/matches?")
                    && request != INFO_MOVIE);
            let credential = if pms {
                "pms-fixture"
            } else {
                "profile-fixture"
            };
            assert!(headers.contains(&format!("x-plex-token: {credential}\r\n")));
            assert_eq!(headers.matches("x-plex-token").count(), 1);
            if request == LIST {
                let offset = root["offset"].as_u64().unwrap_or_default();
                assert!(headers.contains(&format!("x-plex-container-start: {offset}\r\n")));
                assert!(headers.contains("x-plex-container-size: 48\r\n"));
                assert!(headers.contains("x-plex-language: fr\r\n"));
            }
            let body = if root.is_null() {
                String::new()
            } else {
                json!({"MediaContainer":root}).to_string()
            };
            write!(socket, "HTTP/1.1 {status} Mock\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            crate::stream::finish(&socket);
        }
    });
    run(&mut app, &ctx);
    worker.join().unwrap();
    drop(app);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn watchlist_round_trip_uses_profile_for_discover_and_server_for_playback() {
    let movie = json!({"type":"movie","ratingKey":"37","guid":MOVIE,"title":"Les pins"});
    let item = json!({"type":"movie","guid":MOVIE,"title":"Les pins","thumb":"https://metadata-static.plex.tv/a/film.jpg","Media":[{"file":"private"}]});
    fixture(
        [
            ("GET /library/metadata/37", 200, json!({"Metadata":[movie]})),
            (
                CHECK_MOVIE,
                200,
                json!({"UserState":[{"ratingKey":"5d7768ba1234567890abcdef"}]}),
            ),
            (ADD_MOVIE, 204, Value::Null),
            (LIST, 200, json!({"Metadata":[item],"totalSize":1})),
            (FILM, 200, json!({"Metadata":[movie]})),
            ("GET /library/metadata/37", 200, json!({"Metadata":[movie]})),
            (
                CHECK_MOVIE,
                200,
                json!({"UserState":{"watchlistedAt":12345}}),
            ),
            (LIST, 200, json!({"Metadata":[item],"totalSize":1})),
            (REMOVE_MOVIE, 200, Value::Null),
            (LIST, 200, json!({"size":0,"totalSize":0})),
        ],
        |app, ctx| {
            app.pilot_request("catalog.open", &json!({"mode":"detail","id":"37"}), ctx)
                .unwrap();
            settle(app, ctx);
            let state = |app: &mut Luma| app.pilot_request("state", &json!({}), ctx).unwrap();
            assert_eq!(state(app)["watchlist"]["listed"], false);
            assert!(
                app.pilot_request("watchlist.set", &json!({"id":"38","listed":true}), ctx)
                    .is_err()
            );
            let add = json!({"id":"37","listed":true});
            app.pilot_request("watchlist.set", &add, ctx).unwrap();
            assert!(app.pilot_request("watchlist.set", &add, ctx).is_err());
            settle(app, ctx);
            assert_eq!(state(app)["watchlist"]["listed"], true);
            app.pilot_request("catalog.open", &json!({"mode":"watchlist"}), ctx)
                .unwrap();
            settle(app, ctx);
            let page = app.pilot_request("catalog.page", &json!({}), ctx).unwrap();
            assert_eq!(page["items"][0]["id"], MOVIE);
            for bad in ["fixture", "private", "https://"] {
                assert!(!page.to_string().contains(bad));
                assert!(!state(app).to_string().contains(bad));
            }
            assert!(
                app.pilot_request("player.play", &json!({"id":MOVIE}), ctx)
                    .is_err()
            );
            app.pilot_request("catalog.select", &json!({"id":MOVIE}), ctx)
                .unwrap();
            settle(app, ctx);
            assert_eq!((app.view.mode, app.view.id.as_str()), ("detail", "37"));
            assert_eq!(state(app)["watchlist"]["listed"], true);
            app.pilot_request("catalog.back", &json!({}), ctx).unwrap();
            settle(app, ctx);
            assert!(
                app.pilot_request("watchlist.set", &json!({"id":SHOW,"listed":false}), ctx)
                    .is_err()
            );
            app.pilot_request("watchlist.set", &json!({"id":MOVIE,"listed":false}), ctx)
                .unwrap();
            settle(app, ctx);
            assert!(app.error.is_empty(), "{}", app.error);
            assert_eq!(app.data["items"], json!([]));
        },
    );
}

#[test]
fn a_missing_movie_can_still_be_removed_and_denials_do_not_fake_success() {
    fixture(
        [
            (
                LIST,
                200,
                json!({"Metadata":[{"type":"movie","guid":MOVIE,"title":"Les pins"}]}),
            ),
            (FILM, 200, json!({"size":0})),
            (REMOVE_MOVIE, 403, Value::Null),
        ],
        |app, ctx| {
            app.open(View::new("watchlist", "Watchlist"), true);
            settle(app, ctx);
            app.select_watchlist(MOVIE).unwrap();
            settle(app, ctx);
            assert_eq!(app.view.mode, "watchlist");
            assert!(app.error.contains("introuvable"));
            app.set_watchlist(MOVIE, false).unwrap();
            settle(app, ctx);
            assert!(app.error.contains("refusé"));
            assert!(app.extra.notice.is_none());
            assert_eq!(app.data["items"][0]["id"], MOVIE);
        },
    );
}

#[test]
fn restricted_profile_can_go_from_series_to_actor_to_movie_on_server() {
    let series = json!({"type":"show","ratingKey":21,"title":"En mer",
        "Role":[{"tag":"Maya Laurent","role":"Camille","tagKey":"1234567890abcdefabcdefab"}],
        "Director":[{"tag":"Alix Val","id":43}]});
    let movie = json!({"type":"movie","ratingKey":37,"title":"Brume",
        "Role":[{"tag":"Maya Laurent","role":"Sophie","tagKey":"1234567890abcdefabcdefab"}]});
    fixture(
        [
            (
                "GET /library/metadata/21/children",
                200,
                json!({"Metadata":[{"type":"season","ratingKey":22,"parentRatingKey":21}]}),
            ),
            (
                "GET /library/metadata/21",
                200,
                json!({"Metadata":[series]}),
            ),
            (
                "GET /library/people/1234567890abcdefabcdefab/media?excludeElements=Media",
                200,
                json!({"Metadata":[series,movie]}),
            ),
            ("GET /library/metadata/37", 200, json!({"Metadata":[movie]})),
        ],
        |app, ctx| {
            app.info = json!({"profileRestricted":true});
            app.open(View::new("children", "En mer").with_id("21"), true);
            settle(app, ctx);
            let page = app.pilot_request("catalog.page", &json!({}), ctx).unwrap();
            assert_eq!(page["people"][0]["role"], "Camille");
            assert_eq!(page["people"][1]["job"], "Director");
            assert_eq!(page["items"][0]["id"], "22");
            app.pilot_request(
                "catalog.select",
                &json!({"id":page["people"][0]["id"]}),
                ctx,
            )
            .unwrap();
            let end = Instant::now() + Duration::from_secs(8);
            assert_eq!(app.data["plexPending"], false);
            while app.data["serverPending"] == true {
                assert!(Instant::now() < end);
                app.messages(ctx);
                thread::sleep(Duration::from_millis(3));
            }
            assert_eq!(app.data["total"], 2);
            app.pilot_request("catalog.select", &json!({"id":"37"}), ctx)
                .unwrap();
            settle(app, ctx);
            assert_eq!(app.data["people"][0]["role"], "Sophie");
            assert_eq!(app.history.last().unwrap().mode, "person");
            assert!(app.playing.is_empty());
        },
    );
}

#[test]
fn series_without_parent_guid_checks_the_show_and_preserves_playback_on_outage() {
    fixture(
        [
            (
                "GET /library/metadata/21/children",
                200,
                json!({"Metadata":[{"type":"season","ratingKey":22,"parentRatingKey":21}]}),
            ),
            (
                "GET /library/metadata/21",
                200,
                json!({"Metadata":[{"type":"show","ratingKey":21,"guid":SHOW}]}),
            ),
            (
                "GET /library/metadata/5d9c08641234567890abcdef/userState",
                503,
                Value::Null,
            ),
            (
                "GET /library/metadata/5d9c08641234567890abcdef/userState",
                200,
                json!({"UserState":[{"watchlistedAt":"1234"}]}),
            ),
            (
                "PUT /actions/removeFromWatchlist?ratingKey=5d9c08641234567890abcdef",
                204,
                Value::Null,
            ),
        ],
        |app, ctx| {
            app.open(View::new("children", "En mer").with_id("21"), true);
            settle(app, ctx);
            assert!(matches!(app.membership, Membership::Failed(_)));
            assert_eq!(app.data["items"][0]["id"], "22");
            assert!(app.set_watchlist("21", true).is_err());
            app.check_membership();
            settle(app, ctx);
            app.set_watchlist("21", false).unwrap();
            settle(app, ctx);
            assert!(matches!(
                app.membership,
                Membership::Known { listed: false, .. }
            ));
        },
    );
}
