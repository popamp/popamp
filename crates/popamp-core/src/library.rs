//! The media library: the tracks found in the folders the user gave it,
//! kept in `library.jsonl`.
//!
//! The file is JSON Lines: a first line saying what it is, with the
//! folders, then one object per track: its `path`, the file's `size` and
//! `modified` time when it was read, when it was `added`, and its tags
//! under their standard names (see [`TrackMeta`]). A key that is not there
//! has no value; a key Popamp does not know is kept. It is written whole;
//! a crash midway leaves the old file. Popamp only reads the audio files,
//! it never changes them.

use crate::atf::Fields;
use crate::meta::{TrackFields, TrackMeta};
use crate::playlist::is_file;
use crate::replaygain::Stamp;
use crate::stats::Stats;
use crate::text::natural_cmp;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// What a catalog of a plug-in is asked, and what a folder of it holds.
pub use popamp_plugin_api::{Browse, Contents, Folder, Track as CatalogTrack};

/// One audio file of the library, with the tags it had when it was read.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Track {
    pub path: String,
    /// The file's size and change time when its tags were read.
    #[serde(flatten)]
    pub stamp: Stamp,
    /// When the library first saw it, in seconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "crate::text::is_zero")]
    pub added: u64,
    /// The title the user gave it, shown in place of the tags' one; a
    /// catalog asked again keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(flatten)]
    pub meta: TrackMeta,
}

fn text(tag: &Option<String>) -> &str {
    tag.as_deref().unwrap_or("")
}

impl Track {
    /// A track from a file's tags, trimmed, without empty values. A file
    /// without a title shows its name.
    pub fn new(path: String, stamp: Stamp, added: u64, meta: &TrackMeta) -> Track {
        let mut meta = meta.clone();
        for tag in [
            &mut meta.title,
            &mut meta.artist,
            &mut meta.album,
            &mut meta.album_artist,
            &mut meta.year,
            &mut meta.genre,
            &mut meta.track,
            &mut meta.disc,
            &mut meta.comment,
            &mut meta.composer,
        ] {
            *tag = tag.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
        }
        meta.bitrate_kbps = meta.bitrate_kbps.filter(|&b| b > 0);
        if meta.title.is_none() {
            meta.title = Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned());
        }
        Track { path, stamp, added, name: None, meta }
    }

    pub fn title(&self) -> &str {
        self.name.as_deref().unwrap_or(text(&self.meta.title))
    }

    pub fn artist(&self) -> &str {
        text(&self.meta.artist)
    }

    pub fn album(&self) -> &str {
        text(&self.meta.album)
    }

    pub fn genre(&self) -> &str {
        text(&self.meta.genre)
    }

    pub fn year(&self) -> &str {
        text(&self.meta.year)
    }

    pub fn comment(&self) -> &str {
        text(&self.meta.comment)
    }

    /// The track number, `3` of `3/12`; 0 when the file has none.
    pub fn number(&self) -> u32 {
        text(&self.meta.track).split('/').next().and_then(|n| n.trim().parse().ok()).unwrap_or(0)
    }

    pub fn length_ms(&self) -> Option<u64> {
        self.meta.length_ms
    }

    /// 0 when the file does not say.
    pub fn bitrate_kbps(&self) -> u32 {
        self.meta.bitrate_kbps.unwrap_or(0)
    }

    /// The value of `key`, as title formatting names it (`albumartist`,
    /// `date`, a plug-in's own key...), or the file's `filesize`,
    /// `modified` time or when it was `added`, in seconds.
    pub fn field(&self, key: &str) -> Option<String> {
        let known = |n: u64| (n > 0).then(|| n.to_string());
        match key {
            "filesize" => known(self.stamp.size),
            "modified" => known(self.stamp.modified),
            "added" => known(self.added),
            "title" => Some(self.title().to_string()).filter(|t| !t.is_empty()),
            _ => TrackFields { location: &self.path, meta: Some(&self.meta) }.field(key).filter(|v| !v.is_empty()),
        }
    }

    /// The value of the tag `by` groups tracks on.
    fn tag(&self, by: Group) -> &str {
        match by {
            Group::Artist => self.artist(),
            Group::Album => self.album(),
        }
    }

    /// Whether the track has every word of `words` (lower case) in its
    /// tags or its path. The file type is no part of that: `3` would find
    /// every `.mp3`.
    pub(crate) fn has(&self, words: &[String]) -> bool {
        let path = Path::new(&self.path).with_extension("").to_string_lossy().into_owned();
        let hay = [self.title(), self.artist(), self.album(), self.genre(), self.year(), &path].map(|t| t.to_lowercase());
        words.iter().all(|w| hay.iter().any(|h| h.contains(w.as_str())))
    }
}

