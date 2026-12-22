//! The library's albums view: a grid of tiles, one for each album, its
//! cover over its name and its artist.
//!
//! Terms:
//! - *album*: the tracks of one folder with the same album tag. Two
//!   folders with one name are two albums, so a CUE disc image and its
//!   rip side by side do not mix.
//! - *tile*: an album's place in the grid; *line*: a row of tiles.

use crate::library::LibEvent;
use crate::model::{AppEvent, Events};
use crossbeam_channel::{Receiver, Sender};
use popamp_core::library::{Filter, Library, Sort};
use popamp_core::text::natural_cmp;
use popamp_skin::{Bitmap, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

/// One album of the grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Album {
    /// The album tag; empty for tracks without one, which then go by
    /// their folder's name.
    pub name: String,
    /// The artist of all its tracks; empty when they have several.
    pub artist: String,
    pub year: String,
    /// The folder its tracks are in.
    pub folder: String,
    /// Its tracks as places in the library, in album order.
    pub tracks: Vec<usize>,
}

impl Album {
    /// What keeps it apart from every other album.
    pub fn key(&self) -> (&str, &str) {
        (&self.folder, &self.name)
    }

    /// Its title: the album tag, else the folder's name.
    pub fn title(&self) -> &str {
        if self.name.is_empty() {
            Path::new(&self.folder).file_name().and_then(|n| n.to_str()).unwrap_or(&self.folder)
        } else {
            &self.name
        }
    }
}

/// The folder a track's file is in; a CUE track's is its sheet's.
fn folder_of(path: &str) -> &str {
    let file = popamp_core::cue::split_location(path).map_or(path, |(sheet, _)| sheet);
    Path::new(file).parent().and_then(|p| p.to_str()).unwrap_or("")
}

/// The albums of the library whose tracks have every word of `query`,
/// with only those tracks, by artist, year and title. Albums of several
/// artists come last.
pub fn albums(lib: &Library, query: &str) -> Vec<Album> {
    let found = lib.find(&Filter { query, ..Filter::default() }, Sort::Album, false);
    let mut out: Vec<Album> = Vec::new();
    let mut at: HashMap<(&str, &str), usize> = HashMap::new();
    for i in found {
        let t = &lib.tracks[i];
        let key = (folder_of(&t.path), t.album());
        let n = *at.entry(key).or_insert_with(|| {
            out.push(Album {
                name: t.album().to_string(),
                artist: t.artist().to_string(),
                year: String::new(),
                folder: key.0.into(),
                tracks: Vec::new(),
            });
            out.len() - 1
        });
        let a = &mut out[n];
        if a.artist != t.artist() {
            a.artist.clear();
        }
        if a.year.is_empty() {
            t.year().clone_into(&mut a.year);
        }
        a.tracks.push(i);
    }
    out.sort_by(|a, b| {
        (a.artist.is_empty().cmp(&b.artist.is_empty()))
            .then_with(|| natural_cmp(&a.artist, &b.artist))
            .then_with(|| natural_cmp(&a.year, &b.year))
            .then_with(|| natural_cmp(a.title(), b.title()))
            .then_with(|| a.folder.cmp(&b.folder))
    });
    out
}

/// Where the tiles go in the grid's room, in skin pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    /// The room, without the scroll bar.
    pub area: Rect,
    pub cols: usize,
    /// How wide each column is: the room shared out evenly.
    pub col_w: i32,
    /// How high a line of tiles is.
    pub line_h: i32,
    /// The cover's side.
    pub side: i32,
    /// A line of text under the cover.
    pub text_h: i32,
}

/// The room around a tile.
const GAP: i32 = 6;

impl Grid {
    /// The grid in `area` for text `px` high; the cover is ten letters
    /// high, but never wider than the room.
    pub fn new(area: Rect, px: i32) -> Grid {
        let text_h = px + 3;
        let side = (px * 10).min(area.w - 2 * GAP).max(1);
        let cols = ((area.w / (side + 2 * GAP)).max(1)) as usize;
        Grid { area, cols, col_w: area.w / cols as i32, line_h: side + 2 * text_h + 2 * GAP, side, text_h }
    }

    /// How many lines `n` tiles take.
    pub fn lines(&self, n: usize) -> usize {
        n.div_ceil(self.cols)
    }

    /// The cell of tile `i` when line `top` is the first shown: the
    /// cover's square, and the two lines of text under it.
    pub fn cell(&self, i: usize, top: usize) -> (Rect, Rect, Rect) {
        let (line, col) = ((i / self.cols) as i32 - top as i32, (i % self.cols) as i32);
        let x = self.area.x + col * self.col_w + (self.col_w - self.side) / 2;
        let y = self.area.y + line * self.line_h + GAP;
        let cover = Rect { x, y, w: self.side, h: self.side };
        let text = |k: i32| Rect { x: x - GAP / 2, y: y + self.side + k * self.text_h, w: self.side + GAP, h: self.text_h };
        (cover, text(0), text(1))
    }

