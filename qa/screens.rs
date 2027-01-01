// Render actual native widgets over fictional data. No credential lookup or real server.
use super::*;
use eframe::App;
use serde_json::json;
use winit::platform::windows::EventLoopBuilderExtWindows;

fn sample(ctx: &Context) -> Luma {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("qa")
        .join(uuid::Uuid::new_v4().simple().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = Luma::initial(ctx, dir).unwrap();
    app.starting = false;
    app.screen = Screen::Library;
    app.info = json!({"name":"Salon","mode":"À distance","sections":[{"id":"11","title":"Films","kind":"movie"},{"id":"12","title":"Séries","kind":"show"}]});
    let collection:Vec<Value>=["La dernière séance","Le lac des brumes","Aurore","La traversée","Sous les étoiles","Escapade"].iter().enumerate().map(|(i,name)|
        json!({"title":name,"id":(i+1).to_string(),"kind":"movie","year":2024,"quality":"4K","offset":424000,"duration":6005000,"summary":"Dans un village de montagne, un projectionniste prépare une séance en plein air au bord du lac.","genres":"Drame · Aventure"})
    ).collect();
    let shows: Vec<Value> = [
        "Rivages",
        "Cap Nord",
        "L’atelier",
        "Les falaises",
        "Horizons",
        "Reflets",
        "Le col",
    ]
    .iter()
    .enumerate()
    .map(|(i, name)| json!({"title":name,"id":(i+10).to_string(),"kind":"show","year":2024}))
    .collect();
    app.data = Arc::new(
        json!({"resume":{"items":[season()["items"][1]]},"recentMovies":{"items":collection},"recentShows":{"items":shows}}),
    );
    app
}

fn season() -> Value {
    let rows = [
        (
            "Le phare",
            "De retour sur l’île, Léa retrouve le carnet de bord de son grand-père.",
        ),
        (
            "La carte oubliée",
            "Une annotation en marge du carnet indique le chemin d’une crique inaccessible à marée haute.",
        ),
        (
            "Les grandes marées",
            "Le village se prépare à affronter une tempête venue du large.",
        ),
        (
            "Un signal dans la nuit",
            "La radio du phare capte un étrange appel.",
        ),
        (
            "Le passage",
            "Léa et Paul partent explorer les grottes de la côte.",
        ),
        (
            "Le retour des bateaux",
            "Au petit matin, les premières voiles apparaissent à l’horizon.",
        ),
    ];
    let items = rows
        .iter()
        .enumerate()
        .map(|(i, (name, summary))| {
            json!({
                "title":name,"id":(i+21).to_string(),"kind":"episode","summary":summary,
                "show":"Rivages","showId":"10","season":2,"seasonId":"12","episode":i+1,
                "duration":2680000+i*39000,"watched":i==0,"offset":if i==1 {941000} else {0},
            })
        })
        .collect::<Vec<_>>();
    json!({"items":items, "total":rows.len()})
}

// Exercise the native layout without a window or input events. The test only
// keeps the visible text bounds from the in-memory egui layout pass.
fn layout(ctx: &Context, app: &mut Luma, height: f32) -> Vec<(String, Rect)> {
    sized_layout(ctx, app, 1280., height)
}

fn sized_layout(ctx: &Context, app: &mut Luma, width: f32, height: f32) -> Vec<(String, Rect)> {
    let input = RawInput {
        screen_rect: Some(area(0., 0., width, height)),
        ..Default::default()
    };
    ctx.run(input, |ctx| {
        CentralPanel::default()
            .frame(Frame::NONE.fill(BG))
            .show(ctx, |ui| app.catalog(ui, ui.max_rect()));
    })
    .shapes
    .into_iter()
    .filter_map(|s| {
        let Shape::Text(text) = s.shape else {
            return None;
        };
        let rect = Rect::from_min_size(text.pos, text.galley.size());
        s.clip_rect
            .contains(rect.center())
            .then(|| (text.galley.text().to_owned(), rect))
    })
    .collect()
}

#[test]
fn plex_cover_refresh_preserves_edits_and_only_one_return_action() {
    let ctx = Context::default();
    let mut app = sample(&ctx);
    let id = "plex://movie/5d9c08641234567890abcdef";
    app.view = View::new("plex-title", "Le phare");
    app.discover_detail = Some(id.into());
    app.history.push(View::new("home", "Accueil"));
    app.data = Arc::new(
        json!({"items":[{"kind":"movie", "id":id, "title":"Le phare",
        "art":"old", "thumb":"cover", "inWatchlist":true}], "creditRequest":id}),
    );
    app.merge_discover_info(Some(
        json!({"id":id,"art":"full","thumb":"","inWatchlist":false}),
    ));
    let item = &app.data["items"][0];
    assert_eq!(item["art"], "full");
    assert_eq!(item["thumb"], "cover");
    assert_eq!(item["inWatchlist"], true);
    for width in [626., 820., 1000., 1280., 1920., 2560., 3840.] {
        let labels = sized_layout(&ctx, &mut app, width, 1080.);
        assert_eq!(labels.iter().filter(|(s, _)| s == "Retour").count(), 1);
        let back = visible(&labels, "Retour");
        let title = visible(&labels, "Le phare");
        let search = visible(&labels, "Voir sur mon serveur");
        assert!(back.top() > app.bar_height(width));
        assert!(title.bottom() < search.top() && search.right() < width);
    }
}

#[test]
fn completed_items_have_a_folder_action_in_list_and_details() {
    let ctx = Context::default();
    let mut app = sample(&ctx);
    let item = json!({"id":"8","title":"Le phare","kind":"movie","protected":true,
        "duration":6005000,"bytes":1659342425});
    app.view = View::new("offline", "Téléchargements");
    app.data = Arc::new(json!({"items":[item], "total":1}));
    for width in [820., 1280., 2560.] {
        let labels = sized_layout(&ctx, &mut app, width, 840.);
        let reveal = visible(&labels, "Ouvrir le dossier");
        assert!(reveal.left() > visible(&labels, "Le phare").right());
        assert!(reveal.right() < width);
    }
    app.view = View::new("file", "Le phare").with_id("8");
    app.data = Arc::new(item);
    for width in [626., 820., 1280.] {
        let labels = sized_layout(&ctx, &mut app, width, 1080.);
        assert!(visible(&labels, "Ouvrir le dossier").right() < width);
    }
}

#[test]
fn credits_and_filmography_fit_both_window_sizes() {
    let ctx = Context::default();
    let mut app = sample(&ctx);
    let cast = json!([
        {"name":"Maya Laurent","job":"Role","role":"Camille"},
        {"name":"Jules Marin","job":"Role","role":"Noé"},
        {"name":"Alix Val","job":"Director"},
        {"name":"Simon Clair","job":"Writer"}
    ]);
    let mut film = json!({"kind":"movie","id":"44","title":"Brume","people":cast,
        "facts":[["Pays","France"],["Studio","Atelier du lac"],["Sortie","9 juin 2021"]]});
    for width in [820., 1280., 1920.] {
        app.view = View::new("detail", "Brume").with_id("44");
        app.data = Arc::new(film.clone());
        let labels = sized_layout(&ctx, &mut app, width, 2400.);
        let mut previous = 0.;
        for name in [
            "Distribution",
            "Maya Laurent",
            "Camille",
            "Équipe",
            "Alix Val",
            "Réalisation",
            "Détails",
            "Pays",
            "France",
        ] {
            let rect = visible(&labels, name);
            assert!(
                rect.top() >= previous - 1. && rect.right() <= width,
                "{name} / {width} {rect:?} {previous}"
            );
            previous = rect.bottom();
        }
        assert!(visible(&labels, "Maya Laurent").right() < visible(&labels, "Jules Marin").left());
        assert!(visible(&labels, "Alix Val").right() < visible(&labels, "Simon Clair").left());
        app.view = View::new("children", "Brume").with_id("44");
        film["kind"] = "show".into();
        app.data = Arc::new(
            json!({"series":film,"items":[{"kind":"season","id":"45","title":"Saison 1"}]}),
        );
        let labels = sized_layout(&ctx, &mut app, width, 2400.);
        assert!(
            visible(&labels, "Distribution et détails").bottom()
                < visible(&labels, "Saison 1").top()
        );
        assert!(visible(&labels, "Saison 1").bottom() < visible(&labels, "Distribution").top());
        film["kind"] = "movie".into();
        app.view = View::new("person", "Maya Laurent");
        app.view.subject = Some(Arc::new(cast[0].clone()));
        app.data = Arc::new(
            json!({"global":{"bio":"Biographie fictive","born":"4 avril 1980"},
            "items":[{"id":"44","title":"Brume","kind":"movie","year":2021,"credit":"Camille"},
            {"id":"plex://show/5d9c08641234567890abcdef","kind":"show","title":"En mer","credit":"Scénario"}]}),
        );
        let labels = sized_layout(&ctx, &mut app, width, 1400.);
        for name in [
            "Maya Laurent",
            "Biographie",
            "Filmographie",
            "Brume",
            "Camille",
            "En mer",
            "Scénario",
        ] {
            assert!(visible(&labels, name).right() <= width);
        }
        app.view.term = "local".into();
        let labels = sized_layout(&ctx, &mut app, width, 1400.);
        visible(&labels, "Brume");
        assert!(!labels.iter().any(|(s, _)| s == "En mer"));
    }
}

#[test]
fn recommendations_show_all_ranks_and_actions_across_window_sizes() {
    let ctx = Context::default();
    let mut app = sample(&ctx);
    let mut catalog = json!({"updated":"02/03 à 09:00"});
    for (key, ..) in crate::recommendations::PLATFORMS {
        catalog[key]=Value::Array((1..=10).map(|i|json!({
            "id":format!("jw:tm{i}:{key}"),"title":format!("Le rivage {i}"), "year":2026,"date":"2026-03-01",
            "kind":"movie", "rank":i, "group":key
        })).collect());
    }
    for width in [640., 820., 980., 1000., 1150., 1280., 1920.] {
        app.view = View::new("recommendations", "Recommandations");
        app.view.term = "rankings".into();
        app.data = Arc::new(crate::recommendations::page(&catalog, "rankings"));
        let labels = sized_layout(&ctx, &mut app, width, 14000.);
        let tabs = ["Dernières sorties", "Populaires", "Top 10 par plateforme"];
        for label in tabs {
            visible(&labels, label);
        }
        let mut platforms = Vec::<Rect>::new();
        for (_, name, _) in crate::recommendations::PLATFORMS {
            let rect = visible(&labels, name);
            assert!(rect.left() >= 0. && rect.right() <= width);
            assert!(platforms.iter().all(|other| rect.top() > other.bottom()));
            platforms.push(rect);
        }
        assert_eq!(labels.iter().filter(|(s, _)| s == "TOP 10").count(), 8);
        for (index, heading) in platforms.iter().enumerate() {
            let bottom = platforms.get(index + 1).map_or(14000., |r| r.top());
            let ranks = labels
                .iter()
                .filter(|(_, r)| r.top() > heading.bottom() && r.bottom() < bottom)
                .filter_map(|(label, _)| label.parse::<usize>().ok())
                .collect::<Vec<_>>();
            assert_eq!(ranks, (1..=10).collect::<Vec<_>>());
        }
        for i in 1..=10 {
            let rank = visible(&labels, &i.to_string());
            assert!(rank.right() <= width);
            assert!(rank.bottom() < visible(&labels, &format!("Le rivage {i}")).top());
        }
        app.view = View::new("recommendation", "Le rivage").with_id("jw:tm1");
        app.data = Arc::new(catalog["netflix"][0].clone());
        app.membership = Membership::Known {
            guid: "fixture".into(),
            listed: false,
        };
        let labels = sized_layout(&ctx, &mut app, width, 566.);
        let save = visible(&labels, "Ajouter à la Watchlist");
        let server = visible(
            &labels,
            if width < 700. {
                "Mon serveur"
            } else {
                "Chercher sur le serveur"
            },
        );
        assert!(save.right() < server.left() && server.right() <= width && save.bottom() <= 566.);
    }
}

#[test]
fn recommendations_separate_new_and_popular_movies_and_series() {
    let ctx = Context::default();
    let mut app = sample(&ctx);
    for (term, films, shows) in [
        ("", "Films récemment sortis", "Nouvelles séries"),
        ("popular", "Films populaires", "Séries populaires"),
    ] {
        app.view = View::new("recommendations", "Recommandations");
        app.view.term = term.into();
        app.data = Arc::new(json!({"items":[
            {"id":"jw:tm1","kind":"movie","title":"Le film","group":"newMovies","date":"2026-01-01"},
            {"id":"jw:ts2","kind":"show","title":"La série","group":"newShows","date":"2026-01-05"}
        ]}));
        let labels = layout(&ctx, &mut app, 1280.);
        assert!(visible(&labels, films).bottom() < visible(&labels, "Le film").top());
        assert!(visible(&labels, "Le film").bottom() < visible(&labels, shows).top());
        assert!(visible(&labels, shows).bottom() < visible(&labels, "La série").top());
    }
}

fn visible(labels: &[(String, Rect)], text: &str) -> Rect {
    labels
        .iter()
        .find_map(|(name, rect)| (name == text).then_some(*rect))
        .unwrap_or_else(|| panic!("Missing visible label {text:?}"))
}

#[test]
#[ignore = "Headless benchmark: run alone in release mode"]
fn bench_season_layout() {
    let ctx = Context::default();
    let mut app = sample(&ctx);
    app.view = View::new("season", "Rivages — Saison 2").with_id("12");
    for count in [24, 480, 2400] {
        let mut base = season()["items"][0].take();
        base["watched"] = false.into();
        let items = (1..=count)
            .map(|i| {
                let mut item = base.clone();
                item["id"] = i.to_string().into();
                item["episode"] = i.into();
                item["watched"] = (i < count).into();
                item["offset"] = if i == count { 9000.into() } else { 0.into() };
                item
            })
            .collect::<Vec<_>>();
        let mut page = json!({"total":count});
        page["items"] = Value::Array(items);
        app.data = Arc::new(page);
        let run = |app: &mut Luma| {
            let input = RawInput {
                screen_rect: Some(area(0., 0., 1280., 810.)),
                ..Default::default()
            };
            std::hint::black_box(ctx.run(input, |ctx| {
                CentralPanel::default()
                    .frame(Frame::NONE.fill(BG))
                    .show(ctx, |ui| app.catalog(ui, ui.max_rect()));
            }));
        };
        for _ in 0..50 {
            run(&mut app);
        }
        let mut samples = (0..1000)
            .map(|_| {
                let start = Instant::now();
                run(&mut app);
                start.elapsed()
            })
            .collect::<Vec<_>>();
        samples.sort_unstable();
        println!(
            "season {count}: p50={:?} p95={:?} p99={:?} max={:?}",
            samples[499], samples[949], samples[989], samples[999]
        );
    }
}

#[test]
fn actual_egui_navigation() {
    let ctx = Context::default();
    let mut app = sample(&ctx);
    let home = app.data.clone();
    let top = layout(&ctx, &mut app, 810.);
    let mut right = 0.;
    for title in [
        "Accueil",
        "Films",
        "Séries",
        "Recommandations",
        "Watchlist",
        "Parcourir",
        "Tout Plex",
    ] {
        let rect = visible(&top, title);
        assert!(
            rect.left() >= right && rect.right() <= 1280.,
            "{title}: {rect:?}"
        );
        right = rect.right();
    }
    let films = catalog::navigation(&app.info, false)
        .find(|(mode, _, name, _)| *mode == "section" && *name == "Films")
        .map(|(mode, id, name, _)| View::new(mode, name).with_id(id))
        .unwrap();
    app.open(films, false);
    assert_eq!(app.view, View::new("section", "Films").with_id("11"));
    app.data = Arc::new(home["recentMovies"].clone());
    app.screen = Screen::Settings;
    visible(&layout(&ctx, &mut app, 810.), "Réglages");
    app.back();
    assert!(app.screen == Screen::Library);
    assert_eq!(app.view.id, "11");
    app.open(View::new("home", "Accueil"), false);
    app.data = home;
    let labels = layout(&ctx, &mut app, 810.);
    assert!(visible(&labels, "Détails").right() < visible(&labels, "Voir la saison").left());
    let episode = &app.data["resume"]["items"][0];
    let detail = catalog::next_view(episode);
    app.open(detail, true);
    assert_eq!(app.view.mode, "detail");
    assert_eq!(app.view.id, "22");
}

#[test]
fn season_from_home_episode_and_show() {
    let ctx = Context::default();
    let mut app = sample(&ctx);
    let episodes = season();
    app.data = Arc::new(json!({"resume":{"items":[episodes["items"][1]]}}));
    visible(&layout(&ctx, &mut app, 810.), "Voir la saison");
    let expected = View::new("season", "Rivages — Saison 2").with_id("12");
    app.open(catalog::season_view(&app.data["resume"]["items"][0]), true);
    assert_eq!(app.view, expected);
    app.data = Arc::new(episodes.clone());
    visible(&layout(&ctx, &mut app, 810.), "La carte oubliée");
    app.pilot_request("catalog.select", &json!({"id":"22"}), &ctx)
        .unwrap();
    assert_eq!(app.view.mode, "detail");
    assert_eq!(app.view.id, "22");
    app.data = Arc::new(episodes["items"][1].clone());
    visible(&layout(&ctx, &mut app, 810.), "Voir la saison");
    app.open(catalog::season_view(&app.data), true);
    assert_eq!(app.view, expected);
    app.data = Arc::new(episodes);
    visible(&layout(&ctx, &mut app, 810.), "Autres saisons");
    let episode = &app.data["items"][0];
    let show = View::new("children", value(episode, "show")).with_id(value(episode, "showId"));
    app.open(show, true);
    assert_eq!(app.view, View::new("children", "Rivages").with_id("10"));
    app.data = Arc::new(
        json!({"items":[{"kind":"season","id":"12","title":"Saison 2","show":"Rivages"}]}),
    );
    app.pilot_request("catalog.select", &json!({"id":"12"}), &ctx)
        .unwrap();
    assert_eq!(app.view, expected);
}

#[test]
fn last_episode_is_reachable_without_a_page_change() {
    let ctx = Context::default();
    let mut app = sample(&ctx);
    app.view = View::new("season", "Saison 1").with_id("100");
    let items = (1..=62)
        .map(|i| json!({"kind":"episode", "episode":i, "title":format!("Partie {i}"), "id":i.to_string()}))
        .collect::<Vec<_>>();
    app.data = Arc::new(json!({"items":items, "total":62}));
    let first = layout(&ctx, &mut app, 810.);
    visible(&first, "Partie 1");
    assert!(!first.iter().any(|(title, _)| title == "Partie 62"));

    // Expand the in-memory viewport to measure every row in the same list.
    let all = layout(&ctx, &mut app, 8192.);
    let mut bottom = 0.;
    for i in 1..=62 {
        let rect = visible(&all, &format!("Partie {i}"));
        assert!(rect.top() > bottom);
        bottom = rect.bottom();
    }
    assert!(bottom > 810. && bottom <= 8192.);
    assert_eq!(app.view.start, 0);
    assert!(app.data["next"].is_null());
    app.pilot_request("catalog.select", &json!({"id":"62"}), &ctx)
        .unwrap();
    assert_eq!(app.view.mode, "detail");
    assert_eq!(app.view.id, "62");
}
struct Capture {
    app: Luma,
    step: usize,
    waiting: bool,
}
impl App for Capture {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        let names = [
            "accueil-natif",
            "reglages-natifs",
            "association-fictive",
            "profils-fictifs",
            "catalogue-natif",
            "fiche-native",
            "tv-native",
            "playlist-native",
            "episode-natif",
            "saison-native",
            "offline-natif",
            "confirmation-native",
        ];
        let snap = ctx.input(|i| {
            i.events.iter().find_map(|e| {
                if let Event::Screenshot { image, .. } = e {
                    Some(image.clone())
                } else {
                    None
                }
            })
        });
        if let Some(img) = snap {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join("qa")
                .join(format!("{}.png", names[self.step]));
            let rgba: Vec<u8> = img.pixels.iter().flat_map(|p| p.to_array()).collect();
            image::save_buffer(
                path,
                &rgba,
                img.width() as u32,
                img.height() as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            self.step += 1;
            self.waiting = false;
            if self.step == names.len() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            match self.step {
                1 => self.app.screen = Screen::Settings,
                2 => {
                    self.app.screen = Screen::Pair;
                    self.app.code = "TEST".into();
                    self.app.qr = qr_texture(ctx, "TEST");
                }
                3 => {
                    self.app.screen = Screen::Profiles;
                    self.app.choices = vec![
                        json!({"id":"1","title":"Salon","protected":false}),
                        json!({"id":"2","title":"Famille","protected":true}),
                    ];
                }
                4 => {
                    self.app.screen = Screen::Library;
                    self.app.view = View::new("section", "Films").with_id("11");
                    self.app.data =
                        Arc::new(json!({"items":self.app.data["recentMovies"]["items"],"total":6}));
                }
                5 => {
                    self.app.view = View::new("detail", "Fiche");
                    self.app.server = Some(Server::local("http://127.0.0.1:1", "demo"));
                    self.app.extra.root = Some(self.app.prefs.parent().unwrap().to_owned());
                    let mut m = self.app.data["items"][0].clone();
                    m["versions"] = json!([{"label":"Version 1 · 4K · HEVC · MKV","index":0,"subtitles":2,"parts":1},{"label":"Version 2 · 1080p · H264","index":1}]);
                    self.app.data = Arc::new(m);
                }
                6 => {
                    self.app.view = View::new("channels", "Télévision du salon")
                        .with_id("tv.plex.providers.epg.cloud:23");
                    self.app.data = Arc::new(
                        json!({"items":[{"number":"1","title":"Rivages","key":"demo","hd":true},{"number":"2","title":"Sommets","key":"demo2","hd":false}],"total":2}),
                    );
                }
                7 => {
                    self.app.view = View::new("playlist", "Randonnée").with_id("32");
                    self.app.data = Arc::new(
                        json!({"items":[{"title":"La mer","kind":"track","show":"Ma musique","playlistItem":"12","duration":198000},{"title":"La montagne","kind":"track","show":"Ma musique","playlistItem":"13","duration":222000}],"total":2}),
                    );
                    let mut job =
                        DownloadJob::new(json!({"id":"42","title":"Fichier de démonstration"}));
                    job.transfer.bytes = 130;
                    job.transfer.total = 400;
                    self.app.extra.downloads.active.push(job);
                }
                8 => {
                    self.app.extra.downloads.active.clear();
                    self.app.view = View::new("detail", "La carte oubliée").with_id("22");
                    self.app.data = Arc::new(season()["items"][1].clone());
                }
                9 => {
                    self.app.view = View::new("season", "Rivages — Saison 2").with_id("12");
                    self.app.data = Arc::new(season());
                }
                10 => {
                    self.app.view = View::new("file", "Fichier").with_id("20");
                    self.app.server = None;
                    self.app.extra.local = true;
                    self.app.info = json!({"name":"Sur ce PC","mode":"Hors connexion"});
                    self.app.data = Arc::new(
                        json!({"title":"Promenade","bytes":241555000,"kind":"movie","duration":4000000}),
                    );
                }
                11 => {
                    self.app.extra.confirm = Some(extras::Confirm::RemoveFile("20".into()));
                }
                _ => {}
            }
        }
        self.app.update(ctx, frame);
        if !self.waiting {
            self.waiting = true;
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::default()));
        }
        ctx.request_repaint_after(Duration::from_millis(50));
    }
}
// Optional benchmark in the native test harness, outside the shipped binary.
// The same app, offline stream and playback worker handle this silent clip.
struct Watch {
    app: Luma,
    started: Instant,
}
impl Watch {
    fn new(ctx: &Context) -> Self {
        let mut app = sample(ctx);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/qa/mesure-lecture");
        let item = crate::offline::find(&root, "1").unwrap();
        app.extra.local = true;
        app.extra.root = Some(root);
        app.settings.small_cache = true;
        app.info = json!({"name":"Sur ce PC","mode":"Hors connexion"});
        app.view = View::new("file", "Test local").with_id("1");
        app.data = Arc::new(item);
        Self {
            app,
            started: Instant::now(),
        }
    }
}
impl App for Watch {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        if self.app.settings.surface.is_none() {
            self.app.settings.surface = crate::player::Surface::from_frame(frame, ctx);
            assert!(self.app.settings.surface.is_some());
            self.app.launch(&self.app.data.clone(), true);
        }
        self.app.update(ctx, frame);
        assert!(self.app.error.is_empty(), "{}", self.app.error);
        if self.app.playing.is_empty() {
            assert!(self.started.elapsed() >= Duration::from_secs(35));
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else {
            assert!(self.started.elapsed() < Duration::from_secs(65));
            ctx.request_repaint_after(Duration::from_secs(3));
        }
    }
}
#[test]
#[ignore = "Visual QA only, opens a temporary window and saves simulated screens to target/qa"]
fn visual_check() {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default().with_inner_size([1180., 740.]),
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "RustFlix QA — Données fictives",
        options,
        Box::new(|cc| {
            if std::env::var("LUMA_QA_MESURE").as_deref() == Ok("1080p") {
                return Ok(Box::new(Watch::new(&cc.egui_ctx)));
            }
            Ok(Box::new(Capture {
                app: sample(&cc.egui_ctx),
                step: 0,
                waiting: false,
            }))
        }),
    )
    .unwrap();
}