/// A tag the library lists tracks by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Artist,
    Album,
}

/// One value of a tag among some tracks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GroupRow {
    /// Empty for the tracks without the tag.
    pub name: String,
    pub tracks: usize,
    /// How many albums its tracks are from.
    pub albums: usize,
    /// The first year its tracks have.
    pub year: String,
}

/// Which tracks are wanted.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Filter<'a> {
    /// Only the tracks under this folder.
    pub folder: Option<&'a str>,
    /// Only the tracks of this artist and of this album; an empty value
    /// is the tracks without the tag.
    pub artist: Option<&'a str>,
    pub album: Option<&'a str>,
    /// Only the tracks with every word of this text.
    pub query: &'a str,
}

/// The order of a track list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    /// By artist, then album, track number and title.
    #[default]
    Artist,
    Title,
    Album,
    Length,
    /// The newest in the library first.
    Added,
    /// The most stars first.
    Rating,
    /// By track number, then album.
    Number,
    /// By the value of a key, see [`Track::field`]: numbers by value,
    /// other text naturally, no value first; then by album.
    Tag(&'static str),
    /// By the file's name, without its folder.
    File,
    /// The highest first.
    Bitrate,
    /// The most played first.
    Plays,
    /// The latest played first.
    LastPlayed,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Library {
    /// The folders the library is made of, as the user gave them.
    pub folders: Vec<String>,
    pub tracks: Vec<Track>,
    /// How often the tracks were played and how they are rated; kept in
    /// `stats.txt`, not in `library.jsonl`.
    pub stats: Stats,
}

/// The catalog a location is of: `radio` for `radio:jazz/1`; none for a
/// file or a URL.
pub fn catalog_of(location: &str) -> Option<&str> {
    let (id, rest) = location.split_once(':')?;
    (!is_file(location) && !rest.starts_with("//")).then_some(id)
}

/// Whether `path` is in `folder`, at any depth.
pub fn is_under(path: &str, folder: &str) -> bool {
    Path::new(path).starts_with(folder)
}

/// Which tracks `gone` from the library came back among those that
/// `arrived`, renamed or moved: (old path, new path). A file of the same
/// size and length is the same file; failing that, a track with the same
/// artist and title and a length within a second is the same song with
/// its tags edited or its file converted. Each arrival is taken once.
pub fn moves(gone: &[Track], arrived: &[Track]) -> Vec<(String, String)> {
    let mut taken = vec![false; arrived.len()];
    let mut found: Vec<Option<usize>> = vec![None; gone.len()];
    for test in [same_file as fn(&Track, &Track) -> bool, same_song] {
        for (g, old) in gone.iter().enumerate() {
            if found[g].is_none() {
                found[g] = best_fit(old, arrived, &taken, test);
                found[g].inspect(|&a| taken[a] = true);
            }
        }
    }
    let pairs = gone.iter().zip(found).filter_map(|(old, a)| Some((old.path.clone(), arrived[a?].path.clone())));
    pairs.collect()
}

fn same_file(a: &Track, b: &Track) -> bool {
    a.stamp.size > 0 && a.stamp.size == b.stamp.size && a.length_ms() == b.length_ms()
}

fn same_song(a: &Track, b: &Track) -> bool {
    let near = matches!((a.length_ms(), b.length_ms()), (Some(x), Some(y)) if x.abs_diff(y) <= 1000);
    near && !a.title().is_empty() && a.title().eq_ignore_ascii_case(b.title()) && a.artist().eq_ignore_ascii_case(b.artist())
}

/// The arrival not yet `taken` that `test` takes for `old`; of several,
/// the one that kept its file name.
fn best_fit(old: &Track, arrived: &[Track], taken: &[bool], test: fn(&Track, &Track) -> bool) -> Option<usize> {
    let name = |t: &Track| Path::new(&t.path).file_name().map(|n| n.to_os_string());
    let mut fits = (0..arrived.len()).filter(|&a| !taken[a] && test(old, &arrived[a]));
    let first = fits.next()?;
    Some(std::iter::once(first).chain(fits).find(|&a| name(&arrived[a]) == name(old)).unwrap_or(first))
}

/// The last part of `path`: the file's name.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Numbers by value, other text naturally; no value first.
fn by_value(a: Option<String>, b: Option<String>) -> Ordering {
    let number = |v: &str| v.trim().parse::<f64>().ok();
    match (a, b) {
        (Some(a), Some(b)) => match (number(&a), number(&b)) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            _ => natural_cmp(&a, &b),
        },
        (a, b) => a.is_some().cmp(&b.is_some()),
    }
}

fn by_album(a: &Track, b: &Track) -> Ordering {
    natural_cmp(a.album(), b.album()).then(a.number().cmp(&b.number())).then_with(|| natural_cmp(a.title(), b.title()))
}