    /// The tile at `x`, `y` when line `top` is the first shown; it may be
    /// past the last album.
    pub fn at(&self, x: i32, y: i32, top: usize) -> Option<usize> {
        let a = self.area;
        if !(x >= a.x && x < a.x + a.w && y >= a.y && y < a.y + a.h) {
            return None;
        }
        let col = (((x - a.x) / self.col_w) as usize).min(self.cols - 1);
        Some((top + ((y - a.y) / self.line_h) as usize) * self.cols + col)
    }
}

/// A cover asked for: the track it is read from and its size in screen
/// pixels.
pub type Ask = (String, (i32, i32));

/// What is known of a cover at the size it was asked for.
enum Held {
    Asked((i32, i32)),
    Got((i32, i32), Option<Bitmap>),
}

/// The tiles' covers, shrunk to the size they are drawn at. They are read
/// on a thread of their own (`spawn_reader`), which sends each back as
/// `LibEvent::Cover`; without one (in tests) none is ever read.
#[derive(Default)]
pub struct Covers {
    asks: Option<Sender<Ask>>,
    held: RefCell<HashMap<String, Held>>,
}

impl Covers {
    pub fn new(asks: Sender<Ask>) -> Covers {
        Covers { asks: Some(asks), held: RefCell::default() }
    }

    /// Runs `f` with the cover of `track` at `size`: none while it is
    /// read, which this asks for when it was not yet, and `Some(None)`
    /// once it is known the track has none.
    pub fn with<R>(&self, track: &str, size: (i32, i32), f: impl FnOnce(Option<Option<&Bitmap>>) -> R) -> R {
        let mut held = self.held.borrow_mut();
        match held.get(track) {
            Some(Held::Got(at, art)) if *at == size => return f(Some(art.as_ref())),
            Some(Held::Asked(at)) if *at == size => return f(None),
            _ => {}
        }
        if self.asks.as_ref().is_some_and(|a| a.send((track.to_string(), size)).is_ok()) {
            held.insert(track.to_string(), Held::Asked(size));
        }
        f(None)
    }

    /// A cover came back; one asked for at another size since is dropped.
    pub fn put(&self, (track, size): Ask, art: Option<Bitmap>) {
        let mut held = self.held.borrow_mut();
        if matches!(held.get(&track), Some(Held::Asked(at)) if *at == size) {
            held.insert(track, Held::Got(size, art));
        }
    }

    /// The cover of `track` changed: it is read again when next drawn.
    pub fn forget(&self, track: &str) {
        self.held.borrow_mut().remove(track);
    }
}

/// Starts the thread that reads covers. The newest ask goes first, so
/// the tiles in sight come before those scrolled past.
pub fn spawn_reader(events: Events) -> Sender<Ask> {
    let (tx, rx) = crossbeam_channel::unbounded::<Ask>();
    let spawned = std::thread::Builder::new().name("popamp-covers".into()).spawn(move || read_covers(&rx, &events));
    if let Err(e) = spawned {
        log::warn!("cannot start reading covers: {e}");
    }
    tx
}

