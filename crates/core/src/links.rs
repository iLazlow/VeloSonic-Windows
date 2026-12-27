//! `velosonic://` links, in the format of the iOS app: `velosonic://host[:port]/album/id`.
use crate::api::encode;

/// Opens the liked songs, whatever the server.
pub const LIKED: &str = "velosonic://favorites";
const SCHEME: &str = "velosonic://";
/// Longer than any real one; links come from anywhere.
pub const MAX_LENGTH: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Song,
    Album,
    Artist,
    Playlist,
}

const KINDS: [(Kind, &str); 4] = [
    (Kind::Song, "song"),
    (Kind::Album, "album"),
    (Kind::Artist, "artist"),
    (Kind::Playlist, "playlist"),
];

impl Kind {
    /// Key of the kind's name.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Song => "common.label.song",
            Kind::Album => "common.label.album",
            Kind::Artist => "common.label.artist",
            Kind::Playlist => "common.label.playlist",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Liked,
    Item {
        /// Name and port of the server, as [`authority`] gives it.
        host: String,
        kind: Kind,
        id: String,
    },
}

/// Name and, if written out, port of a server address.
pub fn authority(address: &str) -> String {
    let rest = address.split_once("://").map_or(address, |parts| parts.1);
    let name = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let name = name.rsplit_once('@').map_or(name, |parts| parts.1);
    name.to_lowercase()
}

/// The link to something on the server at `address`.
pub fn write(address: &str, kind: Kind, id: &str) -> String {
    let name = KINDS.iter().find(|k| k.0 == kind).map_or("", |k| k.1);
    format!("{SCHEME}{}/{name}/{}", authority(address), encode(id))
}

pub fn is_link(text: &str) -> bool {
    let scheme = text.get(..SCHEME.len());
    text.len() <= MAX_LENGTH && scheme.is_some_and(|s| s.eq_ignore_ascii_case(SCHEME))
}

pub fn read(text: &str) -> Option<Link> {
    let text = text.trim();
    if !is_link(text) {
        return None;
    }
    let host = authority(text);
    if host == "favorites" {
        return Some(Link::Liked);
    }
    let path = text[SCHEME.len()..].split(['?', '#']).next()?;
    let mut parts = path.split('/').skip(1);
    let name = parts.next()?;
    let kind = KINDS.iter().find(|k| k.1 == name)?.0;
    let id = decode(parts.next()?)?;
    let valid = !host.is_empty() && !id.is_empty() && !id.chars().any(char::is_control);
    valid.then_some(Link::Item { host, kind, id })
}

fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        rest = after;
        if first == b'%' {
            let digit = |i: usize| char::from(*after.get(i)?).to_digit(16);
            bytes.push((digit(0)? * 16 + digit(1)?) as u8);
            rest = &after[2..];
        } else {
            bytes.push(first);
        }
    }
    String::from_utf8(bytes).ok()
}

/// The page of an artist on Last.fm.
pub fn lastfm(artist: &str) -> String {
    format!("https://www.last.fm/music/{}", encode(artist))
}

/// A search, as the artist's number there is not known.
pub fn spotify(artist: &str) -> String {
    format!("https://open.spotify.com/search/{}", encode(artist))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_the_ones_of_the_ios_app() {
        let link = write("https://Music.example.net/sub", Kind::Album, "0aB9");
        assert_eq!(link, "velosonic://music.example.net/album/0aB9");
        let link = write("http://10.0.0.2:4533", Kind::Song, "a b/ü");
        assert_eq!(link, "velosonic://10.0.0.2:4533/song/a%20b%2F%C3%BC");
        let item = |host: &str, kind, id: &str| {
            Some(Link::Item {
                host: host.into(),
                kind,
                id: id.into(),
            })
        };
        assert_eq!(read(&link), item("10.0.0.2:4533", Kind::Song, "a b/ü"));
        assert_eq!(
            read("VeloSonic://Host/playlist/x/?y=1#z"),
            item("host", Kind::Playlist, "x")
        );
        assert_eq!(read(LIKED), Some(Link::Liked));
        assert_eq!(read("velosonic://favorites/"), Some(Link::Liked));
    }

    #[test]
    fn anything_else_is_refused() {
        for text in [
            "",
            "velosonic:",
            "velosonic://",
            "velosonic://host",
            "velosonic://host/album",
            "velosonic://host/album/",
            "velosonic://host/server/1",
            "velosonic:///album/1",
            "velosonic://host/album/%",
            "velosonic://host/album/%zz",
            "velosonic://host/album/%ff",
            "velosonic://host/album/a%00b",
            "https://host/album/1",
            "vélosonic://host/album/1",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
        let long = format!("velosonic://host/album/{}", "a".repeat(MAX_LENGTH));
        assert_eq!(read(&long), None);
    }

    #[test]
    fn artists_are_found_elsewhere() {
        assert_eq!(lastfm("AC/DC"), "https://www.last.fm/music/AC%2FDC");
        assert_eq!(
            spotify("Die Ärzte"),
            "https://open.spotify.com/search/Die%20%C3%84rzte"
        );
    }
}
