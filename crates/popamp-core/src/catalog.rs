//! What the library knows of a catalog's tree: the folders and tracks of
//! each folder it opened. The tracks themselves are the library's, by
//! location ([`crate::library::Library::take_catalog`]); the tree only
//! says where they are, as a track may be in more than one folder.
//!
//! Kept in `catalogs/<id>.jsonl`, one opened folder a line:
//! `{"node":"jazz","folders":[{"id":"jazz/cool","title":"Cool"}],"tracks":["radio:96064"]}`,
//! the top of the catalog being the node `""`. It is shown at start, while
//! the catalog is asked again.

use popamp_plugin_api::{Contents, Folder, Track};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// The keys of the library's columns, as the settings and a catalog's
/// `columns` name them.
pub const COLUMNS: [&str; 36] = [
    "artist",
    "title",
    "album",
    "time",
    "genre",
    "year",
    "rating",
    "track",
    "file",
    "comment",
    "bitrate",
    "plays",
    "played",
    "added",
    "albumartist",
    "discnumber",
    "composer",
    "originaldate",
    "bpm",
    "label",
    "grouping",
    "musicbrainz_trackid",
    "codec",
    "samplerate",
    "channels",
    "bitspersample",
    "replaygain_track_gain",
    "replaygain_album_gain",
    "filesize",
    "modified",
    "published",
    "popularity",
    "description",
    "country",
    "language",
    "homepage",
];

/// What a catalog is: its manifest's `[library]` table.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct About {
    /// Its name in the library's tree.
    pub title: String,
    /// The columns its tracks show, by their keys (see [`COLUMNS`]),
    /// for every folder of it; the user may change them.
    #[serde(default)]
    pub columns: Vec<String>,
}

impl About {
    /// Why its columns are none the library has.
    pub fn check_columns(&self) -> Result<(), String> {
        for (i, key) in self.columns.iter().enumerate() {
            if !COLUMNS.contains(&key.as_str()) {
                return Err(format!("[library] has no column {key:?}; there are {}", COLUMNS.join(", ")));
            }
            if self.columns[..i].contains(key) {
                return Err(format!("[library] has the column {key:?} twice"));
            }
        }
        Ok(())
    }
}

/// What one folder held when it was opened.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Opened {
    /// Its folders, without their contents.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<Folder>,
    /// Its tracks' locations, in the catalog's order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tracks: Vec<String>,
}

/// A line of the file.
#[derive(Serialize, Deserialize)]
struct Line {
    node: String,
    #[serde(flatten)]
    opened: Opened,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tree {
    opened: BTreeMap<String, Opened>,
}

impl Tree {
    /// The tree in `text`; broken lines are skipped.
    pub fn parse(text: &str) -> Tree {
        let lines = text.lines().filter_map(|l| serde_json::from_str::<Line>(l).ok());
        Tree { opened: lines.map(|l| (l.node, l.opened)).collect() }
    }

    pub fn to_text(&self) -> String {
        let line = |(node, opened): (&String, &Opened)| Line { node: node.clone(), opened: opened.clone() };
        let lines = self.opened.iter().map(line).map(|l| serde_json::to_string(&l));
        lines.map(|l| l.expect("plain data always serialises") + "\n").collect()
    }

    /// What `node` held, if it was opened.
    pub fn get(&self, node: &str) -> Option<&Opened> {
        self.opened.get(node)
    }

    /// Takes what the catalog gave for `node`: in place of what it held, or
    /// after it for a further part (`more`). A folder given with its
    /// contents is opened too. Returns the tracks, for the library.
    pub fn take(&mut self, node: &str, contents: Contents, more: bool) -> Vec<Track> {
        let mut tracks = Vec::new();
        self.take_into(node, contents, more, &mut tracks);
        tracks
    }

