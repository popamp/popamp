//! The covers a catalog's tracks name by `cover_url`. Each is fetched once,
//! as the catalog may reach (`Source::picture`), into
//! `catalogs/covers/`, a file a track named by its location, and read from
//! there as a file beside a track is. The player asks for the cover of the
//! track that plays and of the one picked in the library; once it came,
//! both are drawn again.

use super::LibEvent;
use crate::model::{AppEvent, Events, Model};
use crossbeam_channel::{Receiver, Sender};
use popamp_audio::source::Sources;
use popamp_core::library::{CatalogTrack, Track};
use popamp_core::meta::TrackMeta;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

/// The key a track's tags name its cover's address by.
const COVER_URL: &str = "cover_url";

/// Where the covers are kept; set once, as the player starts.
static DIR: OnceLock<PathBuf> = OnceLock::new();

/// Keeps the covers in `dir`.
pub fn keep_in(dir: PathBuf) {
    let _ = DIR.set(dir);
}

/// The file the cover of `location` is kept in, if it is a catalog's
/// track; there may be none yet.
pub fn file_of(location: &str) -> Option<PathBuf> {
    popamp_core::library::catalog_of(location)?;
    Some(DIR.get()?.join(popamp_core::text::percent_encode(location, b"")))
}

/// The address `meta` names its cover by.
pub fn url_of(meta: &TrackMeta) -> Option<&str> {
    meta.extra.get(COVER_URL)?.as_str().filter(|u| !u.is_empty())
}

/// The tracks of `had` that `given` names another cover for.
pub fn renamed(had: &[Track], given: &[CatalogTrack]) -> Vec<String> {
    let urls: HashMap<&str, Option<&str>> = given.iter().map(|t| (t.location.as_str(), url_of(&t.meta))).collect();
    let changed = had.iter().filter(|t| urls.get(t.path.as_str()).is_some_and(|&url| url != url_of(&t.meta)));
    changed.map(|t| t.path.clone()).collect()
}

/// A cover asked for: the track's location and the cover's address.
type Ask = (String, String);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Held {
    Asked,
    Here,
    /// It could not be fetched; it is not asked again until the player
    /// starts again or the catalog names another.
    Missing,
}

/// What is known of the covers asked for. Without a thread to fetch them
/// (in tests) none is ever asked.
#[derive(Default)]
pub struct CatalogCovers {
    asks: Option<Sender<Ask>>,
    held: HashMap<String, Held>,
}

impl CatalogCovers {
    pub fn new(asks: Sender<Ask>) -> CatalogCovers {
        CatalogCovers { asks: Some(asks), held: HashMap::new() }
    }

    /// Asks for the cover of `location` at `url`, unless it is kept or
    /// was asked for.
    pub fn want(&mut self, location: &str, url: &str) {
        if self.held.contains_key(location) {
            return;
        }
        let Some(file) = file_of(location) else { return };
        let held = match file.is_file() {
            true => Held::Here,
            false if self.asks.as_ref().is_some_and(|a| a.send((location.into(), url.into())).is_ok()) => Held::Asked,
            false => return,
        };
        self.held.insert(location.to_string(), held);
    }

    /// The cover of `location` came, or could not.
    pub fn came(&mut self, location: String, here: bool) {
        self.held.insert(location, if here { Held::Here } else { Held::Missing });
    }

    /// The file of `location`'s cover, once it is kept.
    pub fn here(&self, location: &str) -> Option<PathBuf> {
        (self.held.get(location) == Some(&Held::Here)).then(|| file_of(location)).flatten()
    }