fn read_covers(rx: &Receiver<Ask>, events: &Events) {
    let mut stack: Vec<Ask> = Vec::new();
    loop {
        if stack.is_empty() {
            let Ok(ask) = rx.recv() else { return };
            stack.push(ask);
        }
        stack.extend(rx.try_iter());
        let Some((track, (w, h))) = stack.pop() else { continue };
        let file = popamp_core::cue::split_location(&track).map_or(track.as_str(), |(sheet, _)| sheet);
        let art = crate::fileinfo::cover_of(Path::new(file)).map(|a| crate::widgets::fit(&a, w, h));
        if !events.send(AppEvent::Library(LibEvent::Cover((track, (w, h)), art))) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use popamp_core::library::Track;
    use popamp_core::meta::TrackMeta;

    fn track(path: &str, artist: &str, album: &str, number: u32, year: &str) -> Track {
        let meta = TrackMeta {
            artist: Some(artist.into()),
            album: Some(album.into()),
            track: Some(number.to_string()),
            year: Some(year.into()),
            title: Some(format!("t{number}")),
            ..TrackMeta::default()
        };
        Track { path: path.into(), meta, ..Track::default() }
    }

    fn library(tracks: Vec<Track>) -> Library {
        Library { tracks, ..Library::default() }
    }

    #[test]
    fn tracks_of_one_folder_and_album_make_one_album_in_track_order() {
        let lib = library(vec![
            track("/m/b/2.mp3", "Bee", "Hive", 2, "2001"),
            track("/m/a/1.mp3", "Ant", "Hill", 1, "1999"),
            track("/m/b/1.mp3", "Bee", "Hive", 1, "2001"),
        ]);
        let found = albums(&lib, "");
        let names: Vec<(&str, &str, &[usize])> = found.iter().map(|a| (a.title(), a.artist.as_str(), a.tracks.as_slice())).collect();
        assert_eq!(names, vec![("Hill", "Ant", &[1][..]), ("Hive", "Bee", &[2, 0][..])]);
        assert_eq!(found[1].year, "2001");
    }

    #[test]
    fn one_album_name_in_two_folders_is_two_albums() {
        let lib = library(vec![track("/m/x/1.mp3", "A", "Best of", 1, ""), track("/m/y/1.mp3", "A", "Best of", 1, "")]);
        let found = albums(&lib, "");
        assert_eq!(found.iter().map(|a| a.folder.as_str()).collect::<Vec<_>>(), ["/m/x", "/m/y"]);
    }

    #[test]
    fn an_album_of_several_artists_has_none_and_comes_last() {
        let lib = library(vec![
            track("/m/v/1.mp3", "A", "Mix", 1, ""),
            track("/m/v/2.mp3", "B", "Mix", 2, ""),
            track("/m/z/1.mp3", "Zed", "Solo", 1, ""),
        ]);
        let found = albums(&lib, "");
        assert_eq!(found.iter().map(|a| (a.title(), a.artist.as_str())).collect::<Vec<_>>(), [("Solo", "Zed"), ("Mix", "")]);
    }

    #[test]
    fn an_album_without_a_tag_goes_by_its_folder() {
        let lib = library(vec![track("/m/Tapes 1987/1.mp3", "A", "", 1, "")]);
        assert_eq!(albums(&lib, "")[0].title(), "Tapes 1987");
    }

    #[test]
    fn the_search_keeps_only_the_tracks_that_match() {
        let lib = library(vec![track("/m/a/1.mp3", "Ant", "Hill", 1, ""), track("/m/b/1.mp3", "Bee", "Hive", 1, "")]);
        let found = albums(&lib, "hive");
        assert_eq!(found.iter().map(Album::title).collect::<Vec<_>>(), ["Hive"]);
    }

    const AREA: Rect = Rect { x: 10, y: 20, w: 300, h: 200 };

    #[test]
    fn the_grid_shares_its_width_out_among_whole_tiles() {
        let g = Grid::new(AREA, 8);
        assert_eq!((g.side, g.cols, g.col_w), (80, 3, 100));
        assert_eq!(g.lines(7), 3);
        let (cover, title, artist) = g.cell(4, 0);
        assert_eq!((cover.x, cover.y), (10 + 100 + 10, 20 + g.line_h + 6));
        assert_eq!((title.y, artist.y), (cover.y + 80, cover.y + 80 + 11));
    }

    #[test]
    fn a_narrow_grid_still_has_one_column_with_a_smaller_cover() {
        let g = Grid::new(Rect { w: 50, ..AREA }, 8);
        assert_eq!((g.cols, g.side), (1, 38));
    }

    #[test]
    fn a_cover_is_asked_for_once_per_size_and_shown_when_it_came() {
        let (tx, rx) = crossbeam_channel::unbounded();
        let covers = Covers::new(tx);
        let shown = |c: &Covers, size| c.with("/m/a/1.mp3", size, |art| art.flatten().map(|b| b.w));
        assert_eq!((shown(&covers, (40, 40)), shown(&covers, (40, 40))), (None, None));
        assert_eq!(rx.try_iter().count(), 1, "asked for once");
        covers.put(("/m/a/1.mp3".into(), (40, 40)), Some(Bitmap::new(40, 30, 0)));
        assert_eq!(shown(&covers, (40, 40)), Some(40));
        assert_eq!(shown(&covers, (60, 60)), None, "another size is read again");
        covers.put(("/m/a/1.mp3".into(), (40, 40)), Some(Bitmap::new(40, 30, 0)));
        assert_eq!(shown(&covers, (60, 60)), None, "the old size coming late is dropped");
        covers.put(("/m/a/1.mp3".into(), (60, 60)), None);
        assert_eq!(covers.with("/m/a/1.mp3", (60, 60), |art| art.map(|a| a.is_none())), Some(true), "known to have none");
        covers.forget("/m/a/1.mp3");
        shown(&covers, (60, 60));
        assert_eq!(rx.try_iter().count(), 2);
    }

    #[test]
    fn a_point_finds_its_tile_counting_the_lines_scrolled_away() {
        let g = Grid::new(AREA, 8);
        assert_eq!(g.at(10 + 250, 20 + 5, 0), Some(2));
        assert_eq!(g.at(10 + 5, 20 + g.line_h + 1, 2), Some(9));
        assert_eq!(g.at(5, 25, 0), None, "left of the grid");
    }
}
