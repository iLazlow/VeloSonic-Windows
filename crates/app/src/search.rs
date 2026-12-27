//! What the search page shows: what the servers find, and the library where they cannot.
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use velosonic_core::api::{FOUND_ALBUMS, FOUND_ARTISTS, FOUND_SONGS};
use velosonic_core::models::{Album, Artist, Found, RadioStation, Track};
use velosonic_core::romaji;
use windows_reactor::ComponentContext;

use crate::app::{Message, VeloSonic, background};
use crate::state::{ItemKey, Page};

/// How long the typing has to pause.
const PAUSE: Duration = Duration::from_millis(300);

/// Which hits are listed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum HitKind {
    /// The best of every kind.
    #[default]
    Top,
    Artists,
    Albums,
    Songs,
    Radio,
}

/// The servers that answered.
type Answers = Vec<(i64, Found)>;

#[derive(Default)]
pub struct Finder {
    /// What the hits belong to. It follows the search box after a short pause.
    pub text: String,
    pub kind: HitKind,
    /// The servers have not answered yet.
    pub asking: bool,
    answers: Answers,
    /// Counts the searches, so that late answers are recognized.
    turn: u64,
    /// The servers have changed since they answered.
    stale: bool,
}

#[derive(Clone)]
pub enum FindStep {
    /// Nothing was typed for a while.
    Due(u64),
    Answered(u64, Arc<Answers>),
    Kind(HitKind),
    /// Enter was pressed.
    Entered,
    /// Takes one search off the list of recent ones, or all.
    Forget(Option<String>),
}

pub struct Hits {
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Arc<Vec<Track>>,
    pub stations: Vec<RadioStation>,
}

impl VeloSonic {
    /// The text in the search box has changed.
    pub fn search_for(&mut self, context: &ComponentContext<Self>, text: String) {
        // The box also reports the text we set ourselves.
        if text == self.search {
            return;
        }
        if self.search.is_empty() {
            self.finder.kind = HitKind::Top;
        }
        self.search = text;
        self.finder.turn += 1;
        if self.search.trim().is_empty() {
            self.finder.text.clear();
            self.finder.answers.clear();
            self.finder.asking = false;
            self.revision += 1;
        } else {
            let turn = self.finder.turn;
            background(context, move || {
                std::thread::sleep(PAUSE);
                Message::Find(FindStep::Due(turn))
            });
        }
        if !self.search.is_empty() && *self.page() != Page::Search {
            self.open(context, Page::Search);
        }
    }

    pub fn find_step(&mut self, context: &ComponentContext<Self>, step: FindStep) {
        match step {
            FindStep::Due(turn) if turn == self.finder.turn => self.find(context),
            FindStep::Answered(turn, answers) if turn == self.finder.turn => {
                self.finder.asking = false;
                self.finder.answers = Arc::unwrap_or_clone(answers);
                self.revision += 1;
            }
            FindStep::Due(_) | FindStep::Answered(..) => {}
            FindStep::Kind(kind) => {
                if self.finder.kind != kind {
                    self.finder.kind = kind;
                    self.scrolled().set(0.0);
                    self.revision += 1;
                }
            }
            FindStep::Entered => {
                self.remember_search();
                // Back to the hits of a text that is still in the box.
                if !self.search.is_empty() && *self.page() != Page::Search {
                    self.open(context, Page::Search);
                }
                if self.finder.text != self.search.trim() {
                    self.find(context);
                }
            }
            FindStep::Forget(text) => {
                let recent = &mut self.settings.recent_searches;
                match text {
                    Some(text) => recent.retain(|s| *s != text),
                    None => recent.clear(),
                }
                self.settings.save();
            }
        }
    }

    /// Shows what the library holds and asks the servers.
    fn find(&mut self, context: &ComponentContext<Self>) {
        let text = self.search.trim().to_string();
        if self.finder.text != text && *self.page() == Page::Search {
            self.scrolled().set(0.0);
        }
        self.finder.turn += 1;
        self.finder.stale = false;
        self.finder.answers.clear();
        self.finder.text.clone_from(&text);
        self.revision += 1;
        let clients = self.visible_clients();
        self.finder.asking = !self.settings.offline && !clients.is_empty() && !text.is_empty();
        if !self.finder.asking {
            return;
        }
        let turn = self.finder.turn;
        let (artists, tracks) = (self.library.artists.clone(), self.library.tracks.clone());
        background(context, move || {
            let mut answers = Answers::new();
            for client in clients {
                if let Ok(found) = client.search(&text) {
                    answers.push((client.server, found));
                }
            }
            // Servers also find composers and the like, whose pages would be empty.
            let listed = artists.iter().map(|a| (a.server, a.id.as_str()));
            let named = tracks.iter().flat_map(|t| {
                let main = t.artist_id.as_deref().into_iter();
                let all = main.chain(t.artists.iter().map(|a| a.id.as_str()));
                all.map(|id| (t.server, id))
            });
            let known: HashSet<(i64, &str)> = listed.chain(named).collect();
            for (server, found) in &mut answers {
                let has_page = |a: &Artist| known.contains(&(*server, a.id.as_str()));
                found.artists.retain(has_page);
            }
            Message::Find(FindStep::Answered(turn, Arc::new(answers)))
        });
    }

