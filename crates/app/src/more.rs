//! What the pages of artists and albums show beside the library, asked for once per start.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use velosonic_core::models::{Album, Artist, Track};
use windows_reactor::ComponentContext;

use crate::app::{Message, VeloSonic, background, plain_text};
use crate::state::{Dialog, ItemKey, Page};

/// Which of an artist's albums are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ReleaseFilter {
    #[default]
    All,
    Albums,
    Singles,
}

impl ReleaseFilter {
    /// Compilations count as albums, as on iOS.
    pub fn shows(self, album: &Album) -> bool {
        match self {
            Self::All => true,
            Self::Albums => album.is_release(&["album", "compilation"]),
            Self::Singles => album.is_release(&["single"]),
        }
    }
}

/// What a server tells about an artist.
pub struct ArtistMore {
    pub top: Arc<Vec<Track>>,
    pub biography: String,
    pub similar: Vec<Artist>,
}

#[derive(Default)]
pub struct More {
    pub artists: HashMap<ItemKey, ArtistMore>,
    /// Albums suggested on the page of another one.
    pub albums: HashMap<ItemKey, Arc<Vec<Album>>>,
    pending: HashSet<Page>,
    pub filter: ReleaseFilter,
    pub whole_biography: bool,
    /// The album of the open dialog as its server describes it.
    pub details: Option<(ItemKey, Value)>,
}

#[derive(Clone)]
pub enum MoreStep {
    /// `None` if the server did not answer.
    Artist(ItemKey, Arc<Option<ArtistMore>>),
    Album(ItemKey, Option<Arc<Vec<Album>>>),
    Details(ItemKey, Arc<Value>),
    Filter(ReleaseFilter),
    WholeBiography(bool),
    Web(String),
}

impl VeloSonic {
    /// Asks for what the open page lacks.
    pub fn load_more(&mut self, context: &ComponentContext<Self>) {
        let page = self.base_page().clone();
        let (Page::Artist(server, id) | Page::Album(server, id)) = &page else {
            return;
        };
        let key = (*server, id.clone());
        if self.settings.offline
            || self.more.pending.contains(&page)
            || self.more.artists.contains_key(&key)
            || self.more.albums.contains_key(&key)
        {
            return;
        }
        let Some(client) = self.client(key.0).cloned() else {
            return;
        };
        self.more.pending.insert(page.clone());
        if matches!(page, Page::Album(..)) {
            background(context, move || {
                let found = client.album_list("random", 20, 0).ok().map(|mut all| {
                    all.retain(|a| a.id != key.1);
                    Arc::new(all)
                });
                Message::More(MoreStep::Album(key, found))
            });
            return;
        }
        let name = self.artist_name(key.0, &key.1);
        background(context, move || {
            // Servers find the most played songs by name.
            let top = name.map(|name| client.top_songs(&name, 10));
            let info = client.artist_info(&key.1, 20);
            let more = if let (Some(Err(_)) | None, Err(_)) = (&top, &info) {
                None
            } else {
                let info = info.unwrap_or_default();
                let mut seen = HashSet::new();
                let mut similar = info.similar_artist;
                // The same artist may be listed twice under different numbers.
                similar.retain(|a| {
                    !a.id.is_empty() && a.id != key.1 && seen.insert(a.name.to_lowercase())
                });
                Some(ArtistMore {
                    top: Arc::new(top.and_then(Result::ok).unwrap_or_default()),
                    biography: plain_text(&info.biography.unwrap_or_default()),
                    similar,
                })
            };
            Message::More(MoreStep::Artist(key, Arc::new(more)))
        });
    }

    pub fn more_step(&mut self, step: MoreStep) {
        match step {
            MoreStep::Artist(key, found) => {
                self.more
                    .pending
                    .remove(&Page::Artist(key.0, key.1.clone()));
                if let Some(Some(found)) = Arc::into_inner(found) {
                    self.more.artists.insert(key, found);
                    self.revision += 1;
                }
            }
            MoreStep::Album(key, found) => {
                self.more.pending.remove(&Page::Album(key.0, key.1.clone()));
                if let Some(found) = found {
                    self.more.albums.insert(key, found);
                    self.revision += 1;
                }
            }
            MoreStep::Details(key, album) => {
                self.more.details = Arc::into_inner(album).map(|album| (key, album));
            }
            MoreStep::Filter(filter) => self.more.filter = filter,
            MoreStep::WholeBiography(on) => self.more.whole_biography = on,
            MoreStep::Web(address) => crate::shell::open_web(&address),
        }
    }

    /// Featured artists are missing from the server's artist list; their songs still name them.
    pub fn artist_name(&self, server: i64, id: &str) -> Option<String> {
        let listed = self.library.artists.iter();
        let similar = self.more.artists.values().flat_map(|more| &more.similar);
        listed
            .chain(similar)
            .find(|a| a.server == server && a.id == id)
            .map(|a| a.name.clone())
            .or_else(|| {
                let tracks = self.library.tracks.iter().chain(self.found_tracks());
                let tracks = tracks.filter(|t| t.server == server);
                let mut all = tracks.flat_map(|t| t.artist_refs());
                all.find(|a| a.id == id).map(|a| a.name)
            })
    }

    /// Opens the dialog about an album and fills in what the library does not hold.
    pub fn show_album(&mut self, context: &ComponentContext<Self>, album: Album) {
        let key = (album.server, album.id.clone());
        self.more.details = None;
        self.dialog = Some(Dialog::Album(Box::new(album)));
        if self.settings.offline {
            return;
        }
        if let Some(client) = self.client(key.0).cloned() {
            background(context, move || {
                let album = client.album_details(&key.1).unwrap_or_default();
                Message::More(MoreStep::Details(key, Arc::new(album)))
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn albums_are_told_from_singles() {
        let album = |kinds: &[&str]| Album {
            release_types: kinds.iter().map(|k| k.to_string()).collect(),
            ..Album::default()
        };
        let shown = |filter: ReleaseFilter| {
            [
                &["Album"][..],
                &["single"],
                &["album", "Compilation"],
                &["EP"],
                &[],
            ]
            .map(|kinds| filter.shows(&album(kinds)))
        };
        assert_eq!(shown(ReleaseFilter::All), [true; 5]);
        assert_eq!(
            shown(ReleaseFilter::Albums),
            [true, false, true, false, false]
        );
        assert_eq!(
            shown(ReleaseFilter::Singles),
            [false, true, false, false, false]
        );
    }
}