#[test]
fn narrow_season_preserves_search_and_correct_episode_time() {
    let ctx = Context::default();
    let mut app = sample(&ctx);
    app.view = View::new("season", "Rivages — Saison 2").with_id("12");
    app.data = Arc::new(season());
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        for width in [640., 820., 980., 1280.] {
            let mut input = RawInput {
                screen_rect: Some(area(0., 0., width, 640.)),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(scale);
            let output = ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    app.catalog(ui, ui.max_rect());
                    let rect = |id| ctx.read_response(ui.make_persistent_id(id)).unwrap().rect;
                    let scope = rect("search-scope");
                    let search = rect("Rechercher");
                    assert!(search.left() - scope.right() > 84.);
                    assert!(!search.intersects(rect("Téléchargements")));
                    assert!(!search.intersects(rect("Changer de profil")));
                });
            });
            assert_eq!(output.pixels_per_point, scale);
            for label in ["La carte oubliée", "15:41 / 45:19", "Reprendre l’épisode 2"] {
                assert!(
                    output
                        .shapes
                        .iter()
                        .any(|s| matches!(&s.shape, Shape::Text(t)
                    if t.galley.text() == label && !t.galley.elided && t.pos.y < 300.))
                );
            }
        }
    }
}

#[test]
fn home_spotlight_follows_the_selected_item_and_resets_after_refresh() {
    let ctx = Context::default();
    let mut app = sample(&ctx);
    let mut data = (*app.data).clone();
    let movie = data["recentMovies"]["items"][0].clone();
    data["resume"]["items"].as_array_mut().unwrap().push(movie);
    app.data = Arc::new(data);
    for width in [820., 1000., 1280., 1920.] {
        let input = RawInput {
            screen_rect: Some(area(0., 0., width, 715.)),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                ui.data_mut(|d| {
                    d.insert_temp(ui.make_persistent_id(("spotlight", app.serial)), 1usize)
                });
                app.home_ui(ui, &app.data.clone());
                let rect = |id| ctx.read_response(id).unwrap().rect;
                let next = rect(ui.make_persistent_id(("spotlight", true)));
                let prev = rect(ui.make_persistent_id(("spotlight", false)));
                assert!(prev.right() < next.left() && next.right() <= width);
                assert!(
                    ctx.read_response(ui.make_persistent_id("resume-season"))
                        .is_none()
                );
                let a = rect(ui.make_persistent_id(("play-resume", "22", 0usize)));
                let b = rect(ui.make_persistent_id(("play-resume", "1", 1usize)));
                assert!(a.right() < b.left() && b.right() <= width && a.top() > next.bottom());
            });
        });
        app.serial += 1;
        let home = sized_layout(&ctx, &mut app, width, 715.);
        visible(&home, "Reprendre à 15:41");
        visible(&home, "Voir la saison");
        visible(&home, "30 min restantes");
        visible(&home, "1 / 2");
    }
}

