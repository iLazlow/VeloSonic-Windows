//! Animated covers from a web service, in the format of the iOS app: it answers with the address
//! of an HLS stream, whose parts together are one MP4 file.
use std::path::Path;

use serde::Deserialize;

use crate::api::encode;

pub const DEFAULT_API: &str = "https://ama.trainswift.net/api/v1/artwork/search?artist={artistName}&album={albumName}&title={songName}&isrc={isrc}";

/// Sharp enough for the player; larger ones only cost more to decode.
const WIDTH: u32 = 480;
const MAX_VIDEO: u64 = 64 * 1024 * 1024;

type Result<T> = std::result::Result<T, String>;

/// What the service is asked about.
#[derive(Clone, Debug, Default)]
pub struct Song {
    pub artist: String,
    pub album: String,
    pub title: String,
    pub isrc: String,
}

fn api_url(template: &str, song: &Song) -> String {
    // Encoded values contain no braces, so one cannot be taken for the next placeholder.
    template
        .trim()
        .replace("{artistName}", &encode(&song.artist))
        .replace("{albumName}", &encode(&song.album))
        .replace("{songName}", &encode(&song.title))
        .replace("{isrc}", &encode(&song.isrc))
}

fn get(url: &str, range: Option<(u64, u64)>) -> std::result::Result<Vec<u8>, ureq::Error> {
    let mut request = crate::net::agent().get(url);
    if let Some((start, length)) = range {
        request = request.header("Range", format!("bytes={start}-{}", start + length - 1));
    }
    let mut response = request.call()?;
    let whole = response.status() != 206;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_VIDEO)
        .read_to_vec()?;
    Ok(match range {
        // The server ignored the wish and sent everything.
        Some((start, length)) if whole => bytes
            .into_iter()
            .skip(start as usize)
            .take(length as usize)
            .collect(),
        _ => bytes,
    })
}

fn text(url: &str) -> Result<String> {
    let bytes = get(url, None).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

/// The address of the square video, `None` if there is none for this song.
pub fn find(template: &str, song: &Song) -> Result<Option<String>> {
    #[derive(Deserialize)]
    struct Answer {
        url: Option<String>,
    }
    match get(&api_url(template, song), None) {
        Ok(body) => {
            let answer: Answer = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
            Ok(answer.url.filter(|u| u.starts_with("http")))
        }
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// The value of `key` in a list like `A=1,B="2,3"`.
fn attribute<'a>(list: &'a str, key: &str) -> Option<&'a str> {
    let mut rest = list;
    while !rest.is_empty() {
        let (name, after) = rest.split_once('=')?;
        let (value, next) = match after.strip_prefix('"') {
            Some(quoted) => {
                let (value, next) = quoted.split_once('"')?;
                (value, next.strip_prefix(',').unwrap_or(next))
            }
            None => after.split_once(',').unwrap_or((after, "")),
        };
        if name.trim() == key {
            return Some(value);
        }
        rest = next;
    }
    None
}

fn resolve(base: &str, uri: &str) -> String {
    if uri.contains("://") {
        return uri.to_string();
    }
    let base = base.split(['?', '#']).next().unwrap_or(base);
    let host = base.find("://").map_or(0, |i| i + 3);
    let root = base[host..].find('/').map_or(base.len(), |i| host + i);
    if uri.starts_with('/') {
        format!("{}{uri}", &base[..root])
    } else {
        let folder = base[root..].rfind('/').map_or(base.len(), |i| root + i);
        format!("{}/{uri}", &base[..folder])
    }
}

/// The smallest H.264 version that is large enough, else the largest.
fn variant(master: &str) -> Option<&str> {
    let mut versions = Vec::new();
    let mut info = None;
    for line in master.lines().map(str::trim) {
        if let Some(list) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            info = Some(list);
        } else if !line.is_empty()
            && !line.starts_with('#')
            && let Some(list) = info.take()
            // Windows has a decoder for HEVC only from the store.
            && attribute(list, "CODECS").is_some_and(|c| c.contains("avc1"))
        {
            let width: u32 = attribute(list, "RESOLUTION")
                .and_then(|r| r.split_once('x')?.0.parse().ok())
                .unwrap_or(0);
            let bandwidth: u64 = attribute(list, "BANDWIDTH")
                .and_then(|b| b.parse().ok())
                .unwrap_or(0);
            versions.push((width, bandwidth, line));
        }
    }
    let enough = versions
        .iter()
        .filter(|v| v.0 >= WIDTH)
        .min_by_key(|v| (v.0, std::cmp::Reverse(v.1)));
    enough
        .or_else(|| versions.iter().max_by_key(|v| (v.0, v.1)))
        .map(|v| v.2)
}

/// An address, and the start and length of the part of it that is meant.
type Part<'a> = (&'a str, Option<(u64, u64)>);

