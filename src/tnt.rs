//! A private, optional extended M3U for the 25 free national positions in
//! metropolitan France. No network request is made when loading this file.
use crate::{
    tv_channels::{CHANNELS, Channel},
    tv_stream,
};
use std::{borrow::Cow, fs, io::Read, path::Path};
use url::Url;

const LIMIT: u64 = 512 * 1024;
// Arcom numbering. LCP and Public Sénat share a single broadcast slot.
const SLOTS: [(&str, &str); 25] = [
    ("tnt-01", "TF1"),
    ("tnt-02", "France 2"),
    ("tnt-03", "France 3"),
    ("tnt-04", "France 4"),
    ("tnt-05", "France 5"),
    ("tnt-06", "M6"),
    ("tnt-07", "ARTE"),
    ("tnt-08", "LCP · Public Sénat"),
    ("tnt-09", "W9"),
    ("tnt-10", "TMC"),
    ("tnt-11", "TFX"),
    ("tnt-12", "Gulli"),
    ("tnt-13", "BFMTV"),
    ("tnt-14", "CNEWS"),
    ("tnt-15", "LCI"),
    ("tnt-16", "franceinfo"),
    ("tnt-17", "CStar"),
    ("tnt-18", "T18"),
    ("tnt-19", "NOVO19"),
    ("tnt-20", "TF1 Séries Films"),
    ("tnt-21", "L’Équipe"),
    ("tnt-22", "6ter"),
    ("tnt-23", "RMC Story"),
    ("tnt-24", "RMC Découverte"),
    ("tnt-25", "RMC Life"),
];

fn read_list(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut list = String::new();
    fs::File::open(path)
        .ok()?
        .take(LIMIT + 1)
        .read_to_string(&mut list)
        .ok()?;
    (list.len() as u64 <= LIMIT).then_some(list)
}

fn slot(info: &str) -> Option<usize> {
    let (attributes, _) = info.split_once(',')?;
    let mut numbers = attributes
        .split_ascii_whitespace()
        .filter_map(|attr| attr.strip_prefix("tvg-chno="));
    let value = numbers.next()?.strip_prefix('"')?.strip_suffix('"')?;
    let n: usize = value.parse().ok()?;
    (numbers.next().is_none() && (1..=SLOTS.len()).contains(&n)).then(|| n - 1)
}

fn parse(text: &str) -> Vec<Channel> {
    let mut entries: [Option<Channel>; SLOTS.len()] = std::array::from_fn(|_| None);
    let mut lines = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if lines
        .next()
        .and_then(|line| line.split_ascii_whitespace().next())
        != Some("#EXTM3U")
    {
        return Vec::new();
    }
    let mut pending = None;
    for line in lines {
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            pending = slot(info);
            continue;
        }
        // Never interpret player options, credentials, cookies, DRM keys or
        // additional request headers supplied by an external playlist.
        let Some(i) = pending.take() else { continue };
        if line.len() > 2048
            || line.starts_with('#')
            || entries[i].is_some()
            || line.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            continue;
        }
        let Ok(url) = Url::parse(line) else { continue };
        if !tv_stream::allowed(&url)
            || url.query().is_some()
            || !url.path().ends_with(".m3u8")
            || entries
                .iter()
                .flatten()
                .any(|other| other.url == url.as_str())
        {
            continue;
        }
        let (id, name) = SLOTS[i];
        entries[i] = Some(Channel {
            id,
            name,
            group: "TNT",
            url: Cow::Owned(url.into()),
        });
    }
    entries.into_iter().flatten().collect()
}

pub fn lineup(path: &Path) -> Vec<Channel> {
    let mut stations = read_list(path).map(|s| parse(&s)).unwrap_or_default();
    let bfm = stations.iter().any(|ch| ch.id == "tnt-13");
    stations.extend(
        CHANNELS
            .iter()
            .filter(|ch| !bfm || ch.id != "bfmtv")
            .cloned(),
    );
    stations
}

pub fn number(channels: &[Channel], index: usize) -> usize {
    // Keep the 1.6.0 numbering in the absence of a list. A partial list
    // must not assign unrelated channels to missing TNT positions.
    if channels[0].group != "TNT" {
        return index + 1;
    }
    let count = channels.partition_point(|c| c.group == "TNT");
    if index < count {
        return channels[index].id[4..].parse().expect("fixed TNT number");
    }
    SLOTS.len() + 1 + index - count
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(text: &str) -> Vec<Channel> {
        let path = std::env::temp_dir().join(format!("playlist-{}.m3u", uuid::Uuid::new_v4()));
        fs::write(&path, text).unwrap();
        let list = lineup(&path);
        fs::remove_file(path).unwrap();
        list
    }

    #[test]
    fn partial_tnt_preserves_numbers_names_and_replaces_the_builtin_duplicate() {
        let list = fixture(
            "\u{feff}#EXTM3U\r\n#EXTINF:-1 tvg-chno=\"13\",B\r\nhttps://live.france24.com/b.m3u8\r\n\
             #EXTINF:-1 tvg-chno=\"3\",A\nhttps://live.france24.com/a.m3u8\n",
        );
        assert_eq!(list.len(), CHANNELS.len() + 1);
        assert_eq!((number(&list, 0), list[0].name), (3, "France 3"));
        assert_eq!((number(&list, 1), list[1].name), (13, "BFMTV"));
        assert_eq!(number(&list, 2), 26);
        assert_eq!(list.iter().filter(|c| c.name == "BFMTV").count(), 1);
    }

    #[test]
    fn untrusted_sources_options_and_nonfree_numbers_are_discarded() {
        for uri in [
            "file:///local.m3u8",
            "https://127.0.0.1/local.m3u8",
            "http://live.france24.com/a.m3u8",
            "https://a@live.france24.com/a.m3u8",
            "https://live.france24.com/a.m3u8?q=1",
            "https://live.france24.com:8443/a.m3u8",
            "https://fake.eu.cdn-redge.media.example/a.m3u8",
            "#EXTVLCOPT:http-referrer=test\nhttps://live.france24.com/a.m3u8",
        ] {
            assert!(parse(&format!("#EXTM3U\n#EXTINF:-1 tvg-chno=\"1\",X\n{uri}")).is_empty());
        }
        for value in ["0", "26", "99999", "-1", "1\" tvg-chno=\"2"] {
            assert!(
                parse(&format!(
                    "#EXTM3U\n#EXTINF:-1 tvg-chno=\"{value}\",X\nhttps://live.france24.com/a.m3u8"
                ))
                .is_empty()
            );
        }
        let original = fixture(&"x".repeat(LIMIT as usize + 1));
        assert_eq!(original.len(), CHANNELS.len());
        assert_eq!(number(&original, 0), 1);
    }

    #[test]
    fn all_25_free_positions_are_sorted_and_unique() {
        let mut text = "#EXTM3U\n".to_owned();
        for n in (1..=25).rev() {
            text.push_str(&format!(
                "#EXTINF:-1 tvg-chno=\"{n}\",T\nhttps://live.france24.com/test-{n}.m3u8\n"
            ));
        }
        let list = fixture(&text);
        assert_eq!(list.len(), CHANNELS.len() + 24);
        for (i, c) in list.iter().enumerate() {
            assert_eq!(number(&list, i), i + 1);
            assert_eq!(list.iter().filter(|other| other.id == c.id).count(), 1);
        }
    }
}