    /// `location` names another cover now: the one kept goes.
    pub fn forget(&mut self, location: &str) {
        self.held.remove(location);
        if let Some(file) = file_of(location) {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Starts the thread that fetches covers, one after another, through the
/// source of each track.
pub fn spawn_fetcher(events: Events, sources: Arc<Sources>) -> Sender<Ask> {
    let (tx, rx) = crossbeam_channel::unbounded::<Ask>();
    let spawned = std::thread::Builder::new().name("popamp-catalog-covers".into()).spawn(move || fetch_all(&rx, &events, &sources));
    if let Err(e) = spawned {
        log::warn!("cannot start fetching covers: {e}");
    }
    tx
}

fn fetch_all(rx: &Receiver<Ask>, events: &Events, sources: &Sources) {
    for (location, url) in rx {
        let fetched = fetch(sources, &location, &url);
        if let Err(e) = &fetched {
            log::warn!("cover of {location}: {e}");
        }
        if !events.send(AppEvent::Library(LibEvent::CatalogCover(location, fetched.is_ok()))) {
            return;
        }
    }
}

/// Keeps the picture at `url` as the cover of `location`.
fn fetch(sources: &Sources, location: &str, url: &str) -> Result<(), String> {
    let bytes = sources.of(location).picture(url)?;
    popamp_skin::Bitmap::decode(&bytes).map_err(|e| format!("{url} is no picture: {e}"))?;
    let file = file_of(location).ok_or("no folder for covers")?;
    popamp_core::files::replace(&file, &bytes).map_err(|e| format!("{}: {e}", file.display()))
}

impl Model {
    /// Asks for the covers of the track that plays and of the one picked
    /// in the library, when they are a catalog's.
    pub fn want_catalog_covers(&mut self) {
        let named = |location: &str, meta: &TrackMeta| url_of(meta).map(|url| (location.to_string(), url.to_string()));
        let playing = self.playing_entry().and_then(|e| named(&e.location, e.meta.as_deref()?));
        let picked = self.library.focused().and_then(|t| named(&t.path, &t.meta));
        for (location, url) in [playing, picked].into_iter().flatten() {
            self.library.catalog_covers.want(&location, &url);
        }
    }

    /// A cover came: what shows it is drawn again.
    pub fn catalog_cover_came(&mut self, location: String, here: bool) {
        self.library.catalog_covers.came(location, here);
        if here {
            self.now_cover.forget();
            self.library.shown_cover.forget();
            self.library.changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use popamp_audio::source::{Context, Playback, Source};
    use popamp_core::playlist::Entry;
    use std::path::Path;

    const GOOD: &str = "https://art.example/good.png";
    const PAGE: &str = "https://art.example/page";

    /// The covers' folder of the tests, one for the process.
    fn dir() -> PathBuf {
        keep_in(std::env::temp_dir().join(format!("popamp-test-covers-{}", std::process::id())));
        DIR.get().unwrap().clone()
    }

    /// A catalog whose tracks are `art:<n>`; its server has one picture.
    struct Art;

    impl Source for Art {
        fn id(&self) -> &str {
            "art"
        }
        fn handles(&self, location: &str) -> bool {
            location.starts_with("art:")
        }
        fn expand(&self, _: &str, _: &Context) -> Result<Option<Vec<popamp_core::plformats::Item>>, String> {
            Ok(None)
        }
        fn describe(&self, _: &str) -> Option<Result<TrackMeta, String>> {
            None
        }
        fn open(&self, _: &str, _: &Context) -> Result<Playback, String> {
            Err("no sound in a test".into())
        }
        fn picture(&self, url: &str) -> Result<Vec<u8>, String> {
            match url {
                GOOD => {
                    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                    let png = dir().join(format!("{}.png", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
                    popamp_skin::Bitmap::new(4, 4, 0xff20_4060).save_png(&png)?;
                    let bytes = std::fs::read(&png).map_err(|e| e.to_string());
                    let _ = std::fs::remove_file(png);
                    bytes
                }
                _ => Ok(b"<html>".to_vec()),
            }
        }
    }

    fn sources() -> Sources {
        let sources = Sources::default();
        sources.set_plugins(vec![Arc::new(Art)], popamp_audio::formats::Decoders::default());
        sources
    }

    fn named(cover: &str) -> TrackMeta {
        TrackMeta { extra: [(COVER_URL.to_string(), cover.into())].into(), ..TrackMeta::default() }
    }

    #[test]
    fn a_cover_is_kept_as_its_tracks_file_only_when_it_is_a_picture() {
        let dir = dir();
        assert_eq!(fetch(&sources(), "art:1", GOOD), Ok(()));
        let file = file_of("art:1").unwrap();
        assert_eq!(file, dir.join("art%3A1"));
        assert_eq!(crate::fileinfo::cover_of(Path::new("art:1")).map(|b| (b.w, b.h)), Some((4, 4)), "read as the track's cover");
        assert!(
            fetch(&sources(), "art:2", PAGE).unwrap_err().starts_with("https://art.example/page is no picture: "),
            "a page in its place"
        );
        assert!(!file_of("art:2").unwrap().exists());
        assert_eq!(file_of("/music/a.mp3"), None, "a file's cover is its own");
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn a_cover_is_asked_for_once_and_asked_again_when_the_catalog_names_another() {
        dir();
        let file = file_of("art:10").unwrap();
        popamp_core::files::replace(&file, b"kept").unwrap();
        let (tx, rx) = crossbeam_channel::unbounded();
        let mut covers = CatalogCovers::new(tx);
        covers.want("art:10", GOOD);
        covers.want("art:11", PAGE);
        covers.want("art:11", PAGE);
        covers.want("/music/a.mp3", GOOD);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [("art:11".to_string(), PAGE.to_string())], "the kept one is not");
        assert_eq!((covers.here("art:10"), covers.here("art:11")), (Some(file.clone()), None));
        covers.came("art:11".into(), false);
        covers.want("art:11", PAGE);
        assert!(rx.try_recv().is_err(), "one that could not be fetched waits for the next start");
        covers.forget("art:10");
        assert!(!file.exists());
        covers.want("art:10", GOOD);
        assert_eq!(rx.try_recv().ok(), Some(("art:10".to_string(), GOOD.to_string())));
    }

    #[test]
    fn a_track_is_renamed_when_its_catalog_names_another_cover_or_none() {
        let had = |n: &str, cover: &str| Track::new(format!("art:{n}"), Default::default(), 0, &named(cover));
        let given = |n: &str, cover: &str| CatalogTrack { location: format!("art:{n}"), meta: named(cover) };
        let had = [had("1", GOOD), had("2", GOOD), had("3", GOOD), had("4", GOOD)];
        let given = [given("1", GOOD), given("2", PAGE), given("3", ""), given("5", GOOD)];
        assert_eq!(renamed(&had, &given), ["art:2", "art:3"], "the one not given now is not asked about");
    }

    #[test]
    fn the_cover_of_the_track_that_plays_is_asked_for_and_shown_once_it_came() {
        dir();
        let mut m = Model::for_tests();
        let (tx, rx) = crossbeam_channel::unbounded();
        m.library.catalog_covers = CatalogCovers::new(tx);
        let file = file_of("art:20").unwrap();
        let _ = std::fs::remove_file(&file);
        m.playlist.push(Entry { meta: Some(Arc::new(named(GOOD))), ..Entry::new("art:20") });
        m.playlist.set_current(Some(0));
        m.want_catalog_covers();
        assert_eq!(rx.try_recv().ok(), Some(("art:20".to_string(), GOOD.to_string())));
        assert_eq!(m.media_snapshot().track.and_then(|t| t.cover), None, "not yet");
        assert_eq!(fetch(&sources(), "art:20", GOOD), Ok(()));
        m.catalog_cover_came("art:20".into(), true);
        assert_eq!(m.media_snapshot().track.and_then(|t| t.cover), Some(file.clone()), "for the desktop's player card");
        assert!(m.now_cover.with("art:20", (4, 4), |art| art.is_some()), "for a panel");
        let _ = std::fs::remove_file(file);
    }
}
