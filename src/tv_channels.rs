//! Public French-language HLS entry points. Keep the stable identifiers when
//! changing a feed. Session-specific variant and segment URLs belong to the relay.

use std::borrow::Cow;

#[derive(Clone)]
pub struct Channel {
    pub id: &'static str,
    pub name: &'static str,
    pub group: &'static str,
    pub url: Cow<'static, str>,
}

// Le Figaro TV serves its master on lefigaro.fr and its media on Freecaster.
pub const CDN_HOSTS: &[&str] = &["live.freecaster.com"];

pub const CHANNELS: &[Channel] = &[
    Channel {
        id: "france-24",
        name: "France 24",
        group: "Information",
        url: Cow::Borrowed(
            "https://live.france24.com/hls/live/2037179/F24_FR_HI_HLS/master_5000.m3u8",
        ),
    },
    Channel {
        id: "bfmtv",
        name: "BFMTV",
        group: "Information",
        url: Cow::Borrowed("https://live-cdn-stream-euw1.bfmtv.bct.nextradiotv.com/master.m3u8"),
    },
    Channel {
        id: "bfm-business",
        name: "BFM Business",
        group: "Information",
        url: Cow::Borrowed("https://live-cdn-stream-euw1.bfmb.bct.nextradiotv.com/master.m3u8"),
    },
    Channel {
        id: "le-figaro-tv",
        name: "Le Figaro TV",
        group: "Information",
        url: Cow::Borrowed("https://static.lefigaro.fr/secom/tnt.m3u8"),
    },
    Channel {
        id: "euronews",
        name: "Euronews",
        group: "Information",
        url: Cow::Borrowed(
            "https://cdn-euronews.akamaized.net/live/eds/euronews-fr/25026/index.m3u8",
        ),
    },
    Channel {
        id: "tv5monde-info",
        name: "TV5MONDE Info",
        group: "Information",
        url: Cow::Borrowed("https://tvf-tvfm.otteravision.com/tvf/tvfm/tvfm_720.m3u8"),
    },
    Channel {
        id: "bfm2",
        name: "BFM2",
        group: "Information",
        url: Cow::Borrowed("https://live-cdn-bfm2-euw1.bfmtv.bct.nextradiotv.com/master.m3u8"),
    },
    Channel {
        id: "monaco-info",
        name: "Monaco Info",
        group: "Information",
        url: Cow::Borrowed("https://webtv.monacoinfo.com/live/prod/index.m3u8"),
    },
    Channel {
        id: "africanews",
        name: "Africanews",
        group: "Information",
        url: Cow::Borrowed(
            "https://cdn-euronews.akamaized.net/live/eds/africanews-fr/25050/index.m3u8",
        ),
    },
    Channel {
        id: "africa-24",
        name: "Africa 24",
        group: "Information",
        url: Cow::Borrowed(
            "https://africa24.vedge.infomaniak.com/livecast/ik:africa24/manifest.m3u8",
        ),
    },
    Channel {
        id: "africa-24-sport",
        name: "Africa 24 Sport",
        group: "Sport",
        url: Cow::Borrowed(
            "https://africa24.vedge.infomaniak.com/livecast/ik:africa24sport/manifest.m3u8",
        ),
    },
    Channel {
        id: "tv5monde-chefs",
        name: "TV5MONDE Chefs",
        group: "Découverte",
        url: Cow::Borrowed("https://tvf-tv5ch.otteravision.com/tvf/tv5ch/tv5ch.m3u8"),
    },
    Channel {
        id: "tvmonaco",
        name: "TVMonaco",
        group: "Découverte",
        url: Cow::Borrowed(
            "https://production-fast-mcrtv.content.okast.tv/channels/2116dc08-1959-465d-857f-3619daefb66b/b702b2b9-aebd-436c-be69-2118f56f3d86/master.m3u8",
        ),
    },
    Channel {
        id: "bfm-lyon",
        name: "BFM Lyon",
        group: "Régions",
        url: Cow::Borrowed("https://live-cdn-bfmtvlyo-euw1.bfmtv.bct.nextradiotv.com/master.m3u8"),
    },
    Channel {
        id: "alpe-d-huez-tv",
        name: "Alpe d’Huez TV",
        group: "Régions",
        url: Cow::Borrowed("https://edge13.vedge.infomaniak.com/livecast/ik:adhtv/manifest.m3u8"),
    },
    Channel {
        id: "bip-tv",
        name: "Bip TV",
        group: "Régions",
        url: Cow::Borrowed("https://hls-biptv.archistream.live/hls/master.m3u8"),
    },
    Channel {
        id: "brionnais-tv",
        name: "Brionnais TV",
        group: "Régions",
        url: Cow::Borrowed("https://stream2.mandarine.media/brionnaistv/brionnaistv/playlist.m3u8"),
    },
    Channel {
        id: "canal-32",
        name: "Canal 32",
        group: "Régions",
        url: Cow::Borrowed("https://canal32-lineaire.b-cdn.net/master.m3u8"),
    },
    Channel {
        id: "iltv",
        name: "ILTV",
        group: "Régions",
        url: Cow::Borrowed("https://live.creacast.com/iltv/smil:iltv.smil/playlist.m3u8"),
    },
    Channel {
        id: "puissance-tv",
        name: "Puissance Télévision",
        group: "Régions",
        url: Cow::Borrowed(
            "https://event.vedge.infomaniak.com/livecast/ik:puissancetelevision/manifest.m3u8",
        ),
    },
    Channel {
        id: "tebeo",
        name: "Tébéo",
        group: "Régions",
        url: Cow::Borrowed("https://tebeo.streamakaci.tv/tebeo/tebeo-multi/playlist.m3u8"),
    },
    Channel {
        id: "tv3v",
        name: "TV3V",
        group: "Régions",
        url: Cow::Borrowed("https://tv3v.live-kd.com/live/tv3v/livestream/index.m3u8"),
    },
    Channel {
        id: "tv7-colmar",
        name: "TV7 Colmar",
        group: "Régions",
        url: Cow::Borrowed("https://tv7.live-kd.com/live/tv7/livestream/playlist.m3u8"),
    },
    Channel {
        id: "via-matele",
        name: "viàMatélé",
        group: "Régions",
        url: Cow::Borrowed(
            "https://5dd226f8f01e8.streamlock.net/via-matele-live/matelelive_1080/playlist.m3u8",
        ),
    },
    Channel {
        id: "vosges-tv",
        name: "Vosges Télévision",
        group: "Régions",
        url: Cow::Borrowed("https://vosgestv.live-kd.com/live/vosgestv/vosgestv/playlist.m3u8"),
    },
    Channel {
        id: "etv-guadeloupe",
        name: "ETV Guadeloupe",
        group: "Régions",
        url: Cow::Borrowed("https://edge12.vedge.infomaniak.com/livecast/ik:etvgp/manifest.m3u8"),
    },
    Channel {
        id: "tele-peyi",
        name: "Télé Péyi",
        group: "Régions",
        url: Cow::Borrowed("https://edge20.vedge.infomaniak.com/livecast/ik:33dm06/manifest.m3u8"),
    },
    Channel {
        id: "zitata-tv",
        name: "Zitata TV",
        group: "Régions",
        url: Cow::Borrowed("https://live.zitata.tv/direct-hls/playlist.m3u8"),
    },
    Channel {
        id: "bfm-alsace",
        name: "BFM Alsace",
        group: "Régions",
        url: Cow::Borrowed("https://live-cdn-bfmtvals-euw1.bfmtv.bct.nextradiotv.com/master.m3u8"),
    },
    Channel {
        id: "bfm-alpes-du-sud",
        name: "BFM Alpes du Sud",
        group: "Régions",
        url: Cow::Borrowed("https://live-cdn-bfmtvalp-euw1.bfmtv.bct.nextradiotv.com/master.m3u8"),
    },
    Channel {
        id: "bfm-haute-provence",
        name: "BFM Haute-Provence",
        group: "Régions",
        url: Cow::Borrowed("https://live-cdn-bfmtvpro-euw1.bfmtv.bct.nextradiotv.com/master.m3u8"),
    },
    Channel {
        id: "bfm-cote-azur",
        name: "BFM Côte d’Azur",
        group: "Régions",
        url: Cow::Borrowed("https://live-cdn-bfmtvcda-euw1.bfmtv.bct.nextradiotv.com/master.m3u8"),
    },
    Channel {
        id: "bfm-grand-lille",
        name: "BFM Grand Lille",
        group: "Régions",
        url: Cow::Borrowed("https://live-cdn-bfmtvlil-euw1.bfmtv.bct.nextradiotv.com/master.m3u8"),
    },
    Channel {
        id: "bfm-grand-littoral",
        name: "BFM Grand Littoral",
        group: "Régions",
        url: Cow::Borrowed("https://live-cdn-bfmtvgdl-euw1.bfmtv.bct.nextradiotv.com/master.m3u8"),
    },
    Channel {
        id: "bfm-marseille",
        name: "BFM Marseille",
        group: "Régions",
        url: Cow::Borrowed("https://live-cdn-bfmtvmar-euw1.bfmtv.bct.nextradiotv.com/master.m3u8"),
    },
    Channel {
        id: "bfm-normandie",
        name: "BFM Normandie",
        group: "Régions",
        url: Cow::Borrowed("https://live-cdn-bfmtvnor-euw1.bfmtv.bct.nextradiotv.com/master.m3u8"),
    },
    Channel {
        id: "bfm-var",
        name: "BFM Toulon Var",
        group: "Régions",
        url: Cow::Borrowed("https://live-cdn-bfmtvvar-euw1.bfmtv.bct.nextradiotv.com/master.m3u8"),
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn channel_ids_are_unique_and_safe_for_navigation() {
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for ch in CHANNELS {
            assert!(!ch.id.is_empty() && ids.insert(ch.id), "{}", ch.id);
            assert!(
                ch.id
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            );
            assert!(
                !ch.name.trim().is_empty() && names.insert(ch.name),
                "{}",
                ch.id
            );
            assert!(!ch.group.trim().is_empty(), "{}", ch.id);
        }
    }

    #[test]
    fn public_entry_points_do_not_store_credentials_or_session_parameters() {
        let mut urls = HashSet::new();
        let mut hosts = HashSet::new();
        for ch in CHANNELS {
            let url = url::Url::parse(&ch.url).expect("invalid TV address");
            assert_eq!(url.scheme(), "https");
            assert!(url.username().is_empty() && url.password().is_none());
            assert!(url.port().is_none() && url.query().is_none() && url.fragment().is_none());
            assert!(url.path().ends_with(".m3u8") && urls.insert(ch.url.as_ref()));
            hosts.insert(url.domain().expect("expected TV domain").to_owned());
        }
        for &host in CDN_HOSTS {
            assert_eq!(
                url::Host::parse(host).unwrap(),
                url::Host::Domain(host.to_owned())
            );
            assert!(!host.contains('*') && hosts.insert(host.to_owned()));
        }
    }
}
