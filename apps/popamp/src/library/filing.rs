//! Moving or copying picked files into a folder of the library, as
//! `Artist/Album/<file name>` under it, away from the window. The library
//! is scanned again after, and follows the moved files with their plays
//! and ratings; the playlists take their new places.

use super::LibEvent;
use crate::menu::{MenuAction, MenuItem};
use crate::model::{AppEvent, Model};
use popamp_core::meta::TrackMeta;
use std::io;
use std::path::{Path, PathBuf};

/// Files to go into library folder `folder`, picked in the playlist or in
/// the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToLibrary {
    pub folder: usize,
    pub copy: bool,
    pub from: Picked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picked {
    Playlist,
    Library,
}

/// "Move to library" and "Copy to library", each with the library's
/// folders.
pub fn menu(folders: &[String], from: Picked) -> [MenuItem; 2] {
    let items = |copy: bool| -> Vec<MenuItem> {
        if folders.is_empty() {
            return vec![MenuItem::label(tr!("menu.playlist.noLibraryFolders"))];
        }
        let item = |(folder, f): (usize, &String)| MenuItem::action(f, "", MenuAction::ToLibrary(ToLibrary { folder, copy, from }));
        folders.iter().enumerate().map(item).collect()
    };
    [MenuItem::sub(tr!("menu.playlist.moveToLibrary"), items(false)), MenuItem::sub(tr!("menu.playlist.copyToLibrary"), items(true))]
}

/// Where the file at `file` goes in library folder `folder`: under its
/// album's artist (else its artist) and its album, by its own name.
pub fn destination(folder: &Path, meta: &TrackMeta, file: &Path) -> PathBuf {
    let artist = meta.album_artist.as_deref().or(meta.artist.as_deref());
    let artist = part(artist, tr!("library.unknownArtist"));
    let album = part(meta.album.as_deref(), tr!("library.unknownAlbum"));
    folder.join(artist).join(album).join(file.file_name().unwrap_or_default())
}

/// A tag as a folder's name, on every system: no slashes or other
/// characters Windows forbids, no dot or space at its end; `none` for no
/// tag.
fn part(tag: Option<&str>, none: &str) -> String {
    let name: String = tag.unwrap_or("").chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    let name = name.trim().trim_end_matches(['.', ' ']);
    if name.is_empty() {
        none.to_string()
    } else {
        name.to_string()
    }
}

/// Moves or copies the file at `from` to `to`, making its folders. A file
/// already at `to` stays; a copy shows there only once whole.
fn file(from: &Path, to: &Path, copy: bool) -> io::Result<()> {
    if to.exists() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} is there already", to.display())));
    }
    std::fs::create_dir_all(to.parent().unwrap_or(Path::new(".")))?;
    if !copy {
        match std::fs::rename(from, to) {
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
            done => return done,
        }
    }
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let part = to.with_file_name(format!(".{name}.popamp-part"));
    let copied = std::fs::copy(from, &part).and_then(|_| std::fs::rename(&part, to));
    if copied.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    copied?;
    if copy {
        Ok(())
    } else {
        std::fs::remove_file(from)
    }
}

/// Files each of `paths` into `folder`; the old and new path of those
/// filed, and how many could not be.
pub fn file_all(paths: &[String], folder: &Path, copy: bool) -> (Vec<(String, String)>, usize) {
    let (mut done, mut failed) = (Vec::new(), 0);
    for path in paths {
        let from = Path::new(path);
        let meta = popamp_audio::read_meta(from, &Default::default()).unwrap_or_default();
        let to = destination(folder, &meta, from);
        if to == from {
            continue;
        }
        match file(from, &to, copy) {
            Ok(()) => done.push((path.clone(), to.to_string_lossy().into_owned())),
            Err(e) => {
                log::warn!("cannot {} {path} to {}: {e}", if copy { "copy" } else { "move" }, to.display());
                failed += 1;
            }
        }
    }
    (done, failed)
}

impl Model {
    /// Moves or copies the picked files into a library folder, away from
    /// the window; `LibEvent::Filed` tells when it is done.
    pub fn file_into_library(&mut self, to: ToLibrary) {
        let Some(folder) = self.library.lib.folders.get(to.folder).map(PathBuf::from) else { return };
        let picked = match to.from {
            Picked::Playlist => self.playlist.entries().iter().filter(|e| e.selected).map(|e| e.location.clone()).collect(),
            Picked::Library => self.library.selected_paths(),
        };
        let paths: Vec<String> = picked
            .into_iter()
            .filter(|p: &String| popamp_core::playlist::is_file(p) && popamp_core::cue::split_location(p).is_none())
            .collect();
        if paths.is_empty() {
            return;
        }
        let events = self.events.clone();
        let spawned = std::thread::Builder::new().name("popamp-filing".into()).spawn(move || {
            let (done, failed) = file_all(&paths, &folder, to.copy);
            events.send(AppEvent::Library(LibEvent::Filed { done, failed, copy: to.copy }));
        });
        if let Err(e) = spawned {
            log::warn!("cannot start filing: {e}");
        }
    }