    fn take_into(&mut self, node: &str, contents: Contents, more: bool, tracks: &mut Vec<Track>) {
        let opened = self.opened.entry(node.to_string()).or_default();
        if !more {
            *opened = Opened::default();
        }
        opened.tracks.extend(contents.tracks.iter().map(|t| t.location.clone()));
        tracks.extend(contents.tracks);
        let mut inner = Vec::new();
        for mut f in contents.folders {
            inner.extend(f.contents.take().map(|c| (f.id.clone(), c)));
            opened.folders.push(f);
        }
        for (id, c) in inner {
            self.take_into(&id, c, false, tracks);
        }
    }

    /// The title of folder `node`, as the folder that holds it gave it.
    pub fn title(&self, node: &str) -> Option<&str> {
        self.opened.values().flat_map(|o| &o.folders).find(|f| f.id == node).map(|f| f.title.as_str())
    }

    /// Every location the tree holds.
    pub fn locations(&self) -> HashSet<&str> {
        self.opened.values().flat_map(|o| o.tracks.iter().map(String::as_str)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(location: &str) -> Track {
        Track { location: location.into(), ..Track::default() }
    }

    fn folder(id: &str, contents: Option<Contents>) -> Folder {
        Folder { id: id.into(), title: id.to_uppercase(), contents }
    }

    #[test]
    fn a_folder_given_with_its_contents_is_opened_and_a_part_goes_after_the_last() {
        let mut tree = Tree::default();
        let jazz = Contents { tracks: vec![track("r:1")], ..Contents::default() };
        let top = Contents { folders: vec![folder("jazz", Some(jazz)), folder("rock", None)], tracks: vec![track("r:0")], more: None };
        let got: Vec<String> = tree.take("", top, false).into_iter().map(|t| t.location).collect();
        assert_eq!(got, ["r:0", "r:1"], "every track of the tree, for the library");
        let titles: Vec<&str> = tree.get("").unwrap().folders.iter().map(|f| f.title.as_str()).collect();
        assert_eq!(titles, ["JAZZ", "ROCK"]);
        assert!(tree.get("").unwrap().folders.iter().all(|f| f.contents.is_none()), "the tree keeps contents once, under their node");
        assert_eq!(tree.get("jazz").unwrap().tracks, ["r:1"]);
        assert_eq!(tree.get("rock"), None, "not opened yet");
        assert_eq!((tree.title("rock"), tree.title("pop")), (Some("ROCK"), None));
        tree.take("rock", Contents { tracks: vec![track("r:2")], ..Contents::default() }, false);
        tree.take("rock", Contents { tracks: vec![track("r:3")], ..Contents::default() }, true);
        assert_eq!(tree.get("rock").unwrap().tracks, ["r:2", "r:3"]);
        tree.take("rock", Contents { tracks: vec![track("r:4")], ..Contents::default() }, false);
        assert_eq!(tree.get("rock").unwrap().tracks, ["r:4"], "asked again, it holds what it holds now");
        let mut all: Vec<&str> = tree.locations().into_iter().collect();
        all.sort();
        assert_eq!(all, ["r:0", "r:1", "r:4"]);
    }

    #[test]
    fn a_catalog_names_its_columns_by_their_keys_each_once() {
        let about = |columns: &[&str]| About { title: "Radio".into(), columns: columns.iter().map(|c| c.to_string()).collect() };
        assert_eq!(about(&["title", "genre", "country", "bitrate"]).check_columns(), Ok(()));
        assert_eq!(about(&[]).check_columns(), Ok(()), "the player's choice");
        assert!(about(&["title", "mood"]).check_columns().unwrap_err().starts_with("[library] has no column \"mood\""));
        assert_eq!(about(&["title", "title"]).check_columns().unwrap_err(), "[library] has the column \"title\" twice");
    }

    #[test]
    fn the_tree_reads_back_what_it_wrote_and_skips_broken_lines() {
        let mut tree = Tree::default();
        let top = Contents { folders: vec![folder("jazz", None)], tracks: vec![track("r:0")], more: None };
        tree.take("", top, false);
        let text = tree.to_text();
        assert_eq!(text, "{\"node\":\"\",\"folders\":[{\"id\":\"jazz\",\"title\":\"JAZZ\"}],\"tracks\":[\"r:0\"]}\n");
        assert_eq!(Tree::parse(&format!("not json\n{text}")), tree);
    }
}