/// How tags are read, saved in the first line as `tag_reading`. A library
/// saved by an older reading drops the stamps of the tracks it may have
/// read wrong, so the next scan reads them again. 1: old tags in a legacy
/// code page (EUC-KR, GBK, ...), and ID3v1 tags, so tracks without a title
/// too.
pub const TAG_READING: u32 = 1;

/// The first line of `library.jsonl`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Head {
    /// Always 1: which file this is and its version.
    popamp_library: u32,
    tag_reading: u32,
    folders: Vec<String>,
}

impl Library {
    /// The library in `text`; broken lines are skipped, and a text that is
    /// no library is an empty one.
    pub fn parse(text: &str) -> Library {
        let mut lines = text.lines();
        let Some(head) = lines.next().and_then(|l| serde_json::from_str::<Head>(l).ok()).filter(|h| h.popamp_library == 1) else {
            return Library::default();
        };
        let tracks = lines.filter_map(|l| serde_json::from_str::<Track>(l).ok()).filter(|t| !t.path.is_empty()).collect();
        let mut lib = Library { folders: head.folders, tracks, ..Library::default() };
        lib.forget_stamps_read_before(head.tag_reading);
        lib
    }

    /// Drops the stamps of the tracks an older tag reading, `reading`, may
    /// have read wrong, so the next scan reads them again.
    pub fn forget_stamps_read_before(&mut self, reading: u32) {
        if reading >= TAG_READING {
            return;
        }
        let reread =
            |t: &Track| t.title().is_empty() || [t.title(), t.artist(), t.album(), t.genre(), t.comment()].iter().any(|s| !s.is_ascii());
        for t in self.tracks.iter_mut().filter(|t| reread(t)) {
            t.stamp = Stamp::default();
        }
    }

    pub fn to_text(&self) -> String {
        let head = Head { popamp_library: 1, tag_reading: TAG_READING, folders: self.folders.clone() };
        let lines = std::iter::once(serde_json::to_string(&head)).chain(self.tracks.iter().map(serde_json::to_string));
        lines.map(|l| l.expect("plain data always serialises") + "\n").collect()
    }

    /// A missing file is an empty library.
    pub fn load(path: &Path) -> Library {
        Library::parse(&std::fs::read_to_string(path).unwrap_or_default())
    }