    /// The files were filed: moved ones are where the playlists had them,
    /// and the library looks through its folders again. Says how it went.
    pub(super) fn filed(&mut self, done: &[(String, String)], failed: usize, copy: bool) {
        if !copy {
            for list in [&mut self.playlist, &mut self.lib_queue] {
                for (old, new) in done {
                    let ids: Vec<u64> = list.entries().iter().filter(|e| &e.location == old).map(|e| e.id).collect();
                    for id in ids {
                        if let Some(e) = list.find_mut_by_id(id) {
                            e.location = new.clone();
                        }
                    }
                }
            }
            self.pl_dirty += 1;
        }
        self.library_rescan(super::Reread::Changed);
        let text = match (failed, copy) {
            (0, false) => trn!(done.len(), "dialog.moved"),
            (0, true) => trn!(done.len(), "dialog.copied"),
            (_, false) => tr!("dialog.cannotMove").to_string(),
            (_, true) => tr!("dialog.cannotCopy").to_string(),
        };
        self.flash(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(artist: Option<&str>, album_artist: Option<&str>, album: Option<&str>) -> TrackMeta {
        TrackMeta {
            artist: artist.map(Into::into),
            album_artist: album_artist.map(Into::into),
            album: album.map(Into::into),
            ..TrackMeta::default()
        }
    }

    #[test]
    fn a_file_goes_under_its_album_artist_and_album_by_its_own_name() {
        let to = |m: &TrackMeta| destination(Path::new("/music"), m, Path::new("/downloads/01 Song.flac"));
        assert_eq!(to(&meta(Some("Freddie"), Some("Queen"), Some("Opera"))), Path::new("/music/Queen/Opera/01 Song.flac"));
        assert_eq!(to(&meta(Some("Queen"), None, Some("Opera"))), Path::new("/music/Queen/Opera/01 Song.flac"));
        assert_eq!(to(&meta(None, None, None)), Path::new("/music/Unknown artist/Unknown album/01 Song.flac"));
        assert_eq!(to(&meta(Some("AC/DC"), None, Some("What? <Live>. "))), Path::new("/music/AC_DC/What_ _Live_/01 Song.flac"));
        assert_eq!(to(&meta(Some("..."), None, Some(" "))), Path::new("/music/Unknown artist/Unknown album/01 Song.flac"));
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("popamp-filing-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn moving_takes_the_file_and_copying_leaves_it_and_one_there_stays() {
        let d = scratch("file");
        let from = d.join("a.mp3");
        std::fs::write(&from, "sound").unwrap();
        let to = d.join("lib/X/Y/a.mp3");
        file(&from, &to, true).unwrap();
        assert_eq!((std::fs::read(&to).unwrap(), from.exists()), (b"sound".to_vec(), true), "copied");
        std::fs::write(&from, "other").unwrap();
        assert_eq!(file(&from, &to, false).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&to).unwrap(), b"sound", "the one there kept");
        let moved = d.join("lib/Z/a.mp3");
        file(&from, &moved, false).unwrap();
        assert_eq!((std::fs::read(&moved).unwrap(), from.exists()), (b"other".to_vec(), false), "moved");
        let left: Vec<_> = std::fs::read_dir(d.join("lib/X/Y")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["a.mp3"], "no part file left");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_moved_file_is_where_the_playlist_has_it_and_the_flash_says_so() {
        let d = scratch("model");
        let from = d.join("in/song.flac");
        std::fs::create_dir_all(from.parent().unwrap()).unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-audio/tests/fixtures/silence.flac");
        std::fs::copy(fixture, &from).unwrap();
        let fields = vec![(popamp_audio::tags::Field::Artist, "Queen".into()), (popamp_audio::tags::Field::Album, "Opera".into())];
        popamp_audio::tags::write(&from, &popamp_audio::tags::Changes { fields, cover: popamp_audio::tags::CoverChange::Keep }).unwrap();
        let mut m = Model::for_tests();
        let location = from.to_string_lossy().into_owned();
        m.on_expanded(
            vec![popamp_core::plformats::Item { location: location.clone(), ..Default::default() }],
            crate::model::AddMode::Append,
        );
        let lib = d.join("lib");
        let (done, failed) = file_all(&[location], &lib, false);
        m.filed(&done, failed, false);
        let to = lib.join("Queen").join("Opera").join("song.flac");
        assert!(to.exists() && !from.exists());
        assert_eq!(m.playlist.entry(0).unwrap().location, to.to_string_lossy());
        assert_eq!(m.transient.as_ref().map(|t| t.0.as_str()), Some("MOVED 1 FILE TO THE LIBRARY"));
        let (again, failed) = file_all(&[to.to_string_lossy().into_owned()], &lib, true);
        assert_eq!((again.len(), failed), (0, 0), "a file in its place already stays");
        let _ = std::fs::remove_dir_all(&d);
    }
}