/// The pieces that make up the file, `None` if they cannot be read.
fn parts(playlist: &str) -> Option<Vec<Part<'_>>> {
    let range = |text: &str, next: u64| {
        let (length, start) = match text.split_once('@') {
            Some((length, start)) => (length, start.parse().ok()?),
            None => (text, next),
        };
        let length: u64 = length.parse().ok()?;
        (length > 0).then_some((start, length))
    };
    let (mut all, mut pending, mut next) = (Vec::new(), None, 0);
    for line in playlist.lines().map(str::trim) {
        if line.starts_with("#EXT-X-KEY:") && !line.contains("METHOD=NONE") {
            return None;
        } else if let Some(list) = line.strip_prefix("#EXT-X-MAP:") {
            let part = match attribute(list, "BYTERANGE") {
                Some(text) => Some(range(text, 0)?),
                None => None,
            };
            all.push((attribute(list, "URI")?, part));
        } else if let Some(text) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            let part = range(text, next)?;
            next = part.0 + part.1;
            pending = Some(part);
        } else if !line.is_empty() && !line.starts_with('#') {
            all.push((line, pending.take()));
        }
    }
    (!all.is_empty()).then_some(all)
}

/// Puts the stream behind `url` into one file.
pub fn download(url: &str, target: &Path) -> Result<()> {
    let master = text(url)?;
    let address = resolve(url, variant(&master).ok_or("no usable video")?);
    let playlist = text(&address)?;
    let parts = parts(&playlist).ok_or("no usable video")?;
    let fetch = |uri: &str, range| get(&resolve(&address, uri), range).map_err(|e| e.to_string());
    let first = parts[0].0;
    let video = if parts.iter().all(|p| p.0 == first && p.1.is_some()) {
        // All of it lies in one file, in this order.
        fetch(first, None)?
    } else {
        let mut video = Vec::new();
        for (uri, range) in parts {
            video.extend(fetch(uri, range)?);
            if video.len() as u64 > MAX_VIDEO {
                return Err("video too large".into());
            }
        }
        video
    };
    let temp = target.with_extension("mp4part");
    std::fs::write(&temp, video)
        .and_then(|()| std::fs::rename(&temp, target))
        .map_err(|e| {
            let _ = std::fs::remove_file(&temp);
            e.to_string()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_encoded_into_the_address() {
        let song = Song {
            artist: "Tyler & {isrc}".into(),
            album: "A/B?".into(),
            title: "ü".into(),
            isrc: "X1".into(),
        };
        assert_eq!(
            api_url(
                " http://h/?a={artistName}&b={albumName}&t={songName}&i={isrc}",
                &song
            ),
            "http://h/?a=Tyler%20%26%20%7Bisrc%7D&b=A%2FB%3F&t=%C3%BC&i=X1"
        );
    }

    #[test]
    fn the_smallest_sufficient_h264_version_is_chosen() {
        let entry = |codec: &str, width: u32, bandwidth: u32| {
            format!(
                "#EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=1,BANDWIDTH={bandwidth},CODECS=\"{codec}\",\
                 RESOLUTION={width}x{width}\n{codec}-{width}-{bandwidth}\n"
            )
        };
        let all = [
            entry("hvc1.2", 486, 5),
            entry("avc1.64001f,mp4a", 1080, 9),
            entry("avc1.64001f,mp4a", 486, 3),
            entry("avc1.64001f,mp4a", 486, 4),
            entry("avc1.64001f,mp4a", 360, 2),
        ];
        assert_eq!(variant(&all.concat()), Some("avc1.64001f,mp4a-486-4"));
        assert_eq!(variant(&all[4]), Some("avc1.64001f,mp4a-360-2"));
        assert_eq!(variant(&all[0]), None);
    }

    #[test]
    fn addresses_are_relative_to_the_playlist() {
        let base = "https://h.example/a/b.m3u8?x=/y/z";
        assert_eq!(resolve(base, "c.mp4"), "https://h.example/a/c.mp4");
        assert_eq!(resolve(base, "/c.mp4"), "https://h.example/c.mp4");
        assert_eq!(resolve(base, "http://o/c"), "http://o/c");
        assert_eq!(resolve("https://h.example", "c"), "https://h.example/c");
    }

    #[test]
    fn pieces_continue_where_the_last_one_ended() {
        let list = "#EXTM3U\n#EXT-X-MAP:URI=\"v.mp4\",BYTERANGE=\"10@0\"\n#EXTINF:1,\n\
                    #EXT-X-BYTERANGE:20@10\nv.mp4\n#EXTINF:1,\n#EXT-X-BYTERANGE:5\nv.mp4\n";
        assert_eq!(
            parts(list).unwrap(),
            [
                ("v.mp4", Some((0, 10))),
                ("v.mp4", Some((10, 20))),
                ("v.mp4", Some((30, 5)))
            ]
        );
        assert_eq!(parts("#EXTM3U\na.m4s\n").unwrap(), [("a.m4s", None)]);
        assert!(parts("#EXT-X-KEY:METHOD=SAMPLE-AES\na.m4s\n").is_none());
        assert!(parts("#EXTM3U\n").is_none());
    }
}