#[test]
fn live_tv_uses_the_same_catalogue_without_a_server_and_across_two_servers() {
    let ctx = Context::default();
    let mut app = sample(&ctx);
    app.reset_catalog(View::new("tv", "TV en direct"));
    let initial = app.data.clone();
    let picker = sized_layout(&ctx, &mut app, 820., 566.);
    visible(&picker, "Serveurs Plex");
    visible(&picker, "France 24");
    assert!(!picker.iter().any(|(label, _)| label == "Tuner Plex"));
    for (width, height) in [(820., 566.), (1440., 850.)] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        app.server = Some(Server::local(&address, "test"));
        app.reset_catalog(View::new("tv", "TV en direct"));
        let labels = sized_layout(&ctx, &mut app, width, height);
        assert_eq!(app.data, initial);
        assert!(!app.loading && app.error.is_empty());
        visible(&labels, "TV en direct");
        visible(&labels, "Tuner Plex");
        visible(&labels, "France 24");
        visible(&labels, "Toutes");
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}

#[test]
fn empty_home_and_failed_pages_offer_recovery_without_an_account() {
    let ctx = Context::default();
    let mut app = sample(&ctx);
    app.data = Arc::new(json!({}));
    let empty = sized_layout(&ctx, &mut app, 820., 566.);
    visible(&empty, "Explorer mes bibliothèques");
    visible(&empty, "Films");
    app.info["sections"] = json!([]);
    let no_access = sized_layout(&ctx, &mut app, 820., 566.);
    visible(&no_access, "Changer de profil");
    visible(&no_access, "Changer de serveur");
    app.view = View::new("section", "Séries");
    app.view.term = "unwatched".into();
    let filtered = sized_layout(&ctx, &mut app, 820., 566.);
    visible(&filtered, "Afficher tous les titres");
    app.data = Arc::new(Value::Null);
    app.error = "Serveur indisponible".into();
    let error = sized_layout(&ctx, &mut app, 820., 566.);
    visible(&error, "Serveur indisponible");
    visible(&error, "Réessayer");
}