    /// The servers or the connection to them have changed.
    pub fn forget_answers(&mut self) {
        self.finder.turn += 1;
        self.finder.stale = true;
        self.finder.asking = false;
        self.finder.answers.clear();
        self.revision += 1;
    }

    /// Asks again if the servers have changed while another page was open.
    pub fn renew_search(&mut self, context: &ComponentContext<Self>) {
        if self.finder.stale && !self.search.trim().is_empty() {
            self.find(context);
        }
    }

    pub fn remember_search(&mut self) {
        if self.settings.remember_search(&self.search) {
            self.settings.save();
        }
    }

    pub fn found_albums(&self) -> impl Iterator<Item = &Album> {
        self.finder.answers.iter().flat_map(|(_, f)| &f.albums)
    }

    pub fn found_tracks(&self) -> impl Iterator<Item = &Track> {
        self.finder.answers.iter().flat_map(|(_, f)| &f.tracks)
    }

    pub fn hits(&self) -> Rc<Hits> {
        self.memo.get(self.revision, "hits", || {
            let wanted = self.finder.text.to_lowercase();
            let has = |text: &str| text.to_lowercase().contains(&wanted);
            let latin = self.settings.romaji;
            let answers = &self.finder.answers;
            if wanted.is_empty() {
                return Hits {
                    artists: Vec::new(),
                    albums: Vec::new(),
                    tracks: Arc::default(),
                    stations: Vec::new(),
                };
            }
            let artists = merged(
                &self.library.artists,
                answers,
                |found| &found.artists,
                |a| (a.server, &a.id),
                |a| has(&a.name),
                |a| latin && has(&romaji::artist(a.server, &a.id, &a.name)),
                FOUND_ARTISTS,
            );
            let albums = merged(
                &self.library.albums,
                answers,
                |found| &found.albums,
                |a| (a.server, &a.id),
                |a| has(a.display_name()) || has(&a.artist),
                |a| latin && (has(&romaji::album(a)) || has(&romaji::album_artist(a))),
                FOUND_ALBUMS,
            );
            let tracks = merged(
                &self.library.tracks,
                answers,
                |found| &found.tracks,
                |t| (t.server, &t.id),
                |t| has(&t.title) || has(&t.artist),
                |t| latin && (has(&romaji::title(t)) || has(&romaji::track_artist(t))),
                FOUND_SONGS,
            );
            let stations = self.remote.stations.iter();
            Hits {
                artists,
                albums,
                tracks: Arc::new(tracks),
                stations: stations.filter(|s| has(&s.name)).cloned().collect(),
            }
        })
    }
}

/// What the servers found, in their order. The library speaks for those that did not answer,
/// and for names in Latin letters, which servers may not know.
fn merged<T: Clone>(
    library: &[T],
    answers: &Answers,
    part: fn(&Found) -> &Vec<T>,
    key: fn(&T) -> (i64, &String),
    plain: impl Fn(&T) -> bool,
    latin: impl Fn(&T) -> bool,
    limit: usize,
) -> Vec<T> {
    let own = |item: &T| -> ItemKey {
        let (server, id) = key(item);
        (server, id.clone())
    };
    let mut hits: Vec<T> = Vec::new();
    for (_, found) in answers {
        hits.extend(part(found).iter().cloned());
    }
    let found: HashSet<ItemKey> = hits.iter().map(own).collect();
    let local = library.iter().filter(|item| {
        if answers.iter().any(|(server, _)| *server == key(item).0) {
            !plain(item) && latin(item) && !found.contains(&own(item))
        } else {
            plain(item) || latin(item)
        }
    });
    hits.extend(local.take(limit).cloned());
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_have_the_say_where_they_answer() {
        let artist = |server, name: &str| Artist {
            server,
            id: name.into(),
            name: name.into(),
            ..Default::default()
        };
        let library = [
            artist(1, "gone x"),
            artist(1, "kana"),
            artist(1, "new x"),
            artist(2, "two x"),
            artist(2, "other"),
        ];
        let show = |answers: &Answers, limit| -> Vec<String> {
            let hits = merged(
                &library,
                answers,
                |found| &found.artists,
                |a| (a.server, &a.id),
                |a| a.name.contains('x'),
                |a| a.name == "kana",
                limit,
            );
            hits.into_iter().map(|a| a.name).collect()
        };
        assert_eq!(show(&Vec::new(), 9), ["gone x", "kana", "new x", "two x"]);
        assert_eq!(show(&Vec::new(), 2), ["gone x", "kana"]);
        let found = |artists| Found {
            artists,
            ..Default::default()
        };
        let first = vec![(1, found(vec![artist(1, "new x")]))];
        assert_eq!(show(&first, 9), ["new x", "kana", "two x"]);
        // Nothing is an answer, too.
        let both = vec![(1, Found::default()), (2, Found::default())];
        assert_eq!(show(&both, 9), ["kana"]);
        let latin = vec![(1, found(vec![artist(1, "kana")])), (2, Found::default())];
        assert_eq!(show(&latin, 9), ["kana"]);
    }
}