    /// Writes the whole library; a crash midway leaves the old file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::files::replace(path, self.to_text())
    }

    /// Adds a folder; false when the library has it already, itself or as
    /// part of a folder it has.
    pub fn add_folder(&mut self, folder: &str) -> bool {
        if folder.is_empty() || self.folders.iter().any(|f| is_under(folder, f)) {
            return false;
        }
        // Folders inside the new one are part of it from now on.
        self.folders.retain(|f| !is_under(f, folder));
        self.folders.push(folder.to_string());
        true
    }

    /// Takes a folder out, with its tracks.
    pub fn remove_folder(&mut self, folder: &str) {
        self.folders.retain(|f| f != folder);
        self.drop_strays();
    }

    /// Forgets the files at `paths`, deleted from disk: their tracks and
    /// their plays and ratings.
    pub fn forget_files(&mut self, paths: &[String]) {
        self.tracks.retain(|t| !paths.contains(&t.path));
        self.stats.forget(paths);
    }

    /// Forgets the files that are in none of the folders; a catalog's
    /// tracks are its own to forget.
    fn drop_strays(&mut self) {
        let folders = &self.folders;
        self.tracks.retain(|t| !is_file(&t.path) || folders.iter().any(|f| is_under(&t.path, f)));
    }

    /// Takes the tracks catalog `id` gave, at `now`: a new one is added,
    /// one the library has takes the new tags and keeps when it came and
    /// the user's title.
    pub fn take_catalog(&mut self, id: &str, tracks: Vec<CatalogTrack>, now: u64) {
        let mut at: HashMap<String, usize> = self.catalog_places(id).map(|i| (self.tracks[i].path.clone(), i)).collect();
        for t in tracks {
            let fresh = Track::new(t.location, Stamp::default(), now, &t.meta);
            match at.get(&fresh.path) {
                Some(&i) => self.tracks[i].meta = fresh.meta,
                None => {
                    at.insert(fresh.path.clone(), self.tracks.len());
                    self.tracks.push(fresh);
                }
            }
        }
    }

    /// Forgets the tracks of catalog `id` that are not among `kept`.
    pub fn keep_catalog(&mut self, id: &str, kept: &HashSet<&str>) {
        self.tracks.retain(|t| catalog_of(&t.path) != Some(id) || kept.contains(t.path.as_str()));
    }

    /// The places of catalog `id`'s tracks in `tracks`.
    fn catalog_places(&self, id: &str) -> impl Iterator<Item = usize> + '_ {
        let id = id.to_string();
        (0..self.tracks.len()).filter(move |&i| catalog_of(&self.tracks[i].path) == Some(id.as_str()))
    }

    /// The tags of every track, by its path.
    pub fn tags_by_path(&self) -> HashMap<&str, &TrackMeta> {
        self.tracks.iter().map(|t| (t.path.as_str(), &t.meta)).collect()
    }

    /// The tracks at `locations` that the library has, as places in
    /// `tracks`, in that order; with `query`, only those that have its words.
    pub fn places(&self, locations: &[String], query: &str) -> Vec<usize> {
        let at: HashMap<&str, usize> = self.tracks.iter().enumerate().map(|(i, t)| (t.path.as_str(), i)).collect();
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let found = locations.iter().filter_map(|p| at.get(p.as_str()).copied());
        found.filter(|&i| words.is_empty() || self.tracks[i].has(&words)).collect()
    }

    /// Gives the track at `path` the user's `title`; an empty one gives the
    /// tags' back. False when the library has no such track.
    pub fn rename(&mut self, path: &str, title: &str) -> bool {
        let Some(t) = self.tracks.iter_mut().find(|t| t.path == path) else { return false };
        t.name = Some(title.trim().to_string()).filter(|t| !t.is_empty());
        true
    }

    /// Takes what a scan of `folder` found in place of what the library
    /// had there.
    /// Puts each of `found` in place of the track at its path, or adds it.
    pub fn upsert(&mut self, found: Vec<Track>) {
        let mut at: HashMap<String, usize> = self.tracks.iter().enumerate().map(|(i, t)| (t.path.clone(), i)).collect();
        for t in found {
            match at.get(&t.path) {
                Some(&i) => self.tracks[i] = t,
                None => {
                    at.insert(t.path.clone(), self.tracks.len());
                    self.tracks.push(t);
                }
            }
        }
    }

    pub fn replace_folder(&mut self, folder: &str, found: Vec<Track>) {
        self.tracks.retain(|t| !is_under(&t.path, folder));
        self.tracks.extend(found);
        self.drop_strays();
    }

    /// The tracks `filter` lets through, as places in `tracks`, in `sort`
    /// order (`reverse` turns it around).
    pub fn find(&self, filter: &Filter, sort: Sort, reverse: bool) -> Vec<usize> {
        let words: Vec<String> = filter.query.split_whitespace().map(str::to_lowercase).collect();
        let passes = |t: &Track| {
            is_file(&t.path)
                && filter.folder.is_none_or(|f| is_under(&t.path, f))
                && filter.artist.is_none_or(|a| t.artist() == a)
                && filter.album.is_none_or(|a| t.album() == a)
                && (words.is_empty() || t.has(&words))
        };
        let mut found: Vec<usize> = (0..self.tracks.len()).filter(|&i| passes(&self.tracks[i])).collect();
        self.sort_tracks(&mut found, sort, reverse);
        found
    }

    /// Puts `tracks` (places in `tracks`) in the order of `sort`, turned
    /// with `reverse`; tracks that tie keep the order of their places.
    pub fn sort_tracks(&self, found: &mut [usize], sort: Sort, reverse: bool) {
        let order = |a: &Track, b: &Track| match sort {
            Sort::Artist => natural_cmp(a.artist(), b.artist()).then_with(|| by_album(a, b)),
            Sort::Title => natural_cmp(a.title(), b.title()),
            Sort::Album => by_album(a, b),
            Sort::Length => a.length_ms().cmp(&b.length_ms()),
            Sort::Added => b.added.cmp(&a.added).then_with(|| natural_cmp(&a.path, &b.path)),
            Sort::Rating => {
                let stars = |t: &Track| self.stats.get(&t.path).rating;
                stars(b).cmp(&stars(a)).then_with(|| natural_cmp(a.artist(), b.artist())).then_with(|| by_album(a, b))
            }
            Sort::Number => a.number().cmp(&b.number()).then_with(|| by_album(a, b)),
            Sort::Tag(key) => by_value(a.field(key), b.field(key)).then_with(|| by_album(a, b)),
            Sort::File => natural_cmp(file_name(&a.path), file_name(&b.path)).then_with(|| natural_cmp(&a.path, &b.path)),
            Sort::Bitrate => b.bitrate_kbps().cmp(&a.bitrate_kbps()).then_with(|| by_album(a, b)),
            Sort::Plays => {
                let plays = |t: &Track| self.stats.get(&t.path).plays;
                plays(b).cmp(&plays(a)).then_with(|| by_album(a, b))
            }
            Sort::LastPlayed => {
                let last = |t: &Track| self.stats.get(&t.path).last_played;
                last(b).cmp(&last(a)).then_with(|| by_album(a, b))
            }
        };
        found.sort_by(|&a, &b| order(&self.tracks[a], &self.tracks[b]).then(a.cmp(&b)));
        if reverse {
            found.reverse();
        }
    }

    /// The values the tag `by` has among the tracks `filter` lets through,
    /// in order. Tracks without the tag count under an empty value, which
    /// comes first.
    pub fn groups(&self, by: Group, filter: &Filter) -> Vec<GroupRow> {
        self.groups_among(by, &self.find(filter, Sort::Album, false))
    }

    /// The values of a tag among `tracks` (indices into `tracks`, in any
    /// order, as a playlist has them), counted like [`Library::groups`].
    pub fn groups_among(&self, by: Group, tracks: &[usize]) -> Vec<GroupRow> {
        let mut found: Vec<&Track> = tracks.iter().map(|&i| &self.tracks[i]).collect();
        found.sort_by(|a, b| by_album(a, b));
        found.sort_by(|a, b| natural_cmp(a.tag(by), b.tag(by)).then(a.tag(by).cmp(b.tag(by))));
        let mut out: Vec<GroupRow> = Vec::new();
        let mut last_album: Option<&str> = None;
        for t in found {
            if out.last().is_none_or(|g| g.name != t.tag(by)) {
                out.push(GroupRow { name: t.tag(by).to_string(), ..GroupRow::default() });
                last_album = None;
            }
            let g = out.last_mut().expect("pushed above");
            g.tracks += 1;
            // Within one value the tracks still come album by album.
            if last_album != Some(t.album()) {
                g.albums += 1;
                last_album = Some(t.album());
            }
            if g.year.is_empty() {
                t.year().clone_into(&mut g.year);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(path: &str, artist: &str, album: &str, number: u32, title: &str) -> Track {
        let tag = |t: &str| Some(t.to_string()).filter(|t| !t.is_empty());
        let track = (number > 0).then(|| number.to_string());
        let meta = TrackMeta { artist: tag(artist), album: tag(album), track, title: tag(title), ..TrackMeta::default() };
        Track { path: path.into(), added: number as u64, meta, ..Track::default() }
    }

    fn sample() -> Library {
        Library {
            folders: vec!["/music".into()],
            tracks: vec![
                track("/music/b/2.mp3", "Beta", "Second", 2, "Two"),
                track("/music/a/10.mp3", "Alpha", "First", 10, "Ten"),
                track("/music/a/9.mp3", "Alpha", "First", 9, "Nine"),
                track("/music/b/1.mp3", "Beta", "Second", 1, "One"),
                track("/music/x.mp3", "", "", 0, "Loose"),
            ],
            ..Library::default()
        }
    }

    fn titles(lib: &Library, found: &[usize]) -> Vec<String> {
        found.iter().map(|&i| lib.tracks[i].title().to_string()).collect()
    }

    fn station(location: &str, title: &str) -> popamp_plugin_api::Track {
        let meta = TrackMeta { title: Some(title.into()), ..TrackMeta::default() };
        popamp_plugin_api::Track { location: location.into(), meta }
    }

    #[test]
    fn upsert_puts_a_track_in_place_of_the_one_at_its_path_or_adds_it() {
        let t = |path: &str, title: &str| Track {
            path: path.into(),
            meta: TrackMeta { title: Some(title.into()), ..TrackMeta::default() },
            ..Track::default()
        };
        let mut lib = Library { tracks: vec![t("/a", "A"), t("/b", "B")], ..Library::default() };
        lib.upsert(vec![t("/b", "B2"), t("/c", "C")]);
        assert_eq!(lib.tracks.iter().map(|t| t.title()).collect::<Vec<_>>(), ["A", "B2", "C"]);
    }

    #[test]
    fn a_catalogs_tracks_are_the_librarys_but_not_its_music_and_a_scan_leaves_them() {
        let mut lib = sample();
        lib.take_catalog("radio", vec![station("radio:1", "Jazz FM"), station("radio:2", "Rock FM")], 100);
        assert_eq!(lib.tracks.len(), 7);
        assert_eq!(lib.find(&Filter::default(), Sort::Title, false).len(), 5, "all music is the folders' files");
        lib.replace_folder("/music", Vec::new());
        let left: Vec<&str> = lib.tracks.iter().map(|t| t.path.as_str()).collect();
        assert_eq!(left, ["radio:1", "radio:2"], "a scan of the folders keeps the catalogs' tracks");
        assert_eq!(lib.tracks[0].added, 100);
    }

    #[test]
    fn a_catalog_asked_again_keeps_when_a_track_came_and_the_title_the_user_gave_it() {
        let mut lib = Library::default();
        lib.take_catalog("radio", vec![station("radio:1", "http://jazz.example/live"), station("radio:2", "Rock")], 100);
        assert!(lib.rename("radio:1", " Jazz "));
        assert!(!lib.rename("radio:9", "Nothing"), "no such track");
        lib.take_catalog("radio", vec![station("radio:1", "http://jazz.example/live2"), station("radio:3", "Pop")], 200);
        let got: Vec<(&str, &str, u64)> = lib.tracks.iter().map(|t| (t.path.as_str(), t.title(), t.added)).collect();
        assert_eq!(got, [("radio:1", "Jazz", 100), ("radio:2", "Rock", 100), ("radio:3", "Pop", 200)]);
        lib.keep_catalog("radio", &["radio:1", "radio:3"].into());
        let got: Vec<&str> = lib.tracks.iter().map(|t| t.path.as_str()).collect();
        assert_eq!(got, ["radio:1", "radio:3"], "what the tree no longer holds goes");
        assert!(lib.rename("radio:1", ""), "an empty title gives the catalog's back");
        lib.take_catalog("radio", vec![station("radio:1", "Jazz FM")], 300);
        assert_eq!(lib.tracks[0].title(), "Jazz FM");
    }

    #[test]
    fn a_saved_library_reads_back_the_same() {
        let mut lib = sample();
        lib.tracks[0].meta.title = Some("Tab\there\nand a line".into());
        lib.tracks[0].meta.length_ms = Some(123_456);
        lib.tracks[0].stamp = Stamp { size: 7, modified: 9 };
        lib.tracks[0].meta.genre = Some("Rock".into());
        lib.tracks[0].meta.year = Some("1996".into());
        lib.tracks[0].meta.comment = Some("Live\tat home".into());
        lib.tracks[0].meta.bitrate_kbps = Some(320);
        lib.tracks[0].meta.extra.insert("cover_url".into(), "https://example.com/c.jpg".into());
        assert_eq!(Library::parse(&lib.to_text()), lib);
    }

    #[test]
    fn the_file_is_json_lines_with_standard_names_and_only_the_values_there_are() {
        let text = sample().to_text();
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some(r#"{"popamp_library":1,"tag_reading":1,"folders":["/music"]}"#));
        assert_eq!(
            lines.next(),
            Some(r#"{"path":"/music/b/2.mp3","added":2,"title":"Two","artist":"Beta","album":"Second","tracknumber":"2"}"#)
        );
        let broken = format!("{}\nnonsense\n{{\"title\":\"no path\"}}\n", text.lines().take(2).collect::<Vec<_>>().join("\n"));
        assert_eq!(Library::parse(&broken).tracks.len(), 1, "broken lines are skipped");
        assert_eq!(Library::parse("nonsense\n"), Library::default(), "a text that is no library is an empty one");
    }

    #[test]
    fn tags_make_a_track_and_the_file_name_stands_in_for_a_title() {
        let meta = TrackMeta {
            artist: Some(" Kangaroo Moon ".into()),
            track: Some("3/12".into()),
            comment: Some("demo ".into()),
            bitrate_kbps: Some(256),
            ..TrackMeta::default()
        };
        let t = Track::new("/music/Keep Them Warm.flac".into(), Stamp::default(), 5, &meta);
        let unknown = Track::new("/v.mkv".into(), Stamp::default(), 5, &TrackMeta { bitrate_kbps: Some(0), ..TrackMeta::default() });
        assert_eq!(unknown.meta.bitrate_kbps, None, "a zero bit rate is no bit rate");
        assert_eq!((t.title(), t.artist(), t.number(), t.added), ("Keep Them Warm", "Kangaroo Moon", 3, 5));
        assert_eq!((t.comment(), t.bitrate_kbps()), ("demo", 256));
    }

    #[test]
    fn tracks_come_by_artist_album_and_number() {
        let lib = sample();
        let all = lib.find(&Filter::default(), Sort::Artist, false);
        assert_eq!(titles(&lib, &all), ["Loose", "Nine", "Ten", "One", "Two"]);
        assert_eq!(titles(&lib, &lib.find(&Filter::default(), Sort::Title, true)), ["Two", "Ten", "One", "Nine", "Loose"]);
        assert_eq!(titles(&lib, &lib.find(&Filter::default(), Sort::Added, false))[0], "Ten", "the newest first");
    }

    #[test]
    fn a_search_needs_every_word_in_any_case() {
        let lib = sample();
        let find = |query| titles(&lib, &lib.find(&Filter { query, ..Filter::default() }, Sort::Artist, false));
        assert_eq!(find("alpha NINE"), ["Nine"]);
        assert_eq!(find("second"), ["One", "Two"]);
        assert_eq!(find("/a/"), ["Nine", "Ten"], "the path counts too");
        assert!(find("mp3").is_empty(), "but not the file type");
        assert!(find("alpha one").is_empty());
    }

    #[test]
    fn groups_count_their_tracks_and_filter_them() {
        let mut lib = sample();
        lib.tracks[0].meta.year = Some("1999".into());
        let artists = lib.groups(Group::Artist, &Filter::default());
        let rows: Vec<(&str, usize, usize)> = artists.iter().map(|g| (g.name.as_str(), g.albums, g.tracks)).collect();
        assert_eq!(rows, [("", 1, 1), ("Alpha", 1, 2), ("Beta", 1, 2)]);
        let of = |artist, album| titles(&lib, &lib.find(&Filter { artist, album, ..Filter::default() }, Sort::Artist, false));
        assert_eq!(of(Some("Beta"), None), ["One", "Two"]);
        assert_eq!(of(Some(""), None), ["Loose"]);
        assert_eq!(of(Some("Alpha"), Some("Second")), Vec::<String>::new(), "artist and album both hold");
        let albums = lib.groups(Group::Album, &Filter { artist: Some("Beta"), ..Filter::default() });
        assert_eq!(albums, [GroupRow { name: "Second".into(), tracks: 2, albums: 1, year: "1999".into() }]);
        assert_eq!(lib.groups(Group::Album, &Filter { query: "ten", ..Filter::default() })[0].name, "First");
    }

    #[test]
    fn groups_among_some_tracks_count_only_those() {
        let lib = sample();
        let some = [3, 1, 0]; // in a playlist's own order
        let artists = lib.groups_among(Group::Artist, &some);
        let rows: Vec<(&str, usize)> = artists.iter().map(|g| (g.name.as_str(), g.tracks)).collect();
        let all = lib.groups(Group::Artist, &Filter::default());
        let expected: Vec<(&str, usize)> = all.iter().map(|g| (g.name.as_str(), g.tracks)).collect();
        assert_ne!(rows, expected, "fewer than the whole library");
        let named = |i: usize| lib.tracks[i].artist().to_string();
        let mut names: Vec<String> = some.iter().map(|&i| named(i)).collect();
        names.sort();
        names.dedup();
        assert_eq!(artists.iter().map(|g| g.name.clone()).collect::<Vec<_>>(), names);
        assert_eq!(artists.iter().map(|g| g.tracks).sum::<usize>(), some.len());
        assert!(lib.groups_among(Group::Album, &[]).is_empty());
    }

    #[test]
    fn tracks_sort_by_year_and_genre_too() {
        let mut lib = sample();
        (lib.tracks[3].meta.year, lib.tracks[1].meta.genre) = (Some("1980".into()), Some("Ambient".into()));
        assert_eq!(titles(&lib, &lib.find(&Filter::default(), Sort::Tag("date"), true))[0], "One");
        assert_eq!(titles(&lib, &lib.find(&Filter::default(), Sort::Tag("genre"), true))[0], "Ten");
    }

    #[test]
    fn tracks_sort_by_number_file_comment_and_bitrate() {
        let mut lib = sample();
        (lib.tracks[4].meta.comment, lib.tracks[2].meta.bitrate_kbps) = (Some("zz".into()), Some(320));
        let first = |sort| titles(&lib, &lib.find(&Filter::default(), sort, false))[0].clone();
        assert_eq!(first(Sort::Number), "Loose", "no number comes first");
        assert_eq!(titles(&lib, &lib.find(&Filter::default(), Sort::Number, true))[0], "Ten");
        assert_eq!(first(Sort::File), "One", "1.mp3, by the name alone");
        assert_eq!(titles(&lib, &lib.find(&Filter::default(), Sort::Tag("comment"), true))[0], "Loose");
        assert_eq!(first(Sort::Bitrate), "Nine", "the highest first");
    }

    #[test]
    fn any_key_shows_and_sorts_numbers_by_value_and_text_naturally_with_no_value_first() {
        let mut lib = sample();
        lib.tracks[0].meta.replaygain_track_gain = Some(-10.5);
        lib.tracks[1].meta.replaygain_track_gain = Some(-6.25);
        lib.tracks[2].meta.extra.insert("country".into(), "US".into());
        lib.tracks[3].stamp = Stamp { size: 900, modified: 5 };
        assert_eq!(lib.tracks[1].field("replaygain_track_gain").as_deref(), Some("-6.25"));
        assert_eq!((lib.tracks[3].field("filesize").as_deref(), lib.tracks[3].field("modified").as_deref()), (Some("900"), Some("5")));
        assert_eq!(lib.tracks[2].field("country").as_deref(), Some("US"), "a plug-in's own key");
        assert_eq!(lib.tracks[4].field("filesize"), None, "no file size is no value");
        let by = |key| titles(&lib, &lib.find(&Filter::default(), Sort::Tag(key), false));
        assert_eq!(by("replaygain_track_gain")[3..], ["Two", "Ten"], "-10.5 before -6.25: by value, after those without");
        assert_eq!(by("country")[4], "Nine");
        assert_eq!(by("tracknumber")[..3], ["Loose", "One", "Two"], "no value first, then 1, 2, 9, 10 as numbers");
    }

    #[test]
    fn tracks_sort_by_plays_and_last_play_the_most_and_latest_first() {
        let mut lib = sample();
        lib.stats = crate::stats::Stats::parse("P\t10\t/music/b/1.mp3\nP\t50\t/music/b/1.mp3\nP\t90\t/music/x.mp3\n");
        assert_eq!(titles(&lib, &lib.find(&Filter::default(), Sort::Plays, false))[..2], ["One", "Loose"]);
        assert_eq!(titles(&lib, &lib.find(&Filter::default(), Sort::LastPlayed, false))[..2], ["Loose", "One"]);
    }

    #[test]
    fn tracks_sort_by_rating_the_most_stars_first() {
        let mut lib = sample();
        lib.stats = crate::stats::Stats::parse("R\t2\t/music/b/1.mp3\nR\t5\t/music/x.mp3\n");
        assert_eq!(titles(&lib, &lib.find(&Filter::default(), Sort::Rating, false)), ["Loose", "One", "Nine", "Ten", "Two"]);
    }

    #[test]
    fn a_renamed_or_moved_track_is_found_again() {
        let file = |path: &str, size, length, artist: &str, title: &str| {
            let mut t = Track { stamp: Stamp { size, modified: 1 }, ..track(path, artist, "", 0, title) };
            t.meta.length_ms = Some(length);
            t
        };
        let gone = [
            file("/in/a.mp3", 100, 5000, "A", "One"),
            file("/in/b.mp3", 200, 6000, "B", "Two"),
            file("/in/c.mp3", 300, 7000, "C", "Three"),
            file("/in/d.mp3", 400, 8000, "D", "Four"),
        ];
        let arrived = [
            file("/out/x.mp3", 100, 5000, "", "x"),
            file("/out/other.mp3", 200, 6000, "", "Two"),
            file("/out/b.mp3", 200, 6000, "", "Two"),
            file("/out/three.flac", 999, 7400, "c", "THREE"),
            file("/out/four.mp3", 400, 9500, "D", "Four"),
        ];
        let found = moves(&gone, &arrived);
        let pairs: Vec<(&str, &str)> = found.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(pairs, [("/in/a.mp3", "/out/x.mp3"), ("/in/b.mp3", "/out/b.mp3"), ("/in/c.mp3", "/out/three.flac")]);
        let unknown = |path| file(path, 0, 5000, "", "");
        assert!(moves(&[unknown("/a.mp3")], &[unknown("/b.mp3")]).is_empty(), "an unknown size proves nothing");
    }

    #[test]
    fn folders_hold_their_tracks() {
        let mut lib = sample();
        assert!(!lib.add_folder("/music/a"), "already inside /music");
        assert!(!lib.add_folder("/music"));
        assert!(lib.add_folder("/more"));
        assert!(!is_under("/music2/x.mp3", "/music"), "a folder is not a prefix of a name");
        let in_a = Filter { folder: Some("/music/a"), ..Filter::default() };
        assert_eq!(lib.find(&in_a, Sort::Artist, false).len(), 2);
        lib.replace_folder("/more", vec![track("/more/n.mp3", "New", "", 0, "N")]);
        assert_eq!(lib.tracks.len(), 6);
        lib.replace_folder("/more", vec![]);
        assert_eq!(lib.tracks.len(), 5, "a rescan drops what is gone");
        lib.remove_folder("/music");
        assert_eq!((lib.folders.as_slice(), lib.tracks.len()), (["/more".to_string()].as_slice(), 0));
        assert!(lib.add_folder("/"), "a parent takes the folders inside it");
        assert_eq!(lib.folders, ["/"]);
    }

    #[test]
    fn a_deleted_file_is_forgotten_with_its_plays() {
        let mut lib = sample();
        let gone = lib.tracks[0].path.clone();
        lib.stats.rate(
            &std::env::temp_dir().join(format!("popamp-forget-{}", std::process::id())),
            &gone,
            crate::stats::Rating::new(5).unwrap(),
        );
        let before = lib.tracks.len();
        lib.forget_files(std::slice::from_ref(&gone));
        assert_eq!(lib.tracks.len(), before - 1);
        assert!(lib.tracks.iter().all(|t| t.path != gone));
        assert_eq!(lib.stats.get(&gone).rating, crate::stats::Rating::NONE);
    }
}