#[test]
fn browse_and_profile_menus_fit_small_windows_with_restricted_libraries() {
    for width in [820., 1280.] {
        for browse in [true, false] {
            let ctx = Context::default();
            let mut app = sample(&ctx);
            app.info["profileRestricted"] = true.into();
            app.info["sections"] = Value::Array((1..=35).map(|id|json!({
                "id":id.to_string(), "title":format!("Médiathèque {id} {}", "Très long ".repeat(20)), "kind":"movie"
            })).collect());
            let mut labels = Vec::new();
            for frame in 0..4 {
                let input = RawInput {
                    screen_rect: Some(area(0., 0., width, 566.)),
                    time: Some(frame as f64),
                    ..Default::default()
                };
                let out = ctx.run(input, |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        let id = if browse {
                            ui.make_persistent_id(("navigation", "browse"))
                                .with("sections")
                        } else {
                            ui.make_persistent_id("Changer de profil").with("account")
                        };
                        ui.memory_mut(|m| m.open_popup(id));
                        app.top(ui, area(0., 0., width, app.bar_height(width)));
                    });
                });
                labels = out
                    .shapes
                    .into_iter()
                    .filter_map(|s| {
                        let Shape::Text(text) = s.shape else {
                            return None;
                        };
                        let rect = Rect::from_min_size(text.pos, text.galley.size());
                        s.clip_rect
                            .contains(rect.center())
                            .then(|| (text.galley.text().to_owned(), rect))
                    })
                    .collect();
            }
            for title in if browse {
                &[
                    "Bibliothèques",
                    "Accès rapides",
                    "Continuer à regarder",
                    "Listes de lecture",
                    "Historique",
                    "TV en direct",
                    "Changer de serveur",
                ][..]
            } else {
                &[
                    "Profil restreint",
                    "Changer de profil",
                    "Changer de serveur",
                    "Réglages",
                ][..]
            } {
                let rect = visible(&labels, title);
                assert!(
                    area(0., 0., width, 566.).contains_rect(rect),
                    "{title} {rect:?}"
                );
            }
            assert!(!labels.iter().any(|(title, _)| matches!(
                title.as_str(),
                "Activité du serveur" | "Recommandations"
            )));
        }
    }
}
